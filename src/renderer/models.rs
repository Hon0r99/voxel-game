//! Модели мобов из цветных параллелепипедов. Коробка — инстанс (матрица и цвет), куб из 36
//! вершин разворачивает вершинный шейдер: CPU каждый кадр пишет только позы.

use glam::{Mat4, Vec3};

use super::{shadows, texture::DEPTH_FORMAT};

const SHADER: &str = concat!(
    include_str!("../../shaders/atmosphere.wgsl"),
    include_str!("../../shaders/frame.wgsl"),
    include_str!("../../shaders/models.wgsl")
);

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

/// Коробка для GPU: столбцы матрицы и линейный цвет с освещением и вспышкой (затенение
/// граней — в шейдере, как у блоков).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ModelInstance {
    transform: [[f32; 4]; 4],
    color: [f32; 3],
}

impl ModelInstance {
    fn of(model: &ModelBox) -> Self {
        let base = Vec3::from_array(model.color.map(srgb_to_linear));
        let color = base.lerp(Vec3::new(1.0, 0.1, 0.1), model.hurt * 0.6) * model.brightness;
        Self {
            transform: model.transform.to_cols_array_2d(),
            color: color.to_array(),
        }
    }
}

/// Вершин в кубе: по два треугольника на грань.
const CUBE_VERTICES: u32 = 36;

pub struct ModelRenderer {
    pipeline: wgpu::RenderPipeline,
    shadow_pipeline: wgpu::RenderPipeline,
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    instance_count: u32,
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
                buffers: &[Some(instance_layout())],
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
                buffers: &[Some(instance_layout())],
            },
            fragment: None,
            primitive: shadows::primitive(device),
            depth_stencil: Some(shadows::depth_state()),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        let instance_capacity = 1024;
        Self {
            pipeline,
            shadow_pipeline,
            instance_buffer: create_instance_buffer(device, instance_capacity),
            instance_capacity,
            instance_count: 0,
        }
    }

    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, boxes: &[ModelBox]) {
        let instances: Vec<ModelInstance> = boxes.iter().map(ModelInstance::of).collect();
        if instances.len() > self.instance_capacity {
            self.instance_capacity = instances.len().next_power_of_two();
            self.instance_buffer = create_instance_buffer(device, self.instance_capacity);
        }
        if !instances.is_empty() {
            queue.write_buffer(&self.instance_buffer, 0, bytemuck::cast_slice(&instances));
        }
        self.instance_count = instances.len() as u32;
    }

    /// Рисует при уже установленной группе привязок кадра.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_with(pass, &self.pipeline);
    }

    /// Рисует модели в проходе теней (привязки кадра каскада уже стоят).
    pub fn draw_shadow(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_with(pass, &self.shadow_pipeline);
    }

    fn draw_with(&self, pass: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline) {
        if self.instance_count == 0 {
            return;
        }
        pass.set_pipeline(pipeline);
        pass.set_vertex_buffer(0, self.instance_buffer.slice(..));
        pass.draw(0..CUBE_VERTICES, 0..self.instance_count);
    }
}

const INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
    0 => Float32x4,
    1 => Float32x4,
    2 => Float32x4,
    3 => Float32x4,
    4 => Float32x3,
];

fn instance_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<ModelInstance>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &INSTANCE_ATTRIBUTES,
    }
}

fn srgb_to_linear(channel: u8) -> f32 {
    (channel as f32 / 255.0).powf(2.2)
}

fn create_instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("model-instances"),
        size: (capacity * std::mem::size_of::<ModelInstance>()) as wgpu::BufferAddress,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}
