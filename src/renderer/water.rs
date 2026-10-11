//! Кадр под водой: после непрозрачного мира цвет HDR-кадра копируется в отдельную текстуру,
//! и проход воды читает её вместе с глубиной (буфер глубины во втором проходе мира только
//! для чтения). Из них `water.wgsl` строит преломление, цвет по толщине воды, пену у берега
//! и отражения в экранном пространстве.

use super::post::HDR_FORMAT;

pub struct SceneCopy {
    color: wgpu::Texture,
    pub bind_group: wgpu::BindGroup,
}

/// Группа 3 полупрозрачного пайплайна: копия цвета кадра и глубина.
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
        ],
    })
}

impl SceneCopy {
    pub fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        depth_view: &wgpu::TextureView,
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
        let color_view = color.create_view(&Default::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene-copy-bind-group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(depth_view),
                },
            ],
        });
        Self { color, bind_group }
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
