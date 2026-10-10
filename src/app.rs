use std::{
    path::PathBuf,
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
    input::InputState,
    renderer::{Camera, RenderStats, Renderer},
    simulation::player::Player,
    storage::{WorldMeta, WorldStorage},
    streaming::{
        ChunkStreamer, LightScheduler, MeshScheduler, WorldJobResult, WorldTasks, column_of,
        spawn_world_tasks,
    },
    world::{
        World,
        block::BlockId,
        chunk::{CHUNK_SIZE, ChunkPos},
        generation::{self, TerrainGenerator},
        raycast::raycast,
    },
};

const WINDOW_TITLE: &str = "Voxel Engine";

/// Ограничение шага симуляции, чтобы после долгой паузы (перетаскивание окна, отладчик)
/// игрок не улетал на большое расстояние за один кадр.
const MAX_FRAME_DT: f32 = 0.1;

/// Время кадра главного потока на отправку чанков в мешинг (копирование окрестностей).
/// Остаток очереди переходит на следующие кадры, поэтому массовые изменения не вызывают фриз.
const MESH_DISPATCH_BUDGET: Duration = Duration::from_millis(2);

/// Время кадра на отправку столбцов на пересчёт света (сбор ссылок на чанки — дёшево).
const LIGHT_DISPATCH_BUDGET: Duration = Duration::from_millis(1);

/// Время кадра на встраивание готовых столбцов и загрузку мешей на GPU.
const RESULTS_BUDGET: Duration = Duration::from_millis(3);

/// Радиус загрузки мира в столбцах чанков.
const VIEW_DISTANCE_CHUNKS: i32 = 12;

/// Как часто изменения мира и игрок записываются на диск, помимо выхода и выгрузки столбцов.
const AUTOSAVE_INTERVAL: Duration = Duration::from_secs(60);

/// Дальность, на которой можно ломать и ставить блоки.
const REACH: f32 = 8.0;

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

pub struct AppOptions {
    /// Каталог сохранения мира.
    pub world_dir: PathBuf,
    /// Seed для нового мира. У существующего мира seed берётся из его сохранения.
    pub seed: u64,
    /// Seed указан явно в командной строке.
    pub seed_explicit: bool,
}

pub struct App {
    options: AppOptions,
    state: Option<State>,
}

impl App {
    pub fn new(options: AppOptions) -> Self {
        Self {
            options,
            state: None,
        }
    }
}

struct State {
    window: Arc<Window>,
    renderer: Renderer,
    world: World,
    storage: Arc<WorldStorage>,
    seed: u64,
    streamer: ChunkStreamer,
    light_scheduler: LightScheduler,
    mesh_scheduler: MeshScheduler,
    tasks: WorldTasks,
    camera: Camera,
    player: Player,
    input: InputState,
    cursor_grabbed: bool,
    selected_block: BlockId,

    last_frame: Instant,
    last_autosave: Instant,
    frame_stats: FrameStats,
    frame_summary: Option<FrameSummary>,
    render_stats: RenderStats,
    /// Момент запуска, пока не загружена и не отрисована начальная область.
    initial_loading: Option<Instant>,
}

#[derive(Clone, Copy)]
enum BlockEdit {
    Break,
    Place,
}

impl State {
    fn new(event_loop: &ActiveEventLoop, options: &AppOptions) -> Self {
        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title(WINDOW_TITLE)
                        .with_inner_size(winit::dpi::LogicalSize::new(1280, 800)),
                )
                .expect("Не удалось создать окно"),
        );

        let mut renderer = pollster::block_on(Renderer::new(
            event_loop.owned_display_handle(),
            window.clone(),
        ));

        // Туман сгущается к краю отрисовываемой области: последний столбец радиуса не рисуется,
        // пока не загружены его соседи.
        let fog_end = ((VIEW_DISTANCE_CHUNKS - 1) * CHUNK_SIZE as i32) as f32;
        renderer.set_fog_range(fog_end * 0.65, fog_end);

        let storage = Arc::new(
            WorldStorage::open(&options.world_dir).unwrap_or_else(|err| {
                panic!(
                    "Не удалось открыть каталог мира {}: {err}",
                    options.world_dir.display()
                )
            }),
        );
        let meta = storage.load_meta().unwrap_or_else(|err| {
            tracing::error!("Метаданные мира повреждены, мир начнётся заново: {err}");
            None
        });

        let seed = match &meta {
            Some(meta) => {
                if options.seed_explicit && options.seed != meta.seed {
                    tracing::warn!(
                        saved = meta.seed,
                        requested = options.seed,
                        "У сохранённого мира свой seed, --seed игнорируется"
                    );
                }
                meta.seed
            }
            None => options.seed,
        };

        let generator = Arc::new(TerrainGenerator::new(seed));
        let tasks = spawn_world_tasks(generator.clone());
        tracing::info!(
            seed,
            world = %storage.root().display(),
            restored = meta.is_some(),
            view_distance = VIEW_DISTANCE_CHUNKS,
            worker_threads = tasks.thread_count(),
            "Мир открыт"
        );

        let (player, camera) = match &meta {
            Some(meta) => {
                let mut player = Player::new(meta.player_position);
                player.flying = meta.flying;
                let mut camera = Camera::looking_at(player.eye_position(), Vec3::ZERO);
                camera.yaw = meta.yaw;
                camera.pitch = meta.pitch;
                (player, camera)
            }
            None => {
                // Новый мир: игрок на поверхности (или воды) над началом координат.
                let spawn = Vec3::new(
                    0.5,
                    generator.height(0, 0).max(generation::SEA_LEVEL) as f32 + 1.0,
                    0.5,
                );
                let player = Player::new(spawn);
                let eye = player.eye_position();
                (
                    player,
                    Camera::looking_at(eye, eye + Vec3::new(1.0, -0.2, 1.0)),
                )
            }
        };

        Self {
            window,
            renderer,
            world: World::default(),
            streamer: ChunkStreamer::new(VIEW_DISTANCE_CHUNKS, storage.clone()),
            storage,
            seed,
            light_scheduler: LightScheduler::default(),
            mesh_scheduler: MeshScheduler::default(),
            tasks,
            camera,
            player,
            input: InputState::default(),
            cursor_grabbed: false,
            selected_block: PLACEABLE_BLOCKS[0],
            last_frame: Instant::now(),
            last_autosave: Instant::now(),
            frame_stats: FrameStats::new(),
            frame_summary: None,
            render_stats: RenderStats::default(),
            initial_loading: Some(Instant::now()),
        }
    }

    /// Записывает изменённые чанки и состояние игрока при выходе. Блокирует до окончания записи.
    fn save(&mut self) {
        let started = Instant::now();
        self.streamer.flush(&mut self.world);
        if self.save_meta() {
            tracing::info!(elapsed = ?started.elapsed(), "Мир сохранён");
        }
    }

    /// Периодическое сохранение: чанки пишутся в потоке ввода-вывода, кадр не ждёт.
    fn autosave(&mut self) {
        if self.last_autosave.elapsed() < AUTOSAVE_INTERVAL {
            return;
        }
        self.last_autosave = Instant::now();
        self.streamer.save_loaded(&self.world);
        self.save_meta();
    }

    fn save_meta(&self) -> bool {
        let meta = WorldMeta {
            seed: self.seed,
            player_position: self.player.position,
            yaw: self.camera.yaw,
            pitch: self.camera.pitch,
            flying: self.player.flying,
        };
        match self.storage.save_meta(&meta) {
            Ok(()) => true,
            Err(err) => {
                tracing::error!("Не удалось сохранить метаданные мира: {err}");
                false
            }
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
                let target_loaded = self
                    .streamer
                    .is_loaded(column_of(ChunkPos::split(target).0));
                if hit.normal != IVec3::ZERO
                    && target_loaded
                    && !self.player.intersects_block(target)
                {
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

    /// Шаг конвейера мира: заказать нужные столбцы, встроить готовые результаты рабочих потоков,
    /// отправить изменённые чанки на мешинг.
    fn update_world(&mut self) {
        self.streamer
            .update(&mut self.world, &self.tasks, self.camera.position);
        self.apply_task_results();

        self.light_scheduler.dispatch(
            &mut self.world,
            &self.streamer,
            &self.tasks,
            LIGHT_DISPATCH_BUDGET,
        );
        let removed = self.mesh_scheduler.dispatch(
            &mut self.world,
            &self.streamer,
            &self.tasks,
            MESH_DISPATCH_BUDGET,
        );
        for pos in removed {
            self.renderer.remove_chunk_mesh(pos);
        }

        let idle = self.streamer.pending_columns() == 0
            && self.light_scheduler.in_flight() == 0
            && self.mesh_scheduler.in_flight() == 0
            && self.world.light_dirty_count() == 0
            && self.world.dirty_count() == 0;
        if idle && let Some(start) = self.initial_loading.take() {
            tracing::info!(
                elapsed = ?start.elapsed(),
                columns = self.streamer.loaded_columns(),
                chunks = self.world.chunk_count(),
                "Начальная область загружена"
            );
        }
    }

    fn apply_task_results(&mut self) {
        let started = Instant::now();
        while started.elapsed() < RESULTS_BUDGET {
            let Some(result) = self.tasks.try_recv() else {
                break;
            };
            match result {
                WorldJobResult::Generated { column, chunks } => {
                    self.streamer.on_generated(&mut self.world, column, chunks);
                }
                WorldJobResult::Lit {
                    column,
                    revision,
                    light,
                } => {
                    if self.light_scheduler.accept(column, revision)
                        && self.streamer.is_loaded(column)
                    {
                        self.world.set_column_light(column, light);
                    }
                }
                WorldJobResult::Meshed {
                    pos,
                    revision,
                    mesh,
                } => {
                    if self.mesh_scheduler.accept(pos, revision) {
                        self.renderer.upload_chunk_mesh(pos, &mesh);
                    }
                }
            }
        }
    }

    fn redraw(&mut self) {
        let now = Instant::now();
        let frame_time = now - self.last_frame;
        self.last_frame = now;

        self.input.apply_mouse_look(&mut self.camera);
        // Пока столбец под игроком не загружен, мир под ним пуст — физику не запускаем.
        let ground_column = column_of(ChunkPos::split(self.player.position.floor().as_ivec3()).0);
        if self.streamer.is_loaded(ground_column) {
            let dt = frame_time.as_secs_f32().min(MAX_FRAME_DT);
            self.player
                .update(&self.world, &self.input.movement(), self.camera.yaw, dt);
        }
        self.camera.position = self.player.eye_position();
        self.update_world();
        self.autosave();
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
        let RenderStats {
            visible_chunks,
            total_chunks,
            triangles,
        } = self.render_stats;
        let pending = self.streamer.pending_columns();
        let loading = if pending > 0 {
            format!(", в очереди {pending}")
        } else {
            String::new()
        };
        title += &format!(
            " | чанков {visible_chunks}/{total_chunks}, треуг. {:.1}k | столбцов {}{loading} | {} | блок: {}",
            triangles as f32 / 1000.0,
            self.streamer.loaded_columns(),
            if self.player.flying {
                "полёт"
            } else {
                "ходьба"
            },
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

        let state = State::new(event_loop, &self.options);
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
                state.input.reset();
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
                    if code == KeyCode::KeyF && pressed && !repeat {
                        state.player.toggle_flying();
                        state.update_title();
                    }
                    state.input.process_key(code, pressed);
                }
            }

            WindowEvent::RedrawRequested => {
                state.redraw();
                state.window.request_redraw();
            }

            _ => {}
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(state) = self.state.as_mut() {
            state.save();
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
            state.input.process_mouse(dx, dy);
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
