//! Слой облаков: клетки 12×12 блоков на высоте 120, плывут по оси X.
//! Клетки вокруг камеры пересобираются каждый кадр — это несколько тысяч вершин.

use glam::Vec3;

use super::{Atmosphere, texture::DEPTH_FORMAT};
use crate::world::noise::Perlin;

const SHADER: &str = include_str!("../../shaders/clouds.wgsl");

const CLOUD_HEIGHT: f32 = 120.0;
const CELL: f32 = 12.0;
/// Скорость дрейфа, блоков в секунду.
const DRIFT_SPEED: f32 = 1.2;
/// Доля неба, занятая облаками, задаётся порогом шума.
const COVERAGE_THRESHOLD: f32 = 0.12;

pub struct CloudLayer {
    pipeline: wgpu::RenderPipeline,
    vertex_buffer: wgpu::Buffer,
    vertex_capacity: usize,
    vertex_count: u32,
    noise: Perlin,
}

impl CloudLayer {
    /// `frame_layout` — раскладка данных кадра (камера, туман, яркость дня), общая с миром.
    pub fn new(
        device: &wgpu::Device,
        frame_layout: &wgpu::BindGroupLayout,
        color_format: wgpu::TextureFormat,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("clouds-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("clouds-pipeline-layout"),
            bind_group_layouts: &[Some(frame_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("clouds-pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<[f32; 3]>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3],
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
            // Облака видны и снизу, и сверху.
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        let vertex_capacity = 6 * 4096;
        Self {
            pipeline,
            vertex_buffer: create_vertex_buffer(device, vertex_capacity),
            vertex_capacity,
            vertex_count: 0,
            noise: Perlin::new(0x00c1_00d5),
        }
    }

    /// Пересобирает клетки облаков в радиусе `radius` блоков от камеры.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        camera: Vec3,
        radius: f32,
        atmosphere: &Atmosphere,
    ) {
        let vertices = cloud_vertices(&self.noise, camera, radius, atmosphere.time);
        if vertices.len() > self.vertex_capacity {
            self.vertex_capacity = vertices.len().next_power_of_two();
            self.vertex_buffer = create_vertex_buffer(device, self.vertex_capacity);
        }
        if !vertices.is_empty() {
            queue.write_buffer(&self.vertex_buffer, 0, bytemuck::cast_slice(&vertices));
        }
        self.vertex_count = vertices.len() as u32;
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, frame_bind_group: &wgpu::BindGroup) {
        if self.vertex_count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, frame_bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.draw(0..self.vertex_count, 0..1);
    }
}

fn cloud_vertices(noise: &Perlin, camera: Vec3, radius: f32, time: f32) -> Vec<[f32; 3]> {
    // Сдвиг всего слоя: целая часть — в номерах клеток, дробная — в положении.
    let drift = time * DRIFT_SPEED;
    let shift = (drift / CELL).floor();
    let offset = drift - shift * CELL;

    let cells = (radius / CELL).ceil() as i32 + 1;
    let center_x = ((camera.x + offset) / CELL).floor() as i32;
    let center_z = (camera.z / CELL).floor() as i32;

    let mut vertices = Vec::new();
    for dz in -cells..=cells {
        for dx in -cells..=cells {
            if (dx * dx + dz * dz) as f32 > (cells * cells) as f32 {
                continue;
            }
            let (cx, cz) = (center_x + dx, center_z + dz);
            // Клетка облака «привязана» к ветру: номер для шума сдвигается вместе с дрейфом.
            let sample = noise.fbm2((cx as f32 - shift) / 5.0, cz as f32 / 5.0, 2);
            if sample < COVERAGE_THRESHOLD {
                continue;
            }
            let x0 = cx as f32 * CELL - offset;
            let z0 = cz as f32 * CELL;
            let (x1, z1) = (x0 + CELL, z0 + CELL);
            let y = CLOUD_HEIGHT;
            vertices.extend_from_slice(&[
                [x0, y, z0],
                [x1, y, z0],
                [x1, y, z1],
                [x0, y, z0],
                [x1, y, z1],
                [x0, y, z1],
            ]);
        }
    }
    vertices
}

fn create_vertex_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("cloud-vertices"),
        size: (capacity * std::mem::size_of::<[f32; 3]>()) as wgpu::BufferAddress,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clouds_cover_part_of_the_sky_and_drift() {
        let noise = Perlin::new(0x00c1_00d5);
        let before = cloud_vertices(&noise, Vec3::ZERO, 200.0, 0.0);
        let after = cloud_vertices(&noise, Vec3::ZERO, 200.0, 5.0);

        let cells = before.len() / 6;
        let total = std::f32::consts::PI * (200.0 / CELL + 1.0).powi(2);
        let share = cells as f32 / total;
        assert!((0.1..0.7).contains(&share), "облачность {share}");
        // Слой дрейфует со временем.
        assert_ne!(before, after);
    }
}
