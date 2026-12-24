//! Осадки и молнии: полосы, развёрнутые к камере. Дождь и снег — столбы шириной в блок над
//! каждым открытым небу столбцом вокруг игрока (рисунок капель и снежинок — в шейдере, по
//! мировой высоте, поэтому соседние столбы стыкуются), молния — цепочка ярких отрезков.
//! Рисуется после воды, без записи глубины.

use glam::Vec3;

use super::texture::DEPTH_FORMAT;

const SHADER: &str = concat!(
    include_str!("../../shaders/atmosphere.wgsl"),
    include_str!("../../shaders/frame.wgsl"),
    include_str!("../../shaders/weather.wgsl")
);

/// Что рисует полоса (`params.x` в weather.wgsl).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WeatherKind {
    Rain = 0,
    Snow = 1,
    Lightning = 2,
}

/// Снос капель и снежинок ветром: блоков по горизонтали на блок падения.
const RAIN_SLANT: f32 = 0.2;
const SNOW_SLANT: f32 = 0.1;

/// Полоса от `start` до `end`, развёрнутая к камере вокруг своей оси.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct WeatherStrip {
    /// xyz — начало, w — половина ширины.
    start: [f32; 4],
    /// xyz — конец, w — непрозрачность (у молнии — яркость).
    end: [f32; 4],
    /// x — вид (`WeatherKind`), y — случайное число столба (0..1), z — густота осадков.
    params: [f32; 4],
}

impl WeatherStrip {
    /// Столб осадков над блоком (x, z) от `bottom` до `top`.
    pub fn column(x: i32, z: i32, bottom: f32, top: f32, kind: WeatherKind, amount: f32) -> Self {
        let center = |y: f32| [x as f32 + 0.5, y, z as f32 + 0.5];
        let [cx, _, cz] = center(0.0);
        // Случайное число столба: у соседей разные фазы капель.
        let hash = (x.wrapping_mul(73_856_093) ^ z.wrapping_mul(19_349_663)) as u32;
        let seed = (hash.wrapping_mul(2_654_435_761) >> 8) as f32 / (1 << 24) as f32;
        // Ветер облаков дует по +X: капли летят с наветренной стороны — верх столба сдвинут
        // против ветра (снежинки сносит слабее).
        let slant = match kind {
            WeatherKind::Snow => SNOW_SLANT,
            _ => RAIN_SLANT,
        } * (top - bottom);
        Self {
            start: [cx, bottom, cz, 0.5],
            end: [cx - slant, top, cz, 1.0],
            params: [kind as u32 as f32, seed, amount, 0.0],
        }
    }

    /// Отрезок молнии.
    pub fn bolt(start: Vec3, end: Vec3, half_width: f32, brightness: f32) -> Self {
        Self {
            start: start.extend(half_width).to_array(),
            end: end.extend(brightness).to_array(),
            params: [WeatherKind::Lightning as u32 as f32, 0.0, 1.0, 0.0],
        }
    }

    /// Отрезок следа метеорита: как молния, но цвета раскалённого камня (`params.w` = 1).
    pub fn meteor(start: Vec3, end: Vec3, half_width: f32, brightness: f32) -> Self {
        Self {
            start: start.extend(half_width).to_array(),
            end: end.extend(brightness).to_array(),
            params: [WeatherKind::Lightning as u32 as f32, 0.0, 1.0, 1.0],
        }
    }
}

pub struct WeatherRenderer {
    pipeline: wgpu::RenderPipeline,
    buffer: wgpu::Buffer,
    capacity: usize,
    count: u32,
}

impl WeatherRenderer {
    /// `layout` — раскладка пайплайнов мира: шейдер читает данные кадра (группа 0).
    pub fn new(
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
        color_format: wgpu::TextureFormat,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("weather-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("weather-pipeline"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<WeatherStrip>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x4, 1 => Float32x4, 2 => Float32x4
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
            // Полоса развёрнута к камере, но её обход зависит от стороны — без отсечения.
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

        let capacity = 1024;
        Self {
            pipeline,
            buffer: create_buffer(device, capacity),
            capacity,
            count: 0,
        }
    }

    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, strips: &[WeatherStrip]) {
        if strips.len() > self.capacity {
            self.capacity = strips.len().next_power_of_two();
            self.buffer = create_buffer(device, self.capacity);
        }
        if !strips.is_empty() {
            queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(strips));
        }
        self.count = strips.len() as u32;
    }

    /// Рисует при уже установленных группах привязок мира.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, self.buffer.slice(..));
        pass.draw(0..6, 0..self.count);
    }
}

fn create_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("weather-strips"),
        size: (capacity * std::mem::size_of::<WeatherStrip>()) as wgpu::BufferAddress,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}
