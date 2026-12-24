//! Частицы: квадраты, развёрнутые к камере. Крошки блоков — кусочки текстуры, рисуются
//! непрозрачными с записью глубины вместе с миром; дым, искры, капли и пыль — пиксельные
//! пятна (сетка клеток без плавных краёв) со смешиванием, после воды и осадков.

use glam::Vec3;

use super::texture::DEPTH_FORMAT;
use crate::simulation::particles::{Particle, ParticleKind};

const SHADER: &str = concat!(
    include_str!("../../shaders/atmosphere.wgsl"),
    include_str!("../../shaders/frame.wgsl"),
    include_str!("../../shaders/particles.wgsl")
);

/// Слой «без текстуры» — пиксельное пятно.
const NO_TEXTURE: u32 = u32::MAX;

/// Форма пиксельного пятна (`layer[3]`, как `SHAPE_*` в particles.wgsl).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum Shape {
    /// Клетки внутри неровного круга.
    Blob = 0,
    /// Сердечко 7×7.
    Heart = 1,
    /// Кольцо по краю сетки — пузырёк.
    Ring = 2,
    /// Овал следа, лежащий на земле (повёрнут по `uv[2]`).
    Print = 3,
}

/// Одна частица для GPU (instance).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ParticleInstance {
    /// xyz — центр, w — половина стороны.
    center: [f32; 4],
    /// Линейный цвет с освещением (у искр — ярче 1), a — непрозрачность.
    color: [f32; 4],
    /// Крошка: угол кусочка текстуры и его размер (в долях текстуры). Пятно: x — доля
    /// выпавших клеток (0..1).
    uv: [f32; 4],
    /// x — слой текстуры блока (`NO_TEXTURE` — пятно); у пятна y — клеток по стороне,
    /// z — зерно узора, w — `Shape`.
    layer: [u32; 4],
}

impl ParticleInstance {
    /// Кусочек текстуры блока `uv_size` × `uv_size` с углом `uv`.
    pub fn textured(
        center: Vec3,
        half_size: f32,
        layer: u32,
        uv: [f32; 2],
        uv_size: f32,
        brightness: f32,
    ) -> Self {
        Self {
            center: center.extend(half_size).to_array(),
            color: [brightness, brightness, brightness, 1.0],
            uv: [uv[0], uv[1], uv_size, uv_size],
            layer: [layer, 0, 0, 0],
        }
    }

    /// Пиксельное пятно цвета `color`: `cells` × `cells` клеток формы `shape`, доля
    /// `dissolve` клеток выпала. `seed` — свой узор у каждой частицы.
    fn pixel(
        center: Vec3,
        half_size: f32,
        color: [f32; 4],
        cells: u32,
        seed: u32,
        dissolve: f32,
        shape: Shape,
    ) -> Self {
        Self {
            center: center.extend(half_size).to_array(),
            color,
            uv: [dissolve.clamp(0.0, 1.0), 0.0, 0.0, 0.0],
            layer: [NO_TEXTURE, cells.max(1), seed, shape as u32],
        }
    }

    /// След на земле: пиксельный овал, лежащий плашмя носком в сторону `yaw`.
    fn print(center: Vec3, half_size: f32, color: [f32; 4], yaw: f32, seed: u32, dissolve: f32) -> Self {
        let mut instance = Self::pixel(center, half_size, color, 6, seed, dissolve, Shape::Print);
        instance.uv[2] = yaw;
        instance
    }

    /// Квадратик в одну клетку: искра, капля, пылинка.
    fn dot(center: Vec3, half_size: f32, color: [f32; 4]) -> Self {
        Self::pixel(center, half_size, color, 1, 0, 0.0, Shape::Blob)
    }

    /// Частица симуляции: рост, угасание и цвет по виду; `brightness` — освещённость в её
    /// точке (искрам не нужна — они светятся сами).
    pub fn of(particle: &Particle, brightness: f32) -> Self {
        let t = particle.progress();
        let fade = 1.0 - t;
        let position = particle.position;
        let light = brightness;
        // Срок жизни у частиц случайный — из него узор, постоянный всю жизнь частицы.
        let seed = particle.life.to_bits();
        match particle.kind {
            ParticleKind::Crumb { texture, uv } => Self::textured(
                position,
                particle.size * (1.0 - t.powi(4)),
                texture.layer(),
                uv,
                0.25,
                light,
            ),
            // Клуб дыма 6×6: светлеет, поднимаясь, появляется и тает выпадением клеток.
            ParticleKind::Smoke => {
                let gray = light * (0.32 + 0.3 * t);
                let dissolve = (1.0 - t / 0.06).max((t - 0.45) / 0.55);
                Self::pixel(
                    position,
                    particle.size * (1.0 + 1.6 * t),
                    [gray, gray, gray, 0.8],
                    6,
                    seed,
                    dissolve,
                    Shape::Blob,
                )
            }
            ParticleKind::Spark => Self::dot(
                position,
                particle.size,
                [3.2 * fade + 0.4, 1.5 * fade + 0.2, 0.4 * fade, fade],
            ),
            ParticleKind::Droplet => Self::dot(
                position,
                particle.size,
                [0.55 * light, 0.65 * light, 0.85 * light, 0.75 * fade],
            ),
            ParticleKind::Dust => {
                let alpha = 0.25 * (t * 5.0).min(1.0) * (fade * 4.0).min(1.0);
                Self::dot(
                    position,
                    particle.size,
                    [0.9 * light, 0.85 * light, 0.75 * light, alpha],
                )
            }
            ParticleKind::Bubble => Self::pixel(
                position,
                particle.size,
                [0.75 * light + 0.1, 0.9 * light + 0.1, 1.0 * light + 0.15, 0.7],
                4,
                seed,
                0.0,
                Shape::Ring,
            ),
            ParticleKind::Hit => Self::pixel(
                position,
                particle.size,
                [0.75 * light, 0.06 * light, 0.05 * light, 1.0],
                2,
                seed,
                (t - 0.5) / 0.5,
                Shape::Blob,
            ),
            ParticleKind::Heart => Self::pixel(
                position,
                particle.size,
                [1.0 * light + 0.3, 0.25 * light, 0.4 * light, 1.0],
                7,
                seed,
                (t - 0.6) / 0.4,
                Shape::Heart,
            ),
            ParticleKind::Puff => {
                let white = light * 0.95;
                Self::pixel(
                    position,
                    particle.size * (1.0 + t),
                    [white, white, white, 0.85],
                    6,
                    seed,
                    t,
                    Shape::Blob,
                )
            }
            ParticleKind::Leaf { texture, uv } => Self::textured(
                position,
                particle.size * (fade * 3.0).min(1.0),
                texture.layer(),
                uv,
                0.25,
                light,
            ),
            // След: темнее снега или песка, тает клетками в последней трети жизни.
            ParticleKind::Print { yaw, snow } => {
                let color = if snow { [0.55, 0.62, 0.75] } else { [0.55, 0.45, 0.32] };
                Self::print(
                    position,
                    particle.size,
                    [color[0] * light, color[1] * light, color[2] * light, 0.55],
                    yaw,
                    seed,
                    (t - 0.65) / 0.35,
                )
            }
            // Огонёк метки-столба: золотистый, светится сам, проявляется и тает на концах.
            ParticleKind::Beacon => {
                let alpha = (t * 8.0).min(1.0) * (fade * 3.0).min(1.0);
                Self::dot(position, particle.size, [2.6, 2.0, 0.7, alpha])
            }
            // Светлячок светится сам и мигает: вспышка раз в ~2 с со своей фазой.
            ParticleKind::Firefly => {
                let phase = particle.age * 3.1 + position.x * 7.0 + position.z * 3.0;
                let blink = (phase.sin() * 0.5 + 0.5).powi(3);
                let alpha = blink * (t * 6.0).min(1.0) * (fade * 4.0).min(1.0);
                Self::dot(
                    position,
                    particle.size * (0.7 + 0.6 * blink),
                    [2.2 * blink + 0.2, 2.8 * blink + 0.3, 0.6 * blink, alpha],
                )
            }
        }
    }

    fn is_textured(&self) -> bool {
        self.layer[0] != NO_TEXTURE
    }
}

pub struct ParticleRenderer {
    solid: wgpu::RenderPipeline,
    soft: wgpu::RenderPipeline,
    buffer: wgpu::Buffer,
    capacity: usize,
    /// В буфере сначала крошки, затем пиксельные пятна.
    solid_count: u32,
    soft_count: u32,
}

impl ParticleRenderer {
    /// `layout` — раскладка пайплайнов мира: кадр и карта оттенков, текстуры блоков.
    pub fn new(
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
        color_format: wgpu::TextureFormat,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("particles-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = |label, fragment, blend, depth_write| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<ParticleInstance>()
                            as wgpu::BufferAddress,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &wgpu::vertex_attr_array![
                            0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Uint32x4
                        ],
                    })],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(depth_write),
                    depth_compare: Some(wgpu::CompareFunction::Greater),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let solid = pipeline("particles-solid", "fs_solid", None, true);
        let soft = pipeline(
            "particles-soft",
            "fs_pixel",
            Some(wgpu::BlendState::ALPHA_BLENDING),
            false,
        );

        let capacity = 1024;
        Self {
            solid,
            soft,
            buffer: create_buffer(device, capacity),
            capacity,
            solid_count: 0,
            soft_count: 0,
        }
    }

    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        particles: &[ParticleInstance],
    ) {
        let (mut solid, soft): (Vec<ParticleInstance>, Vec<ParticleInstance>) = particles
            .iter()
            .partition(|particle| particle.is_textured());
        self.solid_count = solid.len() as u32;
        self.soft_count = soft.len() as u32;
        solid.extend(soft);
        if solid.len() > self.capacity {
            self.capacity = solid.len().next_power_of_two();
            self.buffer = create_buffer(device, self.capacity);
        }
        if !solid.is_empty() {
            queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&solid));
        }
    }

    /// Крошки — вместе с непрозрачным миром (группы привязок мира уже установлены).
    pub fn draw_solid(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.solid_count == 0 {
            return;
        }
        pass.set_pipeline(&self.solid);
        pass.set_vertex_buffer(0, self.buffer.slice(..));
        pass.draw(0..6, 0..self.solid_count);
    }

    /// Пиксельные пятна (со смешиванием) — после воды.
    pub fn draw_soft(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.soft_count == 0 {
            return;
        }
        pass.set_pipeline(&self.soft);
        pass.set_vertex_buffer(0, self.buffer.slice(..));
        pass.draw(0..6, self.solid_count..self.solid_count + self.soft_count);
    }
}

fn create_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("particles"),
        size: (capacity * std::mem::size_of::<ParticleInstance>()) as wgpu::BufferAddress,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}
