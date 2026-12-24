//! Объёмные облака: таблица ступеней колонок на период формы (64×64, `fs_columns`), луч
//! через слой облаков в половинном разрешении (`cloud_volume.wgsl`), затем наложение на HDR-кадр (`cloud_composite.wgsl`: кадр · пропускание + свет облаков).
//! Плотность — бесшовный 3D-шум, построенный при запуске; его же читает `block.wgsl` для
//! теней облаков на земле (группа 0, binding 4–5).

use bytemuck::Zeroable;
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

use super::{
    atmosphere::SkyLook,
    post::{HDR_FORMAT, fullscreen_pipeline},
};

const SHADER: &str = concat!(
    include_str!("../../shaders/atmosphere.wgsl"),
    include_str!("../../shaders/cloud_volume.wgsl")
);
const COMPOSITE_SHADER: &str = include_str!("../../shaders/cloud_composite.wgsl");
/// Сторона текстуры шума в текселях.
const NOISE_SIZE: usize = 64;
/// Период крупной формы облаков в блоках (`SHAPE_SCALE` в шейдерах): сдвиг ветра берётся
/// по модулю него — так он остаётся точным в f32 за сколько угодно часов.
const SHAPE_SCALE: f64 = 768.0;
/// Скорость ветра, блоков в секунду.
const WIND_SPEED: f64 = 2.0;
/// Ячеек облаков в периоде формы вдоль оси (`PERIOD_CELLS` в шейдере): сторона таблицы
/// ступеней колонок.
const PERIOD_CELLS: u32 = 64;
const COLUMN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;

/// Раскладка совпадает со структурой `Clouds` в cloud_volume.wgsl.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CloudUniform {
    inverse_view_proj: [[f32; 4]; 4],
    camera_position: [f32; 4],
    light_direction: [f32; 4],
    light_color: [f32; 4],
    sky: [f32; 4],
    params: [f32; 4],
    look: SkyLook,
    haze: [f32; 4],
}

/// Освещение и погода для облаков на кадр.
pub struct CloudLight {
    pub toward_light: Vec3,
    pub strength: f32,
    pub color: Vec3,
    /// Небо по направлению — в нём облака тают к горизонту.
    pub look: SkyLook,
    /// Плотность воздуха на блок (`FrameUniform::haze`).
    pub air: f32,
    pub daylight: f32,
    pub overcast: f32,
}

pub struct CloudVolume {
    march_layout: wgpu::BindGroupLayout,
    composite_layout: wgpu::BindGroupLayout,
    /// Таблица ступеней колонок на период формы (`fs_columns`), пересчёт каждый кадр: она
    /// зависит от облачности, а стоит 4096 пикселей.
    columns: wgpu::RenderPipeline,
    columns_bind_group: wgpu::BindGroup,
    column_table: wgpu::TextureView,
    march: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    noise_view: wgpu::TextureView,
    noise_sampler: wgpu::Sampler,
    image_sampler: wgpu::Sampler,
    targets: Targets,
}

struct Targets {
    image: wgpu::TextureView,
    march_bind_group: wgpu::BindGroup,
    composite_bind_group: wgpu::BindGroup,
    size: (u32, u32),
}

impl CloudVolume {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        depth_view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Self {
        let texture = |binding, sample_type, view_dimension| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension,
                multisampled: false,
            },
            count: None,
        };
        let sampler = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let float = wgpu::TextureSampleType::Float { filterable: true };
        let uniform_entry = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<CloudUniform>() as u64),
            },
            count: None,
        };
        let march_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cloud-march-layout"),
            entries: &[
                uniform_entry,
                texture(
                    1,
                    wgpu::TextureSampleType::Depth,
                    wgpu::TextureViewDimension::D2,
                ),
                texture(
                    4,
                    wgpu::TextureSampleType::Float { filterable: false },
                    wgpu::TextureViewDimension::D2,
                ),
            ],
        });
        let columns_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cloud-columns-layout"),
            entries: &[
                uniform_entry,
                texture(2, float, wgpu::TextureViewDimension::D3),
                sampler(3),
            ],
        });
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cloud-composite-layout"),
            entries: &[
                texture(0, float, wgpu::TextureViewDimension::D2),
                sampler(1),
            ],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cloud-volume-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let columns = fullscreen_pipeline(
            device,
            "cloud-columns",
            &columns_layout,
            &shader,
            "fs_columns",
            COLUMN_FORMAT,
            None,
        );
        let march = fullscreen_pipeline(
            device,
            "cloud-march",
            &march_layout,
            &shader,
            "fs_march",
            HDR_FORMAT,
            None,
        );
        let composite_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cloud-composite-shader"),
            source: wgpu::ShaderSource::Wgsl(COMPOSITE_SHADER.into()),
        });
        let composite = composite_pipeline(device, &composite_layout, &composite_shader);

        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("cloud-uniform"),
            contents: bytemuck::bytes_of(&CloudUniform::zeroed()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let size = wgpu::Extent3d {
            width: NOISE_SIZE as u32,
            height: NOISE_SIZE as u32,
            depth_or_array_layers: NOISE_SIZE as u32,
        };
        let noise = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("cloud-noise"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::R8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &cloud_noise(),
        );
        let noise_view = noise.create_view(&Default::default());
        let noise_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cloud-noise-sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let column_table = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("cloud-columns"),
                size: wgpu::Extent3d {
                    width: PERIOD_CELLS,
                    height: PERIOD_CELLS,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: COLUMN_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let columns_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cloud-columns-bind-group"),
            layout: &columns_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&noise_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&noise_sampler),
                },
            ],
        });
        let image_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cloud-image-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let targets = Targets::new(
            device,
            &march_layout,
            &composite_layout,
            &uniform,
            depth_view,
            &column_table,
            &image_sampler,
            width,
            height,
        );
        Self {
            march_layout,
            composite_layout,
            columns,
            columns_bind_group,
            column_table,
            march,
            composite,
            uniform,
            noise_view,
            noise_sampler,
            image_sampler,
            targets,
        }
    }

    pub fn resize(
        &mut self,
        device: &wgpu::Device,
        depth_view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) {
        self.targets = Targets::new(
            device,
            &self.march_layout,
            &self.composite_layout,
            &self.uniform,
            depth_view,
            &self.column_table,
            &self.image_sampler,
            width,
            height,
        );
    }

    /// Шум облаков и его сэмплер (с повтором) — для теней облаков в `block.wgsl`.
    pub fn noise(&self) -> (&wgpu::TextureView, &wgpu::Sampler) {
        (&self.noise_view, &self.noise_sampler)
    }

    /// Сдвиг ветра в блоках по модулю периода шума.
    pub fn wind(time: f64) -> f32 {
        (time * WIND_SPEED).rem_euclid(SHAPE_SCALE) as f32
    }

    pub fn prepare(
        &self,
        queue: &wgpu::Queue,
        view_projection: Mat4,
        camera: Vec3,
        time: f64,
        light: &CloudLight,
    ) {
        let (width, height) = self.targets.size;
        let [r, g, b] = light.look.ambient().to_array();
        let uniform = CloudUniform {
            inverse_view_proj: view_projection.inverse().to_cols_array_2d(),
            camera_position: camera.extend(1.0).to_array(),
            light_direction: light.toward_light.extend(light.strength).to_array(),
            light_color: light.color.extend(1.0).to_array(),
            sky: [r, g, b, light.daylight],
            params: [
                Self::wind(time),
                light.overcast,
                width as f32,
                height as f32,
            ],
            look: light.look,
            haze: [light.air, 0.0, 0.0, 0.0],
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
    }

    /// Таблица колонок, затем луч через облака в текстуру половинного разрешения.
    pub fn encode_march(&self, encoder: &mut wgpu::CommandEncoder) {
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("cloud-columns-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.column_table,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.columns);
            pass.set_bind_group(0, &self.columns_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("cloud-march-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.targets.image,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.march);
        pass.set_bind_group(0, &self.targets.march_bind_group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Наложение облаков на HDR-кадр (в уже открытом проходе без глубины).
    pub fn draw_composite(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.composite);
        pass.set_bind_group(0, &self.targets.composite_bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

impl Targets {
    #[allow(clippy::too_many_arguments)]
    fn new(
        device: &wgpu::Device,
        march_layout: &wgpu::BindGroupLayout,
        composite_layout: &wgpu::BindGroupLayout,
        uniform: &wgpu::Buffer,
        depth_view: &wgpu::TextureView,
        column_table: &wgpu::TextureView,
        image_sampler: &wgpu::Sampler,
        width: u32,
        height: u32,
    ) -> Self {
        let image = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("cloud-image"),
                size: wgpu::Extent3d {
                    width: (width / 2).max(1),
                    height: (height / 2).max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: HDR_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let march_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cloud-march-bind-group"),
            layout: march_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(column_table),
                },
            ],
        });
        let composite_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cloud-composite-bind-group"),
            layout: composite_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&image),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(image_sampler),
                },
            ],
        });
        Self {
            image,
            march_bind_group,
            composite_bind_group,
            size: (width.max(1), height.max(1)),
        }
    }
}

/// `кадр · пропускание + свет облаков`: альфа облаков — пропускание.
fn composite_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    shader: &wgpu::ShaderModule,
) -> wgpu::RenderPipeline {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("cloud-composite"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("cloud-composite"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_composite"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_composite"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: HDR_FORMAT,
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::One,
                        dst_factor: wgpu::BlendFactor::SrcAlpha,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Zero,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                }),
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

/// Бесшовный шум облаков `NOISE_SIZE`³: сумма октав шума значений с периодом, кратным
/// стороне текстуры, — текстура повторяется без швов.
fn cloud_noise() -> Vec<u8> {
    const OCTAVES: [(usize, f32); 4] = [(4, 0.5), (8, 0.27), (16, 0.15), (32, 0.08)];
    let n = NOISE_SIZE;
    let mut values = vec![0.0f32; n * n * n];
    for (index, &(cells, weight)) in OCTAVES.iter().enumerate() {
        let lattice: Vec<f32> = (0..cells * cells * cells)
            .map(|i| {
                let mut rng = crate::world::noise::SplitMix64((index as u64) << 32 | i as u64);
                (rng.next() >> 40) as f32 / (1u64 << 24) as f32
            })
            .collect();
        let at = |x: usize, y: usize, z: usize| {
            lattice[((z % cells) * cells + (y % cells)) * cells + (x % cells)]
        };
        let scale = cells as f32 / n as f32;
        for z in 0..n {
            for y in 0..n {
                for x in 0..n {
                    let p = [x as f32 * scale, y as f32 * scale, z as f32 * scale];
                    let cell = p.map(|v| v.floor() as usize);
                    let f = p.map(|v| {
                        let t = v.fract();
                        t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
                    });
                    let mut sum = 0.0;
                    for corner in 0..8 {
                        let (dx, dy, dz) = (corner & 1, (corner >> 1) & 1, corner >> 2);
                        let w = (if dx == 1 { f[0] } else { 1.0 - f[0] })
                            * (if dy == 1 { f[1] } else { 1.0 - f[1] })
                            * (if dz == 1 { f[2] } else { 1.0 - f[2] });
                        sum += w * at(cell[0] + dx, cell[1] + dy, cell[2] + dz);
                    }
                    values[(z * n + y) * n + x] += sum * weight;
                }
            }
        }
    }
    let total: f32 = OCTAVES.iter().map(|&(_, weight)| weight).sum();
    // Сумма октав сжата к середине — растягивается на весь диапазон байта.
    values
        .iter()
        .map(|&v| (((v / total - 0.5) * 1.8 + 0.5).clamp(0.0, 1.0) * 255.0) as u8)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_noise_tiles_and_spans_the_range() {
        let noise = cloud_noise();
        let n = NOISE_SIZE;
        assert_eq!(noise.len(), n * n * n);
        let (min, max) = noise
            .iter()
            .fold((255u8, 0u8), |(lo, hi), &v| (lo.min(v), hi.max(v)));
        assert!(min < 40 && max > 215, "диапазон {min}..{max}");
        // Без шва: соседи через край текстуры отличаются не больше соседей внутри.
        let at = |x: usize, y: usize, z: usize| noise[(z * n + y) * n + x] as i32;
        let seam = (0..n)
            .map(|y| (at(n - 1, y, 5) - at(0, y, 5)).abs())
            .max()
            .unwrap();
        let inside = (0..n)
            .map(|y| (at(n - 2, y, 5) - at(n - 1, y, 5)).abs())
            .max()
            .unwrap();
        assert!(seam <= inside * 2 + 4, "шов {seam}, внутри {inside}");
        // Таблица колонок покрывает ровно период формы: ячейка 12 блоков, период 768.
        assert_eq!(f64::from(PERIOD_CELLS) * 12.0, SHAPE_SCALE);
        assert!(SHADER.contains(&format!("const PERIOD_CELLS: i32 = {PERIOD_CELLS};")));
        assert!(SHADER.contains("const CELL: f32 = 12.0;"));
        // Ветер по модулю периода.
        assert!((CloudVolume::wind(1.0e9) - (2.0e9f64 % SHAPE_SCALE) as f32).abs() < 1e-3);
    }
}
