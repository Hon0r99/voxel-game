//! Раскладка данных кадра и пайплайны мира. Не зависят от окна, поэтому создаются и в тестах.

use super::*;

const BLOCK_VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Uint32, 1 => Uint32, 2 => Uint32];

const CHUNK_INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 1] =
    wgpu::vertex_attr_array![3 => Float32x3];

pub(super) fn block_vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<BlockVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &BLOCK_VERTEX_ATTRIBUTES,
    }
}

/// Смещение чанка — per-instance атрибут из общего буфера смещений; слот чанка задаётся
/// через `first_instance` отрисовки.
pub(super) fn chunk_instance_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<[f32; 3]>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &CHUNK_INSTANCE_ATTRIBUTES,
    }
}

/// Группа 0 мира: данные кадра и карта оттенков.
pub(super) fn frame_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    frame_buffer: &wgpu::Buffer,
    tint: &BiomeTint,
    occlusion: &wgpu::TextureView,
    clouds: &CloudVolume,
    lights: [&wgpu::TextureView; 2],
) -> wgpu::BindGroup {
    let (noise, noise_sampler) = clouds.noise();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("frame-bind-group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: frame_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&tint.view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(&tint.sampler),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(occlusion),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(noise),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::Sampler(noise_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: wgpu::BindingResource::TextureView(lights[0]),
            },
            wgpu::BindGroupEntry {
                binding: 7,
                resource: wgpu::BindingResource::TextureView(lights[1]),
            },
        ],
    })
}

/// Пайплайн одного прохода для вершинных мешей чанков и для упакованных квадов.
pub(super) struct PipelinePair {
    pub(super) vertices: wgpu::RenderPipeline,
    pub(super) quads: wgpu::RenderPipeline,
}

/// Отрисовки одного списка чанков: вершинные меши (с декором) и упакованные квады — два
/// диапазона в общем буфере аргументов.
#[derive(Clone, Default)]
pub(super) struct ChunkDraws {
    pub(super) vertices: Range<usize>,
    pub(super) quads: Range<usize>,
}

impl ChunkDraws {
    /// Порции чанков по маскам (`chunks` — чанк и маска его порций), затем `decor`.
    pub(super) fn collect(
        draws: &mut Vec<DrawIndexedIndirectArgs>,
        chunks: &[(&GpuChunkMesh, u32)],
        decor: &[DrawIndexedIndirectArgs],
    ) -> Self {
        let start = draws.len();
        for &(chunk, mask) in chunks {
            if let Some(range) = chunk.opaque {
                range.push_parts(draws, chunk.slot, &chunk.opaque_parts, mask);
            }
        }
        draws.extend_from_slice(decor);
        let middle = draws.len();
        for &(chunk, mask) in chunks {
            if let Some(range) = chunk.quads {
                range.push_parts(draws, chunk.slot, &chunk.quad_parts, mask);
            }
        }
        Self {
            vertices: start..middle,
            quads: middle..draws.len(),
        }
    }

    pub(super) fn draw(
        &self,
        pool: &ChunkPool,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &PipelinePair,
    ) {
        if !self.vertices.is_empty() {
            pass.set_pipeline(&pipelines.vertices);
            pool.draw(pass, self.vertices.clone());
        }
        if !self.quads.is_empty() {
            pass.set_pipeline(&pipelines.quads);
            pool.draw_quads(pass, self.quads.clone());
        }
    }
}

pub(super) struct WorldPipelines {
    pub(super) frame_layout: wgpu::BindGroupLayout,
    pub(super) shadows: ShadowMap,
    /// Привязки проходов теней: кадр каскада + текстуры блоков (для альфа-выреза).
    pub(super) shadow_layout: wgpu::PipelineLayout,
    /// Привязки мира (кадр + текстуры блоков) — общие и для спрайтов.
    pub(super) layout: wgpu::PipelineLayout,
    /// Группа 3 полупрозрачного прохода: копия кадра и глубина (`water.rs`).
    pub(super) scene_layout: wgpu::BindGroupLayout,
    /// Группа упакованных квадов (`chunk_pool::quad_layout`).
    pub(super) quad_layout: wgpu::BindGroupLayout,
    /// Проход глубины непрозрачных чанков (для SSAO): без цвета.
    pub(super) depth_prepass: PipelinePair,
    /// Проход глубины сплошных граней, где отбрасывать нечего: без фрагментного шейдера.
    pub(super) depth_plain: PipelinePair,
    /// Глубина вырезанного у дальних чанков в начале основного прохода (после отсечения по
    /// глубине): цвет не пишется.
    pub(super) depth_in_world: PipelinePair,
    /// Основной проход без прохода глубины: сам решает перекрытия и пишет глубину.
    pub(super) opaque: PipelinePair,
    /// Основной проход по готовой глубине: сравнение на равенство, без записи и `discard`.
    pub(super) opaque_prepassed: PipelinePair,
    /// Основной проход для сплошных граней без прохода глубины (дальние чанки при SSAO):
    /// пишет глубину, без `discard`.
    pub(super) opaque_plain: PipelinePair,
    pub(super) translucent: wgpu::RenderPipeline,
    /// Проход лучей отражения воды (`reflection_rays.rs`); `None` — устройство без ray query.
    pub(super) reflection_rays: Option<ReflectionRaysPipelines>,
    /// Объёмный свет (`fs_volume`): раскладка полупрозрачного прохода, цель — кадр лучей.
    pub(super) volume: wgpu::RenderPipeline,
    /// Каркас чанков (F6); `None`, если нет `POLYGON_MODE_LINE`.
    pub(super) wireframe: Option<PipelinePair>,
}

impl WorldPipelines {
    /// Необязательные возможности устройства: каркас для отладки и тени без отсечения по
    /// глубине (`shadows::primitive`).
    pub const FEATURES: wgpu::Features =
        wgpu::Features::POLYGON_MODE_LINE.union(wgpu::Features::DEPTH_CLIP_CONTROL);

    /// `trace_layout` — группа аппаратных лучей, если устройство их умеет.
    pub(super) fn new(
        device: &wgpu::Device,
        block_textures: &BlockTextures,
        color_format: wgpu::TextureFormat,
        trace_layout: Option<&wgpu::BindGroupLayout>,
    ) -> Self {
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT.union(wgpu::ShaderStages::COMPUTE),
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        // Пайплайн проверит, что структура `Frame` в шейдере не больше
                        // `FrameUniform`.
                        min_binding_size: wgpu::BufferSize::new(
                            std::mem::size_of::<FrameUniform>() as u64,
                        ),
                    },
                    count: None,
                },
                // Карты оттенков травы, листвы и воды и их сэмплер (`biome_tint`).
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT.union(wgpu::ShaderStages::COMPUTE),
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT.union(wgpu::ShaderStages::COMPUTE),
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                // Затенение SSAO (`ssao.rs`).
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT.union(wgpu::ShaderStages::COMPUTE),
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // Шум облаков и сэмплер с повтором — тени облаков (`cloud_volume.rs`).
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT.union(wgpu::ShaderStages::COMPUTE),
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT.union(wgpu::ShaderStages::COMPUTE),
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::FRAGMENT.union(wgpu::ShaderStages::COMPUTE),
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // Тени от факелов (`local_light.rs`).
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::FRAGMENT.union(wgpu::ShaderStages::COMPUTE),
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("block-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        let shadow_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow-pipeline-layout"),
            bind_group_layouts: &[Some(&frame_layout), Some(&block_textures.bind_group_layout)],
            immediate_size: 0,
        });
        let quad_layout = chunk_pool::quad_layout(device);
        // Квады в тенях: группа квадов — третья, как в основном проходе (группы 2 нет).
        let shadow_quad_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow-quad-pipeline-layout"),
            bind_group_layouts: &[
                Some(&frame_layout),
                Some(&block_textures.bind_group_layout),
                None,
                Some(&quad_layout),
            ],
            immediate_size: 0,
        });
        let shadows = ShadowMap::new(device, &shadow_layout, &shadow_quad_layout, &shader);

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("block-pipeline-layout"),
            bind_group_layouts: &[
                Some(&frame_layout),
                Some(&block_textures.bind_group_layout),
                Some(&shadows.bind_group_layout),
            ],
            immediate_size: 0,
        });
        let quad_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("block-quad-pipeline-layout"),
            bind_group_layouts: &[
                Some(&frame_layout),
                Some(&block_textures.bind_group_layout),
                Some(&shadows.bind_group_layout),
                Some(&quad_layout),
            ],
            immediate_size: 0,
        });

        let scene_layout = water::scene_layout(device);
        let translucent_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("block-translucent-pipeline-layout"),
            bind_group_layouts: &[
                Some(&frame_layout),
                Some(&block_textures.bind_group_layout),
                Some(&shadows.bind_group_layout),
                Some(&scene_layout),
            ],
            immediate_size: 0,
        });

        let reflection_rays = trace_layout.map(|trace_layout| {
            let scene_layout = reflection_rays::trace_scene_layout(device);
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("reflection-rays-pipeline-layout"),
                bind_group_layouts: &[
                    Some(&frame_layout),
                    Some(&block_textures.bind_group_layout),
                    Some(&shadows.bind_group_layout),
                    Some(&scene_layout),
                    Some(trace_layout),
                ],
                immediate_size: 0,
            });
            let rays_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("reflection-rays-shader"),
                source: wgpu::ShaderSource::Wgsl(RAYS_SHADER.into()),
            });
            ReflectionRaysPipelines {
                mask: create_block_pipeline(
                    device,
                    &translucent_layout,
                    &shader,
                    color_format,
                    BlockPass::WaterMask,
                    false,
                ),
                trace: device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some("reflection-rays"),
                    layout: Some(&layout),
                    module: &rays_shader,
                    entry_point: Some("cs_reflection_rays"),
                    compilation_options: Default::default(),
                    cache: None,
                }),
                scene_layout,
            }
        });

        let pair = |pass| PipelinePair {
            vertices: create_block_pipeline(device, &layout, &shader, color_format, pass, false),
            quads: create_block_pipeline(
                device,
                &quad_pipeline_layout,
                &shader,
                color_format,
                pass,
                true,
            ),
        };
        Self {
            depth_prepass: pair(BlockPass::Depth),
            depth_plain: pair(BlockPass::DepthPlain),
            depth_in_world: pair(BlockPass::DepthInWorld),
            opaque: pair(BlockPass::Opaque),
            opaque_prepassed: pair(BlockPass::OpaquePrepassed),
            opaque_plain: pair(BlockPass::OpaquePlain),
            volume: device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("volume-pipeline"),
                layout: Some(&translucent_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_volume"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_volume"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: super::post::HDR_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            }),
            translucent: create_block_pipeline(
                device,
                &translucent_layout,
                &shader,
                color_format,
                BlockPass::Translucent,
                false,
            ),
            reflection_rays,
            wireframe: device
                .features()
                .contains(wgpu::Features::POLYGON_MODE_LINE)
                .then(|| pair(BlockPass::Wireframe)),
            quad_layout,
            scene_layout,
            frame_layout,
            shadows,
            shadow_layout,
            layout,
        }
    }
}

/// Маска воды и вычислительный проход лучей отражения (`reflection_rays.rs`).
pub(super) struct ReflectionRaysPipelines {
    /// Глубина верхних граней воды в половинном разрешении (`fs_water_mask`).
    pub(super) mask: wgpu::RenderPipeline,
    /// `cs_reflection_rays` (`RAYS_SHADER`, группа 4 — `RayTracing::trace_layout`).
    pub(super) trace: wgpu::ComputePipeline,
    /// Группа 3 прохода лучей (`reflection_rays::trace_scene_layout`).
    pub(super) scene_layout: wgpu::BindGroupLayout,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockPass {
    /// Только глубина (проход глубины перед основным).
    Depth,
    /// Только глубина без фрагментного шейдера — для граней, где отбрасывать нечего.
    DepthPlain,
    /// Только глубина (`fs_depth`) внутри основного прохода: цвет не пишется.
    DepthInWorld,
    Opaque,
    /// Основной проход после прохода глубины.
    OpaquePrepassed,
    /// Основной проход сплошных граней без прохода глубины: пишет глубину, без `discard`.
    OpaquePlain,
    Translucent,
    /// Маска воды для лучей отражения: только глубина (`fs_water_mask`).
    WaterMask,
    /// Отладочный каркас поверх непрозрачного: линии, без записи глубины.
    Wireframe,
}

/// `quads` — для упакованных квадов (`vs_quad`, группа квадов в `layout`): из вершинных
/// буферов только смещения чанков.
fn create_block_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    color_format: wgpu::TextureFormat,
    pass: BlockPass,
    quads: bool,
) -> wgpu::RenderPipeline {
    let translucent = pass == BlockPass::Translucent;
    let color_target = [Some(wgpu::ColorTargetState {
        format: color_format,
        blend: translucent.then_some(wgpu::BlendState::ALPHA_BLENDING),
        write_mask: wgpu::ColorWrites::ALL,
    })];
    let depth_only_target = [Some(wgpu::ColorTargetState {
        format: color_format,
        blend: None,
        write_mask: wgpu::ColorWrites::empty(),
    })];
    let (label, entry, targets): (_, _, &[Option<wgpu::ColorTargetState>]) = match pass {
        BlockPass::Depth => ("block-depth-pipeline", "fs_depth", &[]),
        BlockPass::DepthInWorld => (
            "block-depth-in-world-pipeline",
            "fs_depth",
            &depth_only_target,
        ),
        BlockPass::DepthPlain => ("block-depth-plain-pipeline", "", &[]),
        BlockPass::Opaque => ("block-opaque-pipeline", "fs_main", &color_target),
        BlockPass::OpaquePrepassed => (
            "block-opaque-prepassed-pipeline",
            "fs_main_prepassed",
            &color_target,
        ),
        BlockPass::OpaquePlain => (
            "block-opaque-plain-pipeline",
            "fs_main_prepassed",
            &color_target,
        ),
        BlockPass::Translucent => (
            "block-translucent-pipeline",
            "fs_translucent",
            &color_target,
        ),
        BlockPass::WaterMask => ("block-water-mask-pipeline", "fs_water_mask", &[]),
        BlockPass::Wireframe => ("block-wireframe-pipeline", "fs_wire", &color_target),
    };
    let wireframe = pass == BlockPass::Wireframe;
    let buffers = [Some(block_vertex_layout()), Some(chunk_instance_layout())];

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(if quads { "vs_quad" } else { "vs_main" }),
            compilation_options: Default::default(),
            buffers: &buffers[usize::from(quads)..],
        },
        fragment: (pass != BlockPass::DepthPlain).then_some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets,
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            // Поверхность воды должна быть видна и снизу.
            cull_mode: (!translucent && pass != BlockPass::WaterMask).then_some(wgpu::Face::Back),
            polygon_mode: if wireframe {
                wgpu::PolygonMode::Line
            } else {
                wgpu::PolygonMode::Fill
            },
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            // Полупрозрачные грани не пишут глубину, чтобы не скрывать друг друга; каркас и
            // основной проход после прохода глубины — поверх готовой глубины.
            depth_write_enabled: Some(matches!(
                pass,
                BlockPass::Depth
                    | BlockPass::WaterMask
                    | BlockPass::DepthPlain
                    | BlockPass::DepthInWorld
                    | BlockPass::Opaque
                    | BlockPass::OpaquePlain
            )),
            // Основной проход по готовой глубине совпадает с ней до бита (позиции
            // `@invariant`) — сравнение на равенство; каркас лежит на тех же гранях.
            depth_compare: Some(match pass {
                BlockPass::OpaquePrepassed => wgpu::CompareFunction::Equal,
                BlockPass::Opaque | BlockPass::OpaquePlain | BlockPass::Wireframe => {
                    wgpu::CompareFunction::GreaterEqual
                }
                _ => wgpu::CompareFunction::Greater,
            }),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}
