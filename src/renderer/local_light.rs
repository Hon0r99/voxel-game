//! Тени от факелов и фонарей: лучи из пикселя к ближайшим светящимся блокам и к свету в
//! руке по сетке блоков GI (`gi.rs`) или аппаратными лучами (`ray_tracing.rs`), плюс
//! коробки моделей мобов. Основной проход берёт результат вместо света блоков, который
//! обходит стены (`local_light_at` в `block.wgsl`).
use glam::{IVec3, Mat4, Vec3};
use wgpu::util::DeviceExt;

use super::models::ModelBox;

pub(super) const SHADER: &str = concat!(
    include_str!("../../shaders/local_light.wgsl"),
    include_str!("../../shaders/local_light_grid.wgsl"),
    include_str!("../../shaders/voxel_trace.wgsl")
);
/// Тот же проход с аппаратными лучами: директива `enable` — в начале модуля.
pub(super) const RT_SHADER: &str = concat!(
    "enable wgpu_ray_query;\n",
    include_str!("../../shaders/local_light.wgsl"),
    include_str!("../../shaders/local_light_rt.wgsl"),
    include_str!("../../shaders/rt_mesh.wgsl"),
    include_str!("../../shaders/voxel_trace.wgsl")
);
/// Наибольшее число источников и коробок моделей на кадр (размер буферов).
const MAX_SOURCES: usize = 32;
const MAX_OCCLUDERS: usize = 64;
/// Источники и модели дальше этого от камеры не участвуют (свет блока — до 15 блоков,
/// пиксели — в пределах сетки 64³).
const SOURCE_REACH: f32 = 40.0;
const OCCLUDER_REACH: f32 = 32.0;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniform {
    inverse: [[f32; 4]; 4],
    camera: [f32; 4],
    origin: [i32; 4],
    hand: [f32; 4],
    held: [f32; 4],
    counts: [u32; 4],
}

/// Ступень качества: источников, коробок моделей, делитель размера кадра.
pub(super) fn quality_params(quality: u32) -> (usize, usize, u32) {
    match quality {
        1 => (8, 16, 4),
        2 => (16, 32, 2),
        _ => (MAX_SOURCES, MAX_OCCLUDERS, 1),
    }
}

/// Ближайшие к камере светящиеся блоки (не больше `limit`): центр блока и уровень.
pub(super) fn select_sources(
    emitters: impl Iterator<Item = (IVec3, u8)>,
    camera: Vec3,
    limit: usize,
) -> Vec<[f32; 4]> {
    let mut near: Vec<(f32, [f32; 4])> = emitters
        .filter_map(|(pos, level)| {
            let center = pos.as_vec3() + 0.5;
            let distance = center.distance(camera);
            (distance < SOURCE_REACH).then(|| {
                (
                    distance - f32::from(level),
                    [center.x, center.y, center.z, f32::from(level)],
                )
            })
        })
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.truncate(limit);
    near.into_iter().map(|(_, source)| source).collect()
}

/// Ближайшие коробки моделей: строки обратной матрицы (мир → единичный куб).
pub(super) fn select_occluders(
    models: &[ModelBox],
    camera: Vec3,
    limit: usize,
) -> Vec<[[f32; 4]; 3]> {
    let mut near: Vec<(f32, Mat4)> = models
        .iter()
        .filter_map(|model| {
            let distance = model.transform.w_axis.truncate().distance(camera);
            (distance < OCCLUDER_REACH && model.transform.determinant().abs() > 1e-9)
                .then_some((distance, model.transform))
        })
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.truncate(limit);
    near.into_iter()
        .map(|(_, transform)| {
            let inverse = transform.inverse();
            [0, 1, 2].map(|row| inverse.row(row).to_array())
        })
        .collect()
}

/// Точка света в руке: правее и ниже глаз, чуть вперёд.
pub(super) fn hand_position(camera: Vec3, forward: Vec3) -> Vec3 {
    let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
    let up = right.cross(forward).normalize_or(Vec3::Y);
    camera + forward * 0.3 + right * 0.3 - up * 0.25
}

/// Что нужно кадру для прохода.
pub(super) struct LightInput<'a> {
    pub inverse: Mat4,
    pub camera: Vec3,
    pub forward: Vec3,
    pub origin: Option<IVec3>,
    pub held_level: u8,
    pub held_falloff: f32,
    pub models: &'a [ModelBox],
}

pub(super) struct LocalLight {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
    /// С аппаратными лучами (группа 1 — `RayTracing::trace_layout`); `None` — устройство
    /// без ray query.
    rt_pipeline: Option<wgpu::ComputePipeline>,
    uniform: wgpu::Buffer,
    sources: wgpu::Buffer,
    occluders: wgpu::Buffer,
    pub view: wgpu::TextureView,
    bind: Option<wgpu::BindGroup>,
    size: (u32, u32),
    quality: u32,
    /// Сетка есть и данные кадра записаны: проход идёт, кадр читает результат.
    ready: bool,
}

impl LocalLight {
    /// `trace_layout` — группа аппаратных лучей, если устройство их умеет.
    pub fn new(device: &wgpu::Device, trace_layout: Option<&wgpu::BindGroupLayout>) -> Self {
        let buffer = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let read = wgpu::BufferBindingType::Storage { read_only: true };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("local-light-layout"),
            entries: &[
                buffer(0, wgpu::BufferBindingType::Uniform),
                buffer(1, read),
                buffer(2, read),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba16Float,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                buffer(6, read),
                buffer(7, read),
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("local-light-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("local-light-pipeline-layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("local_light"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some("local_light"),
            compilation_options: Default::default(),
            cache: None,
        });
        let rt_pipeline = trace_layout.map(|trace_layout| {
            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("local-light-rt-shader"),
                source: wgpu::ShaderSource::Wgsl(RT_SHADER.into()),
            });
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("local-light-rt-pipeline-layout"),
                bind_group_layouts: &[Some(&layout), Some(trace_layout)],
                immediate_size: 0,
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("local_light_rt"),
                layout: Some(&layout),
                module: &shader,
                entry_point: Some("local_light"),
                compilation_options: Default::default(),
                cache: None,
            })
        });
        let storage = |label, size| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        Self {
            layout,
            pipeline,
            rt_pipeline,
            uniform: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("local-light-uniform"),
                contents: bytemuck::bytes_of(&<Uniform as bytemuck::Zeroable>::zeroed()),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            }),
            sources: storage("local-light-sources", (MAX_SOURCES * 16) as u64),
            occluders: storage("local-light-occluders", (MAX_OCCLUDERS * 48) as u64),
            view: target(device, (1, 1)),
            bind: None,
            size: (1, 1),
            quality: 0,
            ready: false,
        }
    }

    /// Пересоздание при смене качества, размера кадра или сетки (`world` — буферы сетки и
    /// форм блоков из `Gi::world_buffers`). Выключение освобождает цель.
    pub fn configure(
        &mut self,
        device: &wgpu::Device,
        depth: &wgpu::TextureView,
        textures: &wgpu::TextureView,
        world: [&wgpu::Buffer; 2],
        size: (u32, u32),
        quality: u32,
    ) {
        self.quality = quality.min(3);
        self.ready = false;
        if self.quality == 0 {
            self.size = (1, 1);
            self.view = target(device, self.size);
            self.bind = None;
            return;
        }
        let divisor = quality_params(self.quality).2;
        self.size = (
            size.0.div_ceil(divisor).max(1),
            size.1.div_ceil(divisor).max(1),
        );
        self.view = target(device, self.size);
        let entries = [
            self.uniform.as_entire_binding(),
            world[0].as_entire_binding(),
            world[1].as_entire_binding(),
            wgpu::BindingResource::TextureView(depth),
            wgpu::BindingResource::TextureView(textures),
            wgpu::BindingResource::TextureView(&self.view),
            self.sources.as_entire_binding(),
            self.occluders.as_entire_binding(),
        ];
        let entries: Vec<wgpu::BindGroupEntry> = entries
            .into_iter()
            .enumerate()
            .map(|(binding, resource)| wgpu::BindGroupEntry {
                binding: binding as u32,
                resource,
            })
            .collect();
        self.bind = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("local-light-bind"),
            layout: &self.layout,
            entries: &entries,
        }));
    }

    /// Источники, модели и камера на кадр; без сетки проход не идёт.
    pub fn prepare(
        &mut self,
        queue: &wgpu::Queue,
        input: &LightInput<'_>,
        emitters: impl Iterator<Item = (IVec3, u8)>,
    ) {
        self.ready = false;
        let (Some(origin), Some(_)) = (input.origin, &self.bind) else {
            return;
        };
        let (source_limit, occluder_limit, _) = quality_params(self.quality);
        let sources = select_sources(emitters, input.camera, source_limit);
        let occluders = select_occluders(input.models, input.camera, occluder_limit);
        if !sources.is_empty() {
            queue.write_buffer(&self.sources, 0, bytemuck::cast_slice(&sources));
        }
        if !occluders.is_empty() {
            queue.write_buffer(&self.occluders, 0, bytemuck::cast_slice(&occluders));
        }
        let hand = hand_position(input.camera, input.forward);
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&Uniform {
                inverse: input.inverse.to_cols_array_2d(),
                camera: input.camera.extend(1.0).to_array(),
                origin: origin.extend(0).to_array(),
                hand: hand.extend(f32::from(input.held_level)).to_array(),
                held: [input.held_falloff, 0.0, 0.0, 0.0],
                counts: [sources.len() as u32, occluders.len() as u32, 0, 0],
            }),
        );
        self.ready = true;
    }

    /// Есть ли пайплайн с аппаратными лучами.
    pub fn supports_hardware(&self) -> bool {
        self.rt_pipeline.is_some()
    }

    /// `hardware` — группа 1 аппаратных лучей кадра (`RayTracing::trace_bind`); без неё —
    /// лучи по сетке.
    pub fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        timestamps: Option<wgpu::ComputePassTimestampWrites<'_>>,
        hardware: Option<&wgpu::BindGroup>,
    ) {
        let (true, Some(bind)) = (self.ready, &self.bind) else {
            return;
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("local-light-pass"),
            timestamp_writes: timestamps,
        });
        match (hardware, &self.rt_pipeline) {
            (Some(trace), Some(pipeline)) => {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(1, trace, &[]);
            }
            _ => pass.set_pipeline(&self.pipeline),
        }
        pass.set_bind_group(0, bind, &[]);
        pass.dispatch_workgroups(self.size.0.div_ceil(8), self.size.1.div_ceil(8), 1);
    }

    /// Включено и сетка есть: проход идёт, кадр читает результат.
    pub fn ready(&self) -> bool {
        self.ready
    }
}

fn target(device: &wgpu::Device, size: (u32, u32)) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("local-light-output"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_bright_sources_first_and_far_ones_dropped() {
        let emitters = [
            (IVec3::new(100, 0, 0), 15),
            (IVec3::new(5, 0, 0), 10),
            (IVec3::new(3, 0, 0), 15),
            (IVec3::new(-4, 0, 0), 14),
        ];
        let sources = select_sources(emitters.into_iter(), Vec3::splat(0.5), 2);
        assert_eq!(sources.len(), 2);
        assert_eq!(sources[0], [3.5, 0.5, 0.5, 15.0]);
        assert_eq!(sources[1], [-3.5, 0.5, 0.5, 14.0]);
    }

    #[test]
    fn occluder_rows_map_box_corners_to_unit_cube() {
        let transform = Mat4::from_translation(Vec3::new(2.0, 1.0, 0.0))
            * Mat4::from_scale(Vec3::new(0.5, 2.0, 0.5));
        let model = ModelBox {
            transform,
            color: [0; 3],
            brightness: 1.0,
            hurt: 0.0,
        };
        let rows = select_occluders(&[model], Vec3::ZERO, 4);
        let corner = transform.transform_point3(Vec3::splat(0.5)).extend(1.0);
        let local = rows[0].map(|row| glam::Vec4::from_array(row).dot(corner));
        assert!(local.iter().all(|v| (v - 0.5).abs() < 1e-5));
    }
}
