//! Небо: градиент с заревом вокруг солнца и небесные тела — солнце, луна и звёзды на
//! «бесконечности». Рисуется первым, без глубины, с одной лишь ориентацией камеры, поэтому
//! не приближается при движении игрока.

use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

use super::{Atmosphere, sun_direction, texture::DEPTH_FORMAT};

const SHADER: &str = include_str!("../../shaders/sky.wgsl");

/// Расстояние до небесной сферы (меньше дальней плоскости камеры).
const SKY_DISTANCE: f32 = 100.0;
const SUN_SIZE: f32 = 9.0;
const MOON_SIZE: f32 = 6.0;
const STAR_COUNT: usize = 400;
const STAR_SIZE: f32 = 0.22;

/// Раскладка совпадает со структурой `Sky` в sky.wgsl.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SkyUniform {
    rotation_view_proj: [[f32; 4]; 4],
    inverse_view_proj: [[f32; 4]; 4],
    horizon: [f32; 4],
    sun: [f32; 4],
    glow: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SkyVertex {
    position: [f32; 3],
    color: [f32; 4],
}

pub struct SkyRenderer {
    gradient: wgpu::RenderPipeline,
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    vertex_buffer: wgpu::Buffer,
    vertex_count: u32,
    /// Направления звёзд при угле солнца 0 и их яркость.
    stars: Vec<(Vec3, f32)>,
}

impl SkyRenderer {
    pub fn new(device: &wgpu::Device, color_format: wgpu::TextureFormat) -> Self {
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("sky-uniform"),
            contents: bytemuck::bytes_of(&SkyUniform {
                rotation_view_proj: Mat4::IDENTITY.to_cols_array_2d(),
                inverse_view_proj: Mat4::IDENTITY.to_cols_array_2d(),
                horizon: [0.0; 4],
                sun: [0.0, 1.0, 0.0, 0.0],
                glow: [0.0; 4],
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sky-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(
                        std::mem::size_of::<SkyUniform>() as u64
                    ),
                },
                count: None,
            }],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sky-bind-group"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sky-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sky-pipeline-layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let no_depth = || wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: Default::default(),
            bias: Default::default(),
        };
        let gradient = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sky-gradient-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_gradient"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_gradient"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: Some(no_depth()),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sky-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<SkyVertex>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: Some(no_depth()),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        let capacity = (STAR_COUNT + 2) * 6;
        let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sky-vertices"),
            size: (capacity * std::mem::size_of::<SkyVertex>()) as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            gradient,
            pipeline,
            uniform,
            bind_group,
            vertex_buffer,
            vertex_count: 0,
            stars: generate_stars(),
        }
    }

    /// Обновляет небо на кадр. `rotation_view_projection` — камера без перемещения.
    pub fn prepare(
        &mut self,
        queue: &wgpu::Queue,
        rotation_view_projection: Mat4,
        atmosphere: &Atmosphere,
    ) {
        let angle = atmosphere.sun_angle;
        // То же направление, что у прямого света и теней.
        let sun = sun_direction(angle);
        // Зарево: тёплое и сильное у горизонта на восходе и закате, слабое белое днём.
        let sunset = (-(sun.y / 0.25).powi(2)).exp();
        let day = sun.y.clamp(0.0, 1.0);
        let glow = Vec3::new(1.0, 0.5, 0.2) * sunset * 0.9 + Vec3::new(1.0, 0.95, 0.85) * day * 0.3;
        // Тучи закрывают зарево, светила и звёзды.
        let clear = 1.0 - atmosphere.overcast;
        let glow = glow * clear;
        let [r, g, b] = atmosphere.sky_color;
        let uniform = SkyUniform {
            rotation_view_proj: rotation_view_projection.to_cols_array_2d(),
            inverse_view_proj: rotation_view_projection.inverse().to_cols_array_2d(),
            horizon: [r, g, b, 1.0],
            sun: sun.extend(0.0).to_array(),
            glow: glow.extend(1.0).to_array(),
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        // Звёзды проявляются по мере того, как гаснет день.
        // Тучи гасят и день: без куба звёзды проступали бы днём сквозь редеющий дождь.
        let night = ((1.0 - atmosphere.daylight) / 0.8).clamp(0.0, 1.0) * clear.powi(3);

        let mut vertices = Vec::with_capacity((STAR_COUNT + 2) * 6);
        // Диск солнца ярче белого — в HDR-кадре он светится; луна тоже чуть ярче.
        push_billboard(&mut vertices, sun, SUN_SIZE, [6.0, 5.4, 3.8, clear]);
        push_billboard(&mut vertices, -sun, MOON_SIZE, [1.3, 1.35, 1.5, clear]);
        if night > 0.01 {
            let rotation = Mat4::from_rotation_z(angle);
            for &(direction, brightness) in &self.stars {
                let direction = rotation.transform_vector3(direction);
                push_billboard(
                    &mut vertices,
                    direction,
                    STAR_SIZE,
                    [1.0, 1.0, 1.0, brightness * night],
                );
            }
        }

        queue.write_buffer(&self.vertex_buffer, 0, bytemuck::cast_slice(&vertices));
        self.vertex_count = vertices.len() as u32;
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_pipeline(&self.gradient);
        pass.draw(0..3, 0..1);
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.draw(0..self.vertex_count, 0..1);
    }
}

/// Квадрат на небесной сфере в направлении `direction`, развёрнутый к наблюдателю.
fn push_billboard(vertices: &mut Vec<SkyVertex>, direction: Vec3, half_size: f32, color: [f32; 4]) {
    let center = direction.normalize() * SKY_DISTANCE;
    let reference = if direction.z.abs() < 0.9 {
        Vec3::Z
    } else {
        Vec3::X
    };
    let right = direction.cross(reference).normalize() * half_size;
    let up = right.cross(direction).normalize() * half_size;
    let corner = |sx: f32, sy: f32| SkyVertex {
        position: (center + right * sx + up * sy).to_array(),
        color,
    };
    vertices.extend_from_slice(&[
        corner(-1.0, -1.0),
        corner(1.0, -1.0),
        corner(1.0, 1.0),
        corner(-1.0, -1.0),
        corner(1.0, 1.0),
        corner(-1.0, 1.0),
    ]);
}

/// Детерминированные направления звёзд, равномерно по сфере.
fn generate_stars() -> Vec<(Vec3, f32)> {
    let mut rng = crate::world::noise::SplitMix64(0x5747_4152);
    let mut unit = || (rng.next() >> 11) as f32 / (1u64 << 53) as f32;
    (0..STAR_COUNT)
        .map(|_| {
            let z = unit() * 2.0 - 1.0;
            let phi = unit() * std::f32::consts::TAU;
            let r = (1.0 - z * z).sqrt();
            (
                Vec3::new(r * phi.cos(), r * phi.sin(), z),
                0.4 + 0.6 * unit(),
            )
        })
        .collect()
}
