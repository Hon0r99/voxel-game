//! HDR-цель мира, свечение (bloom) и финальный проход: тональная кривая из HDR в цвета
//! экрана. Мир рисуется в `Rgba16Float` — яркость может превышать 1 (солнце, блики),
//! а сжатие в диапазон экрана происходит один раз, в конце.

use super::metalfx::MetalFx;
use super::shafts::{DirectLight, LightShafts};

const SHADER: &str = include_str!("../../shaders/post.wgsl");
const BLOOM_SHADER: &str = include_str!("../../shaders/bloom.wgsl");
const FXAA_SHADER: &str = include_str!("../../shaders/fxaa.wgsl");

/// Формат кадра мира до тональной кривой.
pub const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Экспозиция: множитель яркости перед кривой.
const EXPOSURE: f32 = 1.0;
/// Сила свечения при сложении с кадром.
const BLOOM_INTENSITY: f32 = 0.35;
/// Уровней цепочки свечения (первый — половина разрешения).
const BLOOM_LEVELS: u32 = 6;
/// Размер `Settings` финального прохода (`post.wgsl`).
const SETTINGS_SIZE: u64 = 80;

/// Параметры финального прохода на кадр: время суток, погода, камера под водой.
#[derive(Clone, Copy, Debug)]
pub struct GradeInput {
    /// Высота солнца: синус угла (`Atmosphere::sun_angle`), < 0 — ночь.
    pub sun_height: f32,
    pub overcast: f32,
    pub underwater: bool,
    /// Секунды по модулю часа.
    pub time: f32,
    pub enabled: bool,
    /// Размер экрана в пикселях: кадр мира меньше него (`Renderer::set_render_scale`) —
    /// растягивается с повышением резкости.
    pub output: [f32; 2],
}

/// `Settings` прохода: экспозиция и свечение, затем цветокоррекция. Ночью — холоднее и менее
/// насыщенно, на восходе и закате — тёплые света, в непогоду — серее.
fn post_settings(input: GradeInput) -> [f32; 20] {
    let smoothstep = |a: f32, b: f32, x: f32| {
        let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let night = 1.0 - smoothstep(-0.15, 0.1, input.sun_height);
    let twilight = (1.0 - smoothstep(0.0, 0.3, input.sun_height.abs())) * (1.0 - night);
    let mix3 = |a: [f32; 3], b: [f32; 3], t: f32| {
        [
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
        ]
    };
    let saturation = 1.08 - 0.18 * night - 0.12 * input.overcast;
    let contrast = 1.04;
    let vignette = 0.06;
    let shadow = mix3([0.97, 0.99, 1.04], [0.90, 0.96, 1.12], night);
    let highlight = mix3([1.02, 1.0, 0.97], [1.08, 0.99, 0.88], twilight);
    let flag = |on: bool| f32::from(u8::from(on));
    [
        EXPOSURE,
        BLOOM_INTENSITY,
        flag(input.enabled),
        flag(input.underwater),
        saturation,
        contrast,
        vignette,
        input.time,
        shadow[0],
        shadow[1],
        shadow[2],
        0.25 + 0.15 * night,
        highlight[0],
        highlight[1],
        highlight[2],
        0.2 + 0.2 * twilight,
        input.output[0],
        input.output[1],
        0.0,
        0.0,
    ]
}

pub struct PostProcess {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    settings: wgpu::Buffer,
    sampler: wgpu::Sampler,
    bloom: Bloom,
    shafts: LightShafts,
    /// Кадр мира в HDR: в него рисует основной проход.
    pub hdr_view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
    /// Апскейл MetalFX кадра мира до экрана (`set_metalfx`); `bind_group` тогда читает его
    /// выход вместо `hdr_view`.
    metalfx: Option<MetalFx>,
    /// MetalFX включён настройкой (действует, только если кадр мира меньше экрана).
    metalfx_wanted: bool,
    /// Размер кадра мира и экрана — для пересоздания апскейлера.
    sizes: [(u32, u32); 2],
    fxaa: Fxaa,
    /// Сглаживание FXAA: финальный проход пишет в `fxaa.input`, FXAA — в поверхность.
    pub antialiasing: bool,
}

impl PostProcess {
    /// `depth_view` — глубина кадра мира (по ней лучи солнца отличают небо от земли).
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        output_format: wgpu::TextureFormat,
        depth_view: &wgpu::TextureView,
        (width, height): (u32, u32),
        output: (u32, u32),
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post-layout"),
            entries: &[
                texture_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(SETTINGS_SIZE),
                    },
                    count: None,
                },
                texture_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                // Солнечные лучи (shafts.wgsl), четверть разрешения.
                texture_entry(4),
            ],
        });
        let pipeline = fullscreen_pipeline(
            device,
            "post",
            &layout,
            &shader,
            "fs_main",
            output_format,
            None,
        );
        let settings = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("post-settings"),
            size: SETTINGS_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(
            &settings,
            0,
            bytemuck::cast_slice(&post_settings(GradeInput {
                sun_height: 1.0,
                overcast: 0.0,
                underwater: false,
                time: 0.0,
                enabled: true,
                output: [width as f32, height as f32],
            })),
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("post-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let hdr_view = create_target(device, "hdr-target", width, height);
        let bloom = Bloom::new(device, &sampler, &hdr_view, width, height);
        let shafts = LightShafts::new(device, depth_view, width, height);
        let bind_group = create_bind_group(
            device, &layout, &hdr_view, &settings, &bloom, &shafts, &sampler,
        );
        let fxaa = Fxaa::new(device, output_format, &sampler, output.0, output.1);
        Self {
            pipeline,
            layout,
            settings,
            sampler,
            bloom,
            shafts,
            hdr_view,
            bind_group,
            metalfx: None,
            metalfx_wanted: false,
            sizes: [(width, height), output],
            fxaa,
            antialiasing: false,
        }
    }

    /// Включает или выключает апскейл MetalFX (`metalfx.rs`). Нужен, только если кадр мира
    /// меньше экрана; без поддержки устройства — обычный апскейл в `post.wgsl`.
    pub fn set_metalfx(&mut self, device: &wgpu::Device, enabled: bool) {
        if enabled != self.metalfx_wanted {
            self.metalfx_wanted = enabled;
            self.rebuild_metalfx(device);
        }
    }

    /// Апскейл MetalFX идёт в этом кадре.
    pub fn metalfx_active(&self) -> bool {
        self.metalfx.is_some()
    }

    fn rebuild_metalfx(&mut self, device: &wgpu::Device) {
        let [scene, output] = self.sizes;
        let smaller = scene.0 < output.0 || scene.1 < output.1;
        self.metalfx = (self.metalfx_wanted && smaller)
            .then(|| MetalFx::new(device, scene, output))
            .flatten();
        let source = self.metalfx.as_ref().map_or(&self.hdr_view, |fx| &fx.view);
        self.bind_group = create_bind_group(
            device,
            &self.layout,
            source,
            &self.settings,
            &self.bloom,
            &self.shafts,
            &self.sampler,
        );
    }

    /// Командные буферы апскейла MetalFX — между кадром мира и финальным проходом.
    pub fn encode_upscale(&self, device: &wgpu::Device) -> Vec<wgpu::CommandBuffer> {
        self.metalfx
            .as_ref()
            .map(|fx| fx.encode(device, self.hdr_view.texture()))
            .unwrap_or_default()
    }

    /// `(width, height)` — кадр мира (HDR, bloom, лучи), `output` — экран (FXAA).
    pub fn resize(
        &mut self,
        device: &wgpu::Device,
        depth_view: &wgpu::TextureView,
        (width, height): (u32, u32),
        output: (u32, u32),
    ) {
        self.hdr_view = create_target(device, "hdr-target", width, height);
        self.bloom
            .resize(device, &self.sampler, &self.hdr_view, width, height);
        self.shafts.resize(device, depth_view, width, height);
        self.fxaa.resize(device, &self.sampler, output.0, output.1);
        self.sizes = [(width, height), output];
        self.rebuild_metalfx(device);
    }

    /// Цветокоррекция кадра (`post_settings`).
    pub fn prepare_grade(&self, queue: &wgpu::Queue, input: GradeInput) {
        queue.write_buffer(
            &self.settings,
            0,
            bytemuck::cast_slice(&post_settings(input)),
        );
    }

    /// Положение солнца на экране для лучей (см. `LightShafts::prepare`).
    pub fn prepare_shafts(
        &self,
        queue: &wgpu::Queue,
        view_projection: glam::Mat4,
        camera: &super::camera::Camera,
        aspect: f32,
        light: DirectLight,
    ) {
        self.shafts
            .prepare(queue, view_projection, camera, aspect, light);
    }

    /// Проходы свечения и лучей: после основного прохода, до финального.
    /// Свечение и лучи; `timestamps` — метки времени GPU на последнем проходе.
    /// `shafts` = false — кадр лучей пишет объёмный свет (`volume.wgsl`) после свечения,
    /// метки времени — его.
    pub fn encode_effects(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
        shafts: bool,
    ) {
        self.bloom.encode(encoder);
        if shafts {
            self.shafts.encode(encoder, timestamps);
        }
    }

    /// Кадр лучей, который складывает финальный проход (в него пишет и объёмный свет).
    pub fn shafts_target(&self) -> &wgpu::TextureView {
        self.shafts.result()
    }

    /// С FXAA: тональная кривая отдельным проходом в промежуточную текстуру (её сгладит
    /// `draw`). Без FXAA ничего не делает — кривая рисуется прямо в поверхность.
    pub fn encode_tonemap(&self, encoder: &mut wgpu::CommandEncoder) {
        if self.antialiasing {
            fullscreen_pass(
                encoder,
                &self.fxaa.input,
                true,
                &self.pipeline,
                &self.bind_group,
                None,
            );
        }
    }

    /// Полноэкранный треугольник в поверхность: кадр + свечение, тональная кривая — или,
    /// с FXAA, сглаженный готовый кадр.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.antialiasing {
            pass.set_pipeline(&self.fxaa.pipeline);
            pass.set_bind_group(0, &self.fxaa.bind_group, &[]);
        } else {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
        }
        pass.draw(0..3, 0..1);
    }
}

/// Сглаживание FXAA (`fxaa.wgsl`): кадр после тональной кривой в текстуре формата
/// поверхности, сглаженный — в поверхность.
struct Fxaa {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
    input: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
}

impl Fxaa {
    fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        sampler: &wgpu::Sampler,
        width: u32,
        height: u32,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fxaa-shader"),
            source: wgpu::ShaderSource::Wgsl(FXAA_SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fxaa-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline =
            fullscreen_pipeline(device, "fxaa", &layout, &shader, "fs_main", format, None);
        let (input, bind_group) = Self::target(device, &layout, format, sampler, width, height);
        Self {
            pipeline,
            layout,
            format,
            input,
            bind_group,
        }
    }

    fn resize(&mut self, device: &wgpu::Device, sampler: &wgpu::Sampler, width: u32, height: u32) {
        (self.input, self.bind_group) =
            Self::target(device, &self.layout, self.format, sampler, width, height);
    }

    fn target(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        format: wgpu::TextureFormat,
        sampler: &wgpu::Sampler,
        width: u32,
        height: u32,
    ) -> (wgpu::TextureView, wgpu::BindGroup) {
        let input = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("fxaa-input"),
                size: wgpu::Extent3d {
                    width: width.max(1),
                    height: height.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fxaa-bind-group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&input),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });
        (input, bind_group)
    }
}

/// Цепочка уровней свечения: уменьшение с отбором яркого, затем сложение обратно.
struct Bloom {
    prefilter: wgpu::RenderPipeline,
    downsample: wgpu::RenderPipeline,
    upsample: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    /// Уровни от половины разрешения к меньшим.
    levels: Vec<wgpu::TextureView>,
    /// Вход каждого уменьшения: кадр, затем уровни 0..n-2.
    down_inputs: Vec<wgpu::BindGroup>,
    /// Вход каждого увеличения: уровни n-1..1.
    up_inputs: Vec<wgpu::BindGroup>,
}

impl Bloom {
    fn new(
        device: &wgpu::Device,
        sampler: &wgpu::Sampler,
        hdr_view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bloom-shader"),
            source: wgpu::ShaderSource::Wgsl(BLOOM_SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bloom-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let additive = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::REPLACE,
        };
        let pipeline = |entry, blend| {
            fullscreen_pipeline(device, "bloom", &layout, &shader, entry, HDR_FORMAT, blend)
        };
        let mut bloom = Self {
            prefilter: pipeline("fs_prefilter", None),
            downsample: pipeline("fs_downsample", None),
            upsample: pipeline("fs_upsample", Some(additive)),
            layout,
            levels: Vec::new(),
            down_inputs: Vec::new(),
            up_inputs: Vec::new(),
        };
        bloom.resize(device, sampler, hdr_view, width, height);
        bloom
    }

    fn resize(
        &mut self,
        device: &wgpu::Device,
        sampler: &wgpu::Sampler,
        hdr_view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) {
        self.levels = (1..=BLOOM_LEVELS)
            .map(|level| create_target(device, "bloom-level", width >> level, height >> level))
            .collect();
        let input = |view: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("bloom-input"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                ],
            })
        };
        self.down_inputs = std::iter::once(hdr_view)
            .chain(&self.levels[..self.levels.len() - 1])
            .map(input)
            .collect();
        self.up_inputs = self.levels[1..].iter().rev().map(input).collect();
    }

    fn encode(&self, encoder: &mut wgpu::CommandEncoder) {
        let count = self.levels.len();
        for (level, input) in self.down_inputs.iter().enumerate() {
            let pipeline = if level == 0 {
                &self.prefilter
            } else {
                &self.downsample
            };
            fullscreen_pass(encoder, &self.levels[level], true, pipeline, input, None);
        }
        // Уровень i+1 прибавляется к уровню i, от самого маленького к половине кадра.
        for (step, input) in self.up_inputs.iter().enumerate() {
            let target = count - 2 - step;
            fullscreen_pass(
                encoder,
                &self.levels[target],
                false,
                &self.upsample,
                input,
                None,
            );
        }
    }

    fn result(&self) -> &wgpu::TextureView {
        &self.levels[0]
    }
}

pub(super) fn fullscreen_pass(
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    clear: bool,
    pipeline: &wgpu::RenderPipeline,
    input: &wgpu::BindGroup,
    timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("post-effect-pass"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: if clear {
                    wgpu::LoadOp::Clear(wgpu::Color::BLACK)
                } else {
                    wgpu::LoadOp::Load
                },
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: timestamps,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, input, &[]);
    pass.draw(0..3, 0..1);
}

pub(super) fn fullscreen_pipeline(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::BindGroupLayout,
    shader: &wgpu::ShaderModule,
    entry: &str,
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

pub(super) fn create_target(
    device: &wgpu::Device,
    label: &str,
    width: u32,
    height: u32,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR_FORMAT,
            // COPY_SRC — копия кадра для прохода воды (water.rs).
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

fn create_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    hdr_view: &wgpu::TextureView,
    settings: &wgpu::Buffer,
    bloom: &Bloom,
    shafts: &LightShafts,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("post-bind-group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(hdr_view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: settings.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(bloom.result()),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(shafts.result()),
            },
        ],
    })
}
