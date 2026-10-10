mod camera;
mod crosshair;
mod gpu_timer;
mod placeholder_textures;
mod texture;

pub use camera::Camera;
use camera::Frustum;

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use glam::Vec3;
use wgpu::util::DeviceExt;
use winit::{event_loop::OwnedDisplayHandle, window::Window};

use crate::world::{
    chunk::{CHUNK_SIZE, ChunkPos},
    meshing::{BlockVertex, ChunkMesh, MeshData},
};
use crosshair::Crosshair;
use gpu_timer::GpuTimer;
use texture::{BlockTextures, DEPTH_FORMAT, DepthTexture};

const SHADER: &str = include_str!("../../shaders/block.wgsl");

/// Цвет неба; им же окрашивается туман, чтобы дальние блоки растворялись в небе.
const SKY_COLOR: [f32; 3] = [0.35, 0.65, 0.90];

/// Туман по умолчанию, пока приложение не задало дальность обзора.
const DEFAULT_FOG_RANGE: (f32, f32) = (110.0, 170.0);

const BLOCK_VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 2] =
    wgpu::vertex_attr_array![0 => Uint32, 1 => Uint32];

const CHUNK_INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 1] =
    wgpu::vertex_attr_array![2 => Float32x3];

fn block_vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<BlockVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &BLOCK_VERTEX_ATTRIBUTES,
    }
}

/// Смещение чанка — per-instance атрибут. Сейчас у каждого чанка свой буфер из одного элемента;
/// позже все смещения можно сложить в общий буфер для multi-draw.
fn chunk_instance_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<[f32; 3]>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &CHUNK_INSTANCE_ATTRIBUTES,
    }
}

/// Данные кадра для шейдера блоков. Раскладка совпадает со структурой `Frame` в `block.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct FrameUniform {
    view_proj: [[f32; 4]; 4],
    camera_position: [f32; 4],
    fog_color: [f32; 4],
    fog_start: f32,
    fog_end: f32,
    _padding: [f32; 2],
}

struct GpuMesh {
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    index_count: u32,
}

impl GpuMesh {
    fn new(device: &wgpu::Device, mesh: &MeshData) -> Option<Self> {
        if mesh.indices.is_empty() {
            return None;
        }

        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("chunk-vertices"),
            contents: bytemuck::cast_slice(&mesh.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });

        let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("chunk-indices"),
            contents: bytemuck::cast_slice(&mesh.indices),
            usage: wgpu::BufferUsages::INDEX,
        });

        Some(Self {
            vertex_buffer,
            index_buffer,
            index_count: mesh.indices.len() as u32,
        })
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, origin_buffer: &wgpu::Buffer) {
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.set_vertex_buffer(1, origin_buffer.slice(..));
        pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint16);
        pass.draw_indexed(0..self.index_count, 0, 0..1);
    }
}

struct GpuChunkMesh {
    origin_buffer: wgpu::Buffer,
    origin: Vec3,
    opaque: Option<GpuMesh>,
    translucent: Option<GpuMesh>,
}

impl GpuChunkMesh {
    fn center(&self) -> Vec3 {
        self.origin + Vec3::splat(CHUNK_SIZE as f32 / 2.0)
    }

    fn is_visible(&self, frustum: &Frustum) -> bool {
        frustum.intersects_aabb(self.origin, self.origin + Vec3::splat(CHUNK_SIZE as f32))
    }
}

/// Чем закончилась попытка нарисовать кадр.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FrameOutcome {
    #[default]
    Presented,
    /// Поверхность пересоздана — следующий кадр можно рисовать сразу.
    Retry,
    /// Окно сейчас не видно (закрыто, свёрнуто) — рисовать нет смысла, повторить позже.
    Unavailable,
}

/// Что было нарисовано за кадр.
#[derive(Clone, Copy, Default)]
pub struct RenderStats {
    pub outcome: FrameOutcome,
    /// Чанки, прошедшие frustum culling, из всех загруженных на GPU.
    pub visible_chunks: u32,
    pub total_chunks: u32,
    pub triangles: u32,
    /// Ожидание свободного кадра поверхности. При vsync сюда уходит почти весь запас кадра,
    /// поэтому для оценки нагрузки его вычитают из времени кадра.
    pub surface_wait: Duration,
    /// Время прохода отрисовки на GPU по последнему готовому замеру (запаздывает на 1–2 кадра).
    pub gpu_time: Option<Duration>,
}

impl RenderStats {
    fn record(&mut self, mesh: &GpuMesh) {
        self.triangles += mesh.index_count / 3;
    }
}

pub struct Renderer {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,

    pipelines: WorldPipelines,
    frame_buffer: wgpu::Buffer,
    frame_bind_group: wgpu::BindGroup,
    block_textures: BlockTextures,
    depth: DepthTexture,
    crosshair: Crosshair,
    gpu_timer: Option<GpuTimer>,
    /// Горизонтальное расстояние от камеры, на котором туман начинается и полностью сгущается.
    fog_range: (f32, f32),

    chunk_meshes: HashMap<ChunkPos, GpuChunkMesh>,
}

impl Renderer {
    /// `vsync` — ждать обновления экрана (FPS не выше частоты монитора, без разрывов кадра);
    /// без него кадры показываются сразу — режим для замера реального запаса производительности.
    pub async fn new(display: OwnedDisplayHandle, window: Arc<Window>, vsync: bool) -> Self {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_with_display_handle(
            Box::new(display),
        ));

        let surface = instance
            .create_surface(window.clone())
            .expect("Не удалось создать GPU surface");

        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
                apply_limit_buckets: true,
            })
            .await
            .expect("Не удалось найти GPU");

        let info = adapter.get_info();
        tracing::info!(gpu = %info.name, backend = ?info.backend, "GPU выбран");

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                // Замер времени GPU, если адаптер его поддерживает.
                required_features: adapter.features() & GpuTimer::FEATURES,
                ..Default::default()
            })
            .await
            .expect("Не удалось создать GPU device");

        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .expect("Не удалось настроить поверхность");
        config.present_mode = if vsync {
            wgpu::PresentMode::AutoVsync
        } else {
            wgpu::PresentMode::AutoNoVsync
        };
        surface.configure(&device, &config);

        let refresh_hz = window
            .current_monitor()
            .and_then(|monitor| monitor.refresh_rate_millihertz())
            .map(|millihertz| millihertz as f32 / 1000.0);
        tracing::info!(
            format = ?config.format,
            present_mode = ?config.present_mode,
            supported = ?surface.get_capabilities(&adapter).present_modes,
            monitor_hz = ?refresh_hz,
            "Surface настроен"
        );

        let frame_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame-uniforms"),
            size: std::mem::size_of::<FrameUniform>() as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let block_textures = BlockTextures::new(&device, &queue);
        let pipelines = WorldPipelines::new(&device, &block_textures, config.format);

        let frame_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame-bind-group"),
            layout: &pipelines.frame_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: frame_buffer.as_entire_binding(),
            }],
        });

        let gpu_timer = GpuTimer::new(&device, &queue);
        if gpu_timer.is_none() {
            tracing::warn!("Адаптер не поддерживает timestamp queries — время GPU не измеряется");
        }

        let depth = DepthTexture::new(&device, config.width, config.height);
        let crosshair = Crosshair::new(&device, config.format);
        crosshair.resize(&queue, config.width, config.height, window.scale_factor());

        Self {
            window,
            surface,
            device,
            queue,
            config,
            pipelines,
            frame_buffer,
            frame_bind_group,
            block_textures,
            depth,
            crosshair,
            gpu_timer,
            fog_range: DEFAULT_FOG_RANGE,
            chunk_meshes: HashMap::new(),
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }

        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        self.depth = DepthTexture::new(&self.device, width, height);
        self.crosshair
            .resize(&self.queue, width, height, self.window.scale_factor());
    }

    pub fn set_fog_range(&mut self, start: f32, end: f32) {
        self.fog_range = (start, end);
    }

    pub fn remove_chunk_mesh(&mut self, pos: ChunkPos) {
        self.chunk_meshes.remove(&pos);
    }

    /// Загружает меш чанка на GPU, заменяя предыдущий. Пустой меш удаляет чанк из отрисовки.
    pub fn upload_chunk_mesh(&mut self, pos: ChunkPos, mesh: &ChunkMesh) {
        let opaque = GpuMesh::new(&self.device, &mesh.opaque);
        let translucent = GpuMesh::new(&self.device, &mesh.translucent);
        if opaque.is_none() && translucent.is_none() {
            self.chunk_meshes.remove(&pos);
            return;
        }

        let origin = pos.origin().as_vec3();
        let origin_buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("chunk-origin"),
                contents: bytemuck::cast_slice(&origin.to_array()),
                usage: wgpu::BufferUsages::VERTEX,
            });

        self.chunk_meshes.insert(
            pos,
            GpuChunkMesh {
                origin_buffer,
                origin,
                opaque,
                translucent,
            },
        );
    }

    pub fn render(&mut self, camera: &Camera) -> RenderStats {
        let mut stats = RenderStats::default();

        let acquire_started = Instant::now();
        let acquired = self.surface.get_current_texture();
        stats.surface_wait = acquire_started.elapsed();

        let frame = match acquired {
            wgpu::CurrentSurfaceTexture::Success(frame) => frame,
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,

            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                stats.outcome = FrameOutcome::Retry;
                return stats;
            }

            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                stats.outcome = FrameOutcome::Unavailable;
                return stats;
            }

            wgpu::CurrentSurfaceTexture::Validation => {
                panic!("Ошибка валидации GPU surface");
            }
        };

        let aspect = self.config.width as f32 / self.config.height as f32;
        let view_projection = camera.view_projection(aspect);
        let frustum = Frustum::from_view_projection(view_projection);
        let [r, g, b] = SKY_COLOR;
        let uniform = FrameUniform {
            view_proj: view_projection.to_cols_array_2d(),
            camera_position: camera.position.extend(1.0).to_array(),
            fog_color: [r, g, b, 1.0],
            fog_start: self.fog_range.0,
            fog_end: self.fog_range.1,
            _padding: [0.0; 2],
        };
        self.queue
            .write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&uniform));

        stats.total_chunks = self.chunk_meshes.len() as u32;
        let visible: Vec<&GpuChunkMesh> = self
            .chunk_meshes
            .values()
            .filter(|chunk| chunk.is_visible(&frustum))
            .collect();
        stats.visible_chunks = visible.len() as u32;

        // Полупрозрачные чанки рисуются от дальних к ближним, чтобы смешивание было корректным.
        let mut translucent: Vec<_> = visible
            .iter()
            .filter_map(|chunk| Some((*chunk, chunk.translucent.as_ref()?)))
            .collect();
        translucent.sort_by(|(a, _), (b, _)| {
            let distance = |chunk: &GpuChunkMesh| chunk.center().distance_squared(camera.position);
            distance(b).total_cmp(&distance(a))
        });

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let timer_slot = self.gpu_timer.as_ref().and_then(GpuTimer::begin_frame);
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame-encoder"),
            });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("world-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: r as f64,
                            g: g as f64,
                            b: b as f64,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth.view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: timer_slot
                    .zip(self.gpu_timer.as_ref())
                    .map(|(slot, timer)| timer.timestamp_writes(slot)),
                occlusion_query_set: None,
                multiview_mask: None,
            });

            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            pass.set_bind_group(1, &self.block_textures.bind_group, &[]);

            pass.set_pipeline(&self.pipelines.opaque);
            for chunk in &visible {
                if let Some(mesh) = &chunk.opaque {
                    mesh.draw(&mut pass, &chunk.origin_buffer);
                    stats.record(mesh);
                }
            }

            pass.set_pipeline(&self.pipelines.translucent);
            for (chunk, mesh) in translucent {
                mesh.draw(&mut pass, &chunk.origin_buffer);
                stats.record(mesh);
            }

            self.crosshair.draw(&mut pass);
        }

        let resolved = self
            .gpu_timer
            .as_ref()
            .map(|timer| timer.resolve_previous(&mut encoder, timer_slot))
            .unwrap_or_default();
        self.queue.submit([encoder.finish()]);
        if let Some(timer) = &self.gpu_timer {
            timer.map(&resolved);
        }
        stats.gpu_time = self
            .gpu_timer
            .as_ref()
            .and_then(|timer| timer.collect(&self.device));

        self.window.pre_present_notify();
        self.queue.present(frame);

        stats
    }
}

/// Раскладка данных кадра и пайплайны мира. Не зависят от окна, поэтому создаются и в тестах.
struct WorldPipelines {
    frame_layout: wgpu::BindGroupLayout,
    opaque: wgpu::RenderPipeline,
    translucent: wgpu::RenderPipeline,
}

impl WorldPipelines {
    fn new(
        device: &wgpu::Device,
        block_textures: &BlockTextures,
        color_format: wgpu::TextureFormat,
    ) -> Self {
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    // Пайплайн проверит, что структура `Frame` в шейдере не больше `FrameUniform`.
                    min_binding_size: wgpu::BufferSize::new(
                        std::mem::size_of::<FrameUniform>() as u64
                    ),
                },
                count: None,
            }],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("block-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("block-pipeline-layout"),
            bind_group_layouts: &[Some(&frame_layout), Some(&block_textures.bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = |pass| create_block_pipeline(device, &layout, &shader, color_format, pass);
        Self {
            opaque: pipeline(BlockPass::Opaque),
            translucent: pipeline(BlockPass::Translucent),
            frame_layout,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockPass {
    Opaque,
    Translucent,
}

fn create_block_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    color_format: wgpu::TextureFormat,
    pass: BlockPass,
) -> wgpu::RenderPipeline {
    let translucent = pass == BlockPass::Translucent;

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if translucent {
            "block-translucent-pipeline"
        } else {
            "block-opaque-pipeline"
        }),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(block_vertex_layout()), Some(chunk_instance_layout())],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: color_format,
                blend: translucent.then_some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            // Поверхность воды должна быть видна и снизу.
            cull_mode: (!translucent).then_some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            // Полупрозрачные грани не пишут глубину, чтобы не скрывать друг друга.
            depth_write_enabled: Some(!translucent),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GPU-устройство без окна; `None`, если подходящего адаптера нет (например, в CI без GPU).
    fn headless_device() -> Option<(wgpu::Device, wgpu::Queue)> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::default(),
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: true,
        }))
        .ok()?;
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()
    }

    /// Шейдеры компилируются только при запуске, поэтому их совместимость с раскладками вершин,
    /// uniform-структурой и привязками проверяется созданием всех пайплайнов на реальном устройстве.
    #[test]
    fn shaders_and_pipelines_pass_validation() {
        let Some((device, queue)) = headless_device() else {
            eprintln!("GPU недоступен — проверка пайплайнов пропущена");
            return;
        };
        let format = wgpu::TextureFormat::Bgra8UnormSrgb;

        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let block_textures = BlockTextures::new(&device, &queue);
        let _pipelines = WorldPipelines::new(&device, &block_textures, format);
        let crosshair = Crosshair::new(&device, format);
        crosshair.resize(&queue, 1280, 800, 2.0);
        let error = pollster::block_on(scope.pop());

        assert!(error.is_none(), "{error:?}");
    }
}
