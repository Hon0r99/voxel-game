use super::texture::DEPTH_FORMAT;

const SHADER: &str = include_str!("../../shaders/crosshair.wgsl");

/// Половина длины линий и половина толщины в логических пикселях.
const HALF_LENGTH: f32 = 9.0;
const HALF_THICKNESS: f32 = 1.0;
/// Два прямоугольника горизонтали + два вертикальных плеча без центра, по 6 вершин.
const VERTEX_COUNT: u32 = 3 * 6;

/// Прицел в центре экрана. Цвет инвертирует фон, поэтому виден и на небе, и на блоках.
pub struct Crosshair {
    pipeline: wgpu::RenderPipeline,
    vertex_buffer: wgpu::Buffer,
}

impl Crosshair {
    pub fn new(device: &wgpu::Device, color_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("crosshair-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("crosshair-pipeline-layout"),
            bind_group_layouts: &[],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("crosshair-pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<[f32; 2]>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    // Белый источник с фактором (1 - dst) даёт инверсию цвета под прицелом.
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::OneMinusDst,
                            dst_factor: wgpu::BlendFactor::Zero,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent::REPLACE,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            // Проход мира использует буфер глубины, поэтому формат обязан совпадать.
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("crosshair-vertices"),
            size: (VERTEX_COUNT as usize * std::mem::size_of::<[f32; 2]>()) as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            pipeline,
            vertex_buffer,
        }
    }

    /// Пересчитывает вершины под размер окна в физических пикселях.
    pub fn resize(&self, queue: &wgpu::Queue, width: u32, height: u32, scale_factor: f64) {
        let scale = scale_factor as f32;
        let (length, thickness) = (HALF_LENGTH * scale, HALF_THICKNESS * scale);

        // Прямоугольники в пикселях относительно центра: горизонталь и два вертикальных плеча.
        let rects = [
            [-length, -thickness, length, thickness],
            [-thickness, thickness, thickness, length],
            [-thickness, -length, thickness, -thickness],
        ];

        let to_ndc = |x: f32, y: f32| [x * 2.0 / width as f32, y * 2.0 / height as f32];
        let vertices: Vec<[f32; 2]> = rects
            .iter()
            .flat_map(|&[x0, y0, x1, y1]| {
                [
                    to_ndc(x0, y0),
                    to_ndc(x1, y0),
                    to_ndc(x1, y1),
                    to_ndc(x0, y0),
                    to_ndc(x1, y1),
                    to_ndc(x0, y1),
                ]
            })
            .collect();

        queue.write_buffer(&self.vertex_buffer, 0, bytemuck::cast_slice(&vertices));
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.draw(0..VERTEX_COUNT, 0..1);
    }
}
