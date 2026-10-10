use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use glam::{IVec3, Vec3};
use winit::{
    application::ApplicationHandler,
    event::{DeviceEvent, DeviceId, ElementState, KeyEvent, MouseButton, WindowEvent},
    event_loop::ActiveEventLoop,
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, Window, WindowId},
};

use crate::{
    fly_camera::FlyCamera,
    renderer::{Camera, RenderStats, Renderer},
    world::{
        World,
        block::BlockId,
        chunk::ChunkPos,
        generation::{self, TerrainGenerator},
        meshing::{self, ChunkNeighborhood},
        raycast::raycast,
    },
};

const WINDOW_TITLE: &str = "Voxel Engine";

/// Ограничение шага симуляции, чтобы после долгой паузы (перетаскивание окна, отладчик)
/// камера не улетала на большое расстояние за один кадр.
const MAX_FRAME_DT: f32 = 0.1;

/// Время кадра на перестройку мешей. Остаток очереди переходит на следующие кадры,
/// поэтому массовые изменения не вызывают фриз.
const REMESH_BUDGET: Duration = Duration::from_millis(4);

/// Дальность, на которой можно ломать и ставить блоки.
const REACH: f32 = 8.0;

/// Радиус мира в чанках. Пока мир фиксированного размера; заменится streaming на этапе 5.
const WORLD_RADIUS_CHUNKS: i32 = 10;

/// Блоки, выбираемые клавишами 1–9.
const PLACEABLE_BLOCKS: [BlockId; 9] = [
    BlockId::STONE,
    BlockId::DIRT,
    BlockId::GRASS,
    BlockId::SAND,
    BlockId::GRAVEL,
    BlockId::SNOW,
    BlockId::OAK_LOG,
    BlockId::OAK_LEAVES,
    BlockId::WATER,
];

pub struct App {
    seed: u64,
    state: Option<State>,
}

impl App {
    pub fn new(seed: u64) -> Self {
        Self { seed, state: None }
    }
}

struct State {
    window: Arc<Window>,
    renderer: Renderer,
    world: World,
    camera: Camera,
    fly_camera: FlyCamera,
    cursor_grabbed: bool,
    selected_block: BlockId,

    last_frame: Instant,
    frame_stats: FrameStats,
    frame_summary: Option<FrameSummary>,
    render_stats: RenderStats,
    /// Момент запуска, пока не построены меши всех чанков начального мира.
    initial_meshing: Option<Instant>,
}

#[derive(Clone, Copy)]
enum BlockEdit {
    Break,
    Place,
}

impl State {
    fn new(event_loop: &ActiveEventLoop, seed: u64) -> Self {
        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title(WINDOW_TITLE)
                        .with_inner_size(winit::dpi::LogicalSize::new(1280, 800)),
                )
                .expect("Не удалось создать окно"),
        );

        let renderer = pollster::block_on(Renderer::new(
            event_loop.owned_display_handle(),
            window.clone(),
        ));

        let started = Instant::now();
        let generator = TerrainGenerator::new(seed);
        let world = generation::generate_world(&generator, WORLD_RADIUS_CHUNKS);
        tracing::info!(
            seed,
            chunks = world.chunk_count(),
            elapsed = ?started.elapsed(),
            "Мир сгенерирован"
        );

        // Старт над центром мира, взгляд по диагонали вниз.
        let spawn = Vec3::new(
            0.5,
            generator.height(0, 0).max(generation::SEA_LEVEL) as f32 + 24.0,
            0.5,
        );
        let camera = Camera::looking_at(spawn, spawn + Vec3::new(1.0, -0.45, 1.0));

        Self {
            window,
            renderer,
            world,
            camera,
            fly_camera: FlyCamera::default(),
            cursor_grabbed: false,
            selected_block: PLACEABLE_BLOCKS[0],
            last_frame: Instant::now(),
            frame_stats: FrameStats::new(),
            frame_summary: None,
            render_stats: RenderStats::default(),
            initial_meshing: Some(started),
        }
    }

    fn set_cursor_grab(&mut self, grab: bool) {
        if grab == self.cursor_grabbed {
            return;
        }

        let result = if grab {
            // На macOS поддерживается только Locked; Confined — запасной вариант для других платформ.
            self.window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| self.window.set_cursor_grab(CursorGrabMode::Confined))
        } else {
            self.window.set_cursor_grab(CursorGrabMode::None)
        };

        if let Err(err) = result {
            tracing::warn!("Не удалось изменить захват курсора: {err}");
            return;
        }

        self.window.set_cursor_visible(!grab);
        self.cursor_grabbed = grab;
    }

    fn edit_block(&mut self, edit: BlockEdit) {
        let Some(hit) = raycast(
            &self.world,
            self.camera.position,
            self.camera.forward(),
            REACH,
        ) else {
            return;
        };

        match edit {
            BlockEdit::Break => self.world.set_block(hit.block, BlockId::AIR),
            BlockEdit::Place => {
                // Нулевая нормаль — камера внутри блока; ставить некуда.
                let target = hit.block + hit.normal;
                let camera_cell = self.camera.position.floor().as_ivec3();
                if hit.normal != IVec3::ZERO && target != camera_cell {
                    self.world.set_block(target, self.selected_block);
                }
            }
        }
    }

    fn select_block(&mut self, code: KeyCode) -> bool {
        let slot = match code {
            KeyCode::Digit1 => 0,
            KeyCode::Digit2 => 1,
            KeyCode::Digit3 => 2,
            KeyCode::Digit4 => 3,
            KeyCode::Digit5 => 4,
            KeyCode::Digit6 => 5,
            KeyCode::Digit7 => 6,
            KeyCode::Digit8 => 7,
            KeyCode::Digit9 => 8,
            _ => return false,
        };
        self.selected_block = PLACEABLE_BLOCKS[slot];
        self.update_title();
        true
    }

    /// Перестраивает меши изменённых чанков, начиная с ближайших к камере, в пределах бюджета.
    fn remesh_dirty_chunks(&mut self) {
        let started = Instant::now();
        let camera_chunk = ChunkPos::split(self.camera.position.floor().as_ivec3()).0;
        let dirty = self.world.dirty_chunks_by_distance(camera_chunk);

        if dirty.is_empty() {
            if let Some(start) = self.initial_meshing.take() {
                tracing::info!(elapsed = ?start.elapsed(), "Меши начального мира построены");
            }
            return;
        }

        for pos in dirty {
            if started.elapsed() >= REMESH_BUDGET {
                break;
            }

            let mesh = if self.world.chunk(pos).is_some() {
                meshing::build_chunk_mesh(&ChunkNeighborhood::gather(&self.world, pos))
            } else {
                meshing::ChunkMesh::default()
            };
            self.renderer.upload_chunk_mesh(pos, &mesh);
            self.world.mark_clean(pos);
        }
    }

    fn redraw(&mut self) {
        let now = Instant::now();
        let frame_time = now - self.last_frame;
        self.last_frame = now;

        self.fly_camera
            .update(&mut self.camera, frame_time.as_secs_f32().min(MAX_FRAME_DT));
        self.remesh_dirty_chunks();
        self.render_stats = self.renderer.render(&self.camera);

        if let Some(summary) = self.frame_stats.record(frame_time) {
            self.frame_summary = Some(summary);
            self.update_title();
        }
    }

    fn update_title(&self) {
        let mut title = String::from(WINDOW_TITLE);
        if let Some(FrameSummary {
            fps,
            average_ms,
            worst_ms,
        }) = self.frame_summary
        {
            title += &format!(" | {fps:.0} FPS | кадр {average_ms:.2} мс, макс. {worst_ms:.2} мс");
        }
        let RenderStats { chunks, triangles } = self.render_stats;
        title += &format!(
            " | чанков {chunks}, треуг. {:.1}k | блок: {}",
            triangles as f32 / 1000.0,
            self.selected_block.def().name
        );
        self.window.set_title(&title);
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }

        let state = State::new(event_loop, self.seed);
        state.window.request_redraw();
        self.state = Some(state);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(state) = self.state.as_mut() else {
            return;
        };

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),

            WindowEvent::Resized(size) => {
                state.renderer.resize(size.width, size.height);
            }

            WindowEvent::Focused(false) => {
                state.set_cursor_grab(false);
                state.fly_camera.reset();
            }

            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } => match (state.cursor_grabbed, button) {
                (false, MouseButton::Left) => state.set_cursor_grab(true),
                (true, MouseButton::Left) => state.edit_block(BlockEdit::Break),
                (true, MouseButton::Right) => state.edit_block(BlockEdit::Place),
                _ => {}
            },

            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        physical_key: PhysicalKey::Code(code),
                        state: key_state,
                        repeat,
                        ..
                    },
                ..
            } => {
                let pressed = key_state == ElementState::Pressed;
                if code == KeyCode::Escape {
                    if pressed {
                        state.set_cursor_grab(false);
                    }
                } else if !(pressed && !repeat && state.select_block(code)) {
                    state.fly_camera.process_key(code, pressed);
                }
            }

            WindowEvent::RedrawRequested => {
                state.redraw();
                state.window.request_redraw();
            }

            _ => {}
        }
    }

    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device_id: DeviceId,
        event: DeviceEvent,
    ) {
        let Some(state) = self.state.as_mut() else {
            return;
        };

        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event
            && state.cursor_grabbed
        {
            state.fly_camera.process_mouse(dx, dy);
        }
    }
}

#[derive(Clone, Copy)]
struct FrameSummary {
    fps: f64,
    average_ms: f64,
    worst_ms: f64,
}

/// Раз в секунду считает FPS, среднее и худшее время кадра.
struct FrameStats {
    period_start: Instant,
    frames: u32,
    total: Duration,
    worst: Duration,
}

impl FrameStats {
    const PERIOD: Duration = Duration::from_secs(1);

    fn new() -> Self {
        Self {
            period_start: Instant::now(),
            frames: 0,
            total: Duration::ZERO,
            worst: Duration::ZERO,
        }
    }

    fn record(&mut self, frame_time: Duration) -> Option<FrameSummary> {
        self.frames += 1;
        self.total += frame_time;
        self.worst = self.worst.max(frame_time);

        let elapsed = self.period_start.elapsed();
        if elapsed < Self::PERIOD {
            return None;
        }

        let summary = FrameSummary {
            fps: self.frames as f64 / elapsed.as_secs_f64(),
            average_ms: self.total.as_secs_f64() * 1000.0 / self.frames as f64,
            worst_ms: self.worst.as_secs_f64() * 1000.0,
        };
        *self = Self::new();
        Some(summary)
    }
}
