//! Частицы: квадраты, развёрнутые к камере. Крошки блоков — кусочки текстуры, рисуются
//! непрозрачными с записью глубины вместе с миром; дым, искры, капли и пыль — мягкие круглые
//! пятна со смешиванием, после воды и осадков.

use glam::Vec3;

use super::texture::DEPTH_FORMAT;
use crate::simulation::particles::{Particle, ParticleKind};

const SHADER: &str = include_str!("../../shaders/particles.wgsl");

/// Слой «без текстуры» — мягкое круглое пятно.
const NO_TEXTURE: u32 = u32::MAX;

/// Одна частица для GPU (instance).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ParticleInstance {
    /// xyz — центр, w — половина стороны.
    center: [f32; 4],
    /// Линейный цвет с освещением (у искр — ярче 1), a — непрозрачность.
    color: [f32; 4],
    /// Угол кусочка текстуры и его размер (в долях текстуры).
    uv: [f32; 4],
    /// x — слой текстуры блока (`NO_TEXTURE` — пятно).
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

    /// Мягкое круглое пятно цвета `color`.
    pub fn soft(center: Vec3, half_size: f32, color: [f32; 4]) -> Self {
        Self {
            center: center.extend(half_size).to_array(),
            color,
            uv: [0.0; 4],
            layer: [NO_TEXTURE, 0, 0, 0],
        }
    }

    /// Частица симуляции: рост, угасание и цвет по виду; `brightness` — освещённость в её
    /// точке (искрам не нужна — они светятся сами).
    pub fn of(particle: &Particle, brightness: f32) -> Self {
        let t = particle.progress();
        let fade = 1.0 - t;
        let position = particle.position;
        let light = brightness;
        match particle.kind {
            ParticleKind::Crumb { texture, uv } => Self::textured(
                position,
                particle.size * (1.0 - t.powi(4)),
                texture.layer(),
                uv,
                0.25,
                light,
            ),
            ParticleKind::Smoke => {
                let gray = light * 0.55;
                let alpha = 0.45 * fade * (t / 0.1).min(1.0);
                Self::soft(
                    position,
                    particle.size * (1.0 + 3.0 * t),
                    [gray, gray, gray, alpha],
                )
            }
            ParticleKind::Spark => Self::soft(
                position,
                particle.size,
                [3.2 * fade + 0.4, 1.5 * fade + 0.2, 0.4 * fade, fade],
            ),
            ParticleKind::Droplet => Self::soft(
                position,
                particle.size,
                [0.55 * light, 0.65 * light, 0.85 * light, 0.75 * fade],
            ),
            ParticleKind::Dust => {
                let alpha = 0.25 * (t * 5.0).min(1.0) * (fade * 4.0).min(1.0);
                Self::soft(
                    position,
                    particle.size,
                    [0.9 * light, 0.85 * light, 0.75 * light, alpha],
                )
            }
            ParticleKind::Bubble => Self::soft(
                position,
                particle.size,
                [0.75 * light + 0.1, 0.9 * light + 0.1, 1.0 * light + 0.15, 0.55],
            ),
            ParticleKind::Hit => Self::soft(
                position,
                particle.size,
                [0.75 * light, 0.06 * light, 0.05 * light, fade],
            ),
            ParticleKind::Heart => Self::soft(
                position,
                particle.size,
                [1.0 * light + 0.3, 0.25 * light, 0.4 * light, fade],
            ),
            ParticleKind::Puff => {
                let white = light * 0.95;
                Self::soft(
                    position,
                    particle.size * (1.0 + t),
                    [white, white, white, 0.7 * fade],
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
            // Светлячок светится сам и мигает: вспышка раз в ~2 с со своей фазой.
            ParticleKind::Firefly => {
                let phase = particle.age * 3.1 + position.x * 7.0 + position.z * 3.0;
                let blink = (phase.sin() * 0.5 + 0.5).powi(3);
                let alpha = blink * (t * 6.0).min(1.0) * (fade * 4.0).min(1.0);
                Self::soft(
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
    /// В буфере сначала крошки, затем пятна.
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
            "fs_soft",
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

    /// Мягкие частицы — после воды.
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
