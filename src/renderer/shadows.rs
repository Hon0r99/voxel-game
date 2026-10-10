//! Тени от солнца (ночью — от луны): два каскада карт глубины вокруг игрока из положения
//! светила. Ближний — чёткий (тексель ≈ 0.03 блока), дальний — крупнее, зато горы и деревья
//! отбрасывают тени на сотни блоков. Каждый кадр в каскады рисуются чанки в их коробках
//! (листва с альфа-вырезом — тени ажурные), основной проход сравнивает глубину (PCF 3×3):
//! вблизи по ближнему каскаду, дальше — по дальнему, между ними — плавный переход.
//! За дальним радиусом тени гаснут, остаётся рассеянный свет неба.

use glam::{
    Mat4, Vec3,
    camera::rh::{proj::directx, view},
};

use super::{block_vertex_layout, chunk_instance_layout};

/// Каскад теней: полуширина области вокруг игрока (блоки) и сторона карты (тексели).
#[derive(Clone, Copy)]
pub struct Cascade {
    pub radius: f32,
    pub size: u32,
}

/// Ближний и дальний каскады (порядок совпадает с `NEAR_SHADOW_SIZE`/`FAR_SHADOW_SIZE`
/// в block.wgsl).
pub const CASCADES: [Cascade; 2] = [
    Cascade {
        radius: 64.0,
        size: 4096,
    },
    Cascade {
        radius: 256.0,
        size: 2048,
    },
];
/// Глубина области вдоль луча света: от светила до земли и ниже (горы до 320).
const SHADOW_DEPTH: f32 = 768.0;
const SHADOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

pub struct ShadowMap {
    /// Карты каскадов (`CASCADES`).
    views: [wgpu::TextureView; 2],
    pipeline: wgpu::RenderPipeline,
    /// Группа 2 основного прохода: карта теней и сэмплер сравнения.
    pub bind_group_layout: wgpu::BindGroupLayout,
    pub bind_group: wgpu::BindGroup,
}

impl ShadowMap {
    /// `layout` — раскладка пайплайна теней (кадр + текстуры блоков для альфа-выреза).
    pub fn new(
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
        shader: &wgpu::ShaderModule,
    ) -> Self {
        let views = CASCADES.map(|cascade| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("shadow-map"),
                    size: wgpu::Extent3d {
                        width: cascade.size,
                        height: cascade.size,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: SHADOW_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
                // Дальний каскад.
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow-bind-group"),
            layout: &bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&views[0]),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&views[1]),
                },
            ],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("shadow-pipeline"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs_shadow"),
                compilation_options: Default::default(),
                buffers: &[Some(block_vertex_layout()), Some(chunk_instance_layout())],
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_shadow"),
                compilation_options: Default::default(),
                targets: &[],
            }),
            // Без отсечения: у растений и тонких стенок нет «задней» стороны.
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: SHADOW_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                // Смещение против «теневых прыщей» на освещённых гранях.
                bias: wgpu::DepthBiasState {
                    constant: 2,
                    slope_scale: 2.0,
                    clamp: 0.0,
                },
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        Self {
            views,
            pipeline,
            bind_group_layout,
            bind_group,
        }
    }

    pub fn pipeline(&self) -> &wgpu::RenderPipeline {
        &self.pipeline
    }

    /// Карта каскада `index` (`CASCADES`).
    pub fn view(&self, index: usize) -> &wgpu::TextureView {
        &self.views[index]
    }
}

/// Матрица вида-проекции света для каскада: ортогональная коробка вокруг `center`, смотрящая
/// против `toward_light`. Центр привязан к сетке текселей — при движении игрока тени не дрожат.
pub fn light_view_projection(center: Vec3, toward_light: Vec3, cascade: Cascade) -> Mat4 {
    let radius = cascade.radius;
    let up = if toward_light.y.abs() > 0.99 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    let rotation = view::look_to_mat4(Vec3::ZERO, -toward_light, up);
    let texel = 2.0 * radius / cascade.size as f32;
    let mut snapped = rotation.transform_point3(center);
    snapped.x = (snapped.x / texel).round() * texel;
    snapped.y = (snapped.y / texel).round() * texel;
    let center = rotation.inverse().transform_point3(snapped);

    let eye = center + toward_light * SHADOW_DEPTH * 0.5;
    let view = view::look_to_mat4(eye, -toward_light, up);
    let projection = directx::orthographic(-radius, radius, -radius, radius, 0.0, SHADOW_DEPTH);
    projection * view
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn center_lands_in_the_middle_of_the_map() {
        let toward_light = Vec3::new(0.5, 0.8, 0.3).normalize();
        let center = Vec3::new(100.0, 64.0, -40.0);
        let clip = light_view_projection(center, toward_light, CASCADES[0]).project_point3(center);
        assert!(clip.x.abs() < 0.01 && clip.y.abs() < 0.01, "{clip}");
        assert!((clip.z - 0.5).abs() < 0.01, "{clip}");
        // Точка выше по лучу света — ближе к светилу, глубина меньше.
        let above = light_view_projection(center, toward_light, CASCADES[1])
            .project_point3(center + toward_light * 20.0);
        assert!(above.z < clip.z);
    }
}
