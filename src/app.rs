use std::{
    path::PathBuf,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use glam::{IVec2, IVec3, Vec3};
use winit::{
    application::ApplicationHandler,
    event::{
        DeviceEvent, DeviceId, ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent,
    },
    event_loop::{ActiveEventLoop, ControlFlow},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, Window, WindowId},
};

use crate::{
    audio::{Ambience, Audio, Material, Sound},
    containers::{Container, Containers, has_container},
    frame_stats::{FrameStats, FrameSummary},
    gameplay::{self, GameMode, Gameplay},
    hud::{
        self, CraftingView, HudView, InventoryTarget, PauseAction, Screen, Station, StationView,
        WeatherChange, WeatherHud,
    },
    input::InputState,
    items::{ClickButton, Inventory, ItemKind, ItemStack, ToolKind},
    menu::{Menu, MenuRequest},
    mob_models::mob_boxes,
    renderer::{
        Atmosphere, Camera, DebugView, FrameOutcome, MAP_SIZE, ModelBox, ParticleInstance,
        RenderStats, Renderer, Sprite, TINT_MAP_SIZE, TINT_TEXEL,
    },
    settings::{SETTINGS_FILE, SettingChange, Settings},
    simulation::{
        entities::Entities,
        farming::{self, Farming},
        mobs::{MobContext, Mobs},
        particles::Particles,
        player::Player,
        sleep::{self, Sleep},
        time::WorldClock,
        vitals::{Exposure, MAX_AIR, Vitals},
        weather::{Sky, Weather},
    },
    storage::{WorldMeta, WorldStorage},
    streaming::{
        ChunkStreamer, LightScheduler, LodStreamer, MeshScheduler, WorldJob, WorldJobResult,
        WorldTasks, column_of, spawn_world_tasks,
    },
    weather_view::WeatherView,
    world::{
        MAX_CHUNK_Y, MIN_CHUNK_Y, WORLD_MAX_Y, WORLD_MIN_Y, World, WorldMemory,
        block::{BlockId, BlockShape, Facing},
        chunk::{CHUNK_SIZE, ChunkPos},
        fixtures,
        generation::{Precipitation, SEA_LEVEL, Soundscape, TerrainGenerator},
        lighting,
        map::{self, MapView},
        meshing::DECOR_RADIUS,
        noise::SplitMix64,
        raycast::{RayHit, ray_box, raycast},
    },
};

const WINDOW_TITLE: &str = "Voxel Engine";

/// Ограничение шага симуляции, чтобы после долгой паузы (перетаскивание окна, отладчик)
/// игрок не улетал на большое расстояние за один кадр.
const MAX_FRAME_DT: f32 = 0.1;
/// Как часто берётся биом под камерой для дымки.
const HAZE_SAMPLE_PERIOD: Duration = Duration::from_millis(500);

/// Время кадра главного потока на отправку чанков в мешинг (копирование окрестностей).
/// Остаток очереди переходит на следующие кадры, поэтому массовые изменения не вызывают фриз.
const MESH_DISPATCH_BUDGET: Duration = Duration::from_millis(2);

/// Время кадра на отправку столбцов на пересчёт света (сбор ссылок на чанки — дёшево).
const LIGHT_DISPATCH_BUDGET: Duration = Duration::from_millis(1);

/// Край нарисованных чанков в блоках от середины центрального столбца: дальше меши
/// последних столбцов могут ещё не появиться (меш строится при загруженных соседях).
fn chunk_edge(view_distance: i32) -> f32 {
    (view_distance as f32 - 1.75) * CHUNK_SIZE as f32
}

/// Край чанков и ширина полосы перед ним, где чанки растворяются в дальнем рельефе (блоки).
fn lod_blend(settings: &Settings) -> (f32, f32) {
    let edge = chunk_edge(settings.view_distance);
    let blend = (settings.lod_blend as f32 * CHUNK_SIZE as f32).min(edge - CHUNK_SIZE as f32);
    (edge, blend.max(0.0))
}

/// Два нажатия пробела быстрее этого — включение и выключение полёта.
const DOUBLE_TAP: Duration = Duration::from_millis(300);

const RESULTS_BUDGET: Duration = Duration::from_millis(3);

/// Как часто изменения мира и игрок записываются на диск, помимо выхода и выгрузки столбцов.
const AUTOSAVE_INTERVAL: Duration = Duration::from_secs(60);

/// Через сколько повторить кадр, если поверхность недоступна, а winit не сообщил о перекрытии окна.
const UNAVAILABLE_RETRY: Duration = Duration::from_millis(100);

/// Дальность, на которой можно ломать и ставить блоки.
const REACH: f32 = 6.0;

/// Промежуток между ударами по блоку при добыче, секунды.
const MINING_HIT_INTERVAL: f32 = 0.25;

/// С какой высоты падения слышно приземление, блоков: обычный прыжок — уже слышно.
const LANDING_SOUND_HEIGHT: f32 = 0.5;

/// Фон пещеры: толща над головой, с которой он начинается, и за сколько блоков нарастает…
const CAVE_ROOF_MIN: i32 = 6;
const CAVE_ROOF_FADE: f32 = 10.0;
/// …и небесный свет, ниже которого место считается закрытым (под кроной он почти полный).
const CAVE_SKY_LIGHT: f32 = 8.0;
/// Ветер на открытом месте: с какой высоты и за сколько блоков нарастает.
const WIND_ALTITUDE_MIN: i32 = 90;
const WIND_ALTITUDE_FADE: f32 = 60.0;
/// Прибой слышен не выше стольких блоков над уровнем моря.
const SHORE_HEIGHT: i32 = 16;

/// Сколько показывается название выбранного предмета над хотбаром (последняя секунда — затухание).
const SELECTION_LABEL_TIME: f32 = 2.0;

/// Какой мир открыть.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldLaunch {
    /// Каталог сохранения мира.
    pub dir: PathBuf,
    /// Seed для нового мира. У существующего мира seed берётся из его сохранения.
    pub seed: u64,
    /// Seed задан явно (командная строка, экран создания) — предупредить, если у мира другой.
    pub seed_explicit: bool,
    /// Начать (или продолжить мир) в творческом режиме.
    pub creative: bool,
}

pub struct AppOptions {
    /// Каталог со всеми мирами.
    pub saves_dir: PathBuf,
    /// Мир из командной строки (`--world`, `--seed`) — открывается сразу, без меню.
    pub world: Option<WorldLaunch>,
    /// `--vsync`, если указан: важнее значения из настроек.
    pub vsync: Option<bool>,
    /// `--log-frames`: раз в секунду писать в лог сводку кадров и разбивку CPU по фазам.
    pub log_frames: bool,
    /// `--exit-after`: выйти (с сохранением) через столько времени — для автоматических замеров.
    pub exit_after: Option<Duration>,
}

pub struct App {
    options: AppOptions,
    mode: Option<Mode>,
    started: Instant,
}

/// Главное меню или открытый мир; окно и рендерер переходят между ними в `Shell`.
enum Mode {
    Menu(Box<MenuMode>),
    Game(Box<State>),
}

impl App {
    pub fn new(options: AppOptions) -> Self {
        Self {
            options,
            mode: None,
            started: Instant::now(),
        }
    }

    /// Открывает мир: меню отдаёт окно и рендерер.
    fn enter_world(&mut self, launch: &WorldLaunch) {
        let Some(Mode::Menu(menu)) = self.mode.take() else {
            return;
        };
        let mut state = State::new(menu.shell, launch, self.options.log_frames);
        state.set_cursor_grab(true);
        state.window.request_redraw();
        self.mode = Some(Mode::Game(Box::new(state)));
    }

    /// Сохраняет мир, останавливает его потоки и возвращается в меню.
    fn leave_world(&mut self) {
        let Some(Mode::Game(mut state)) = self.mode.take() else {
            return;
        };
        state.save();
        state.set_cursor_grab(false);
        let shell = state.into_shell();
        let menu = MenuMode::new(shell, self.options.saves_dir.clone());
        menu.shell.window.request_redraw();
        self.mode = Some(Mode::Menu(Box::new(menu)));
    }
}

/// То, что живёт всё время работы игры — и в меню, и в мире.
struct Shell {
    window: Arc<Window>,
    renderer: Renderer,
    settings: Settings,
    audio: Audio,
    /// Положение курсора в физических пикселях окна.
    cursor_position: Option<(f64, f64)>,
    /// Окно полностью закрыто другими окнами или свёрнуто — кадры не рисуются.
    occluded: bool,
}

impl Shell {
    fn new(event_loop: &ActiveEventLoop, vsync: Option<bool>) -> Self {
        let mut settings = Settings::load(SETTINGS_FILE.as_ref());
        if let Some(vsync) = vsync {
            settings.vsync = vsync;
        }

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
            settings.vsync,
        ));
        renderer.set_ssao(settings.ssao);
        renderer.set_volumetric_clouds(settings.volumetric_clouds);
        renderer.set_color_grading(settings.color_grading);
        renderer.set_antialiasing(settings.antialiasing);
        renderer.apply_render_scale(&settings);

        Self {
            window,
            renderer,
            settings,
            audio: Audio::new(),
            cursor_position: None,
            occluded: false,
        }
    }
}

/// Главное меню поверх неба: камера медленно поворачивается, облака плывут.
struct MenuMode {
    shell: Shell,
    menu: Menu,
    camera: Camera,
    /// Часы неба: время суток стоит (предзакатное солнце), идёт только время анимаций.
    clock: WorldClock,
    opened: Instant,
    last_frame: Instant,
    retry_at: Option<Instant>,
}

impl MenuMode {
    fn new(mut shell: Shell, saves: PathBuf) -> Self {
        shell.renderer.clear_world();
        shell.renderer.set_crosshair_visible(false);
        shell.window.set_title(WINDOW_TITLE);
        let mut camera = Camera::looking_at(Vec3::new(0.0, 90.0, 0.0), Vec3::new(-1.0, 90.15, 0.3));
        camera.fov_y = (shell.settings.fov as f32).to_radians();
        Self {
            shell,
            menu: Menu::new(saves),
            camera,
            clock: WorldClock {
                seconds: crate::simulation::time::DAY_LENGTH * 0.43,
            },
            opened: Instant::now(),
            last_frame: Instant::now(),
            retry_at: None,
        }
    }

    fn ui_size(&self) -> (f32, f32) {
        self.shell.renderer.ui_begin().size()
    }

    fn window_event(&mut self, event: WindowEvent) -> MenuRequest {
        let request = match event {
            WindowEvent::CloseRequested => MenuRequest::Quit,
            WindowEvent::Resized(size) => {
                self.shell.renderer.resize(size.width, size.height);
                MenuRequest::None
            }
            WindowEvent::Occluded(occluded) => {
                self.shell.occluded = occluded;
                if !occluded {
                    self.last_frame = Instant::now();
                    self.shell.window.request_redraw();
                }
                MenuRequest::None
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.shell.cursor_position = Some((position.x, position.y));
                MenuRequest::None
            }
            WindowEvent::CursorLeft { .. } => {
                self.shell.cursor_position = None;
                MenuRequest::None
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let ui = self.shell.renderer.ui_begin();
                match self.shell.cursor_position {
                    Some((x, y)) => {
                        let point = ui.physical_to_ui(x, y);
                        if self.menu.is_button(ui.size(), &self.shell.settings, point) {
                            self.shell.audio.play(Sound::Click);
                        }
                        self.menu.click(ui.size(), &self.shell.settings, point)
                    }
                    None => MenuRequest::None,
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let steps = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y.signum() as i32,
                    MouseScrollDelta::PixelDelta(position) => -position.y.signum() as i32,
                };
                let size = self.ui_size();
                self.menu.scroll(size, steps);
                MenuRequest::None
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        physical_key: PhysicalKey::Code(code),
                        state: ElementState::Pressed,
                        text,
                        ..
                    },
                ..
            } => {
                let size = self.ui_size();
                self.menu.key(size, code, text.as_deref())
            }
            WindowEvent::RedrawRequested => {
                self.redraw();
                MenuRequest::None
            }
            _ => MenuRequest::None,
        };
        match request {
            MenuRequest::Setting(change) => {
                self.shell.settings.change(change);
                self.shell.settings.save(SETTINGS_FILE.as_ref());
                match change {
                    SettingChange::ToggleVsync => {
                        self.shell.renderer.set_vsync(self.shell.settings.vsync);
                    }
                    SettingChange::ToggleSsao => {
                        self.shell.renderer.set_ssao(self.shell.settings.ssao);
                    }
                    SettingChange::ToggleClouds => {
                        let volumetric = self.shell.settings.volumetric_clouds;
                        self.shell.renderer.set_volumetric_clouds(volumetric);
                    }
                    SettingChange::ToggleGrading => {
                        let grading = self.shell.settings.color_grading;
                        self.shell.renderer.set_color_grading(grading);
                    }
                    SettingChange::ToggleAntialiasing => {
                        let antialiasing = self.shell.settings.antialiasing;
                        self.shell.renderer.set_antialiasing(antialiasing);
                    }
                    SettingChange::RenderScale(_) => {
                        let settings = &self.shell.settings;
                        self.shell.renderer.apply_render_scale(settings);
                    }
                    SettingChange::Fov(_) => {
                        self.camera.fov_y = (self.shell.settings.fov as f32).to_radians();
                    }
                    _ => {}
                }
                MenuRequest::None
            }
            request => request,
        }
    }

    /// Кадры меню всегда идут по `RedrawRequested` — с частотой монитора, без холостого цикла.
    fn redraw(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().min(MAX_FRAME_DT);
        self.last_frame = now;
        self.retry_at = None;
        self.camera.yaw += dt * 0.02;

        let renderer = &mut self.shell.renderer;
        renderer.set_atmosphere(Atmosphere {
            sky_color: self.clock.sky_color(),
            daylight: self.clock.daylight(),
            time: self.clock.seconds + self.opened.elapsed().as_secs_f64(),
            sun_angle: self.clock.sun_angle(),
            underwater: false,
            haze_density: 1.0,
            held_light: 0,
            ..Atmosphere::default()
        });
        let mut ui = renderer.ui_begin();
        let mouse = self
            .shell
            .cursor_position
            .map(|(x, y)| ui.physical_to_ui(x, y));
        self.menu.draw(&mut ui, &self.shell.settings, mouse);
        renderer.set_ui(&ui);
        match renderer.render(&self.camera).outcome {
            FrameOutcome::Presented | FrameOutcome::Retry => {
                if !self.shell.occluded {
                    self.shell.window.request_redraw();
                }
            }
            FrameOutcome::Unavailable => {
                self.retry_at = Some(Instant::now() + UNAVAILABLE_RETRY);
            }
        }
    }
}

struct State {
    window: Arc<Window>,
    renderer: Renderer,
    world: World,
    /// Название мира (имя каталога) — для заголовка окна.
    name: String,
    storage: Arc<WorldStorage>,
    seed: u64,
    streamer: ChunkStreamer,
    light_scheduler: LightScheduler,
    lod: LodStreamer,
    /// Центр, для которого чанкам рядом уже заказан травяной декор.
    decor_center: Option<IVec2>,
    mesh_scheduler: MeshScheduler,
    tasks: WorldTasks,
    camera: Camera,
    player: Player,
    input: InputState,
    gameplay: Gameplay,
    clock: WorldClock,
    weather: Weather,
    /// Погода у игрока: осадки по биому, намокание, молнии, шум дождя.
    weather_view: WeatherView,
    vitals: Vitals,
    entities: Entities,
    particles: Particles,
    /// Сундуки и печи мира.
    containers: Containers,
    /// Сундук или печь, открытые в окне инвентаря.
    open_container: Option<IVec3>,
    mobs: Mobs,
    /// Влажность пашни и рост пшеницы.
    farming: Farming,
    /// Случайность для разлёта выпавших предметов.
    rng: SplitMix64,
    /// Точка возрождения мира.
    spawn: Vec3,
    /// Изголовье кровати, у которой возрождается игрок.
    bed: Option<IVec3>,
    /// Игрок лежит в кровати и засыпает.
    sleep: Option<Sleep>,
    /// Затемнение экрана после сна, гаснет со временем.
    wake_fade: f32,
    /// Непрозрачность красной вспышки после урона, гаснет со временем.
    damage_flash: f32,
    audio: Audio,
    /// Пройденное по земле расстояние с последнего шага — для звука шагов.
    stride: f32,
    /// Камера была под водой в прошлом кадре — для всплеска при погружении.
    was_underwater: bool,
    settings: Settings,
    screen: Screen,
    cursor_grabbed: bool,
    /// Положение курсора в физических пикселях окна.
    cursor_position: Option<(f64, f64)>,
    /// Блок под прицелом в этом кадре.
    target: Option<RayHit>,
    /// Левая кнопка удерживается — в выживании идёт добыча блока под прицелом.
    attack_held: bool,
    /// Добываемый блок и доля готовности (0–1).
    mining: Option<(IVec3, f32)>,
    selection_changed: Instant,
    /// Короткая подсказка над хотбаром (режим, скорость полёта, время) и когда она появилась.
    notice: Option<(String, Instant)>,
    /// Последнее нажатие пробела — двойное включает полёт в творческом режиме.
    last_jump_press: Option<Instant>,
    /// Время суток остановлено (творческий режим, G).
    time_frozen: bool,
    /// Плитки дальнего рельефа окрашены по уровню детализации (творческий режим, L).
    lod_highlight: bool,
    generator: Arc<TerrainGenerator>,
    /// Карта мира: масштаб, картинка на экране и её пиксели (для PNG), строящаяся картинка.
    map_scale: i32,
    map_shown: Option<(MapView, Vec<u8>)>,
    map_job: Option<(MapView, mpsc::Receiver<Vec<u8>>)>,

    /// С vsync кадры идут по `RedrawRequested` — на macOS его доставляет цикл отображения AppKit
    /// с частотой монитора. Без vsync кадры рисуются прямо из `about_to_wait`, иначе AppKit
    /// всё равно ограничил бы их частотой монитора.
    vsync: bool,
    /// Окно полностью закрыто другими окнами или свёрнуто — кадры не рисуются.
    occluded: bool,
    /// Отладочный оверлей со статистикой (переключается клавишей F3).
    overlay_visible: bool,
    /// Отладка: режим отображения (F5), каркас (F6), границы чанков (F7), пауза загрузки
    /// мира (F8) — смотреть отсечение и LOD со стороны.
    debug_view: DebugView,
    wireframe: bool,
    chunk_borders: bool,
    streaming_paused: bool,
    /// Когда повторить кадр, если поверхность была недоступна.
    retry_at: Option<Instant>,

    last_frame: Instant,
    last_autosave: Instant,
    frame_stats: FrameStats,
    frame_summary: Option<FrameSummary>,
    /// Память мира — обновляется вместе со сводкой кадров, раз в секунду.
    world_memory: WorldMemory,
    /// Время последнего обхода отсечения пещер.
    occlusion_time: Duration,
    /// Угол заказанной карты оттенков травы и листвы.
    foliage_tint: Option<IVec2>,
    /// Дымка биома: текущая (плавно догоняет цель), цель и когда брался биом.
    haze: ([f32; 3], f32),
    haze_target: ([f32; 3], f32),
    /// Звуковой фон биома под камерой; берётся вместе с дымкой.
    soundscape: Soundscape,
    haze_sampled: Instant,
    /// Северное сияние: плавно к `Biome::aurora` биома под камерой, как дымка.
    aurora: f32,
    aurora_target: f32,
    log_frames: bool,
    /// Время CPU по фазам кадра с последней сводки: симуляция, мир, интерфейс, отрисовка.
    phases: [Duration; 4],
    phase_frames: u32,
    render_stats: RenderStats,
    /// Момент запуска, пока не загружена и не отрисована начальная область.
    initial_loading: Option<Instant>,
}

/// Что сделать с циклом событий после обработки ввода.
enum Request {
    None,
    /// Сохранить мир и выйти в главное меню.
    ToMenu,
    /// Закрыть игру (мир сохраняется в `exiting`).
    Exit,
}

impl State {
    fn new(shell: Shell, launch: &WorldLaunch, log_frames: bool) -> Self {
        let Shell {
            window,
            mut renderer,
            settings,
            audio,
            cursor_position,
            occluded,
        } = shell;
        renderer.set_crosshair_visible(true);

        let storage = Arc::new(WorldStorage::open(&launch.dir).unwrap_or_else(|err| {
            panic!(
                "Не удалось открыть каталог мира {}: {err}",
                launch.dir.display()
            )
        }));
        let name = launch
            .dir
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        window.set_title(&format!("{WINDOW_TITLE} - {name}"));
        let containers =
            Containers::deserialize(&storage.load_containers().unwrap_or_else(|err| {
                tracing::error!("Не удалось прочитать сундуки и печи: {err}");
                String::new()
            }));
        let meta = storage.load_meta().unwrap_or_else(|err| {
            tracing::error!("Метаданные мира повреждены, мир начнётся заново: {err}");
            None
        });

        let seed = match &meta {
            Some(meta) => {
                if launch.seed_explicit && launch.seed != meta.seed {
                    tracing::warn!(
                        saved = meta.seed,
                        requested = launch.seed,
                        "У сохранённого мира свой seed, --seed игнорируется"
                    );
                }
                meta.seed
            }
            None => launch.seed,
        };
        let restored = meta.is_some();
        let mut mobs = Mobs::new(seed);
        mobs.load(&storage.load_mobs().unwrap_or_else(|err| {
            tracing::error!("Не удалось прочитать прирученных животных: {err}");
            String::new()
        }));

        let generator = Arc::new(TerrainGenerator::new(seed));
        let tasks = spawn_world_tasks(generator.clone());
        tracing::info!(
            seed,
            world = %storage.root().display(),
            restored,
            view_distance = settings.view_distance,
            worker_threads = tasks.thread_count(),
            "Мир открыт"
        );

        let clock = meta
            .as_ref()
            .map_or_else(WorldClock::default, |meta| WorldClock {
                seconds: meta.world_time,
            });
        let vitals = meta
            .as_ref()
            .map_or_else(Vitals::default, |meta| Vitals::new(meta.health, meta.food));
        let weather = meta
            .as_ref()
            .and_then(|meta| meta.weather.clone())
            .unwrap_or_else(|| Weather::new(seed));
        let saved_spawn = meta.as_ref().map(|meta| meta.spawn);
        let bed = meta.as_ref().and_then(|meta| meta.bed);
        let (player, mut camera, mut gameplay) = match meta {
            Some(meta) => {
                let mut player = Player::new(meta.player_position);
                let mode = if meta.creative {
                    GameMode::Creative
                } else {
                    GameMode::Survival
                };
                player.flying = meta.flying && mode == GameMode::Creative;
                let mut camera = Camera::looking_at(player.eye_position(), Vec3::ZERO);
                camera.yaw = meta.yaw;
                camera.pitch = meta.pitch;
                (player, camera, Gameplay::new(mode, meta.inventory))
            }
            None => {
                // Новый мир: игрок на ближайшей к началу координат суше.
                let spawn = generator.spawn_point().as_vec3() + Vec3::new(0.5, 0.0, 0.5);
                let player = Player::new(spawn);
                let eye = player.eye_position();
                (
                    player,
                    Camera::looking_at(eye, eye + Vec3::new(1.0, -0.2, 1.0)),
                    Gameplay::new(GameMode::Survival, Inventory::default()),
                )
            }
        };
        if launch.creative {
            gameplay.mode = GameMode::Creative;
        }
        camera.fov_y = (settings.fov as f32).to_radians();
        let spawn = saved_spawn.unwrap_or(player.position);

        let mut input = InputState::default();
        input.sensitivity = settings.sensitivity;

        let mut state = Self {
            window,
            renderer,
            world: World::default(),
            name,
            streamer: ChunkStreamer::new(settings.view_distance, storage.clone()),
            storage,
            seed,
            light_scheduler: LightScheduler::default(),
            lod: LodStreamer::new(),
            decor_center: None,
            mesh_scheduler: MeshScheduler::default(),
            tasks,
            camera,
            player,
            input,
            gameplay,
            clock,
            weather,
            weather_view: WeatherView::new(seed),
            vitals,
            entities: Entities::default(),
            particles: Particles::new(seed),
            containers,
            open_container: None,
            mobs,
            farming: Farming::new(seed),
            rng: SplitMix64(seed),
            spawn,
            bed,
            sleep: None,
            wake_fade: 0.0,
            damage_flash: 0.0,
            audio,
            stride: 0.0,
            was_underwater: false,
            vsync: settings.vsync,
            settings,
            screen: Screen::Playing,
            cursor_grabbed: false,
            cursor_position,
            target: None,
            attack_held: false,
            mining: None,
            selection_changed: Instant::now(),
            notice: None,
            last_jump_press: None,
            time_frozen: false,
            lod_highlight: false,
            generator: generator.clone(),
            map_scale: 4,
            map_shown: None,
            map_job: None,
            occluded,
            overlay_visible: false,
            debug_view: DebugView::Normal,
            wireframe: false,
            chunk_borders: false,
            streaming_paused: false,
            retry_at: None,
            last_frame: Instant::now(),
            last_autosave: Instant::now(),
            frame_stats: FrameStats::new(),
            frame_summary: None,
            world_memory: WorldMemory::default(),
            occlusion_time: Duration::ZERO,
            foliage_tint: None,
            haze: ([1.0; 3], 1.0),
            haze_target: ([1.0; 3], 1.0),
            soundscape: Soundscape::Meadow,
            haze_sampled: Instant::now(),
            aurora: 0.0,
            aurora_target: 0.0,
            log_frames,
            phases: [Duration::ZERO; 4],
            phase_frames: 0,
            render_stats: RenderStats::default(),
            initial_loading: Some(Instant::now()),
        };
        state.apply_view_distance();
        // Новый мир сразу получает метаданные: в списке миров виден его seed и режим.
        if !restored {
            state.save_meta();
        }
        state
    }

    /// Окно, рендерер и настройки возвращаются в меню; мир, его потоки и задачи закрываются.
    fn into_shell(self) -> Shell {
        let State {
            window,
            renderer,
            settings,
            mut audio,
            cursor_position,
            occluded,
            ..
        } = self;
        audio.stop_world_loops();
        Shell {
            window,
            renderer,
            settings,
            audio,
            cursor_position,
            occluded,
        }
    }

    fn apply_view_distance(&mut self) {
        let view_distance = self.settings.view_distance;
        self.streamer.set_view_distance(view_distance);
        self.renderer.set_view_distance(view_distance);
        self.apply_lod();
    }

    /// Дальний рельеф по настройкам: кольца уровней, полоса перехода от чанков и туман.
    fn apply_lod(&mut self) {
        let (edge, blend) = lod_blend(&self.settings);
        let rings = self.settings.lod_rings();
        // Плитки нужны с начала полосы перехода (с запасом в полчанка).
        let inner = (edge - blend - CHUNK_SIZE as f32 / 2.0).max(0.0);
        self.lod.configure(inner, rings);
        // Туман прячет край дальнего рельефа, если он есть, иначе — край чанков. С LOD он
        // начинается с четверти пути — ближний километр чистый, дальние хребты тонут в дымке.
        let (fog_start, fog_end) = match rings {
            Some(rings) => {
                let end = (rings.horizon * CHUNK_SIZE as i32) as f32 * 0.95;
                (end * 0.25, end)
            }
            None => (edge * 0.6, edge + CHUNK_SIZE as f32 / 2.0),
        };
        self.renderer.set_fog_range(fog_start, fog_end);
        self.camera.z_far = fog_end * 1.5;
    }

    /// Записывает изменённые чанки и состояние игрока при выходе. Блокирует до окончания записи.
    fn save(&mut self) {
        let started = Instant::now();
        self.gameplay.close_inventory();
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
            creative: self.gameplay.is_creative(),
            inventory: self.gameplay.inventory.clone(),
            world_time: self.clock.seconds,
            health: self.vitals.health,
            food: self.vitals.food,
            spawn: self.spawn,
            bed: self.bed,
            weather: Some(self.weather.clone()),
        };
        if let Err(err) = self.storage.save_containers(&self.containers.serialize()) {
            tracing::error!("Не удалось сохранить сундуки и печи: {err}");
        }
        if let Err(err) = self.storage.save_mobs(&self.mobs.serialize()) {
            tracing::error!("Не удалось сохранить прирученных животных: {err}");
        }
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

    /// Переключение экрана: в игре курсор захвачен, в окнах — свободен, движение сбрасывается.
    fn set_screen(&mut self, screen: Screen) {
        if self.screen == Screen::Inventory && screen != Screen::Inventory {
            self.gameplay.close_inventory();
            self.open_container = None;
            self.audio.play(Sound::InventoryClose);
        }
        if screen == Screen::Inventory && self.screen != Screen::Inventory {
            self.audio.play(Sound::InventoryOpen);
        }
        self.screen = screen;
        self.input.reset();
        self.attack_held = false;
        self.mining = None;
        self.set_cursor_grab(screen == Screen::Playing);
    }

    fn break_block(&mut self) {
        let Some(hit) = self.target.as_ref() else {
            return;
        };
        let block = self.world.block(hit.block);
        if block == BlockId::BEDROCK && !self.gameplay.is_creative() {
            return;
        }
        let pos = hit.block;
        let held = self
            .gameplay
            .inventory
            .selected_stack()
            .map(|stack| stack.item);
        // Кровать и дверь ломаются целиком, добыча — одна.
        let other = sleep::bed_at(&self.world, pos)
            .map(|(head, foot, _)| if head == pos { foot } else { head })
            .or_else(|| {
                fixtures::door_at(&self.world, pos).map(|door| {
                    if door.lower == pos {
                        door.upper()
                    } else {
                        door.lower
                    }
                })
            });
        self.world.set_block(pos, BlockId::AIR);
        self.particles.break_block(pos, block);
        if let Some(other) = other {
            self.particles.break_block(other, self.world.block(other));
            self.world.set_block(other, BlockId::AIR);
        }
        for stack in self.gameplay.on_block_broken(block, pos) {
            self.drop_item(pos.as_vec3() + Vec3::splat(0.5), stack, Vec3::Y * 3.0);
        }
        // Лестницы на боках и дверь сверху без опоры ломаются с добычей.
        for cell in [Some(pos), other].into_iter().flatten() {
            for attached in fixtures::supported_by(&self.world, cell) {
                self.break_unsupported(attached);
            }
        }
        // Растение, пшеница или факел без опоры снизу ломаются вместе с ней.
        let above = pos + IVec3::Y;
        let plant = self.world.block(above);
        if plant.def().shape == BlockShape::Cross {
            self.world.set_block(above, BlockId::AIR);
            self.particles.break_block(above, plant);
            for stack in self.gameplay.on_block_broken(plant, above) {
                self.drop_item(above.as_vec3() + Vec3::splat(0.5), stack, Vec3::Y * 2.0);
            }
        }
        for stack in self.containers.remove(pos) {
            self.drop_item(pos.as_vec3() + Vec3::splat(0.5), stack, Vec3::Y * 3.0);
        }
        if let Some(material) = Material::of(block) {
            self.audio.play(Sound::Break(material));
        }
        self.wear_held(gameplay::block_wear(block, held));
    }

    /// Блок, потерявший опору, ломается с добычей; дверь — целиком.
    fn break_unsupported(&mut self, cell: IVec3) {
        let block = self.world.block(cell);
        if let Some(door) = fixtures::door_at(&self.world, cell) {
            let upper = door.upper();
            self.particles.break_block(upper, self.world.block(upper));
            self.world.set_block(upper, BlockId::AIR);
        }
        self.world.set_block(cell, BlockId::AIR);
        self.particles.break_block(cell, block);
        for stack in self.gameplay.on_block_broken(block, cell) {
            self.drop_item(cell.as_vec3() + Vec3::splat(0.5), stack, Vec3::Y * 2.0);
        }
    }

    /// Износ инструмента в руке; сломанный исчезает со звуком.
    fn wear_held(&mut self, amount: u16) {
        if self.gameplay.wear_held(amount) {
            self.audio.play(Sound::ToolBreak);
            self.selection_changed = Instant::now();
        }
    }

    /// Что открыто в верхней части окна инвентаря.
    fn station(&self) -> Option<Station> {
        self.station_view().map(|view| view.station())
    }

    fn station_view(&self) -> Option<StationView> {
        if let Some(container) = self.open_container.and_then(|pos| self.containers.get(pos)) {
            return Some(match container {
                Container::Chest(slots) => StationView::Chest(**slots),
                Container::Furnace(furnace) => StationView::Furnace {
                    slots: furnace.slots,
                    burn: if furnace.burn_total > 0.0 {
                        furnace.burn_left / furnace.burn_total
                    } else {
                        0.0
                    },
                    progress: furnace.progress,
                },
            });
        }
        (!self.gameplay.is_creative()).then(|| {
            StationView::Crafting(CraftingView {
                size: self.gameplay.craft_size,
                grid: self.gameplay.craft_grid,
                output: self.gameplay.craft_result(),
            })
        })
    }

    /// Печи горят и в паузе инвентаря; при смене огня блок меняется на горящий или потухший.
    fn update_containers(&mut self, dt: f32) {
        for (pos, lit) in self.containers.tick(dt) {
            let block = self.world.block(pos);
            if block == BlockId::FURNACE || block == BlockId::FURNACE_LIT {
                let next = if lit {
                    BlockId::FURNACE_LIT
                } else {
                    BlockId::FURNACE
                };
                self.world.set_block(pos, next);
            }
        }
    }

    /// Покормить пшеницей животное под прицелом, если оно ближе блока. `true` — съело.
    fn feed_mob(&mut self) -> bool {
        let Some(item) = self
            .gameplay
            .inventory
            .selected_stack()
            .map(|stack| stack.item)
        else {
            return false;
        };
        let (origin, direction) = (self.camera.position, self.camera.forward());
        let Some((index, distance)) = self.mobs.raycast(origin, direction, REACH) else {
            return false;
        };
        let block_distance = self.target.as_ref().and_then(|hit| {
            ray_box(
                origin,
                direction,
                hit.block.as_vec3(),
                hit.block.as_vec3() + Vec3::ONE,
            )
        });
        if block_distance.is_some_and(|block| block < distance) || !self.mobs.feed(index, item) {
            return false;
        }
        self.gameplay.consume_placed();
        self.audio.play(Sound::Eat);
        let mob = &self.mobs.list[index];
        self.particles
            .hearts(mob.position + Vec3::Y * mob.size().1, 4);
        true
    }

    /// Правая кнопка: животное ест пшеницу, дверь открывается или закрывается, кровать —
    /// сон, сундук и печь открываются, верстак открывает крафт 3×3, еда съедается (если
    /// голоден), иначе ставится блок.
    fn use_item(&mut self) {
        if self.feed_mob() {
            return;
        }
        if let Some(hit) = &self.target
            && let Some(door) = fixtures::door_at(&self.world, hit.block)
        {
            fixtures::toggle_door(&mut self.world, door);
            self.audio.play(Sound::Hit(Material::Wood));
            return;
        }
        let targeted = self.target.as_ref().map(|hit| self.world.block(hit.block));
        if let Some(hit) = &self.target
            && let Some((head, _, facing)) = sleep::bed_at(&self.world, hit.block)
        {
            self.use_bed(head, facing);
            return;
        }
        if let (Some(hit), Some(block)) = (&self.target, targeted)
            && has_container(block)
        {
            let pos = hit.block;
            self.containers.open(pos, block);
            self.set_screen(Screen::Inventory);
            self.open_container = Some(pos);
            return;
        }
        if targeted == Some(BlockId::CRAFTING_TABLE) && !self.gameplay.is_creative() {
            self.set_screen(Screen::Inventory);
            self.gameplay.open_crafting(3);
            return;
        }
        let held = self
            .gameplay
            .inventory
            .selected_stack()
            .map(|stack| stack.item);
        let aimed = self.target.as_ref().map(|hit| (hit.block, hit.normal));
        match (held.map(|item| item.def().kind), aimed) {
            // Мотыга вспахивает землю (не снизу), семена сажаются на верх пашни.
            (Some(ItemKind::Tool(ToolKind::Hoe, _)), Some((pos, normal))) => {
                if normal != IVec3::NEG_Y && farming::till(&mut self.world, pos) {
                    self.audio.play(Sound::Place(Material::Earth));
                    self.wear_held(1);
                }
                return;
            }
            (Some(ItemKind::Seed(crop)), Some((pos, normal))) => {
                if normal == IVec3::Y && farming::plant(&mut self.world, pos, crop) {
                    self.gameplay.consume_placed();
                    self.audio.play(Sound::Place(Material::Plant));
                }
                return;
            }
            _ => {}
        }
        if let Some(stack) = self.gameplay.inventory.selected_stack()
            && let ItemKind::Food(nourishment) = stack.item.def().kind
        {
            if !self.gameplay.is_creative() && self.vitals.is_hungry() {
                self.gameplay.inventory.take_selected();
                self.vitals.eat(nourishment);
                self.audio.play(Sound::Eat);
            }
            return;
        }
        self.place_block();
    }

    /// Кровать — точка возрождения; ночью или в грозу, если рядом нет монстров, —
    /// сон до утра.
    fn use_bed(&mut self, head: IVec3, facing: Facing) {
        let new_spawn = self.bed != Some(head);
        self.bed = Some(head);
        if !self.clock.is_night() && self.weather.thunder() <= 0.0 {
            self.notify(if new_spawn {
                "Точка возрождения установлена. Спать можно только ночью"
            } else {
                "Спать можно только ночью или в грозу"
            });
            return;
        }
        let monsters = self
            .mobs
            .list
            .iter()
            .filter(|mob| !mob.kind.is_passive())
            .map(|mob| mob.position);
        if !self.gameplay.is_creative() && sleep::monsters_near(head, monsters) {
            self.notify("Рядом монстры — уснуть не получится");
            return;
        }
        if new_spawn {
            self.notify("Точка возрождения установлена");
        }
        self.sleep = Some(Sleep::new(head, facing));
        self.player.velocity = Vec3::ZERO;
        self.attack_held = false;
        self.mining = None;
    }

    /// Встать с кровати: после сна — утро и ясная погода, иначе просто подъём.
    fn wake_up(&mut self, slept: bool) {
        let Some(sleep) = self.sleep.take() else {
            return;
        };
        if slept {
            let night_start = self.clock.seconds;
            self.clock.sleep_until_morning();
            // Пшеница растёт и пока игрок спит.
            let slept_for = (self.clock.seconds - night_start) as f32;
            self.farming
                .catch_up(&mut self.world, &[sleep.head], slept_for);
            if self.weather.rain() > 0.0 {
                self.weather.set(Sky::Clear);
            }
        }
        self.wake_fade = sleep.fade();
        if sleep::bed_at(&self.world, sleep.head).is_some() {
            self.player
                .teleport(sleep::bed_exit(&self.world, sleep.head, sleep.facing));
        }
    }

    /// Кровать ставится изножьем в `foot`, изголовьем от игрока.
    fn place_bed(&mut self, foot: IVec3) {
        let forward = self.camera.forward();
        let facing = Facing::from_direction(forward.x, forward.z);
        let head = foot + sleep::step(facing);
        let loaded = [foot, head]
            .into_iter()
            .all(|cell| self.streamer.is_loaded(column_of(ChunkPos::split(cell).0)));
        let blocks_player =
            self.player.intersects_block(foot) || self.player.intersects_block(head);
        if !loaded || blocks_player || !sleep::can_place_bed(&self.world, foot, facing) {
            self.notify("Для кровати нужно два свободных блока на твёрдом полу");
            return;
        }
        sleep::place_bed(&mut self.world, foot, facing);
        self.gameplay.consume_placed();
        if let Some(material) = Material::of(BlockId::BED) {
            self.audio.play(Sound::Place(material));
        }
    }

    /// Дверь ставится нижней половиной в `lower`, закрытой к игроку.
    fn place_door(&mut self, lower: IVec3) {
        let forward = self.camera.forward();
        let facing = Facing::from_direction(forward.x, forward.z);
        let upper = lower + IVec3::Y;
        let loaded = [lower, upper]
            .into_iter()
            .all(|cell| self.streamer.is_loaded(column_of(ChunkPos::split(cell).0)));
        let blocks_player =
            self.player.intersects_block(lower) || self.player.intersects_block(upper);
        if !loaded || blocks_player || !fixtures::can_place_door(&self.world, lower) {
            self.notify("Для двери нужно два свободных блока на твёрдом полу");
            return;
        }
        fixtures::place_door(&mut self.world, lower, facing);
        self.gameplay.consume_placed();
        self.audio.play(Sound::Place(Material::Wood));
    }

    /// Лестница ставится на бок стены `wall`, в клетку `cell` перед ним.
    fn place_ladder(&mut self, wall: IVec3, cell: IVec3) {
        let loaded = self.streamer.is_loaded(column_of(ChunkPos::split(cell).0));
        let Some(ladder) = fixtures::ladder_for(&self.world, wall, cell).filter(|_| loaded) else {
            self.notify("Лестницу ставят на бок сплошного блока");
            return;
        };
        self.world.set_block(cell, ladder);
        self.gameplay.consume_placed();
        self.audio.play(Sound::Place(Material::Wood));
    }

    fn place_block(&mut self) {
        let Some(hit) = self.target.as_ref() else {
            return;
        };
        let Some(block) = self.gameplay.block_to_place() else {
            return;
        };
        // Нулевая нормаль — камера внутри блока; ставить некуда.
        if hit.normal != IVec3::ZERO {
            let (wall, cell) = (hit.block, hit.block + hit.normal);
            match block.def().shape {
                BlockShape::Bed { .. } => return self.place_bed(cell),
                BlockShape::Door { .. } => return self.place_door(cell),
                BlockShape::Ladder { .. } => return self.place_ladder(wall, cell),
                _ => {}
            }
        } else if block.base() != block {
            return;
        }
        // Полублок на верх такого же полублока — вместе целый блок.
        let (target, block) = match block.slab_full() {
            Some(full) if hit.normal == IVec3::Y && self.world.block(hit.block) == block => {
                (hit.block, full)
            }
            // Нулевая нормаль — камера внутри блока; ставить некуда.
            _ => (hit.block + hit.normal, block),
        };
        let target_loaded = self
            .streamer
            .is_loaded(column_of(ChunkPos::split(target).0));
        let blocks_player = block.is_solid() && self.player.intersects_block(target);
        if hit.normal != IVec3::ZERO && target_loaded && !blocks_player {
            self.world.set_block(target, block);
            self.gameplay.consume_placed();
            if let Some(material) = Material::of(block) {
                self.audio.play(Sound::Place(material));
            }
        }
    }

    fn pick_block(&mut self) {
        if let Some(hit) = self.target.as_ref() {
            let block = self.world.block(hit.block);
            self.gameplay.pick_block(block);
            self.selection_changed = Instant::now();
        }
    }

    fn select_slot(&mut self, code: KeyCode) -> bool {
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
        if self.gameplay.inventory.selected != slot {
            self.audio.play(Sound::SlotSwitch);
        }
        self.gameplay.inventory.selected = slot;
        self.selection_changed = Instant::now();
        true
    }

    /// Курсор в пикселях интерфейса.
    fn ui_cursor(&self) -> Option<(f32, f32)> {
        let ui = self.renderer.ui_begin();
        self.cursor_position.map(|(x, y)| ui.physical_to_ui(x, y))
    }

    fn on_mouse_button(&mut self, button: MouseButton) -> Request {
        match self.screen {
            Screen::Playing => {
                if !self.cursor_grabbed {
                    self.set_cursor_grab(true);
                    return Request::None;
                }
                match button {
                    MouseButton::Left if self.attack_mob() => {}
                    MouseButton::Left if self.gameplay.is_creative() => self.break_block(),
                    MouseButton::Left => self.attack_held = true,
                    MouseButton::Right => self.use_item(),
                    MouseButton::Middle => self.pick_block(),
                    _ => {}
                }
            }
            Screen::Inventory => {
                let Some(point) = self.ui_cursor() else {
                    return Request::None;
                };
                let button = match button {
                    MouseButton::Left => ClickButton::Primary,
                    MouseButton::Right => ClickButton::Secondary,
                    _ => return Request::None,
                };
                let size = self.renderer.ui_begin().size();
                let target = hud::inventory_target(size, self.station(), point);
                match (target, self.open_container) {
                    (InventoryTarget::Outside, _) if self.gameplay.cursor_stack.is_none() => {
                        self.set_screen(Screen::Playing);
                    }
                    (InventoryTarget::Container(slot), Some(pos)) => {
                        self.containers
                            .click(pos, slot, &mut self.gameplay.cursor_stack, button);
                    }
                    _ => self.gameplay.inventory_click(target, button),
                }
            }
            Screen::Dead => {
                let Some(point) = self.ui_cursor() else {
                    return Request::None;
                };
                let size = self.renderer.ui_begin().size();
                if button == MouseButton::Left && hud::respawn_clicked(size, point) {
                    self.audio.play(Sound::Click);
                    self.respawn();
                }
            }
            Screen::Map => {
                if button == MouseButton::Left
                    && let Some(point) = self.ui_cursor()
                {
                    self.teleport_on_map(point);
                }
            }
            Screen::Paused => {
                if button != MouseButton::Left {
                    return Request::None;
                }
                let Some(point) = self.ui_cursor() else {
                    return Request::None;
                };
                let size = self.renderer.ui_begin().size();
                let creative = self.gameplay.is_creative();
                let weather = self.weather_hud();
                if let Some(action) =
                    hud::pause_action(size, &self.settings, creative, weather.as_ref(), point)
                {
                    self.audio.play(Sound::Click);
                    return self.apply_pause_action(action);
                }
            }
        }
        Request::None
    }

    fn apply_pause_action(&mut self, action: PauseAction) -> Request {
        match action {
            PauseAction::Resume => self.set_screen(Screen::Playing),
            PauseAction::ToMenu => return Request::ToMenu,
            PauseAction::ToggleMode => self.toggle_mode(),
            PauseAction::Weather(change) => self.change_weather(change),
            PauseAction::Setting(change) => {
                self.settings.change(change);
                self.settings.save(SETTINGS_FILE.as_ref());
                match change {
                    SettingChange::ViewDistance(_) => self.apply_view_distance(),
                    SettingChange::LodHorizon(_)
                    | SettingChange::LodDetail(_)
                    | SettingChange::LodBlend(_) => self.apply_lod(),
                    SettingChange::Fov(_) => {
                        self.camera.fov_y = (self.settings.fov as f32).to_radians();
                    }
                    SettingChange::Sensitivity(_) => {
                        self.input.sensitivity = self.settings.sensitivity;
                    }
                    SettingChange::ToggleSsao => self.renderer.set_ssao(self.settings.ssao),
                    SettingChange::ToggleClouds => {
                        self.renderer
                            .set_volumetric_clouds(self.settings.volumetric_clouds);
                    }
                    SettingChange::ToggleGrading => {
                        self.renderer.set_color_grading(self.settings.color_grading);
                    }
                    SettingChange::ToggleAntialiasing => {
                        self.renderer.set_antialiasing(self.settings.antialiasing);
                    }
                    SettingChange::RenderScale(_) => {
                        self.renderer.apply_render_scale(&self.settings);
                    }
                    SettingChange::ToggleVsync => {
                        self.vsync = self.settings.vsync;
                        self.renderer.set_vsync(self.vsync);
                        self.window.request_redraw();
                    }
                }
            }
        }
        Request::None
    }

    /// Погода для меню паузы — только в творческом режиме.
    fn weather_hud(&self) -> Option<WeatherHud> {
        self.gameplay.is_creative().then(|| WeatherHud {
            sky: self.weather.sky.name(),
            strength: (self.weather.strength * 100.0).round() as u32,
            locked: self.weather.locked,
            minutes: (self.weather.remaining / 60.0).round().max(0.0) as u32,
            precipitation: match self.weather_view.precipitation_override {
                None => "по биому",
                Some(Precipitation::Rain) => "дождь",
                Some(Precipitation::Snow) => "снег",
                Some(Precipitation::None) => "нет",
            },
        })
    }

    fn change_weather(&mut self, change: WeatherChange) {
        match change {
            WeatherChange::Sky(step) => {
                self.weather.cycle_by(step);
            }
            WeatherChange::Strength(step) => self.weather.adjust_strength(step),
            WeatherChange::Duration(step) => self.weather.adjust_remaining(step),
            WeatherChange::ToggleLock => self.weather.locked = !self.weather.locked,
            WeatherChange::Precipitation(step) => self.weather_view.cycle_precipitation(step),
            WeatherChange::Strike => self.weather.request_strike(),
        }
    }

    fn toggle_mode(&mut self) {
        self.gameplay.mode = match self.gameplay.mode {
            GameMode::Survival => GameMode::Creative,
            GameMode::Creative => {
                self.player.flying = false;
                self.player.noclip = false;
                GameMode::Survival
            }
        };
        let name = match self.gameplay.mode {
            GameMode::Survival => "Режим: выживание",
            GameMode::Creative => "Режим: творческий",
        };
        self.notify(name);
    }

    fn notify(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), Instant::now()));
    }

    /// Клавиши творческого режима для тестов: полёт, сквозь стены, время, телепорт.
    fn creative_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Space => {
                let now = Instant::now();
                let double = self
                    .last_jump_press
                    .is_some_and(|last| now - last < DOUBLE_TAP);
                self.last_jump_press = (!double).then_some(now);
                if double {
                    self.player.toggle_flying();
                    let text = if self.player.flying {
                        "Полёт"
                    } else {
                        "Ходьба"
                    };
                    self.notify(text);
                }
            }
            KeyCode::KeyN => {
                if !self.player.flying {
                    self.player.toggle_flying();
                }
                self.player.noclip = !self.player.noclip;
                let text = if self.player.noclip {
                    "Сквозь стены: вкл"
                } else {
                    "Сквозь стены: выкл"
                };
                self.notify(text);
            }
            KeyCode::KeyT => {
                let phase = self.clock.skip_to_next_phase();
                self.notify(phase);
            }
            KeyCode::KeyG => {
                self.time_frozen = !self.time_frozen;
                let text = if self.time_frozen {
                    "Время остановлено"
                } else {
                    "Время идёт"
                };
                self.notify(text);
            }
            KeyCode::KeyH => self.teleport_to_surface(),
            KeyCode::KeyR => {
                let sky = self.weather.cycle();
                self.notify(format!("Погода: {}", sky.name()));
            }
            KeyCode::KeyL => {
                self.lod_highlight = !self.lod_highlight;
                self.renderer.set_lod_highlight(self.lod_highlight);
                let text = if self.lod_highlight {
                    "Уровни дальнего рельефа: подсветка"
                } else {
                    "Уровни дальнего рельефа: обычный вид"
                };
                self.notify(text);
            }
            _ => {}
        }
    }

    /// Карта мира вокруг игрока: строится в фоновом потоке, показывается, когда готова.
    fn open_map(&mut self) {
        self.set_screen(Screen::Map);
        self.request_map();
    }

    fn request_map(&mut self) {
        let feet = self.player.position.floor().as_ivec3();
        let view = MapView {
            center: IVec2::new(feet.x, feet.z),
            scale: self.map_scale,
            size: MAP_SIZE,
        };
        let generator = self.generator.clone();
        let (sender, receiver) = mpsc::channel();
        std::thread::Builder::new()
            .name("map".into())
            .spawn(move || {
                let _ = sender.send(map::render(&generator, view));
            })
            .expect("Не удалось запустить поток карты");
        self.map_job = Some((view, receiver));
    }

    /// Готовая картинка карты — на экран.
    fn poll_map(&mut self) {
        let Some((view, receiver)) = &self.map_job else {
            return;
        };
        if let Ok(pixels) = receiver.try_recv() {
            self.renderer.set_map_image(&pixels);
            self.map_shown = Some((*view, pixels));
            self.map_job = None;
        }
    }

    fn zoom_map(&mut self, steps: i32) {
        let scale = if steps > 0 {
            self.map_scale * 2
        } else {
            self.map_scale / 2
        };
        self.map_scale = scale.clamp(1, 32);
        self.request_map();
    }

    /// Клик по карте: телепорт в эту точку над рельефом, в полёте — чанки ещё грузятся.
    fn teleport_on_map(&mut self, point: (f32, f32)) {
        let size = self.renderer.ui_begin().size();
        let (Some((view, _)), Some((px, py))) =
            (&self.map_shown, hud::map_pixel(size, point, MAP_SIZE))
        else {
            return;
        };
        let block = view.block_at(px, py);
        let ground = self.generator.surface_level(block.x, block.y);
        self.player.teleport(Vec3::new(
            block.x as f32 + 0.5,
            ground as f32 + 3.0,
            block.y as f32 + 0.5,
        ));
        if !self.player.flying {
            self.player.toggle_flying();
        }
        self.set_screen(Screen::Playing);
        self.notify(format!("Телепорт: {} {}", block.x, block.y));
    }

    /// Текущая картинка карты — PNG в папку мира.
    fn save_map(&mut self) {
        let Some((view, pixels)) = &self.map_shown else {
            return;
        };
        let name = format!(
            "map_{}_{}_x{}.png",
            view.center.x, view.center.y, view.scale
        );
        let path = self.storage.root().join(&name);
        match map::save_png(&path, view.size, pixels) {
            Ok(()) => self.notify(format!("Карта сохранена: {name}")),
            Err(err) => tracing::error!("Не удалось сохранить карту: {err}"),
        }
    }

    /// Описание точки под курсором на карте.
    fn map_hover(&self) -> Option<String> {
        let size = self.renderer.ui_begin().size();
        let (view, _) = self.map_shown.as_ref()?;
        let (px, py) = hud::map_pixel(size, self.ui_cursor()?, MAP_SIZE)?;
        let block = view.block_at(px, py);
        Some(format!(
            "{} {}  {}",
            block.x,
            block.y,
            self.generator.describe(block.x, block.y)
        ))
    }

    /// На верх самого высокого твёрдого блока под (или над) игроком.
    fn teleport_to_surface(&mut self) {
        let column = self.player.position.floor().as_ivec3();
        let top = (WORLD_MIN_Y..WORLD_MAX_Y)
            .rev()
            .map(|y| IVec3::new(column.x, y, column.z))
            .find(|cell| self.world.block(*cell).is_solid());
        if let Some(top) = top {
            let feet = self.player.position.with_y(top.y as f32 + 1.0);
            self.player.teleport(feet);
            self.notify("На поверхность");
        }
    }

    fn on_key(&mut self, code: KeyCode, pressed: bool, repeat: bool) {
        let fresh_press = pressed && !repeat;
        if fresh_press {
            match (code, self.screen) {
                (KeyCode::Escape, Screen::Dead) => return,
                (KeyCode::Escape, Screen::Playing) => return self.set_screen(Screen::Paused),
                (KeyCode::Escape, _) => return self.set_screen(Screen::Playing),
                (KeyCode::KeyE, Screen::Playing) => return self.set_screen(Screen::Inventory),
                (KeyCode::KeyE, Screen::Inventory) => return self.set_screen(Screen::Playing),
                (KeyCode::F3, _) => self.overlay_visible = !self.overlay_visible,
                (KeyCode::F5, _) => {
                    self.debug_view = self.debug_view.next();
                    self.renderer.set_debug_view(self.debug_view);
                }
                (KeyCode::F6, _) => {
                    self.wireframe = !self.wireframe;
                    if !self.renderer.set_wireframe(self.wireframe) {
                        tracing::warn!("Каркас недоступен: GPU не рисует линиями");
                        self.wireframe = false;
                    }
                }
                (KeyCode::F7, _) => self.chunk_borders = !self.chunk_borders,
                (KeyCode::F8, _) => self.streaming_paused = !self.streaming_paused,
                (KeyCode::KeyM, Screen::Map) => return self.set_screen(Screen::Playing),
                (KeyCode::KeyP, Screen::Map) => return self.save_map(),
                (KeyCode::KeyM, Screen::Playing) if self.gameplay.is_creative() => {
                    return self.open_map();
                }
                _ => {}
            }
        }
        if self.screen != Screen::Playing {
            return;
        }
        if fresh_press {
            if self.select_slot(code) {
                return;
            }
            if code == KeyCode::KeyF && self.gameplay.is_creative() {
                self.player.toggle_flying();
            }
            if code == KeyCode::KeyQ {
                self.throw_selected();
            }
            if code == KeyCode::F4 {
                self.toggle_mode();
            }
            if self.gameplay.is_creative() {
                self.creative_key(code);
            }
        }
        self.input.process_key(code, pressed);
    }

    /// Шаг конвейера мира: заказать нужные столбцы, встроить готовые результаты рабочих потоков,
    /// отправить изменённые чанки на мешинг.
    fn update_world(&mut self) {
        if !self.streaming_paused {
            self.streamer
                .update(&mut self.world, &self.tasks, self.camera.position);
            self.request_decor();
            self.request_foliage_tint();
            for tile in self.lod.update(self.streamer.center(), &self.tasks) {
                self.renderer.remove_lod_tile(tile);
            }
        }
        if let Some(center) = self.streamer.center() {
            let middle = (center.as_vec2() + 0.5) * CHUNK_SIZE as f32;
            let (edge, blend) = lod_blend(&self.settings);
            // Без дальнего рельефа чанки не растворяются: за ними только туман.
            let edge = if self.settings.lod_horizon > 0 {
                edge
            } else {
                f32::MAX
            };
            self.renderer.set_lod_clip(middle, edge, blend);
        }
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
        for (pos, visibility) in removed {
            self.renderer.remove_chunk_mesh(pos);
            self.renderer.set_chunk_visibility(pos, visibility);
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

    /// Множитель небесного света: время суток и тучи.
    fn daylight(&self) -> f32 {
        self.clock.daylight() * self.weather.daylight_factor()
    }

    /// Цвет неба: в непогоду — серый и темнее, во вспышку молнии — светлее.
    fn sky_color(&self) -> [f32; 3] {
        let sky = self.clock.sky_color();
        let overcast = self.weather.rain();
        let gray = (sky[0] * 0.3 + sky[1] * 0.55 + sky[2] * 0.15) * 0.8;
        let dim = 1.0 - 0.25 * overcast - 0.3 * self.weather.thunder();
        let flash = self.weather_view.flash() * 0.5;
        std::array::from_fn(|i| {
            (sky[i] + (gray - sky[i]) * overcast * 0.8) * dim + flash * [0.75, 0.8, 1.0][i]
        })
    }

    /// Уровень света предмета в руке: факел светит так же, как поставленный.
    fn held_light(&self) -> u8 {
        self.gameplay
            .inventory
            .selected_stack()
            .and_then(|stack| stack.item.block())
            .map_or(0, |block| block.def().light_emission)
    }

    /// Дымка биома под камерой: раз в полсекунды берётся биом, к его дымке текущая плавно
    /// подтягивается за несколько секунд — на границе биомов без скачка.
    fn update_haze(&mut self, dt: f32) {
        if self.haze_sampled.elapsed() >= HAZE_SAMPLE_PERIOD {
            self.haze_sampled = Instant::now();
            let camera = self.camera.position.floor().as_ivec3();
            let biome = self.generator.biome_at(camera.x, camera.z);
            self.haze_target = biome.haze();
            self.aurora_target = biome.aurora();
            self.weather_view.biome_precipitation = biome.precipitation();
            self.soundscape = biome.soundscape();
        }
        let blend = 1.0 - (-dt * 0.7).exp();
        let ((color, density), (target_color, target_density)) = (&mut self.haze, self.haze_target);
        for (channel, target) in color.iter_mut().zip(target_color) {
            *channel += (target - *channel) * blend;
        }
        *density += (target_density - *density) * blend;
        self.aurora += (self.aurora_target - self.aurora) * blend;
    }

    /// Карта оттенков травы и листвы центрируется на игроке и заказывается заново, когда
    /// он отходит от её центра на четверть стороны.
    fn request_foliage_tint(&mut self) {
        let side = TINT_MAP_SIZE as i32 * TINT_TEXEL;
        let camera = self.camera.position.floor().as_ivec3();
        let camera = IVec2::new(camera.x, camera.z);
        if let Some(origin) = self.foliage_tint
            && (camera - (origin + IVec2::splat(side / 2)))
                .abs()
                .max_element()
                < side / 4
        {
            return;
        }
        // Угол по сетке в 64 блока: при движении туда-обратно карта не пересчитывается.
        let origin = (camera - IVec2::splat(side / 2)).div_euclid(IVec2::splat(64)) * 64;
        self.foliage_tint = Some(origin);
        self.tasks.submit(WorldJob::FoliageTint(origin), 0);
    }

    /// Игрок перешёл в другой столбец: чанки, вошедшие в радиус декора без травы,
    /// перестраиваются с ней.
    fn request_decor(&mut self) {
        let center = self.streamer.center();
        if center == self.decor_center {
            return;
        }
        self.decor_center = center;
        let Some(center) = center else {
            return;
        };
        for dz in -DECOR_RADIUS..=DECOR_RADIUS {
            for dx in -DECOR_RADIUS..=DECOR_RADIUS {
                if dx * dx + dz * dz > DECOR_RADIUS * DECOR_RADIUS {
                    continue;
                }
                for cy in MIN_CHUNK_Y..MAX_CHUNK_Y {
                    let pos = ChunkPos(IVec3::new(center.x + dx, cy, center.y + dz));
                    if self.renderer.needs_decor(pos) {
                        self.world.mark_dirty_if_loaded(pos);
                    }
                }
            }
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
                    decor,
                } => {
                    if self.mesh_scheduler.accept(pos, revision) {
                        self.renderer.upload_chunk_mesh(pos, &mesh, decor);
                    }
                }
                WorldJobResult::Lod { tile, mesh } => {
                    if self.lod.accept(tile) {
                        self.renderer.upload_lod_tile(tile, &mesh);
                    }
                }
                WorldJobResult::FoliageTint { origin, pixels } => {
                    if self.foliage_tint == Some(origin) {
                        self.renderer.set_biome_tint(origin, &pixels);
                    }
                }
            }
        }
    }

    fn redraw(&mut self) {
        let now = Instant::now();
        let frame_time = now - self.last_frame;
        self.last_frame = now;
        self.retry_at = None;

        if self.screen == Screen::Playing {
            self.input.apply_mouse_look(&mut self.camera);
        }
        // Пауза останавливает игрока; пока столбец под ним не загружен, мир под ним пуст.
        let ground_column = column_of(ChunkPos::split(self.player.position.floor().as_ivec3()).0);
        let dt = frame_time.as_secs_f32().min(MAX_FRAME_DT);
        if self.screen != Screen::Paused {
            if !self.time_frozen {
                self.clock.advance(dt);
            }
            let strike = self.weather.update(dt);
            self.weather_view.update(
                dt,
                &self.weather,
                strike,
                &self.world,
                self.player.eye_position(),
                &mut self.audio,
            );
            self.update_containers(dt);
            self.farming.update(
                &mut self.world,
                &[self.player.position.floor().as_ivec3()],
                dt,
            );
            if let Some(sleep) = &mut self.sleep {
                let movement = self.input.movement();
                let leaving = movement.forward != 0.0 || movement.strafe != 0.0 || movement.jump;
                if sleep.update(dt) || leaving {
                    self.wake_up(!leaving);
                }
            } else if self.streamer.is_loaded(ground_column) && self.screen != Screen::Dead {
                let before = self.player.position;
                let was_on_ground = self.player.on_ground;
                self.player
                    .update(&self.world, &self.input.movement(), self.camera.yaw, dt);
                if was_on_ground
                    && !self.player.on_ground
                    && self.player.velocity.y > 0.0
                    && !self.player.flying
                {
                    let below = (before - Vec3::Y * 0.1).floor().as_ivec3();
                    if let Some(material) = Material::of(self.world.block(below)) {
                        self.audio.play(Sound::Jump(material));
                    }
                }
                self.play_footsteps(before);
                self.update_vitals(dt);
            }
            self.update_entities(dt);
            self.update_mobs(dt);
            self.update_particles(dt);
        }
        self.audio.update(dt);
        if self.sleep.is_none() {
            self.wake_fade = sleep::wake_fade(self.wake_fade, dt);
        }
        let simulated = Instant::now();
        self.camera.position = self
            .sleep
            .map_or_else(|| self.player.eye_position(), |sleep| sleep.eye());
        let eye_block = self.world.block(self.camera.position.floor().as_ivec3());
        let underwater = eye_block == BlockId::WATER;
        self.update_ambience(underwater);
        if underwater && !self.was_underwater {
            self.audio.play(Sound::Splash);
            let surface = self.camera.position.floor() + Vec3::new(0.0, 1.0, 0.0);
            self.particles.splash(Vec3::new(
                self.camera.position.x,
                surface.y,
                self.camera.position.z,
            ));
        }
        self.was_underwater = underwater;
        self.update_haze(frame_time.as_secs_f32().min(MAX_FRAME_DT));
        let (haze, haze_density) = self.haze;
        let sky = self.sky_color();
        let overcast = self.weather.rain();
        self.renderer.set_atmosphere(Atmosphere {
            sky_color: std::array::from_fn(|i| sky[i] * haze[i]),
            daylight: self.daylight() + self.weather_view.flash() * 0.6,
            time: self.clock.seconds,
            sun_angle: self.clock.sun_angle(),
            underwater,
            // В дождь туман ближе.
            haze_density: haze_density * (1.0 - 0.4 * overcast),
            held_light: self.held_light(),
            overcast,
            wetness: self.weather_view.wetness(),
            rain: self.weather_view.rain(),
            aurora: self.aurora,
        });
        self.renderer
            .set_weather(self.weather_view.strips(self.camera.position, underwater));
        self.update_world();
        self.autosave();
        let world_done = Instant::now();

        self.target = (self.screen == Screen::Playing && self.sleep.is_none())
            .then(|| {
                raycast(
                    &self.world,
                    self.camera.position,
                    self.camera.forward(),
                    REACH,
                )
            })
            .flatten();
        self.update_mining(dt);
        self.renderer.set_sprites(self.item_sprites());
        self.renderer.set_particles(self.particle_instances());
        self.renderer.set_models(self.mob_models());
        self.renderer
            .set_outline(self.target.as_ref().map(|hit| hit.block));
        let camera_chunk = self
            .camera
            .position
            .floor()
            .as_ivec3()
            .div_euclid(IVec3::splat(CHUNK_SIZE as i32));
        self.renderer
            .set_chunk_borders(self.chunk_borders.then_some(camera_chunk));
        self.build_ui();
        let ui_done = Instant::now();
        let camera_block = self.camera.position.floor().as_ivec3();
        self.renderer
            .set_occlusion_enabled(!self.world.block(camera_block).is_opaque());
        self.render_stats = self.renderer.render(&self.camera);
        if let Some(time) = self.render_stats.occlusion_time {
            self.occlusion_time = time;
        }
        // Отрисовка без ожидания свободного кадра поверхности.
        let render_time = ui_done
            .elapsed()
            .saturating_sub(self.render_stats.surface_wait);
        for (phase, time) in self.phases.iter_mut().zip([
            simulated - now,
            world_done - simulated,
            ui_done - world_done,
            render_time,
        ]) {
            *phase += time;
        }
        self.phase_frames += 1;

        match self.render_stats.outcome {
            FrameOutcome::Presented | FrameOutcome::Retry => {
                if self.vsync && !self.occluded {
                    self.window.request_redraw();
                }
            }
            FrameOutcome::Unavailable => {
                self.retry_at = Some(Instant::now() + UNAVAILABLE_RETRY);
            }
        }

        // Время работы кадра без ожидания vsync — реальная нагрузка на главный поток.
        let cpu_time = now.elapsed().saturating_sub(self.render_stats.surface_wait);
        if self.render_stats.outcome == FrameOutcome::Presented
            && let Some(summary) = self.frame_stats.record(
                frame_time,
                cpu_time,
                self.render_stats.surface_wait,
                self.render_stats.gpu_time,
            )
        {
            if self.log_frames {
                let frames = self.phase_frames.max(1);
                let [simulation, world, ui, render] = self
                    .phases
                    .map(|phase| phase.as_secs_f64() * 1000.0 / frames as f64);
                tracing::info!(
                    "{:.0} FPS (запас ~{:.0}) кадр {:.2} мс (макс. {:.2}) CPU {:.2} мс (макс. {:.2}) GPU {}{} | симуляция {simulation:.2} мир {world:.2} интерфейс {ui:.2} отрисовка {render:.2} | чанки {}/{} (скрыто пещер {}, обход {:.2} мс) треуг. {}k",
                    summary.fps,
                    summary.potential_fps(),
                    summary.frame_ms,
                    summary.worst_frame_ms,
                    summary.cpu_ms,
                    summary.worst_cpu_ms,
                    summary
                        .gpu_ms
                        .map_or("-".to_string(), |gpu| format!("{gpu:.2} мс")),
                    summary
                        .gpu_sections_ms
                        .map_or(String::new(), |sections| format!(
                            " ({})",
                            gpu_sections_text(&sections)
                        )),
                    self.render_stats.visible_chunks,
                    self.render_stats.total_chunks,
                    self.render_stats.occluded_chunks,
                    self.occlusion_time.as_secs_f32() * 1000.0,
                    self.render_stats.triangles / 1000,
                );
                self.phases = [Duration::ZERO; 4];
                self.phase_frames = 0;
            }
            self.frame_summary = Some(summary);
            self.world_memory = self.world.memory_usage();
        }
    }

    /// Здоровье и сытость: урон от падения, воды, лавы и голода; смерть открывает свой экран.
    fn update_vitals(&mut self, dt: f32) {
        self.damage_flash = (self.damage_flash - dt * 1.5).max(0.0);
        let fall = self.player.take_fall_distance();
        if let Some(fall) = fall {
            let feet = self.player.position;
            let below = self.world.block((feet - Vec3::Y * 0.1).floor().as_ivec3());
            self.particles.landing(feet, below, fall);
            if fall > LANDING_SOUND_HEIGHT
                && let Some(material) = Material::of(below)
            {
                self.audio.play(Sound::Land(material));
            }
        }
        if self.gameplay.is_creative() {
            return;
        }

        let movement = self.input.movement();
        let moving = movement.forward != 0.0 || movement.strafe != 0.0;
        let exposure = Exposure {
            moving,
            sprinting: moving && movement.sprint,
            head_in_water: self.player.head_in_water(&self.world),
            in_lava: self.player.in_lava(&self.world),
        };
        let mut damage = self.vitals.tick(dt, exposure);
        if let Some(distance) = fall {
            let fall_damage = self.vitals.land(distance);
            if fall_damage > 0.0 {
                self.audio.play(Sound::HurtHeavy);
            }
            damage += fall_damage;
        }
        if damage > 0.0 {
            self.damage_flash = 0.35;
        }
        if self.vitals.is_dead() {
            // Всё, что было при себе, рассыпается на месте смерти.
            let position = self.player.position + Vec3::Y;
            for stack in self.gameplay.take_all_items() {
                self.drop_item(position, stack, Vec3::Y * 4.0);
            }
            self.set_screen(Screen::Dead);
        }
    }

    /// Предмет выпадает в мир с небольшим случайным разлётом.
    fn drop_item(&mut self, position: Vec3, stack: ItemStack, velocity: Vec3) {
        let mut jitter = || ((self.rng.next() % 1000) as f32 / 1000.0 - 0.5) * 2.0;
        let spread = Vec3::new(jitter(), 0.0, jitter());
        self.entities.spawn_item(position, stack, velocity + spread);
    }

    /// `Q`: выбросить предмет из выбранного слота вперёд.
    fn throw_selected(&mut self) {
        if let Some(item) = self.gameplay.inventory.take_selected() {
            let forward = self.camera.forward();
            let position = self.camera.position + forward * 0.5 - Vec3::Y * 0.3;
            self.drop_item(
                position,
                ItemStack::new(item, 1),
                forward * 6.0 + Vec3::Y * 1.5,
            );
            self.audio.play(Sound::Throw);
        }
    }

    /// Физика выпавших предметов и подбор тех, что долетели до игрока.
    fn update_entities(&mut self, dt: f32) {
        let collector = (self.screen != Screen::Dead).then(|| self.player.position + Vec3::Y * 0.9);
        let mut reachable = self.entities.update(&self.world, dt, &[collector]);
        // С конца, чтобы удаление не сдвигало ещё не обработанные индексы.
        reachable.sort_unstable_by(|a, b| b.cmp(a));
        for (index, _) in reachable {
            let stack = self.entities.items[index].stack;
            let leftover = self.gameplay.inventory.add_stack(stack);
            if leftover < stack.count {
                self.audio.play(Sound::Pickup);
            }
            if leftover == 0 {
                self.entities.items.swap_remove(index);
            } else {
                self.entities.items[index].stack.count = leftover;
            }
        }
    }

    /// Удар по мобу под прицелом, если он ближе блока. `false` — мобов на прицеле нет.
    fn attack_mob(&mut self) -> bool {
        let (origin, direction) = (self.camera.position, self.camera.forward());
        let Some((index, distance)) = self.mobs.raycast(origin, direction, REACH) else {
            return false;
        };
        let block_distance = self.target.as_ref().and_then(|hit| {
            ray_box(
                origin,
                direction,
                hit.block.as_vec3(),
                hit.block.as_vec3() + Vec3::ONE,
            )
        });
        if block_distance.is_some_and(|block| block < distance) {
            return false;
        }
        let held = self
            .gameplay
            .inventory
            .selected_stack()
            .map(|stack| stack.item);
        if self.mobs.list[index].hurt(gameplay::attack_damage(held), origin) {
            self.audio.play(Sound::Hurt);
            self.wear_held(gameplay::attack_wear(held));
        }
        true
    }

    /// Мобы: их ИИ и физика, удары по игроку, добыча с убитых.
    fn update_mobs(&mut self, dt: f32) {
        let alive = self.screen != Screen::Dead && !self.gameplay.is_creative();
        let players = [(self.player.position, alive)];
        let context = MobContext {
            players: &players,
            daylight: self.daylight(),
        };
        let events = self.mobs.update(&self.world, dt, context);
        if !events.hits.is_empty() {
            self.wake_up(false);
        }
        for birth in &events.births {
            self.particles.hearts(*birth + Vec3::Y * 0.6, 7);
        }
        // Над влюблёнными изредка всплывают сердечки.
        for mob in self.mobs.list.iter().filter(|mob| mob.love > 0.0) {
            if (self.rng.next() % 1000) as f32 / 1000.0 < dt * 2.0 {
                let height = mob.size().1;
                self.particles.hearts(mob.position + Vec3::Y * height, 1);
            }
        }
        for (_, damage, direction) in events.hits {
            self.vitals.health = (self.vitals.health - damage).max(0.0);
            self.damage_flash = 0.35;
            self.player.velocity += direction * 6.0 + Vec3::Y * 4.0;
            self.audio.play(Sound::Hurt);
        }
        let mut puffs: Vec<Vec3> = Vec::new();
        for (position, stack) in events.drops {
            if !puffs.contains(&position) {
                puffs.push(position);
                self.particles.puff(position + Vec3::Y * 0.5);
            }
            self.drop_item(position, stack, Vec3::Y * 3.0);
        }
    }

    /// Освещённость точки с учётом времени суток — для спрайтов и моделей.
    fn brightness_at(&self, position: Vec3) -> f32 {
        let light = self.world.light_at(position.floor().as_ivec3());
        let sky = 0.8f32.powi(15 - lighting::sky_of(light) as i32) * self.daylight();
        let block = 0.8f32.powi(15 - lighting::block_of(light) as i32);
        sky.max(block).max(0.06)
    }

    fn mob_models(&self) -> Vec<ModelBox> {
        let mut boxes = Vec::new();
        for mob in &self.mobs.list {
            let brightness = self.brightness_at(mob.position + Vec3::Y * 0.5);
            mob_boxes(mob, brightness, &mut boxes);
        }
        boxes
    }

    /// Спрайты выпавших предметов с освещением в их точке.
    /// Частицы: физика, источники вокруг камеры, брызги дождя.
    fn update_particles(&mut self, dt: f32) {
        let camera = self.player.eye_position();
        let rate = self.weather_view.splash_rate();
        let view = &self.weather_view;
        self.particles
            .rain_splashes(dt, rate, |u, v| view.splash_point(camera, u, v));
        let night = ((1.0 - self.daylight()) / 0.8).clamp(0.0, 1.0);
        let rain = self.weather_view.rain();
        self.particles
            .emit_ambient(&self.world, camera, dt, night, rain);
        self.particles.update(&self.world, camera, dt);
    }

    /// Частицы для отрисовки с освещением в их точке.
    fn particle_instances(&self) -> Vec<ParticleInstance> {
        self.particles
            .list
            .iter()
            .map(|particle| ParticleInstance::of(particle, self.brightness_at(particle.position)))
            .collect()
    }

    fn item_sprites(&self) -> Vec<Sprite> {
        self.entities
            .items
            .iter()
            .map(|item| {
                let bob = (item.age * 2.5).sin() * 0.06;
                Sprite {
                    center: item.position + Vec3::Y * (0.12 + bob),
                    half_size: 0.22,
                    layer: item.stack.item.icon_layer(),
                    brightness: self.brightness_at(item.position),
                }
            })
            .collect()
    }

    fn respawn(&mut self) {
        self.vitals = Vitals::default();
        let position = self.bed_spawn().unwrap_or(self.spawn);
        self.player.teleport(position);
        self.damage_flash = 0.0;
        self.set_screen(Screen::Playing);
    }

    /// Где возродиться у кровати; `None` — кровати нет (сломана), тогда у точки мира.
    /// Пока столбец кровати не загружен, игрок появляется на ней — физика ждёт загрузки.
    fn bed_spawn(&mut self) -> Option<Vec3> {
        let head = self.bed?;
        if !self.streamer.is_loaded(column_of(ChunkPos::split(head).0)) {
            return Some(sleep::bed_top(head));
        }
        match sleep::bed_at(&self.world, head) {
            Some((head, _, facing)) => Some(sleep::bed_exit(&self.world, head, facing)),
            None => {
                self.bed = None;
                self.notify("Кровать не найдена — возрождение в начале мира");
                None
            }
        }
    }

    /// Добыча в выживании: пока кнопка зажата и прицел на том же блоке, растёт прогресс;
    /// смена блока начинает заново, готовый блок ломается.
    fn update_mining(&mut self, dt: f32) {
        let target = self.target.as_ref().map(|hit| hit.block);
        let (Some(pos), true) = (target, self.attack_held && !self.gameplay.is_creative()) else {
            self.mining = None;
            return;
        };
        let held = self
            .gameplay
            .inventory
            .selected_stack()
            .map(|stack| stack.item);
        let Some(time) = gameplay::break_time(self.world.block(pos), held) else {
            self.mining = None;
            return;
        };
        let before = match self.mining {
            Some((mining_pos, progress)) if mining_pos == pos => progress,
            _ => 0.0,
        };
        let progress = before + dt / time;
        // Стук по блоку — через равные промежутки времени, первый — сразу.
        if (before == 0.0
            || (before * time / MINING_HIT_INTERVAL).floor()
                != (progress * time / MINING_HIT_INTERVAL).floor())
            && let Some(material) = Material::of(self.world.block(pos))
        {
            self.audio.play(Sound::Hit(material));
        }
        if progress >= 1.0 {
            self.break_block();
            self.mining = None;
        } else {
            self.mining = Some((pos, progress));
            // Крошки с грани под прицелом, около десятка в секунду.
            if self.rng.next() % 1000 < (dt * 12_000.0) as u64
                && let Some(hit) = &self.target
            {
                let normal = hit.normal.as_vec3();
                let point = pos.as_vec3() + Vec3::splat(0.5) + normal * 0.5;
                self.particles
                    .mining(pos, self.world.block(pos), point, normal);
            }
        }
    }

    /// Фон по месту: пещера (темно и толща над головой), вода, а под открытым небом — по
    /// биому и времени суток; дождь глушит птиц и сверчков и усиливает ветер.
    fn update_ambience(&mut self, underwater: bool) {
        let camera = self.camera.position.floor().as_ivec3();
        let sky_light = f32::from(lighting::sky_of(self.world.light_at(camera)));
        let roof = self.weather_view.roof;
        let depth = ((roof - CAVE_ROOF_MIN) as f32 / CAVE_ROOF_FADE).clamp(0.0, 1.0);
        let darkness = (1.0 - sky_light / CAVE_SKY_LIGHT).clamp(0.0, 1.0);
        let cave = depth * darkness;
        let outdoors = if underwater {
            0.0
        } else {
            sky_light / f32::from(lighting::MAX_LIGHT) * (1.0 - cave)
        };
        let day = ((self.clock.daylight() - 0.3) / 0.4).clamp(0.0, 1.0);
        let rain = self.weather_view.rain();
        let calm = outdoors * (1.0 - rain);
        let altitude = ((camera.y - WIND_ALTITUDE_MIN) as f32 / WIND_ALTITUDE_FADE).clamp(0.0, 1.0);
        let biome_wind = match self.soundscape {
            Soundscape::Cold => 0.7,
            Soundscape::Dry => 0.4,
            _ => 0.0,
        };
        let wind = outdoors * self.weather_view.open_sky * altitude.max(biome_wind).max(rain * 0.5);
        let lively = matches!(self.soundscape, Soundscape::Forest | Soundscape::Meadow);
        let near_sea = camera.y <= SEA_LEVEL + SHORE_HEIGHT;
        self.audio.set_ambience(Ambience {
            cave,
            underwater: f32::from(u8::from(underwater)),
            wind,
            forest: calm * day * f32::from(u8::from(self.soundscape == Soundscape::Forest)),
            meadow: calm * day * f32::from(u8::from(self.soundscape == Soundscape::Meadow)),
            night: calm * (1.0 - day) * f32::from(u8::from(lively)),
            shore: outdoors * f32::from(u8::from(self.soundscape == Soundscape::Shore && near_sea)),
        });
    }

    /// Шаг звучит каждые 1,7 блока, пройденных по земле; звук — по материалу под ногами.
    fn play_footsteps(&mut self, before: Vec3) {
        const STEP_LENGTH: f32 = 1.7;
        if !self.player.on_ground || self.player.flying {
            return;
        }
        let moved = (self.player.position - before) * Vec3::new(1.0, 0.0, 1.0);
        self.stride += moved.length();
        if self.stride < STEP_LENGTH {
            return;
        }
        self.stride = 0.0;
        let below = (self.player.position - Vec3::Y * 0.1).floor().as_ivec3();
        if let Some(material) = Material::of(self.world.block(below)) {
            self.audio.play(Sound::Step(material));
        }
    }

    fn build_ui(&mut self) {
        self.poll_map();
        let on_map = self.screen == Screen::Map;
        let map_rect = (on_map && self.map_shown.is_some())
            .then(|| hud::map_rect(self.renderer.ui_begin().size()));
        self.renderer.set_map_rect(map_rect);
        let map_hover = on_map.then(|| self.map_hover()).flatten();
        let mut ui = self.renderer.ui_begin();
        let debug_lines = self.overlay_visible.then(|| self.overlay_lines());
        // Подсказка показывается вместо названия предмета, если она свежее выбора слота.
        let notice = self
            .notice
            .as_ref()
            .filter(|(_, at)| *at > self.selection_changed);
        let since_selection = notice
            .map_or(self.selection_changed, |(_, at)| *at)
            .elapsed()
            .as_secs_f32();
        let view = HudView {
            screen: self.screen,
            creative: self.gameplay.is_creative(),
            inventory: &self.gameplay.inventory,
            cursor_stack: self.gameplay.cursor_stack,
            mouse: (!self.cursor_grabbed)
                .then(|| self.cursor_position.map(|(x, y)| ui.physical_to_ui(x, y)))
                .flatten(),
            debug_lines: debug_lines.as_deref(),
            settings: &self.settings,
            selection_label: (SELECTION_LABEL_TIME - since_selection).clamp(0.0, 1.0),
            notice: notice.map(|(text, _)| text.as_str()),
            map: on_map.then(|| hud::MapHud {
                scale: self.map_scale,
                building: self.map_job.is_some(),
                hover: map_hover.as_deref(),
            }),
            vitals: (!self.gameplay.is_creative()).then_some((
                self.vitals.health.ceil() as u8,
                self.vitals.food.ceil() as u8,
            )),
            air: (self.vitals.air < MAX_AIR).then(|| self.vitals.air.ceil() as u8),
            damage_flash: self.damage_flash,
            sleep_fade: self.sleep.map_or(self.wake_fade, |sleep| sleep.fade()),
            station: self.station_view(),
            break_progress: self.mining.map(|(_, progress)| progress),
            weather: self.weather_hud(),
        };
        hud::draw(&mut ui, &view);
        self.renderer.set_ui(&ui);
    }

    /// Окно снова видно: рисование возобновляется без скачка времени кадра.
    fn set_occluded(&mut self, occluded: bool) {
        if self.occluded == occluded {
            return;
        }
        self.occluded = occluded;
        tracing::debug!(occluded, "Видимость окна изменилась");
        if !occluded {
            self.last_frame = Instant::now();
            self.frame_stats = FrameStats::new();
            self.window.request_redraw();
        }
    }

    /// Строки отладочного оверлея. Статистика кадра обновляется раз в секунду,
    /// остальное — каждый кадр.
    fn overlay_lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "{WINDOW_TITLE}  мир {}  seed {}",
            self.name, self.seed
        )];
        let feet = self.player.position.floor().as_ivec3();
        lines.push(self.generator.describe(feet.x, feet.z));

        match self.frame_summary {
            Some(
                summary @ FrameSummary {
                    fps,
                    frame_ms,
                    worst_frame_ms,
                    cpu_ms,
                    worst_cpu_ms,
                    wait_ms,
                    gpu_ms,
                    gpu_sections_ms,
                },
            ) => {
                let gpu = gpu_ms.map_or(String::from("-"), |gpu| format!("{gpu:.2} мс"));
                let potential = summary.potential_fps();
                lines.push(format!(
                    "{fps:.0} FPS (запас ~{potential:.0})  кадр {frame_ms:.2} мс (макс. {worst_frame_ms:.2})"
                ));
                lines.push(format!(
                    "CPU {cpu_ms:.2} мс (макс. {worst_cpu_ms:.2})  GPU {gpu}  ожидание {wait_ms:.2} мс  3D {}%",
                    self.renderer.render_scale_percent()
                ));
                if let Some(sections) = gpu_sections_ms {
                    lines.push(format!("GPU: {}", gpu_sections_text(&sections)));
                }
            }
            None => lines.push(String::from("FPS -")),
        }

        let RenderStats {
            visible_chunks,
            total_chunks,
            occluded_chunks,
            triangles,
            ..
        } = self.render_stats;
        lines.push(format!(
            "чанки {visible_chunks}/{total_chunks}  скрыто пещер {occluded_chunks} (обход {:.2} мс)  треуг. {:.1}k",
            self.occlusion_time.as_secs_f32() * 1000.0,
            triangles as f32 / 1000.0
        ));
        lines.push(format!(
            "столбцы {}  в очереди {}  дальний рельеф {}",
            self.streamer.loaded_columns(),
            self.streamer.pending_columns(),
            self.lod.loaded_tiles()
        ));
        let megabytes = |bytes: usize| bytes as f32 / (1024.0 * 1024.0);
        lines.push(format!(
            "память: блоки {:.0} МБ ({} чанков), свет {:.0} МБ",
            megabytes(self.world_memory.blocks),
            self.world.chunk_count(),
            megabytes(self.world_memory.light),
        ));
        let mesh = self.render_stats.mesh_memory;
        lines.push(format!(
            "меши GPU {:.0}/{:.0} МБ  дыр {}  фрагментация {:.0}%",
            megabytes(mesh.used_bytes as usize),
            megabytes(mesh.capacity_bytes as usize),
            mesh.holes,
            mesh.fragmentation * 100.0
        ));

        if self.debug_view != DebugView::Normal
            || self.wireframe
            || self.chunk_borders
            || self.streaming_paused
        {
            let on = |flag: bool| if flag { "вкл" } else { "выкл" };
            lines.push(format!(
                "отладка: F5 вид {}  F6 каркас {}  F7 чанки {}  F8 пауза загрузки {}",
                self.debug_view.name(),
                on(self.wireframe),
                on(self.chunk_borders),
                on(self.streaming_paused)
            ));
        }

        let position = self.player.position;
        let movement = if self.player.flying {
            "полёт"
        } else {
            "ходьба"
        };
        let mode = if self.gameplay.is_creative() {
            "творческий"
        } else {
            "выживание"
        };
        lines.push(format!(
            "XYZ {:.1} {:.1} {:.1}  {movement}, {mode}",
            position.x, position.y, position.z
        ));
        lines.push(format!(
            "погода: {} (смена через {:.0} с), {}",
            self.weather.sky.name(),
            self.weather.remaining.max(0.0),
            self.weather_view.describe()
        ));
        if let Some(hit) = &self.target {
            let block = self.world.block(hit.block);
            lines.push(format!(
                "цель: {} ({} {} {})",
                block.def().name,
                hit.block.x,
                hit.block.y,
                hit.block.z
            ));
        }
        lines
    }
}

impl State {
    /// События окна в мире.
    fn window_event(&mut self, event: WindowEvent) -> Request {
        match event {
            WindowEvent::CloseRequested => return Request::Exit,

            WindowEvent::Resized(size) => {
                self.renderer.resize(size.width, size.height);
            }

            WindowEvent::Occluded(occluded) => self.set_occluded(occluded),

            WindowEvent::Focused(false) => {
                if self.screen == Screen::Playing {
                    self.set_screen(Screen::Paused);
                } else {
                    self.input.reset();
                }
            }

            WindowEvent::CursorMoved { position, .. } => {
                self.cursor_position = Some((position.x, position.y));
            }

            WindowEvent::CursorLeft { .. } => self.cursor_position = None,

            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } => return self.on_mouse_button(button),

            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                self.attack_held = false;
                self.mining = None;
            }

            WindowEvent::MouseWheel { delta, .. } if self.screen == Screen::Map => {
                let steps = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y.signum() as i32,
                    MouseScrollDelta::PixelDelta(position) => -position.y.signum() as i32,
                };
                if steps != 0 {
                    self.zoom_map(steps);
                }
            }

            WindowEvent::MouseWheel { delta, .. } if self.screen == Screen::Playing => {
                let steps = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y.signum() as i32,
                    MouseScrollDelta::PixelDelta(position) => -position.y.signum() as i32,
                };
                if steps != 0 && self.player.flying && self.input.sprinting() {
                    // Control + колесо в полёте — скорость полёта.
                    let speed = self.player.fly_speed * 1.25f32.powi(-steps);
                    self.player.fly_speed = speed.clamp(2.0, 200.0);
                    let text = format!("Скорость полёта: {:.0}", self.player.fly_speed);
                    self.notify(text);
                } else if steps != 0 {
                    self.gameplay.scroll_hotbar(steps);
                    self.selection_changed = Instant::now();
                    self.audio.play(Sound::SlotSwitch);
                }
            }

            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        physical_key: PhysicalKey::Code(code),
                        state: key_state,
                        repeat,
                        ..
                    },
                ..
            } => self.on_key(code, key_state == ElementState::Pressed, repeat),

            WindowEvent::RedrawRequested => self.redraw(),

            _ => {}
        }
        Request::None
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.mode.is_some() {
            return;
        }

        let shell = Shell::new(event_loop, self.options.vsync);
        shell.window.request_redraw();
        self.mode = Some(match &self.options.world {
            Some(launch) => {
                Mode::Game(Box::new(State::new(shell, launch, self.options.log_frames)))
            }
            None => Mode::Menu(Box::new(MenuMode::new(
                shell,
                self.options.saves_dir.clone(),
            ))),
        });
    }

    /// С vsync кадры идут по запросам перерисовки, между ними цикл спит. Без vsync кадр мира
    /// рисуется здесь же, сразу после разбора событий. Если поверхность была недоступна, цикл
    /// просыпается по таймеру и пробует снова; пока окно закрыто, цикл просто спит.
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self
            .options
            .exit_after
            .is_some_and(|limit| self.started.elapsed() >= limit)
        {
            event_loop.exit();
            return;
        }
        let (window, retry_at) = match self.mode.as_mut() {
            None => return,
            Some(Mode::Menu(menu)) => {
                if menu.shell.occluded {
                    event_loop.set_control_flow(ControlFlow::Wait);
                    return;
                }
                (&menu.shell.window, &mut menu.retry_at)
            }
            Some(Mode::Game(state)) => {
                if state.occluded {
                    event_loop.set_control_flow(ControlFlow::Wait);
                    return;
                }
                if state.retry_at.is_none() && !state.vsync {
                    state.redraw();
                    event_loop.set_control_flow(ControlFlow::Poll);
                    return;
                }
                (&state.window, &mut state.retry_at)
            }
        };
        match *retry_at {
            Some(at) if Instant::now() < at => {
                event_loop.set_control_flow(ControlFlow::WaitUntil(at));
            }
            Some(_) => {
                *retry_at = None;
                window.request_redraw();
                event_loop.set_control_flow(ControlFlow::Wait);
            }
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match self.mode.as_mut() {
            None => {}
            Some(Mode::Game(state)) => match state.window_event(event) {
                Request::None => {}
                Request::ToMenu => self.leave_world(),
                Request::Exit => event_loop.exit(),
            },
            Some(Mode::Menu(menu)) => match menu.window_event(event) {
                MenuRequest::Play(launch) => self.enter_world(&launch),
                MenuRequest::Quit => event_loop.exit(),
                MenuRequest::None | MenuRequest::Setting(_) => {}
            },
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(Mode::Game(state)) = self.mode.as_mut() {
            state.save();
        }
    }

    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device_id: DeviceId,
        event: DeviceEvent,
    ) {
        let Some(Mode::Game(state)) = self.mode.as_mut() else {
            return;
        };

        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event
            && state.cursor_grabbed
        {
            state.input.process_mouse(dx, dy);
        }
    }
}

/// Участки кадра на GPU с ненулевым временем: «тени 1.20 мир 3.40 …».
fn gpu_sections_text(sections: &[f64; crate::renderer::GPU_SECTIONS]) -> String {
    crate::renderer::SECTION_NAMES
        .iter()
        .zip(sections)
        .filter(|(_, ms)| **ms >= 0.005)
        .map(|(name, ms)| format!("{name} {ms:.2}"))
        .collect::<Vec<_>>()
        .join(" ")
}
