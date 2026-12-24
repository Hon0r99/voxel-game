//! Трещины добычи: грани блока (по частям его формы) чуть больше самого блока, текстура
//! стадии умножает цвет кадра под ней. Рисуются после непрозрачного мира, глубина —
//! только для чтения. Берут текстуры из массива блоков и данные кадра у пайплайнов мира.

use glam::Vec3;

use super::texture::DEPTH_FORMAT;
use crate::world::block::TextureId;

const SHADER: &str = concat!(
    include_str!("../../shaders/atmosphere.wgsl"),
    include_str!("../../shaders/frame.wgsl"),
    include_str!("../../shaders/cracks.wgsl")
);

/// Трещины чуть выше граней, чтобы не мерцать с ними в глубине.
const INFLATE: f32 = 0.002;

/// Часть блока в трещинах: коробка в мире и стадия 0–9.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrackBox {
    pub min: Vec3,
    pub max: Vec3,
    pub stage: u8,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CrackVertex {
    position: [f32; 3],
    uv: [f32; 2],
    layer: u32,
}

pub struct CrackRenderer {
    pipeline: wgpu::RenderPipeline,
    vertex_buffer: wgpu::Buffer,
    vertex_capacity: usize,
    vertex_count: u32,
    boxes: Vec<CrackBox>,
}

impl CrackRenderer {
    pub fn new(
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
        color_format: wgpu::TextureFormat,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cracks-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        // Цвет кадра × цвет трещины; альфа кадра не меняется.
        let multiply = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Dst,
                dst_factor: wgpu::BlendFactor::Zero,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cracks-pipeline"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<CrackVertex>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Uint32],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(multiply),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        let vertex_capacity = 36 * 9;
        Self {
            pipeline,
            vertex_buffer: create_vertex_buffer(device, vertex_capacity),
            vertex_capacity,
            vertex_count: 0,
            boxes: Vec::new(),
        }
    }

    /// Новые трещины; буфер переписывается, только если они изменились.
    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, boxes: &[CrackBox]) {
        if self.boxes == boxes {
            return;
        }
        self.boxes = boxes.to_vec();
        let vertices: Vec<CrackVertex> = boxes.iter().flat_map(box_vertices).collect();
        if vertices.len() > self.vertex_capacity {
            self.vertex_capacity = vertices.len().next_power_of_two();
            self.vertex_buffer = create_vertex_buffer(device, self.vertex_capacity);
        }
        if !vertices.is_empty() {
            queue.write_buffer(&self.vertex_buffer, 0, bytemuck::cast_slice(&vertices));
        }
        self.vertex_count = vertices.len() as u32;
    }

    /// Рисует при уже установленных группах привязок мира (кадр и текстуры блоков).
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.vertex_count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.draw(0..self.vertex_count, 0..1);
    }
}

/// 6 граней коробки (по 2 треугольника против часовой снаружи). UV — положение внутри
/// блока, как у текстур граней: у части формы трещина совпадает с трещиной целого блока.
fn box_vertices(crack: &CrackBox) -> Vec<CrackVertex> {
    let min = crack.min - Vec3::splat(INFLATE);
    let max = crack.max + Vec3::splat(INFLATE);
    let layer = TextureId::crack(crack.stage).layer();
    let cell = crack.min.floor();
    // Координата внутри блока: доли 0..1 (у верхней границы — 1, а не 0 следующего блока).
    let local = |value: f32, base: f32| (value - base).clamp(0.0, 1.0);
    let mut vertices = Vec::with_capacity(36);
    // (нормаль-ось, знак): углы грани в порядке обхода и UV из двух других осей.
    let faces: [(usize, bool); 6] = [
        (0, true),
        (0, false),
        (1, true),
        (1, false),
        (2, true),
        (2, false),
    ];
    for (axis, positive) in faces {
        let (u_axis, v_axis) = match axis {
            0 => (2, 1),
            1 => (0, 2),
            _ => (0, 1),
        };
        let fixed = if positive { max[axis] } else { min[axis] };
        let corner = |a: bool, b: bool| {
            let mut p = Vec3::ZERO;
            p[axis] = fixed;
            p[u_axis] = if a { max[u_axis] } else { min[u_axis] };
            p[v_axis] = if b { max[v_axis] } else { min[v_axis] };
            let uv = [
                local(p[u_axis], cell[u_axis]),
                1.0 - local(p[v_axis], cell[v_axis]),
            ];
            CrackVertex {
                position: p.to_array(),
                uv,
                layer,
            }
        };
        let quad = [
            corner(false, false),
            corner(true, false),
            corner(true, true),
            corner(false, true),
        ];
        // Обход против часовой стрелки, если смотреть снаружи: для правой тройки осей
        // (u, v, нормаль) — прямой порядок при положительной нормали.
        let right_handed = matches!((axis, u_axis, v_axis), (0, 1, 2) | (1, 2, 0) | (2, 0, 1));
        let forward = positive == right_handed;
        let order: [usize; 6] = if forward {
            [0, 1, 2, 0, 2, 3]
        } else {
            [0, 2, 1, 0, 3, 2]
        };
        vertices.extend(order.iter().map(|&index| quad[index]));
    }
    vertices
}

fn create_vertex_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("crack-vertices"),
        size: (capacity * std::mem::size_of::<CrackVertex>()) as wgpu::BufferAddress,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Все треугольники смотрят наружу: нормаль по обходу — от центра коробки.
    #[test]
    fn faces_wind_outward() {
        let crack = CrackBox {
            min: Vec3::new(3.0, -2.0, 5.0),
            max: Vec3::new(4.0, -1.5, 6.0),
            stage: 4,
        };
        let vertices = box_vertices(&crack);
        assert_eq!(vertices.len(), 36);
        let center = (crack.min + crack.max) * 0.5;
        for triangle in vertices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from_array(triangle[i].position));
            let normal = (b - a).cross(c - a);
            assert!(normal.dot(a - center) > 0.0, "{a} {b} {c}");
            for vertex in triangle {
                assert!(vertex.uv.iter().all(|t| (0.0..=1.0).contains(t)));
            }
        }
    }
}
