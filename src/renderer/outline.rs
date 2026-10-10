//! Контур блока под прицелом: 12 рёбер куба линиями поверх мира с учётом глубины.

use glam::{IVec3, Vec3};

use super::texture::DEPTH_FORMAT;

const SHADER: &str = include_str!("../../shaders/outline.wgsl");

/// Контур чуть больше блока, чтобы линии не мерцали, совпадая с его гранями.
const INFLATE: f32 = 0.003;
const VERTEX_COUNT: u32 = 24;

pub struct BlockOutline {
    pipeline: wgpu::RenderPipeline,
    vertex_buffer: wgpu::Buffer,
    target: Option<IVec3>,
}

impl BlockOutline {
    /// `frame_layout` — раскладка данных кадра (матрица камеры), общая с пайплайнами мира.
    pub fn new(
        device: &wgpu::Device,
        frame_layout: &wgpu::BindGroupLayout,
        color_format: wgpu::TextureFormat,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("outline-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("outline-pipeline-layout"),
            bind_group_layouts: &[Some(frame_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("outline-pipeline"),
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
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::LineList,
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

        let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("outline-vertices"),
            size: (VERTEX_COUNT as usize * std::mem::size_of::<[f32; 3]>()) as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            pipeline,
            vertex_buffer,
            target: None,
        }
    }

    pub fn set_target(&mut self, queue: &wgpu::Queue, target: Option<IVec3>) {
        if self.target == target {
            return;
        }
        self.target = target;
        if let Some(block) = target {
            queue.write_buffer(&self.vertex_buffer, 0, bytemuck::cast_slice(&edges(block)));
        }
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, frame_bind_group: &wgpu::BindGroup) {
        if self.target.is_none() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, frame_bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.draw(0..VERTEX_COUNT, 0..1);
    }
}

/// 12 рёбер слегка раздутого куба — пары вершин для `LineList`.
fn edges(block: IVec3) -> [[f32; 3]; VERTEX_COUNT as usize] {
    let min = block.as_vec3() - Vec3::splat(INFLATE);
    let max = block.as_vec3() + Vec3::splat(1.0 + INFLATE);
    let corner = |x: bool, y: bool, z: bool| {
        [
            if x { max.x } else { min.x },
            if y { max.y } else { min.y },
            if z { max.z } else { min.z },
        ]
    };

    let mut vertices = [[0.0; 3]; VERTEX_COUNT as usize];
    let mut next = 0;
    // Рёбра вдоль каждой оси: 4 параллельных отрезка.
    for axis in 0..3 {
        for a in [false, true] {
            for b in [false, true] {
                let point = |along: bool| match axis {
                    0 => corner(along, a, b),
                    1 => corner(a, along, b),
                    _ => corner(a, b, along),
                };
                vertices[next] = point(false);
                vertices[next + 1] = point(true);
                next += 2;
            }
        }
    }
    vertices
}
