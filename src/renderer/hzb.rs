//! Отсечение перекрытого по глубине (`hzb.wgsl`): после прохода глубины строится пирамида
//! самой дальней глубины (HZB), и проход отсечения копирует отрисовки основного прохода —
//! чанков, плиток LOD, полупрозрачного — в отдельный буфер, обнуляя те, чья коробка целиком
//! за геометрией кадра. Отсечение точное: основной проход только добавляет глубину поверх
//! прохода глубины, и закрытое по ней в нём тоже не нарисовалось бы.
//!
//! Отсечение не бесплатно: пирамида и, главное, ожидание основного прохода записанного на GPU
//! буфера (он больше не идёт параллельно с SSAO) — 0.3–1 мс в 5K. Окупается оно, только когда
//! закрыт дальний рельеф (пещера, низина, вода у берега), поэтому включается по обратной
//! связи (`Feedback`): шейдер считает закрытые треугольники LOD, CPU читает их с задержкой
//! в пару кадров. На картинку решение не влияет.

use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
};

use glam::Mat4;

use super::post::{fullscreen_pass, fullscreen_pipeline};

const SHADER: &str = include_str!("../../shaders/hzb.wgsl");
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
/// Ширина цели прохода отсечения (`CULL_WIDTH` в hzb.wgsl): пиксель — отрисовка.
const CULL_WIDTH: u32 = 256;
/// Строк цели прохода отсечения.
const CULL_ROWS: u32 = 512;
/// Больше отрисовок одного пула за кадр отсечение не обрабатывает.
pub const MAX_DRAWS: usize = (CULL_WIDTH * CULL_ROWS) as usize;

/// Откуда шейдер берёт коробки отрисовок (`BOUNDS_CHUNK` в hzb.wgsl).
#[derive(Clone, Copy)]
pub enum Bounds {
    /// Смещения слотов пула чанков (`first_instance` — слот).
    Chunks,
    /// Min и max плиток LOD кадра (`first_instance` — номер плитки).
    Tiles,
}

/// Отрисовки одного пула для отсечения.
pub struct CullTarget<'a> {
    /// Аргументы отрисовок пула (`DrawIndexedIndirectArgs`) и буфер для итога — те же места.
    pub draws: &'a wgpu::Buffer,
    pub culled: &'a wgpu::Buffer,
    pub bounds: &'a wgpu::Buffer,
    pub kind: Bounds,
    /// Какие отрисовки проверять.
    pub range: Range<usize>,
}

/// Раскладка совпадает со структурой `Cull` в hzb.wgsl.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CullUniform {
    view_proj: [[f32; 4]; 4],
    screen: [f32; 4],
    range: [u32; 4],
}

/// Отсечение включено, если закрыто не меньше этой доли треугольников LOD.
const WORTH_CULLING: f32 = 0.5;
/// Выключенное отсечение раз в столько кадров пробует снова.
const PROBE_INTERVAL: u32 = 30;
/// Буферов чтения счётчиков (кадры в работе у GPU).
const READBACKS: usize = 3;

const FREE: u8 = 0;
const MAPPING: u8 = 1;
const READY: u8 = 2;

/// Решение «отсекать или нет» по счётчикам прошлых кадров.
struct Feedback {
    /// Счётчики кадра (`lod_triangles` в hzb.wgsl): всего и закрытых.
    counters: wgpu::Buffer,
    readbacks: Vec<(wgpu::Buffer, Arc<AtomicU8>)>,
    /// Буфер чтения, в который скопированы счётчики этого кадра.
    pending: Option<usize>,
    enabled: bool,
    /// Кадров до следующей пробы выключенного отсечения.
    until_probe: u32,
    #[cfg(test)]
    forced: Option<bool>,
    /// Последние прочитанные счётчики (всего, закрыто).
    #[cfg(test)]
    last: Option<(u32, u32)>,
}

pub struct Hzb {
    first: wgpu::RenderPipeline,
    down: wgpu::RenderPipeline,
    cull: wgpu::RenderPipeline,
    /// Цель прохода отсечения: в неё ничего не пишется, нужна только сетка пикселей.
    cull_target: wgpu::TextureView,
    first_layout: wgpu::BindGroupLayout,
    down_layout: wgpu::BindGroupLayout,
    cull_layout: wgpu::BindGroupLayout,
    /// Данные отсечения на каждый пул кадра (чанки, LOD).
    uniforms: [wgpu::Buffer; 2],
    targets: Targets,
    feedback: Feedback,
}

/// Пирамида под текущий размер кадра.
struct Targets {
    /// Уровни по одному (цели построения).
    levels: Vec<wgpu::TextureView>,
    /// Вход построения каждого уровня: глубина, затем предыдущий уровень.
    inputs: Vec<wgpu::BindGroup>,
    /// Вся пирамида — для отсечения.
    view: wgpu::TextureView,
    /// Размер кадра (глубины).
    size: (u32, u32),
}

impl Hzb {
    pub fn new(
        device: &wgpu::Device,
        depth_view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("hzb-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let texture_entry = |binding, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let float = wgpu::TextureSampleType::Float { filterable: false };
        let first_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hzb-first-layout"),
            entries: &[texture_entry(0, wgpu::TextureSampleType::Depth)],
        });
        let down_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hzb-down-layout"),
            entries: &[texture_entry(1, float)],
        });
        let storage = |binding, read_only| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let cull_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hzb-cull-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(
                            std::mem::size_of::<CullUniform>() as u64
                        ),
                    },
                    count: None,
                },
                storage(3, true),
                storage(4, true),
                texture_entry(5, float),
                storage(6, false),
                storage(7, false),
            ],
        });
        let first = fullscreen_pipeline(
            device,
            "hzb-first",
            &first_layout,
            &shader,
            "fs_first",
            FORMAT,
            None,
        );
        let down = fullscreen_pipeline(
            device,
            "hzb-down",
            &down_layout,
            &shader,
            "fs_down",
            FORMAT,
            None,
        );
        let cull_format = wgpu::TextureFormat::R8Unorm;
        let cull = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("hzb-cull"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("hzb-cull"),
                    bind_group_layouts: &[Some(&cull_layout)],
                    immediate_size: 0,
                }),
            ),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_cull"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: cull_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::empty(),
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let cull_target = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("hzb-cull-target"),
                size: wgpu::Extent3d {
                    width: CULL_WIDTH,
                    height: CULL_ROWS,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: cull_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let uniform = || {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("hzb-cull-uniform"),
                size: std::mem::size_of::<CullUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let targets = Targets::new(
            device,
            &first_layout,
            &down_layout,
            depth_view,
            width,
            height,
        );
        Self {
            first,
            down,
            cull,
            cull_target,
            first_layout,
            down_layout,
            cull_layout,
            uniforms: [uniform(), uniform()],
            targets,
            feedback: Feedback::new(device),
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
            &self.first_layout,
            &self.down_layout,
            depth_view,
            width,
            height,
        );
    }

    /// Строит пирамиду по глубине прохода глубины и пишет отрисовки `targets` (не больше
    /// двух пулов, не больше `MAX_DRAWS` в каждом) в их буферы итога, закрытые — с нулём
    /// экземпляров. Вызывать после прохода глубины, до основного.
    /// Отсекать ли в этом кадре: отсечение окупалось в прошлых кадрах или пора пробы.
    pub fn wanted(&mut self) -> bool {
        let feedback = &mut self.feedback;
        #[cfg(test)]
        if let Some(culling) = feedback.forced {
            return culling;
        }
        if feedback.enabled {
            return true;
        }
        if feedback.until_probe > 1 {
            feedback.until_probe -= 1;
            return false;
        }
        feedback.until_probe = PROBE_INTERVAL;
        true
    }

    /// После `submit` кадра с отсечением: запросить чтение его счётчиков.
    pub fn after_submit(&mut self) {
        if let Some(index) = self.feedback.pending.take() {
            let (buffer, state) = &self.feedback.readbacks[index];
            let state = state.clone();
            buffer.map_async(wgpu::MapMode::Read, .., move |result| {
                state.store(if result.is_ok() { READY } else { FREE }, Ordering::Release);
            });
        }
    }

    /// Читает готовые счётчики (не ждёт GPU) и обновляет решение.
    pub fn collect(&mut self, device: &wgpu::Device) {
        let _ = device.poll(wgpu::PollType::Poll);
        let feedback = &mut self.feedback;
        for (buffer, state) in &feedback.readbacks {
            if state.load(Ordering::Acquire) != READY {
                continue;
            }
            if let Ok(view) = buffer.get_mapped_range(..) {
                let word = |at: usize| u32::from_le_bytes(view[at..at + 4].try_into().unwrap());
                let (total, hidden) = (word(0), word(4));
                feedback.enabled = total > 0 && hidden as f32 >= total as f32 * WORTH_CULLING;
                #[cfg(test)]
                {
                    feedback.last = Some((total, hidden));
                }
            }
            buffer.unmap();
            state.store(FREE, Ordering::Release);
        }
    }

    /// Отсечение в каждом кадре (`Some(true)`), никогда (`Some(false)`) или по обратной
    /// связи (`None`) — для тестов: картинка от него не зависит.
    #[cfg(test)]
    pub fn force(&mut self, culling: Option<bool>) {
        self.feedback.forced = culling;
    }

    /// Последние прочитанные счётчики треугольников LOD: (всего, закрыто).
    #[cfg(test)]
    pub fn last_counters(&self) -> Option<(u32, u32)> {
        self.feedback.last
    }

    pub fn cull(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view_projection: Mat4,
        targets: &[CullTarget<'_>],
    ) {
        if targets.iter().all(|target| target.range.is_empty()) {
            return;
        }
        for (level, input) in self.targets.levels.iter().zip(&self.targets.inputs) {
            let pipeline = if std::ptr::eq(level, &self.targets.levels[0]) {
                &self.first
            } else {
                &self.down
            };
            fullscreen_pass(encoder, level, false, pipeline, input, None);
        }
        let (width, height) = self.targets.size;
        let bind_groups: Vec<_> = targets
            .iter()
            .zip(&self.uniforms)
            .filter(|(target, _)| !target.range.is_empty())
            .map(|(target, uniform)| {
                let range = &target.range;
                queue.write_buffer(
                    uniform,
                    0,
                    bytemuck::bytes_of(&CullUniform {
                        view_proj: view_projection.to_cols_array_2d(),
                        screen: [
                            width as f32,
                            height as f32,
                            self.targets.levels.len() as f32,
                            0.0,
                        ],
                        range: [
                            range.start as u32,
                            range.len() as u32,
                            target.kind as u32,
                            0,
                        ],
                    }),
                );
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("hzb-cull-bind-group"),
                    layout: &self.cull_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: uniform.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: target.draws.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: target.bounds.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: wgpu::BindingResource::TextureView(&self.targets.view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 6,
                            resource: target.culled.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 7,
                            resource: self.feedback.counters.as_entire_binding(),
                        },
                    ],
                });
                (bind_group, range.len() as u32)
            })
            .collect();
        // Счётчики кадра — в свободный буфер чтения; нет свободного — кадр без них.
        let readback = self
            .feedback
            .readbacks
            .iter()
            .position(|(_, state)| state.load(Ordering::Acquire) == FREE);
        queue.write_buffer(&self.feedback.counters, 0, &[0; 8]);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("hzb-cull-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.cull_target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.cull);
        for (bind_group, count) in &bind_groups {
            // Строки цели по числу отрисовок.
            let rows = count.div_ceil(CULL_WIDTH).min(CULL_ROWS);
            pass.set_scissor_rect(0, 0, CULL_WIDTH, rows);
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        drop(pass);
        if let Some(index) = readback {
            let (buffer, state) = &self.feedback.readbacks[index];
            state.store(MAPPING, Ordering::Release);
            encoder.copy_buffer_to_buffer(&self.feedback.counters, 0, buffer, 0, 8);
            self.feedback.pending = Some(index);
        }
    }
}

impl Feedback {
    fn new(device: &wgpu::Device) -> Self {
        let buffer = |label, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: 8,
                usage,
                mapped_at_creation: false,
            })
        };
        Self {
            counters: buffer(
                "hzb-counters",
                wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_DST
                    | wgpu::BufferUsages::COPY_SRC,
            ),
            readbacks: (0..READBACKS)
                .map(|_| {
                    (
                        buffer(
                            "hzb-counters-readback",
                            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                        ),
                        Arc::new(AtomicU8::new(FREE)),
                    )
                })
                .collect(),
            pending: None,
            enabled: false,
            until_probe: 1,
            #[cfg(test)]
            forced: None,
            #[cfg(test)]
            last: None,
        }
    }
}

impl Targets {
    fn new(
        device: &wgpu::Device,
        first_layout: &wgpu::BindGroupLayout,
        down_layout: &wgpu::BindGroupLayout,
        depth_view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        // Уровень 0 — половина кадра (с округлением вверх), последний — 1×1.
        let base = (width.div_ceil(2), height.div_ceil(2));
        let count = 32 - base.0.max(base.1).leading_zeros();
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hzb"),
            size: wgpu::Extent3d {
                width: base.0,
                height: base.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let level_view = |level| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let levels: Vec<_> = (0..count).map(level_view).collect();
        let inputs = (0..count as usize)
            .map(|level| {
                let (layout, binding, view) = if level == 0 {
                    (first_layout, 0, depth_view)
                } else {
                    (down_layout, 1, &levels[level - 1])
                };
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("hzb-level-input"),
                    layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding,
                        resource: wgpu::BindingResource::TextureView(view),
                    }],
                })
            })
            .collect();
        Self {
            levels,
            inputs,
            view: texture.create_view(&Default::default()),
            size: (width, height),
        }
    }
}
