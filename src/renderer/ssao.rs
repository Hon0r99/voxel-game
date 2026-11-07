//! Затенение углов (SSAO) и контактные тени. Непрозрачные чанки сначала рисуются только в
//! буфер глубины (проход глубины), по нему в половинном разрешении считается затенение
//! (`ssao.wgsl`, r — рассеянный свет, g — прямой), размывается с учётом глубины, и основной
//! проход читает результат (группа 0, binding 3 у `block.wgsl`) — уже с готовой глубиной.

use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

use super::post::fullscreen_pipeline;

const SHADER: &str = include_str!("../../shaders/ssao.wgsl");
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg8Unorm;
/// Сырое затенение одним словом (`pack_raw` в ssao.wgsl): рассеянный и прямой свет по 8 бит
/// и расстояние точки до камеры в f16 (вес размытия; −1 — небо), чтобы размытие не читало
/// глубину и брало квадрат 2×2 одной выборкой `textureGather`.
const RAW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Uint;
/// Дальше этого от камеры (блоки) затенения нет (`AO_DISTANCE` в ssao.wgsl).
pub const AO_DISTANCE: f32 = 192.0;
/// Радиус выборки затенения в блоках и его сила.
const RADIUS: f32 = 0.8;
const INTENSITY: f32 = 1.1;

/// Раскладка совпадает со структурой `Ssao` в ssao.wgsl.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SsaoUniform {
    view_proj: [[f32; 4]; 4],
    inverse_view_proj: [[f32; 4]; 4],
    camera_position: [f32; 4],
    light: [f32; 4],
    params: [f32; 4],
}

pub struct Ssao {
    layout: wgpu::BindGroupLayout,
    blur_layout: wgpu::BindGroupLayout,
    /// Точечный сэмплер с повтором края — `textureGather` в размытии.
    sampler: wgpu::Sampler,
    ao: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    targets: Targets,
}

/// Текстуры половинного разрешения и их группы привязок (зависят от размера окна).
struct Targets {
    raw: wgpu::TextureView,
    /// Итог — его читает основной проход.
    blurred: wgpu::TextureView,
    ao_bind_group: wgpu::BindGroup,
    blur_bind_group: wgpu::BindGroup,
    size: (u32, u32),
}

impl Ssao {
    pub fn new(
        device: &wgpu::Device,
        depth_view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ssao-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(
                            std::mem::size_of::<SsaoUniform>() as u64
                        ),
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
        });
        let blur_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ssao-blur-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                    count: None,
                },
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ssao-raw-sampler"),
            ..Default::default()
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ssao-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let ao = fullscreen_pipeline(device, "ssao", &layout, &shader, "fs_ao", RAW_FORMAT, None);
        let blur = fullscreen_pipeline(
            device,
            "ssao-blur",
            &blur_layout,
            &shader,
            "fs_blur",
            FORMAT,
            None,
        );
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("ssao-uniform"),
            contents: bytemuck::bytes_of(&SsaoUniform {
                view_proj: Mat4::IDENTITY.to_cols_array_2d(),
                inverse_view_proj: Mat4::IDENTITY.to_cols_array_2d(),
                camera_position: [0.0; 4],
                light: [0.0; 4],
                params: [RADIUS, INTENSITY, width as f32, height as f32],
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let targets = Targets::new(
            device,
            [&layout, &blur_layout],
            &sampler,
            &uniform,
            depth_view,
            width,
            height,
        );
        Self {
            layout,
            blur_layout,
            sampler,
            ao,
            blur,
            uniform,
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
            [&self.layout, &self.blur_layout],
            &self.sampler,
            &self.uniform,
            depth_view,
            width,
            height,
        );
    }

    /// Затенение, которое читает основной проход.
    pub fn output(&self) -> &wgpu::TextureView {
        &self.targets.blurred
    }

    pub fn prepare(
        &self,
        queue: &wgpu::Queue,
        view_projection: Mat4,
        camera: Vec3,
        toward_light: Vec3,
        light_strength: f32,
    ) {
        let (width, height) = self.targets.size;
        let uniform = SsaoUniform {
            view_proj: view_projection.to_cols_array_2d(),
            inverse_view_proj: view_projection.inverse().to_cols_array_2d(),
            camera_position: camera.extend(1.0).to_array(),
            light: toward_light.extend(light_strength).to_array(),
            params: [RADIUS, INTENSITY, width as f32, height as f32],
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
    }

    /// Затенение по глубине прохода глубины и его размытие; `timestamps` — метки времени GPU
    /// на проходе размытия.
    pub fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        for (label, pipeline, bind_group, target) in [
            (
                "ssao-pass",
                &self.ao,
                &self.targets.ao_bind_group,
                &self.targets.raw,
            ),
            (
                "ssao-blur-pass",
                &self.blur,
                &self.targets.blur_bind_group,
                &self.targets.blurred,
            ),
        ] {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                // Начало — у первого прохода, конец — у размытия.
                timestamp_writes: timestamps.as_ref().map(|t| wgpu::RenderPassTimestampWrites {
                    query_set: t.query_set,
                    beginning_of_pass_write_index: if label == "ssao-pass" {
                        t.beginning_of_pass_write_index
                    } else {
                        None
                    },
                    end_of_pass_write_index: if label == "ssao-blur-pass" {
                        t.end_of_pass_write_index
                    } else {
                        None
                    },
                }),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

impl Targets {
    fn new(
        device: &wgpu::Device,
        [layout, blur_layout]: [&wgpu::BindGroupLayout; 2],
        sampler: &wgpu::Sampler,
        uniform: &wgpu::Buffer,
        depth_view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Self {
        let half = ((width / 2).max(1), (height / 2).max(1));
        let target = |label, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: half.0,
                        height: half.1,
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
                .create_view(&Default::default())
        };
        let raw = target("ssao-raw", RAW_FORMAT);
        let blurred = target("ssao-blurred", FORMAT);
        let ao_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ssao-bind-group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(depth_view),
                },
            ],
        });
        let blur_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ssao-blur-bind-group"),
            layout: blur_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&raw),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });
        Self {
            raw,
            blurred,
            ao_bind_group,
            blur_bind_group,
            size: (width.max(1), height.max(1)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ao_distance_in_shader_matches() {
        let constant = format!("const AO_DISTANCE: f32 = {AO_DISTANCE:.1};");
        assert!(SHADER.contains(&constant), "{constant}");
    }
}
