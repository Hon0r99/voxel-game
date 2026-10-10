//! Отладочный текстовый оверлей поверх мира: строки пиксельным шрифтом на полупрозрачной подложке.

use super::{
    font::{self, CELL_WIDTH, GLYPH_HEIGHT, GLYPH_WIDTH},
    texture::DEPTH_FORMAT,
};

const SHADER: &str = include_str!("../../shaders/text.wgsl");

/// Пикселей шрифта в одном логическом пикселе экрана.
const FONT_SCALE: f32 = 2.0;
/// Отступ панели от края окна и текста от края панели, в пикселях шрифта.
const MARGIN: f32 = 3.0;
const PADDING: f32 = 3.0;
/// Расстояние между строками, в пикселях шрифта.
const LINE_HEIGHT: f32 = (GLYPH_HEIGHT + 3) as f32;

const TEXT_COLOR: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const PANEL_COLOR: [f32; 4] = [0.0, 0.0, 0.0, 0.45];

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct TextVertex {
    /// Физические пиксели от левого верхнего угла окна.
    position: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ScreenUniform {
    size: [f32; 2],
    _padding: [f32; 2],
}

/// Квады подложки и символов для строк текста. `scale` — физических пикселей в пикселе шрифта.
pub fn layout(lines: &[String], scale: f32, atlas_size: (u32, u32)) -> Vec<TextVertex> {
    let mut vertices = Vec::new();
    if lines.iter().all(|line| line.is_empty()) {
        return vertices;
    }

    let longest = lines
        .iter()
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0);
    let panel_width = longest as f32 * CELL_WIDTH as f32 - 1.0 + 2.0 * PADDING;
    let panel_height =
        lines.len() as f32 * LINE_HEIGHT - (LINE_HEIGHT - GLYPH_HEIGHT as f32) + 2.0 * PADDING;

    let quad = |vertices: &mut Vec<TextVertex>,
                (x, y, width, height): (f32, f32, f32, f32),
                cell: usize,
                color: [f32; 4]| {
        let (cx, cy) = font::cell_origin(cell);
        let (aw, ah) = (atlas_size.0 as f32, atlas_size.1 as f32);
        let (u0, v0) = (cx as f32 / aw, cy as f32 / ah);
        let (u1, v1) = (
            (cx + GLYPH_WIDTH) as f32 / aw,
            (cy + GLYPH_HEIGHT) as f32 / ah,
        );
        let (x0, y0, x1, y1) = (
            x * scale,
            y * scale,
            (x + width) * scale,
            (y + height) * scale,
        );
        let corner = |x, y, u, v| TextVertex {
            position: [x, y],
            uv: [u, v],
            color,
        };
        vertices.extend_from_slice(&[
            corner(x0, y0, u0, v0),
            corner(x1, y0, u1, v0),
            corner(x1, y1, u1, v1),
            corner(x0, y0, u0, v0),
            corner(x1, y1, u1, v1),
            corner(x0, y1, u0, v1),
        ]);
    };

    quad(
        &mut vertices,
        (MARGIN, MARGIN, panel_width, panel_height),
        font::solid_index(),
        PANEL_COLOR,
    );

    for (row, line) in lines.iter().enumerate() {
        let y = MARGIN + PADDING + row as f32 * LINE_HEIGHT;
        for (column, c) in line.chars().enumerate() {
            if c == ' ' {
                continue;
            }
            let x = MARGIN + PADDING + column as f32 * CELL_WIDTH as f32;
            quad(
                &mut vertices,
                (x, y, GLYPH_WIDTH as f32, GLYPH_HEIGHT as f32),
                font::glyph_index(c),
                TEXT_COLOR,
            );
        }
    }

    vertices
}

pub struct TextOverlay {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    screen_buffer: wgpu::Buffer,
    vertex_buffer: wgpu::Buffer,
    vertex_capacity: usize,
    vertex_count: u32,
    atlas_size: (u32, u32),
    scale: f32,
}

impl TextOverlay {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        color_format: wgpu::TextureFormat,
    ) -> Self {
        let atlas = font::build_atlas();
        let atlas_texture = wgpu::util::DeviceExt::create_texture_with_data(
            device,
            queue,
            &wgpu::TextureDescriptor {
                label: Some("font-atlas"),
                size: wgpu::Extent3d {
                    width: atlas.width,
                    height: atlas.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::wgt::TextureDataOrder::LayerMajor,
            &atlas.pixels,
        );
        let atlas_view = atlas_texture.create_view(&wgpu::TextureViewDescriptor::default());
        // Nearest: глифы рисуются целым числом экранных пикселей на пиксель шрифта.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("font-sampler"),
            ..Default::default()
        });

        let screen_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("text-screen"),
            size: std::mem::size_of::<ScreenUniform>() as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("text-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(
                            std::mem::size_of::<ScreenUniform>() as u64,
                        ),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("text-bind-group"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: screen_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("text-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("text-pipeline-layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("text-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<TextVertex>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x2, 1 => Float32x2, 2 => Float32x4
                    ],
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

        let vertex_capacity = 6 * 512;
        Self {
            pipeline,
            bind_group,
            screen_buffer,
            vertex_buffer: create_vertex_buffer(device, vertex_capacity),
            vertex_capacity,
            vertex_count: 0,
            atlas_size: (atlas.width, atlas.height),
            scale: FONT_SCALE,
        }
    }

    /// Размер окна в физических пикселях и коэффициент масштабирования экрана.
    pub fn resize(&mut self, queue: &wgpu::Queue, width: u32, height: u32, scale_factor: f64) {
        // Целое число физических пикселей на пиксель шрифта — без размытия и «пляшущих» глифов.
        self.scale = (FONT_SCALE * scale_factor as f32).round().max(1.0);
        let uniform = ScreenUniform {
            size: [width as f32, height as f32],
            _padding: [0.0; 2],
        };
        queue.write_buffer(&self.screen_buffer, 0, bytemuck::bytes_of(&uniform));
    }

    pub fn set_lines(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, lines: &[String]) {
        let vertices = layout(lines, self.scale, self.atlas_size);
        if vertices.len() > self.vertex_capacity {
            self.vertex_capacity = vertices.len().next_power_of_two();
            self.vertex_buffer = create_vertex_buffer(device, self.vertex_capacity);
        }
        if !vertices.is_empty() {
            queue.write_buffer(&self.vertex_buffer, 0, bytemuck::cast_slice(&vertices));
        }
        self.vertex_count = vertices.len() as u32;
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.vertex_count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.draw(0..self.vertex_count, 0..1);
    }
}

fn create_vertex_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("text-vertices"),
        size: (capacity * std::mem::size_of::<TextVertex>()) as wgpu::BufferAddress,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atlas_size() -> (u32, u32) {
        let atlas = font::build_atlas();
        (atlas.width, atlas.height)
    }

    #[test]
    fn empty_text_draws_nothing() {
        assert!(layout(&[], 2.0, atlas_size()).is_empty());
        assert!(layout(&[String::new()], 2.0, atlas_size()).is_empty());
    }

    #[test]
    fn panel_plus_one_quad_per_visible_character() {
        let lines = vec!["FPS 60".to_string(), "кадр".to_string()];
        let vertices = layout(&lines, 2.0, atlas_size());
        // Подложка + 5 символов первой строки (без пробела) + 4 второй.
        assert_eq!(vertices.len(), 6 * (1 + 5 + 4));
    }

    #[test]
    fn characters_advance_by_cell_and_lines_by_line_height() {
        let lines = vec!["AB".to_string(), "C".to_string()];
        let scale = 3.0;
        let vertices = layout(&lines, scale, atlas_size());
        let quad_origin = |quad: usize| vertices[quad * 6].position;

        let a = quad_origin(1);
        let b = quad_origin(2);
        let c = quad_origin(3);
        assert_eq!(b[0] - a[0], CELL_WIDTH as f32 * scale);
        assert_eq!(c[1] - a[1], LINE_HEIGHT * scale);
        assert_eq!(c[0], a[0]);

        // Подложка охватывает весь текст.
        let panel_min = quad_origin(0);
        let panel_max = vertices[2].position;
        assert!(panel_min[0] < a[0] && panel_min[1] < a[1]);
        let b_right = vertices[2 * 6 + 2].position;
        let c_bottom = vertices[3 * 6 + 2].position;
        assert!(panel_max[0] > b_right[0] && panel_max[1] > c_bottom[1]);
    }
}
