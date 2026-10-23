//! 2D-интерфейс поверх мира: прямоугольники, текст пиксельным шрифтом и иконки предметов.
//!
//! Координаты задаются в «пикселях интерфейса» — одном пикселе шрифта; в физические пиксели
//! они переводятся целым коэффициентом, поэтому пиксельный стиль не размывается.

use super::{
    font::{self, CELL_WIDTH, GLYPH_HEIGHT, GLYPH_WIDTH},
    texture::BlockTextures,
};

const SHADER: &str = include_str!("../../shaders/ui.wgsl");

/// Пикселей интерфейса в одном логическом пикселе экрана.
const UI_SCALE: f32 = 2.0;
/// Значение `layer`, при котором вершина берёт покрытие из атласа шрифта, а не из текстур блоков.
const FONT_LAYER: u32 = u32::MAX;

pub type Color = [f32; 4];

/// Тёмный цвет (яркость sRGB ниже половины) — текст без тени.
fn is_dark([r, g, b, _]: Color) -> bool {
    0.3 * r + 0.59 * g + 0.11 * b < 0.5
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct UiVertex {
    /// Физические пиксели от левого верхнего угла окна.
    position: [f32; 2],
    uv: [f32; 2],
    color: Color,
    layer: u32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ScreenUniform {
    size: [f32; 2],
    _padding: [f32; 2],
}

/// Сборщик кадра интерфейса. Элементы рисуются в порядке добавления — последние поверх.
pub struct UiBuilder {
    vertices: Vec<UiVertex>,
    /// Физических пикселей в пикселе интерфейса.
    scale: f32,
    screen: (f32, f32),
    atlas_size: (f32, f32),
}

impl UiBuilder {
    fn new(scale: f32, screen_physical: (u32, u32), atlas_size: (u32, u32)) -> Self {
        Self {
            vertices: Vec::new(),
            scale,
            screen: (screen_physical.0 as f32, screen_physical.1 as f32),
            atlas_size: (atlas_size.0 as f32, atlas_size.1 as f32),
        }
    }

    /// Размер окна в пикселях интерфейса.
    pub fn size(&self) -> (f32, f32) {
        (self.screen.0 / self.scale, self.screen.1 / self.scale)
    }

    /// Перевод физических координат курсора в пиксели интерфейса.
    pub fn physical_to_ui(&self, x: f64, y: f64) -> (f32, f32) {
        (x as f32 / self.scale, y as f32 / self.scale)
    }

    fn quad(&mut self, (x, y, w, h): (f32, f32, f32, f32), uv: [f32; 4], color: Color, layer: u32) {
        // Привязка к целым физическим пикселям: края не дрожат и не размываются.
        let snap = |value: f32| (value * self.scale).round();
        let (x0, y0, x1, y1) = (snap(x), snap(y), snap(x + w), snap(y + h));
        let [u0, v0, u1, v1] = uv;
        let corner = |x, y, u, v| UiVertex {
            position: [x, y],
            uv: [u, v],
            color,
            layer,
        };
        self.vertices.extend_from_slice(&[
            corner(x0, y0, u0, v0),
            corner(x1, y0, u1, v0),
            corner(x1, y1, u1, v1),
            corner(x0, y0, u0, v0),
            corner(x1, y1, u1, v1),
            corner(x0, y1, u0, v1),
        ]);
    }

    fn atlas_uv(&self, cell: usize, width: u32, height: u32) -> [f32; 4] {
        let (cx, cy) = font::cell_origin(cell);
        let (aw, ah) = self.atlas_size;
        [
            cx as f32 / aw,
            cy as f32 / ah,
            (cx + width) as f32 / aw,
            (cy + height) as f32 / ah,
        ]
    }

    pub fn rect(&mut self, x: f32, y: f32, width: f32, height: f32, color: Color) {
        // Середина закрашенной ячейки: соседние ячейки атласа не попадут в выборку.
        let [u0, v0, u1, v1] = self.atlas_uv(font::solid_index(), GLYPH_WIDTH, GLYPH_HEIGHT);
        let (u, v) = ((u0 + u1) / 2.0, (v0 + v1) / 2.0);
        self.quad((x, y, width, height), [u, v, u, v], color, FONT_LAYER);
    }

    /// Рамка толщиной `thickness` внутри прямоугольника.
    pub fn frame(&mut self, x: f32, y: f32, width: f32, height: f32, thickness: f32, color: Color) {
        self.rect(x, y, width, thickness, color);
        self.rect(x, y + height - thickness, width, thickness, color);
        self.rect(x, y + thickness, thickness, height - 2.0 * thickness, color);
        self.rect(
            x + width - thickness,
            y + thickness,
            thickness,
            height - 2.0 * thickness,
            color,
        );
    }

    /// Ширина строки в пикселях интерфейса.
    pub fn text_width(text: &str) -> f32 {
        let count = text.chars().count() as f32;
        (count * CELL_WIDTH as f32 - 1.0).max(0.0)
    }

    pub const LINE_HEIGHT: f32 = GLYPH_HEIGHT as f32;

    /// Текст. Светлый — с тенью (смещённой на пиксель вниз-вправо), читается поверх мира;
    /// тёмный («чернила» на бумаге) — без тени, как напечатанный.
    pub fn text(&mut self, x: f32, y: f32, text: &str, color: Color) {
        self.text_scaled(x, y, text, color, 1.0);
    }

    /// Текст, увеличенный в `scale` раз (заголовки); ширина — `text_width * scale`.
    pub fn text_scaled(&mut self, x: f32, y: f32, text: &str, color: Color, scale: f32) {
        if !is_dark(color) {
            let shadow = [0.12, 0.07, 0.04, color[3] * 0.85];
            self.glyphs_scaled(x + scale, y + scale, text, shadow, scale);
        }
        self.glyphs_scaled(x, y, text, color, scale);
    }

    fn glyphs_scaled(&mut self, x: f32, y: f32, text: &str, color: Color, scale: f32) {
        for (column, c) in text.chars().enumerate() {
            if c == ' ' {
                continue;
            }
            let uv = self.atlas_uv(font::glyph_index(c), GLYPH_WIDTH, GLYPH_HEIGHT);
            let gx = x + column as f32 * CELL_WIDTH as f32 * scale;
            self.quad(
                (
                    gx,
                    y,
                    GLYPH_WIDTH as f32 * scale,
                    GLYPH_HEIGHT as f32 * scale,
                ),
                uv,
                color,
                FONT_LAYER,
            );
        }
    }

    /// Иконка — слой массива текстур блоков.
    /// Часть иконки `[x0, y0, x1, y1]` (доли квадрата) — силуэт неполного блока.
    pub fn icon_part(&mut self, x: f32, y: f32, size: f32, layer: u32, part: [f32; 4]) {
        let [x0, y0, x1, y1] = part;
        self.quad(
            (x + x0 * size, y + y0 * size, (x1 - x0) * size, (y1 - y0) * size),
            part,
            [1.0; 4],
            layer,
        );
    }

    #[cfg(test)]
    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }
}

pub struct UiRenderer {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    screen_buffer: wgpu::Buffer,
    vertex_buffer: wgpu::Buffer,
    vertex_capacity: usize,
    vertex_count: u32,
    atlas_size: (u32, u32),
    scale: f32,
    screen: (u32, u32),
}

impl UiRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        color_format: wgpu::TextureFormat,
        block_textures: &BlockTextures,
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
        // Nearest: пиксельные глифы и иконки рисуются целым числом экранных пикселей.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ui-sampler"),
            ..Default::default()
        });

        let screen_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ui-screen"),
            size: std::mem::size_of::<ScreenUniform>() as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let texture_entry = |binding, view_dimension| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ui-layout"),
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
                texture_entry(1, wgpu::TextureViewDimension::D2),
                texture_entry(2, wgpu::TextureViewDimension::D2Array),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ui-bind-group"),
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
                    resource: wgpu::BindingResource::TextureView(&block_textures.view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ui-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ui-pipeline-layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ui-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<UiVertex>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Uint32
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
            // Рисуется в финальном проходе поверх мира, без буфера глубины.
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        let vertex_capacity = 6 * 2048;
        Self {
            pipeline,
            bind_group,
            screen_buffer,
            vertex_buffer: create_vertex_buffer(device, vertex_capacity),
            vertex_capacity,
            vertex_count: 0,
            atlas_size: (atlas.width, atlas.height),
            scale: UI_SCALE,
            screen: (1, 1),
        }
    }

    /// Размер окна в физических пикселях и коэффициент масштабирования экрана.
    pub fn resize(&mut self, queue: &wgpu::Queue, width: u32, height: u32, scale_factor: f64) {
        self.scale = (UI_SCALE * scale_factor as f32).round().max(1.0);
        self.screen = (width.max(1), height.max(1));
        let uniform = ScreenUniform {
            size: [width as f32, height as f32],
            _padding: [0.0; 2],
        };
        queue.write_buffer(&self.screen_buffer, 0, bytemuck::bytes_of(&uniform));
    }

    /// Пустой кадр интерфейса под текущий размер окна.
    pub fn begin(&self) -> UiBuilder {
        UiBuilder::new(self.scale, self.screen, self.atlas_size)
    }

    pub fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, ui: &UiBuilder) {
        let vertices = &ui.vertices;
        if vertices.len() > self.vertex_capacity {
            self.vertex_capacity = vertices.len().next_power_of_two();
            self.vertex_buffer = create_vertex_buffer(device, self.vertex_capacity);
        }
        if !vertices.is_empty() {
            queue.write_buffer(&self.vertex_buffer, 0, bytemuck::cast_slice(vertices));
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
        label: Some("ui-vertices"),
        size: (capacity * std::mem::size_of::<UiVertex>()) as wgpu::BufferAddress,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn builder() -> UiBuilder {
        let atlas = font::build_atlas();
        UiBuilder::new(4.0, (2560, 1600), (atlas.width, atlas.height))
    }

    #[test]
    fn text_draws_shadow_and_glyph_per_visible_character() {
        let mut ui = builder();
        ui.text(0.0, 0.0, "FPS 60", [1.0; 4]);
        // 5 символов без пробела, каждый — тень и сам глиф.
        assert_eq!(ui.vertex_count(), 6 * 5 * 2);
        assert_eq!(UiBuilder::text_width("AB"), 2.0 * CELL_WIDTH as f32 - 1.0);
    }

    #[test]
    fn dark_ink_text_has_no_shadow() {
        let mut ui = builder();
        ui.text(0.0, 0.0, "FPS 60", [0.2, 0.14, 0.08, 1.0]);
        assert_eq!(ui.vertex_count(), 6 * 5);
    }

    #[test]
    fn coordinates_scale_to_whole_physical_pixels() {
        let mut ui = builder();
        assert_eq!(ui.size(), (640.0, 400.0));
        ui.rect(1.3, 2.0, 10.0, 5.0, [1.0; 4]);
        let first = ui.vertices[0].position;
        assert_eq!(first, [5.0, 8.0]);
    }
}
