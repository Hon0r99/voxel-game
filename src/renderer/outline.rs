//! Контур блока под прицелом: 12 рёбер куба линиями поверх мира с учётом глубины.
//! Тем же способом — отладочные границы чанков вокруг камеры (F7) и выделение дев-режима.

use glam::{IVec3, Vec3};

use super::texture::DEPTH_FORMAT;
use crate::world::{WORLD_MAX_Y, WORLD_MIN_Y, chunk::CHUNK_SIZE};

const SHADER: &str = concat!(
    include_str!("../../shaders/atmosphere.wgsl"),
    include_str!("../../shaders/frame.wgsl"),
    include_str!("../../shaders/outline.wgsl")
);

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
        let pipeline = line_pipeline(device, frame_layout, color_format, "fs_main");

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

/// Пайплайн линий поверх мира: глубина проверяется, но не пишется. `fragment` — цвет.
fn line_pipeline(
    device: &wgpu::Device,
    frame_layout: &wgpu::BindGroupLayout,
    color_format: wgpu::TextureFormat,
    fragment: &str,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("outline-shader"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("outline-pipeline-layout"),
        bind_group_layouts: &[Some(frame_layout)],
        immediate_size: 0,
    });

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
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
            entry_point: Some(fragment),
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
    })
}

/// Отладочные границы чанков (F7): рёбра чанка камеры и вертикали по углам столбцов вокруг.
pub struct ChunkBorders {
    pipeline: wgpu::RenderPipeline,
    vertex_buffer: wgpu::Buffer,
    /// Чанк камеры, для которого построены линии; `None` — выключено.
    chunk: Option<IVec3>,
}

/// Вертикали по углам столбцов ±`BORDER_COLUMNS` от камеры.
const BORDER_COLUMNS: i32 = 2;
const BORDER_CORNERS: usize = ((2 * BORDER_COLUMNS + 2) * (2 * BORDER_COLUMNS + 2)) as usize;
const BORDER_VERTEX_COUNT: usize = VERTEX_COUNT as usize + BORDER_CORNERS * 2;

impl ChunkBorders {
    pub fn new(
        device: &wgpu::Device,
        frame_layout: &wgpu::BindGroupLayout,
        color_format: wgpu::TextureFormat,
    ) -> Self {
        Self {
            pipeline: line_pipeline(device, frame_layout, color_format, "fs_chunk"),
            vertex_buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("chunk-border-vertices"),
                size: (BORDER_VERTEX_COUNT * std::mem::size_of::<[f32; 3]>())
                    as wgpu::BufferAddress,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            chunk: None,
        }
    }

    /// `chunk` — чанк камеры или `None`, чтобы выключить.
    pub fn set_chunk(&mut self, queue: &wgpu::Queue, chunk: Option<IVec3>) {
        if self.chunk == chunk {
            return;
        }
        self.chunk = chunk;
        let Some(chunk) = chunk else {
            return;
        };
        let size = CHUNK_SIZE as f32;
        let min = chunk.as_vec3() * size;
        let mut vertices: Vec<[f32; 3]> = edges_of(min, min + Vec3::splat(size), INFLATE).to_vec();
        for dz in -BORDER_COLUMNS..=BORDER_COLUMNS + 1 {
            for dx in -BORDER_COLUMNS..=BORDER_COLUMNS + 1 {
                let x = (chunk.x + dx) as f32 * size;
                let z = (chunk.z + dz) as f32 * size;
                vertices.push([x, WORLD_MIN_Y as f32, z]);
                vertices.push([x, WORLD_MAX_Y as f32, z]);
            }
        }
        queue.write_buffer(&self.vertex_buffer, 0, bytemuck::cast_slice(&vertices));
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, frame_bind_group: &wgpu::BindGroup) {
        if self.chunk.is_none() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, frame_bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.draw(0..BORDER_VERTEX_COUNT as u32, 0..1);
    }
}

/// Рамка выделения дев-режима (`/pos1`, `/pos2`): рёбра коробки из блоков `min..=max`.
pub struct SelectionBox {
    pipeline: wgpu::RenderPipeline,
    vertex_buffer: wgpu::Buffer,
    selection: Option<(IVec3, IVec3)>,
}

/// Рамка выделения раздута сильнее контура блока — видна поверх него.
const SELECTION_INFLATE: f32 = 0.02;

impl SelectionBox {
    pub fn new(
        device: &wgpu::Device,
        frame_layout: &wgpu::BindGroupLayout,
        color_format: wgpu::TextureFormat,
    ) -> Self {
        Self {
            pipeline: line_pipeline(device, frame_layout, color_format, "fs_selection"),
            vertex_buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("selection-vertices"),
                size: (VERTEX_COUNT as usize * std::mem::size_of::<[f32; 3]>())
                    as wgpu::BufferAddress,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            selection: None,
        }
    }

    pub fn set(&mut self, queue: &wgpu::Queue, selection: Option<(IVec3, IVec3)>) {
        self.selection = selection;
        if let Some((min, max)) = selection {
            let edges = edges_of(
                min.as_vec3(),
                (max + IVec3::ONE).as_vec3(),
                SELECTION_INFLATE,
            );
            queue.write_buffer(&self.vertex_buffer, 0, bytemuck::cast_slice(&edges));
        }
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, frame_bind_group: &wgpu::BindGroup) {
        if self.selection.is_none() {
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
    edges_of(block.as_vec3(), block.as_vec3() + Vec3::ONE, INFLATE)
}

/// 12 рёбер коробки `min..max`, раздутой на `inflate`.
fn edges_of(min: Vec3, max: Vec3, inflate: f32) -> [[f32; 3]; VERTEX_COUNT as usize] {
    let min = min - Vec3::splat(inflate);
    let max = max + Vec3::splat(inflate);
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
