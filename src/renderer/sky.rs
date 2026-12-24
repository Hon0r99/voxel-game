//! Небо: градиент с заревом вокруг солнца и небесные тела — солнце, луна и звёзды на
//! «бесконечности». Рисуется первым, без глубины, с одной лишь ориентацией камеры, поэтому
//! не приближается при движении игрока.

use bytemuck::Zeroable;
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

use super::{Atmosphere, atmosphere::SkyLook, sun_direction, texture::DEPTH_FORMAT};

const SHADER: &str = concat!(
    include_str!("../../shaders/atmosphere.wgsl"),
    include_str!("../../shaders/sky.wgsl")
);

/// Расстояние до небесной сферы (меньше дальней плоскости камеры).
const SKY_DISTANCE: f32 = 100.0;
const SUN_SIZE: f32 = 9.0;
const MOON_SIZE: f32 = 6.0;
const STAR_COUNT: usize = 1500;
/// Половина стороны самой крупной звезды; слабые — до `STAR_MIN` от неё.
const STAR_SIZE: f32 = 0.24;
const STAR_MIN: f32 = 0.38;
/// Падающие звёзды: окно времени, вероятность звезды в окне, длительность полёта.
const METEOR_PERIOD: f64 = 9.0;
const METEOR_CHANCE: f32 = 0.35;
const METEOR_DURATION: f32 = 0.9;

/// Раскладка совпадает со структурой `Sky` в sky.wgsl.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SkyUniform {
    rotation_view_proj: [[f32; 4]; 4],
    inverse_view_proj: [[f32; 4]; 4],
    look: SkyLook,
    night: [f32; 4],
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
    /// Направления звёзд при угле солнца 0, их яркость и фаза мерцания.
    stars: Vec<Star>,
}

impl SkyRenderer {
    pub fn new(device: &wgpu::Device, color_format: wgpu::TextureFormat) -> Self {
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("sky-uniform"),
            contents: bytemuck::bytes_of(&SkyUniform {
                rotation_view_proj: Mat4::IDENTITY.to_cols_array_2d(),
                inverse_view_proj: Mat4::IDENTITY.to_cols_array_2d(),
                look: SkyLook::zeroed(),
                night: [0.0; 4],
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

        let capacity = (STAR_COUNT + 3) * 6;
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
        // Тучи закрывают светила и звёзды.
        let clear = 1.0 - atmosphere.overcast;
        // Звёзды проявляются по мере того, как гаснет день.
        // Тучи гасят и день: без куба звёзды проступали бы днём сквозь редеющий дождь.
        let night = ((1.0 - atmosphere.daylight) / 0.8).clamp(0.0, 1.0) * clear.powi(3);
        let time = (atmosphere.time % 3600.0) as f32;
        let uniform = SkyUniform {
            rotation_view_proj: rotation_view_projection.to_cols_array_2d(),
            inverse_view_proj: rotation_view_projection.inverse().to_cols_array_2d(),
            look: SkyLook::new(atmosphere),
            night: [
                time,
                night,
                atmosphere.aurora,
                rainbow(sun.y, atmosphere.wetness, atmosphere.overcast),
            ],
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));

        let mut vertices = Vec::with_capacity((STAR_COUNT + 3) * 6);
        // Диск солнца ярче белого — в HDR-кадре он светится; луна тоже чуть ярче.
        push_billboard(&mut vertices, sun, SUN_SIZE, [6.0, 5.4, 3.8, clear]);
        push_billboard(&mut vertices, -sun, MOON_SIZE, [1.3, 1.35, 1.5, clear]);
        if night > 0.01 {
            let rotation = Mat4::from_rotation_z(angle);
            for star in &self.stars {
                let [r, g, b] = star.color;
                let direction = rotation.transform_vector3(star.direction);
                // Мерцание: у каждой звезды свои частота и фаза; у горизонта сильнее
                // (толще воздух).
                let depth = 1.0 - direction.y.clamp(0.0, 1.0);
                let twinkle = 1.0
                    - (0.15 + 0.35 * depth) * (0.5 + 0.5 * (time * star.speed + star.phase).sin());
                push_billboard(
                    &mut vertices,
                    direction,
                    STAR_SIZE * star.size,
                    [r, g, b, star.brightness * night * twinkle],
                );
            }
            if let Some((head, tail, fade)) = meteor(atmosphere.time) {
                push_streak(
                    &mut vertices,
                    head,
                    tail,
                    STAR_SIZE * 0.8,
                    2.5 * night * fade,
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

/// Полоса от `tail` к `head` на небесной сфере: голова яркая, хвост гаснет.
fn push_streak(
    vertices: &mut Vec<SkyVertex>,
    head: Vec3,
    tail: Vec3,
    half_width: f32,
    brightness: f32,
) {
    let head = head.normalize() * SKY_DISTANCE;
    let tail = tail.normalize() * SKY_DISTANCE;
    let side = (head - tail).cross(head).normalize_or_zero() * half_width;
    let bright = [1.6, 1.6, 1.8, brightness];
    let faded = [1.0, 1.0, 1.2, 0.0];
    let vertex = |position: Vec3, color| SkyVertex {
        position: position.to_array(),
        color,
    };
    vertices.extend_from_slice(&[
        vertex(tail - side, faded),
        vertex(head - side, bright),
        vertex(head + side, bright),
        vertex(tail - side, faded),
        vertex(head + side, bright),
        vertex(tail + side, faded),
    ]);
}

/// Падающая звезда в момент `time`: голова, конец хвоста и яркость (растёт и гаснет за
/// полёт). Время делится на окна по `METEOR_PERIOD`; в окне звезда есть с вероятностью
/// `METEOR_CHANCE` — путь и момент старта из хеша номера окна, без состояния.
pub(super) fn meteor(time: f64) -> Option<(Vec3, Vec3, f32)> {
    let window = (time / METEOR_PERIOD).floor();
    let mut rng = crate::world::noise::SplitMix64(0x4d45_5445_4f52 ^ window as i64 as u64);
    let mut unit = || (rng.next() >> 11) as f32 / (1u64 << 53) as f32;
    if unit() > METEOR_CHANCE {
        return None;
    }
    let start = unit() * (METEOR_PERIOD as f32 - METEOR_DURATION);
    let t = ((time - window * METEOR_PERIOD) as f32 - start) / METEOR_DURATION;
    if !(0.0..1.0).contains(&t) {
        return None;
    }
    // Старт высоко в небе, полёт вниз и вбок на ~25°.
    let azimuth = unit() * std::f32::consts::TAU;
    let elevation = 0.5 + unit() * 0.6;
    let from = Vec3::new(
        azimuth.cos() * elevation.cos(),
        elevation.sin(),
        azimuth.sin() * elevation.cos(),
    );
    let sideways = Vec3::Y.cross(from).normalize_or_zero() * (unit() - 0.5) * 2.0;
    let direction = (sideways - Vec3::Y * 0.7).normalize_or_zero();
    let path = 0.45;
    let head = (from + direction * path * t).normalize();
    let tail = (from + direction * path * (t - 0.25).max(0.0)).normalize();
    let fade = (t * 6.0).min(1.0) * (1.0 - t);
    Some((head, tail, fade))
}

/// Радуга после дождя: земля ещё мокрая, тучи разошлись, солнце над горизонтом, но
/// невысоко (выше ~42° дуга целиком под горизонтом).
fn rainbow(sun_height: f32, wetness: f32, overcast: f32) -> f32 {
    let smoothstep = |a: f32, b: f32, x: f32| {
        let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    smoothstep(0.15, 0.5, wetness)
        * (1.0 - smoothstep(0.15, 0.45, overcast))
        * smoothstep(0.02, 0.12, sun_height)
        * (1.0 - smoothstep(0.45, 0.65, sun_height))
}

struct Star {
    direction: Vec3,
    brightness: f32,
    /// Доля `STAR_SIZE` и цвет: крупные — редкие и яркие, от голубых до янтарных.
    size: f32,
    color: [f32; 3],
    /// Мерцание: радиан в секунду и начальная фаза.
    speed: f32,
    phase: f32,
}

/// Детерминированные направления звёзд, равномерно по сфере.
fn generate_stars() -> Vec<Star> {
    let mut rng = crate::world::noise::SplitMix64(0x5747_4152);
    let mut unit = || (rng.next() >> 11) as f32 / (1u64 << 53) as f32;
    (0..STAR_COUNT)
        .map(|_| {
            let z = unit() * 2.0 - 1.0;
            let phi = unit() * std::f32::consts::TAU;
            let r = (1.0 - z * z).sqrt();
            // Крупных мало: куб случайного числа.
            let magnitude = unit().powi(3);
            let warmth = unit();
            let color = Vec3::new(0.72, 0.85, 1.25).lerp(Vec3::new(1.25, 0.95, 0.65), warmth.powi(2));
            Star {
                direction: Vec3::new(r * phi.cos(), r * phi.sin(), z),
                brightness: 0.3 + 0.7 * magnitude.sqrt(),
                size: STAR_MIN + (1.0 - STAR_MIN) * magnitude,
                color: (color * (1.0 + 0.8 * magnitude)).to_array(),
                speed: 1.5 + 3.0 * unit(),
                phase: unit() * std::f32::consts::TAU,
            }
        })
        .collect()
}
