//! Модели мобов из цветных параллелепипедов. Геометрия собирается на CPU каждый кадр:
//! мобов немного, а анимация ног проще всего так.

use glam::{Mat4, Vec3};

use super::{shadows, texture::DEPTH_FORMAT};

const SHADER: &str = include_str!("../../shaders/models.wgsl");

/// Затенение граней как у блоков: +X, −X, +Y, −Y, +Z, −Z.
const FACE_SHADE: [f32; 6] = [0.6, 0.6, 1.0, 0.5, 0.8, 0.8];

/// Параллелепипед модели: `transform` переводит единичный куб `[-0.5, 0.5]³` в мир.
#[derive(Clone, Copy, Debug)]
pub struct ModelBox {
    pub transform: Mat4,
    /// Цвет в sRGB.
    pub color: [u8; 3],
    /// Освещённость в точке модели.
    pub brightness: f32,
    /// Доля красной вспышки после удара, 0..1.
    pub hurt: f32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ModelVertex {
    position: [f32; 3],
    color: [f32; 3],
}

pub struct ModelRenderer {
    pipeline: wgpu::RenderPipeline,
    shadow_pipeline: wgpu::RenderPipeline,
    vertex_buffer: wgpu::Buffer,
    vertex_capacity: usize,
    vertex_count: u32,
}

impl ModelRenderer {
    /// `shadow_layout` — привязки проходов теней (кадр каскада + текстуры блоков).
    pub fn new(
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
        shadow_layout: &wgpu::PipelineLayout,
        color_format: wgpu::TextureFormat,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("models-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("models-pipeline"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(vertex_layout())],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            // Повороты частей меняют порядок обхода, поэтому без отсечения граней.
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        let shadow_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("models-shadow-pipeline"),
            layout: Some(shadow_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_shadow"),
                compilation_options: Default::default(),
                buffers: &[Some(vertex_layout())],
            },
            fragment: None,
            primitive: shadows::primitive(device),
            depth_stencil: Some(shadows::depth_state()),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        let vertex_capacity = 36 * 128;
        Self {
            pipeline,
            shadow_pipeline,
            vertex_buffer: create_vertex_buffer(device, vertex_capacity),
            vertex_capacity,
            vertex_count: 0,
        }
    }

    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, boxes: &[ModelBox]) {
        let vertices: Vec<ModelVertex> = boxes.iter().flat_map(box_vertices).collect();
        if vertices.len() > self.vertex_capacity {
            self.vertex_capacity = vertices.len().next_power_of_two();
            self.vertex_buffer = create_vertex_buffer(device, self.vertex_capacity);
        }
        if !vertices.is_empty() {
            queue.write_buffer(&self.vertex_buffer, 0, bytemuck::cast_slice(&vertices));
        }
        self.vertex_count = vertices.len() as u32;
    }

    /// Рисует при уже установленной группе привязок кадра.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.vertex_count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.draw(0..self.vertex_count, 0..1);
    }

    /// Рисует модели в проходе теней (привязки кадра каскада уже стоят).
    pub fn draw_shadow(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.vertex_count == 0 {
            return;
        }
        pass.set_pipeline(&self.shadow_pipeline);
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.draw(0..self.vertex_count, 0..1);
    }
}

const VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 2] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];

fn vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<ModelVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &VERTEX_ATTRIBUTES,
    }
}

fn srgb_to_linear(channel: u8) -> f32 {
    (channel as f32 / 255.0).powf(2.2)
}

/// 36 вершин параллелепипеда: по два треугольника на грань.
fn box_vertices(model: &ModelBox) -> Vec<ModelVertex> {
    let base = Vec3::from_array(model.color.map(srgb_to_linear));
    let color = base.lerp(Vec3::new(1.0, 0.1, 0.1), model.hurt * 0.6) * model.brightness;
    let corner = |x: f32, y: f32, z: f32| model.transform.transform_point3(Vec3::new(x, y, z));

    let mut vertices = Vec::with_capacity(36);
    for (face, shade) in FACE_SHADE.iter().enumerate() {
        let axis = face / 2;
        let sign = if face % 2 == 0 { 0.5 } else { -0.5 };
        // Две другие оси обходят квадрат грани.
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let point = |a: f32, b: f32| {
            let mut local = [0.0; 3];
            local[axis] = sign;
            local[u] = a;
            local[v] = b;
            corner(local[0], local[1], local[2]).to_array()
        };
        let color = (color * *shade).to_array();
        let quad = [
            point(-0.5, -0.5),
            point(0.5, -0.5),
            point(0.5, 0.5),
            point(-0.5, 0.5),
        ];
        for index in [0, 1, 2, 0, 2, 3] {
            vertices.push(ModelVertex {
                position: quad[index],
                color,
            });
        }
    }
    vertices
}

fn create_vertex_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("model-vertices"),
        size: (capacity * std::mem::size_of::<ModelVertex>()) as wgpu::BufferAddress,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}
