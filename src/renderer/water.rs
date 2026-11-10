//! Кадр под водой: после непрозрачного мира цвет HDR-кадра копируется в отдельную текстуру,
//! и проход воды читает её вместе с глубиной (буфер глубины во втором проходе мира только
//! для чтения). Из них `water.wgsl` строит преломление, цвет по толщине воды, пену у берега
//! и отражения в экранном пространстве; для отражений «Мир» — ещё сетку блоков GI
//! (`renderer/gi.rs`): что не нашлось в кадре, луч ищет по блокам.

use super::post::HDR_FORMAT;

pub struct SceneCopy {
    color: wgpu::Texture,
    view: wgpu::TextureView,
    pub bind_group: wgpu::BindGroup,
}

/// Группа 3 полупрозрачного пайплайна: копия цвета кадра и глубина (0–1); сетка клеток,
/// формы блоков и кэш света GI (3–5, `Gi::world_buffers`). Binding 2 группы 3 занят
/// квадами в других пайплайнах того же шейдера.
pub fn scene_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("scene-copy-layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            storage(3),
            storage(4),
            storage(5),
            // Результат прохода лучей отражения (`reflection_rays.rs`).
            wgpu::BindGroupLayoutEntry {
                binding: 6,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    })
}

fn storage(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    color: &wgpu::TextureView,
    depth: &wgpu::TextureView,
    world: [&wgpu::Buffer; 3],
    rays: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("scene-copy-bind-group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(color),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(depth),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: world[0].as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: world[1].as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: world[2].as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: wgpu::BindingResource::TextureView(rays),
            },
        ],
    })
}

impl SceneCopy {
    pub fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        depth_view: &wgpu::TextureView,
        world: [&wgpu::Buffer; 3],
        rays: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Self {
        let color = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scene-copy"),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = color.create_view(&Default::default());
        let bind_group = bind_group(device, layout, &view, depth_view, world, rays);
        Self {
            color,
            view,
            bind_group,
        }
    }

    /// Новая сетка блоков или результат лучей отражения (эффекты включены/выключены) — та
    /// же копия кадра.
    pub fn rebind(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        depth_view: &wgpu::TextureView,
        world: [&wgpu::Buffer; 3],
        rays: &wgpu::TextureView,
    ) {
        self.bind_group = bind_group(device, layout, &self.view, depth_view, world, rays);
    }

    /// Копирует HDR-кадр (того же размера) в текстуру для прохода воды.
    pub fn copy(&self, encoder: &mut wgpu::CommandEncoder, hdr: &wgpu::TextureView) {
        encoder.copy_texture_to_texture(
            hdr.texture().as_image_copy(),
            self.color.as_image_copy(),
            self.color.size(),
        );
    }
}
