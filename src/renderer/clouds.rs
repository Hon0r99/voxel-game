//! Слой облаков: клетки 12×12 блоков на высоте `CLOUD_HEIGHT`, плывут по оси X.
//! Геометрия зависит только от клетки камеры и целого сдвига дрейфа и пересобирается,
//! когда они меняются; плавный дробный сдвиг — uniform, который читает шейдер.

use glam::Vec3;

use super::{Atmosphere, texture::DEPTH_FORMAT};
use crate::world::noise::Perlin;

const SHADER: &str = concat!(
    include_str!("../../shaders/atmosphere.wgsl"),
    include_str!("../../shaders/frame.wgsl"),
    include_str!("../../shaders/clouds.wgsl")
);

const CLOUD_HEIGHT: f32 = 192.0;
const CELL: f32 = 12.0;
/// Скорость дрейфа, блоков в секунду.
const DRIFT_SPEED: f32 = 1.2;
/// Доля неба, занятая облаками, задаётся порогом шума.
const COVERAGE_THRESHOLD: f32 = 0.12;
/// В ливень порог ниже на столько — тучи затягивают почти всё небо.
const OVERCAST_THRESHOLD_DROP: f32 = 0.55;
/// Ступеней облачности: геометрия пересобирается при смене ступени, а не каждый кадр.
const COVERAGE_STEPS: f32 = 12.0;

pub struct CloudLayer {
    pipeline: wgpu::RenderPipeline,
    vertex_buffer: wgpu::Buffer,
    vertex_capacity: usize,
    vertex_count: u32,
    noise: Perlin,
    /// Дробный сдвиг слоя по X (блоки) для шейдера.
    offset_buffer: wgpu::Buffer,
    offset_bind_group: wgpu::BindGroup,
    /// Сетка, по которой построена текущая геометрия; `None` — ещё не строилась.
    built: Option<CloudGrid>,
}

/// Какие клетки облаков нужны: всё, от чего зависит геометрия слоя.
#[derive(Clone, Copy, Debug, PartialEq)]
struct CloudGrid {
    center_x: i32,
    center_z: i32,
    /// Целый сдвиг дрейфа в клетках.
    shift: i64,
    cells: i32,
    /// Ступень облачности непогоды (0 — ясно, `COVERAGE_STEPS` — ливень).
    coverage: u8,
}

/// Сетка облаков вокруг камеры и дробный сдвиг слоя в блоках.
fn cloud_grid(camera: Vec3, radius: f32, time: f64, overcast: f32) -> (CloudGrid, f32) {
    // Сдвиг всего слоя: целая часть — в номерах клеток, дробная — в положении.
    let drift = time * DRIFT_SPEED as f64;
    let shift = (drift / CELL as f64).floor();
    let offset = (drift - shift * CELL as f64) as f32;
    let grid = CloudGrid {
        center_x: ((camera.x + offset) / CELL).floor() as i32,
        center_z: (camera.z / CELL).floor() as i32,
        shift: shift as i64,
        cells: (radius / CELL).ceil() as i32 + 1,
        coverage: (overcast.clamp(0.0, 1.0) * COVERAGE_STEPS).round() as u8,
    };
    (grid, offset)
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
        let offset_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("clouds-offset-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(16),
                },
                count: None,
            }],
        });
        let offset_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("clouds-offset"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let offset_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("clouds-offset-bind-group"),
            layout: &offset_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: offset_buffer.as_entire_binding(),
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("clouds-pipeline-layout"),
            bind_group_layouts: &[Some(frame_layout), Some(&offset_layout)],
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
            offset_buffer,
            offset_bind_group,
            built: None,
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
        let (grid, offset) = cloud_grid(camera, radius, atmosphere.time, atmosphere.overcast);
        queue.write_buffer(
            &self.offset_buffer,
            0,
            bytemuck::cast_slice(&[offset, atmosphere.overcast, 0.0, 0.0]),
        );
        if self.built == Some(grid) {
            return;
        }
        self.built = Some(grid);

        let vertices = cloud_vertices(&self.noise, grid);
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
        pass.set_bind_group(1, &self.offset_bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.draw(0..self.vertex_count, 0..1);
    }
}

/// Клетки слоя без дробного сдвига (его добавляет шейдер).
fn cloud_vertices(noise: &Perlin, grid: CloudGrid) -> Vec<[f32; 3]> {
    let CloudGrid {
        center_x,
        center_z,
        shift,
        cells,
        coverage,
    } = grid;
    let threshold =
        COVERAGE_THRESHOLD - OVERCAST_THRESHOLD_DROP * f32::from(coverage) / COVERAGE_STEPS;
    // Шум берётся по номеру клетки относительно ветра; остаток по модулю периода
    // держит аргумент шума небольшим и точным в f32.
    let shift = shift.rem_euclid(1 << 16) as f32;

    let mut vertices = Vec::new();
    for dz in -cells..=cells {
        for dx in -cells..=cells {
            if (dx * dx + dz * dz) as f32 > (cells * cells) as f32 {
                continue;
            }
            let (cx, cz) = (center_x + dx, center_z + dz);
            // Клетка облака «привязана» к ветру: номер для шума сдвигается вместе с дрейфом.
            let sample = noise.fbm2((cx as f32 - shift) / 5.0, cz as f32 / 5.0, 2);
            if sample < threshold {
                continue;
            }
            let x0 = cx as f32 * CELL;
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
        let (grid, _) = cloud_grid(Vec3::ZERO, 200.0, 0.0, 0.0);
        let before = cloud_vertices(&noise, grid);
        // Пока дрейф меньше клетки, геометрия та же — сдвигает шейдер.
        let (same, offset) = cloud_grid(Vec3::ZERO, 200.0, 5.0, 0.0);
        assert_eq!(same, grid);
        assert!((offset - 5.0 * DRIFT_SPEED).abs() < 1e-4);
        let (later, _) = cloud_grid(Vec3::ZERO, 200.0, 25.0, 0.0);
        let after = cloud_vertices(&noise, later);

        let cells = before.len() / 6;
        let total = std::f32::consts::PI * (200.0 / CELL + 1.0).powi(2);
        let share = cells as f32 / total;
        assert!((0.1..0.7).contains(&share), "облачность {share}");
        // Слой дрейфует со временем.
        assert_ne!(before, after);

        // В ливень тучи затягивают почти всё небо.
        let (storm, _) = cloud_grid(Vec3::ZERO, 200.0, 0.0, 1.0);
        let storm_share = cloud_vertices(&noise, storm).len() as f32 / 6.0 / total;
        assert!(storm_share > 0.85, "облачность в ливень {storm_share}");
    }
}
