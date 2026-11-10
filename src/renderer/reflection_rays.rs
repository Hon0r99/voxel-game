//! Проход лучей отражения воды «Лучи»: маска воды (глубина верхних граней в половинном
//! разрешении, `fs_water_mask`), затем вычислительный проход (`cs_reflection_rays`,
//! `water_rays.wgsl`) пускает из каждого текселя маски аппаратный луч отражения по TLAS
//! (`ray_tracing.rs`) и пишет цвет мира и уверенность. Шейдер воды читает результат
//! (`rays_reflection_at`) и сам ray query не содержит: в шейдере всех пикселей воды Metal
//! стоил бы ~6 мс в 5K даже без лучей.

use super::{pipelines::WorldPipelines, texture::DEPTH_FORMAT};

/// Формат результата: цвет мира в отражении и уверенность (a < 0 — не вода).
const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const WORKGROUP: u32 = 8;

/// Группа 3 вычислительного прохода: сетка, формы и кэш GI (3–5, для кэша света), маска
/// (7) и результат (8). Остальные привязки группы 3 шейдера мира проходу не нужны.
pub(super) fn trace_scene_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let storage = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("reflection-rays-scene-layout"),
        entries: &[
            storage(3),
            storage(4),
            storage(5),
            wgpu::BindGroupLayoutEntry {
                binding: 7,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 8,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::WriteOnly,
                    format: OUTPUT_FORMAT,
                    view_dimension: wgpu::TextureViewDimension::D2,
                },
                count: None,
            },
        ],
    })
}

/// Цели прохода в половинном разрешении кадра мира — только пока режим «Лучи» включён;
/// иначе результат — текстура 1×1 (вода её не читает).
pub(super) struct ReflectionRays {
    output: wgpu::TextureView,
    active: Option<Active>,
}

struct Active {
    depth: wgpu::TextureView,
    size: (u32, u32),
    bind: wgpu::BindGroup,
}

impl ReflectionRays {
    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            output: output_texture(device, (1, 1)),
            active: None,
        }
    }

    /// Цели под размер кадра мира `scene` (`None` — режим выключен, цели освобождаются).
    /// `world` — буферы сетки (`Gi::world_buffers`).
    pub fn configure(
        &mut self,
        device: &wgpu::Device,
        pipelines: &WorldPipelines,
        scene: Option<(u32, u32)>,
        world: [&wgpu::Buffer; 3],
    ) {
        let Some(((width, height), rays)) = scene.zip(pipelines.reflection_rays.as_ref()) else {
            self.active = None;
            self.output = output_texture(device, (1, 1));
            return;
        };
        let size = (width.div_ceil(2).max(1), height.div_ceil(2).max(1));
        self.output = output_texture(device, size);
        let depth = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("reflection-rays-depth"),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("reflection-rays-scene-bind"),
            layout: &rays.scene_layout,
            entries: &[
                entry(3, world[0]),
                entry(4, world[1]),
                entry(5, world[2]),
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(&depth),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(&self.output),
                },
            ],
        });
        self.active = Some(Active { depth, size, bind });
    }

    /// Результат для воды (группа 3, binding 6 — `water::scene_layout`).
    pub fn output_view(&self) -> &wgpu::TextureView {
        &self.output
    }

    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// Маска воды и лучи. `world` — привязки групп 0–3 полупрозрачного прохода (кадр,
    /// текстуры, тени, копия кадра), `trace` — группа лучей кадра (`RayTracing::trace_bind`);
    /// `draw` рисует полупрозрачные чанки.
    pub fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipelines: &WorldPipelines,
        world: [&wgpu::BindGroup; 4],
        trace: &wgpu::BindGroup,
        draw: impl FnOnce(&mut wgpu::RenderPass<'_>),
    ) {
        let (Some(active), Some(rays)) = (&self.active, &pipelines.reflection_rays) else {
            return;
        };
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("reflection-rays-mask-pass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &active.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&rays.mask);
            for (index, group) in world.iter().enumerate() {
                pass.set_bind_group(index as u32, *group, &[]);
            }
            draw(&mut pass);
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("reflection-rays-pass"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&rays.trace);
        for (index, group) in world[..3].iter().enumerate() {
            pass.set_bind_group(index as u32, *group, &[]);
        }
        pass.set_bind_group(3, &active.bind, &[]);
        pass.set_bind_group(4, trace, &[]);
        pass.dispatch_workgroups(
            active.size.0.div_ceil(WORKGROUP),
            active.size.1.div_ceil(WORKGROUP),
            1,
        );
    }
}

fn output_texture(device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("reflection-rays-output"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OUTPUT_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

fn entry(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: buffer.as_entire_binding(),
    }
}
