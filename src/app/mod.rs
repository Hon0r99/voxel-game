mod chat;
mod effects;
mod input;
mod map_screen;
mod menu_mode;
mod overlay;
mod remote;

use chat::Chat;
use effects::{Effects, Surroundings};
use map_screen::MapScreen;
use overlay::{DebugToggles, FrameTiming};
use remote::NetSession;

use remote::PendingJoin;
#[cfg(test)]
pub use remote::handshake;

use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use glam::{IVec2, IVec3, Vec3};
use menu_mode::MenuMode;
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
    audio::{Ambience, Audio},
    containers::Container,
    frame_stats::{FrameStats, FrameSummary},
    gameplay::{self, BlockUse, Gameplay, REACH},
    hand::{self, Hand},
    hud::{self, CraftingView, HudView, PauseAction, Screen, Station, StationView, WeatherHud},
    input::InputState,
    items::{ClickButton, InventoryTarget, ItemId, ItemKind, ToolKind},
    menu::{Menu, MenuRequest},
    mob_models::{
        ANIM_DETAIL_RANGE, Around, MobAnimator, PlayerAnimator, Shape, mob_boxes, player_boxes,
        player_item,
    },
    net::{
        ClientLink,
        protocol::{
            Action, Aim, ClientMessage, CreativeCommand, EntityId, MarkKind, MobView, PlayerId,
            Welcome, WorldMark,
        },
        snapshots::{Sampled, Snapshots},
        tcp,
    },
    renderer::{
        Atmosphere, Camera, CrackBox, DebugView, FrameOutcome, ItemDraw, MAP_SIZE, ModelBox,
        ParticleInstance, RenderStats, Renderer, has_glyph,
    },
    server::{ServerConfig, ServerHandle},
    settings::{SETTINGS_FILE, SettingChange, Settings},
    simulation::{
        particles::Particles,
        phenomena::Phenomenon,
        player::Player,
        sleep::{self, Sleep},
        time::WorldClock,
        vitals::{MAX_AIR, MAX_WARMTH, MAX_WATER, Vitals},
        weather::{Weather, WeatherChange},
    },
    sound::Sound,
    streaming::{
        ChunkStreamer, LightScheduler, LodReach, LodStreamer, MeshScheduler, WorldJob,
        WorldJobResult, WorldTasks, column_of, spawn_world_tasks,
    },
    weather_view::WeatherView,
    world::{
        MAX_CHUNK_Y, MIN_CHUNK_Y, WORLD_MAX_Y, WORLD_MIN_Y, World, WorldMemory,
        block::{BlockId, BlockShape, Material},
        chunk::{CHUNK_SIZE, ChunkPos},
        generation::{
            Precipitation, SEA_LEVEL, Soundscape, TINT_MAP_SIZE, TINT_TEXEL, TerrainGenerator,
            WorldOptions,
        },
        lighting,
        map::{self, Exploration, MapView},
        meshing::DECOR_RADIUS,
        noise::SplitMix64,
        raycast::{RayHit, ray_box, raycast},
        shape,
    },
};

const WINDOW_TITLE: &str = "Voxel Engine";

/// Потоков генерации и света у встроенного сервера: он держит только радиус симуляции,
/// остальные ядра нужны клиенту.
const INTEGRATED_SERVER_THREADS: usize = 2;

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

/// Скорость бега другого игрока: быстрее — шаги поднимают крошки (ходьба — 4.3).
const SPRINT_SPEED: f32 = 5.0;
/// Половина длины следа ноги на снегу и песке.
const PRINT_SIZE: f32 = 0.13;
/// Фонарь в руке слабеет на столько уровней за блок — светит на ~25 блоков, факел — на 14.
const LANTERN_FALLOFF: f32 = 0.6;

/// Какая нога ступила при этой фазе ходьбы: левая (−1) на чётном полупериоде, правая (1).
fn foot_side(walk_phase: f32) -> f32 {
    if (walk_phase / std::f32::consts::PI).floor().rem_euclid(2.0) == 0.0 {
        -1.0
    } else {
        1.0
    }
}

/// Крошек из-под ног за шаг: при беге — всегда, при ходьбе — только по сыпучему.
fn step_crumbs(material: Material, sprinting: bool) -> usize {
    match (sprinting, material) {
        (true, _) => 4,
        (false, Material::Sand | Material::Snow) => 2,
        _ => 0,
    }
}

/// Стадия трещин 0–9 по доле добычи.
pub(super) fn crack_stage(progress: f32) -> u8 {
    (progress * 10.0).clamp(0.0, 9.0) as u8
}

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

/// Как часто клиент со свёрнутым окном разбирает сообщения сервера и шлёт своё положение.
const OCCLUDED_NETWORK_PERIOD: Duration = Duration::from_millis(100);

/// Через сколько повторить кадр, если поверхность недоступна, а winit не сообщил о перекрытии окна.
const UNAVAILABLE_RETRY: Duration = Duration::from_millis(100);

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
/// Туманное утро: туман густой до стольких блоков над морем и редеет ещё за столько.
const MIST_LOW: i32 = 14;
const MIST_HIGH: f32 = 40.0;
/// Большое сияние прибавляет к обычному столько (в холодном биоме — ярче).
const GREAT_AURORA: f32 = 1.0;

/// Сколько видна строка чата после прихода (последние две секунды — затухание) и сколько
/// строк помнится.
const CHAT_SHOWN: f32 = 10.0;
const CHAT_HISTORY: usize = 50;
/// Сколько строк чата видно при наборе сообщения.
const CHAT_OPEN_LINES: usize = 12;
const MAX_CHAT_INPUT: usize = 200;
/// Имена игроков видны не дальше этого, блоков.
const NAME_TAG_RANGE: f32 = 48.0;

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
    /// Новый мир — плоский (мастерская дев-режима).
    pub flat: bool,
}

pub struct AppOptions {
    /// Каталог со всеми мирами.
    pub saves_dir: PathBuf,
    /// Мир из командной строки (`--world`, `--seed`) — открывается сразу, без меню.
    pub world: Option<WorldLaunch>,
    /// `--vsync`, если указан: важнее значения из настроек.
    pub vsync: Option<bool>,
    /// `--connect <адрес>`: сразу войти на сервер.
    pub connect: Option<String>,
    /// `--name <имя>`: имя игрока вместо настроек.
    pub player_name: Option<String>,
    /// `--log-frames`: раз в секунду писать в лог сводку кадров и разбивку CPU по фазам.
    pub log_frames: bool,
    /// `--exit-after`: выйти (с сохранением) через столько времени — для автоматических замеров.
    pub exit_after: Option<Duration>,
    /// `--dev`: режим разработчика — команды в чате, шаблоны построек с диска.
    pub dev: bool,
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
        let mut state = State::new(
            menu.shell,
            launch,
            self.options.log_frames,
            self.options.dev,
        );
        state.set_cursor_grab(state.screen == Screen::Playing);
        state.window.request_redraw();
        self.mode = Some(Mode::Game(Box::new(state)));
    }

    /// Сохраняет мир, останавливает его потоки и возвращается в меню. Если сервер
    /// отключил игрока — меню показывает причину.
    fn leave_world(&mut self) {
        let Some(Mode::Game(mut state)) = self.mode.take() else {
            return;
        };
        state.save();
        state.set_cursor_grab(false);
        let reason = state.net.disconnected.take();
        let shell = state.into_shell();
        let mut menu = MenuMode::new(shell, self.options.saves_dir.clone());
        if let Some(reason) = reason {
            menu.menu.show_join_error(format!("Отключено: {reason}"));
        }
        menu.shell.window.request_redraw();
        self.mode = Some(Mode::Menu(Box::new(menu)));
    }

    /// Сетевая игра: войти на сервер; не вышло — экран сетевой игры с причиной.
    fn join_server(&mut self, address: String, name: String) {
        let Some(Mode::Menu(menu)) = self.mode.take() else {
            return;
        };
        let mut shell = menu.shell;
        shell.settings.server_address = address.clone();
        shell.settings.player_name = name;
        shell.settings.save(SETTINGS_FILE.as_ref());
        self.mode = Some(self.connect(shell, address));
    }

    /// Меню с экраном «Подключение…»; вход на сервер идёт в фоне (`PendingJoin`), итог
    /// забирает `finish_join`.
    fn connect(&self, shell: Shell, address: String) -> Mode {
        let name = shell.settings.player_name.clone();
        let mut menu = MenuMode::new(shell, self.options.saves_dir.clone());
        menu.menu.show_connecting(&address);
        menu.pending = Some(PendingJoin::start(address, name));
        menu.shell.window.request_redraw();
        Mode::Menu(Box::new(menu))
    }

    /// Фоновое подключение закончилось: войти в мир или показать причину на экране сетевой игры.
    fn finish_join(&mut self, result: Result<(ClientLink, Welcome), String>) {
        let Some(Mode::Menu(mut menu)) = self.mode.take() else {
            return;
        };
        menu.pending = None;
        let (link, welcome) = match result {
            Ok(joined) => joined,
            Err(reason) => {
                tracing::warn!(%reason, "Не удалось войти на сервер");
                menu.menu.show_join_error(reason);
                self.mode = Some(Mode::Menu(menu));
                return;
            }
        };
        let (log_frames, dev) = (self.options.log_frames, self.options.dev);
        self.mode = Some(
            match State::enter_server(menu.shell, link, welcome, log_frames, dev) {
                Ok(mut state) => {
                    state.set_cursor_grab(state.screen == Screen::Playing);
                    state.window.request_redraw();
                    Mode::Game(Box::new(state))
                }
                Err(error) => {
                    let (shell, reason) = *error;
                    tracing::warn!(%reason, "Не удалось войти на сервер");
                    let mut menu = MenuMode::new(shell, self.options.saves_dir.clone());
                    menu.menu.show_join_error(reason);
                    menu.shell.window.request_redraw();
                    Mode::Menu(Box::new(menu))
                }
            },
        );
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
        renderer.set_quality(settings.render_quality());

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

struct State {
    window: Arc<Window>,
    renderer: Renderer,
    /// Мир клиента: сгенерирован здесь же, изменения игроков — с сервера.
    world: World,
    /// Название мира (имя каталога) — для заголовка окна.
    name: String,
    /// Встроенный сервер одиночной игры; `None` — игра на чужом сервере.
    server: Option<ServerHandle>,
    /// Связь с сервером: подключение, игроки, номера действий и предсказания, переносы.
    net: NetSession,
    /// Адрес для друзей, если свой мир открыт для сети.
    network_address: Option<String>,
    seed: u64,
    /// Загрузка мира клиента: что генерировать, светить и мешить, дальний рельеф, рабочие потоки.
    streaming: Streaming,
    camera: Camera,
    /// Тело игрока: движение считает клиент.
    player: Player,
    input: InputState,
    /// Режим, инвентарь, рука, сетка крафта — с сервера, с заранее применёнными кликами.
    gameplay: Gameplay,
    clock: WorldClock,
    /// Время суток остановлено на сервере (творческий режим, G).
    time_frozen: bool,
    weather: Weather,
    /// Погода у игрока: осадки по биому, намокание, молнии, шум дождя.
    weather_view: WeatherView,
    /// Молния из события сервера — для погоды у игрока на ближайшем кадре.
    strike: Option<IVec2>,
    /// Здоровье, сытость, воздух — с сервера.
    vitals: Vitals,
    particles: Particles,
    /// Сундук или печь, открытые в окне инвентаря, и их содержимое с сервера.
    open_container: Option<IVec3>,
    container: Option<Container>,
    /// Мобы, предметы и другие игроки: снимки сервера и их состояние на этот кадр.
    snapshots: Snapshots,
    entities: Sampled,
    /// Чат: пришедшие сообщения и набираемое.
    chat: Chat,
    /// Карта мира: масштаб, готовая и строящаяся картинка, каталог для PNG.
    map: MapScreen,
    /// Косметика кадра: затемнения и вспышки, шаги и всплески, анимации других игроков и мобов.
    effects: Effects,
    /// Биом под камерой: дымка, звуковой фон, северное сияние — плавно догоняют цель.
    surroundings: Surroundings,
    /// Игрок лежит в кровати (по слову сервера) и засыпает.
    sleep: Option<Sleep>,
    /// Игрок попросил встать с кровати и ждёт ответа сервера.
    leaving_bed: bool,
    audio: Audio,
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
    /// Рука от первого лица.
    hand: Hand,
    selection_changed: Instant,
    /// Короткая подсказка над хотбаром (режим, скорость полёта, время) и когда она появилась.
    notice: Option<(String, Instant)>,
    /// Последнее нажатие пробела — двойное включает полёт в творческом режиме.
    last_jump_press: Option<Instant>,
    generator: Arc<TerrainGenerator>,

    /// С vsync кадры идут по `RedrawRequested` — на macOS его доставляет цикл отображения AppKit
    /// с частотой монитора. Без vsync кадры рисуются прямо из `about_to_wait`, иначе AppKit
    /// всё равно ограничил бы их частотой монитора.
    vsync: bool,
    /// Окно полностью закрыто другими окнами или свёрнуто — кадры не рисуются.
    occluded: bool,
    /// Отладочные переключатели: оверлей F3, скрытый интерфейс F1, F5–F8, подсветка LOD.
    debug: DebugToggles,
    /// Открытая страница меню паузы.
    pause_page: hud::PausePage,
    /// Когда повторить кадр, если поверхность была недоступна.
    retry_at: Option<Instant>,

    last_frame: Instant,
    /// Замеры кадра для оверлея и `--log-frames`.
    stats: FrameTiming,
}

/// Загрузка мира клиента: что генерировать, светить и мешить, дальний рельеф, рабочие потоки.
pub(super) struct Streaming {
    pub(super) streamer: ChunkStreamer,
    pub(super) light_scheduler: LightScheduler,
    pub(super) mesh_scheduler: MeshScheduler,
    pub(super) lod: LodStreamer,
    pub(super) tasks: WorldTasks,
    /// Центр, для которого чанкам рядом уже заказан травяной декор.
    pub(super) decor_center: Option<IVec2>,
    /// Угол заказанной карты оттенков травы и листвы.
    pub(super) foliage_tint: Option<IVec2>,
    /// Момент запуска, пока не загружена и не отрисована начальная область.
    pub(super) initial_loading: Option<Instant>,
}

/// Генератор мира сервера: клиент генерирует столбцы сам (см. docs/multiplayer.md).
fn generator_for(welcome: &Welcome, dev: bool) -> TerrainGenerator {
    let options = WorldOptions {
        flat: welcome.flat,
        dev,
    };
    TerrainGenerator::with_options(welcome.seed, options)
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
    /// Одиночная игра: свой сервер в отдельном потоке и подключение к нему по каналам.
    fn new(shell: Shell, launch: &WorldLaunch, log_frames: bool, dev: bool) -> Self {
        let name = shell.settings.player_name.clone();
        let server = ServerHandle::start(ServerConfig {
            dir: launch.dir.clone(),
            seed: launch.seed,
            creative: launch.creative,
            owner: Some(name.clone()),
            world_threads: INTEGRATED_SERVER_THREADS,
            dev,
            flat: launch.flat,
        })
        .unwrap_or_else(|err| {
            panic!(
                "Не удалось открыть каталог мира {}: {err}",
                launch.dir.display()
            )
        });
        let link = server.connect_local();
        let welcome = remote::handshake(&link, &name)
            .unwrap_or_else(|reason| panic!("Встроенный сервер не принял игрока: {reason}"));
        if launch.seed_explicit && launch.seed != welcome.seed {
            tracing::warn!(
                saved = welcome.seed,
                requested = launch.seed,
                "У сохранённого мира свой seed, --seed игнорируется"
            );
        }
        Self::join(
            shell,
            link,
            welcome,
            Some(server),
            launch.dir.clone(),
            log_frames,
            dev,
        )
    }

    /// Сетевая игра на чужом сервере по готовому подключению (`PendingJoin`). Не вышло —
    /// окно и рендерер возвращаются с причиной.
    fn enter_server(
        shell: Shell,
        link: ClientLink,
        welcome: Welcome,
        log_frames: bool,
        dev: bool,
    ) -> Result<Self, Box<(Shell, String)>> {
        // Мир клиент генерирует сам: он должен совпасть с миром сервера до блока.
        if generator_for(&welcome, dev).fingerprint() != welcome.fingerprint {
            return Err(Box::new((
                shell,
                "Мир сервера генерируется иначе - нужна та же версия игры".into(),
            )));
        }
        Ok(Self::join(
            shell,
            link,
            welcome,
            None,
            PathBuf::from("maps"),
            log_frames,
            dev,
        ))
    }

    /// Начать игру по приветствию сервера.
    fn join(
        shell: Shell,
        link: ClientLink,
        welcome: Welcome,
        server: Option<ServerHandle>,
        map_dir: PathBuf,
        log_frames: bool,
        dev: bool,
    ) -> Self {
        let Shell {
            window,
            mut renderer,
            settings,
            audio,
            cursor_position,
            occluded,
        } = shell;
        renderer.set_crosshair_visible(true);
        let pixel_masks = renderer.pixel_masks();
        window.set_title(&format!("{WINDOW_TITLE} - {}", welcome.world_name));

        let seed = welcome.seed;
        let generator = Arc::new(generator_for(&welcome, dev));
        let tasks = spawn_world_tasks(generator.clone());
        tracing::info!(
            seed,
            world = %welcome.world_name,
            local = server.is_some(),
            view_distance = settings.view_distance,
            worker_threads = tasks.thread_count(),
            "Мир открыт"
        );

        let mut player = Player::new(welcome.position);
        player.flying = welcome.flying;
        let mut camera = Camera::looking_at(player.eye_position(), Vec3::ZERO);
        camera.yaw = welcome.yaw;
        camera.pitch = welcome.pitch;
        camera.fov_y = (settings.fov as f32).to_radians();
        let state = &welcome.state;
        let mut gameplay = Gameplay::new(state.mode, state.inventory.clone());
        gameplay.cursor_stack = state.cursor_stack;
        gameplay.craft_grid = state.craft_grid;
        let mut vitals = Vitals::new(state.health, state.food);
        vitals.air = state.air;

        let mut input = InputState::default();
        input.sensitivity = settings.sensitivity;

        let view_distance = settings.view_distance;
        let mut client = Self {
            window,
            renderer,
            world: World::default(),
            name: welcome.world_name.clone(),
            server,
            network_address: None,
            seed,
            camera,
            player,
            input,
            gameplay,
            clock: WorldClock {
                seconds: welcome.clock,
            },
            time_frozen: false,
            weather: welcome.weather.clone(),
            weather_view: WeatherView::new(seed),
            strike: None,
            vitals,
            particles: Particles::new(seed),
            open_container: None,
            container: None,
            snapshots: Snapshots::default(),
            entities: Sampled::default(),
            sleep: None,
            leaving_bed: false,
            audio,
            vsync: settings.vsync,
            settings,
            screen: Screen::Playing,
            cursor_grabbed: false,
            cursor_position,
            target: None,
            attack_held: false,
            mining: None,
            hand: Hand::default(),
            selection_changed: Instant::now(),
            notice: None,
            last_jump_press: None,
            generator: generator.clone(),
            occluded,
            pause_page: hud::PausePage::Main,
            retry_at: None,
            last_frame: Instant::now(),
            streaming: Streaming {
                streamer: ChunkStreamer::remote(view_distance),
                light_scheduler: LightScheduler::default(),
                mesh_scheduler: MeshScheduler::new(pixel_masks),
                lod: LodStreamer::new(),
                tasks,
                decor_center: None,
                foliage_tint: None,
                initial_loading: Some(Instant::now()),
            },
            net: NetSession {
                link,
                player_id: welcome.player,
                others: welcome.players.iter().cloned().collect(),
                seq: 0,
                acked: 0,
                predicted: HashMap::new(),
                teleport: 0,
                last_move: Instant::now(),
                last_heard: Instant::now(),
                pending_fall: None,
                paused_sent: false,
                disconnected: None,
            },
            chat: Chat {
                messages: VecDeque::new(),
                input: String::new(),
            },
            map: MapScreen {
                dir: map_dir,
                scale: 4,
                shown: None,
                job: None,
                exploration: Exploration::default(),
                stale: false,
                bed: None,
                camp: None,
                death: None,
                marks: Vec::new(),
                editing: None,
            },
            effects: Effects {
                rng: SplitMix64(seed),
                wake_fade: 0.0,
                damage_flash: 0.0,
                stride: 0.0,
                was_underwater: false,
                player_animators: HashMap::new(),
                remote_steps: HashMap::new(),
                mob_hurt: HashMap::new(),
                mob_animators: HashMap::new(),
            },
            surroundings: Surroundings {
                haze: ([1.0; 3], 1.0),
                haze_target: ([1.0; 3], 1.0),
                soundscape: Soundscape::Meadow,
                haze_sampled: Instant::now(),
                aurora: 0.0,
                aurora_target: 0.0,
                fireflies: 0.0,
            },
            debug: DebugToggles {
                overlay_visible: false,
                interface_hidden: false,
                view: DebugView::Normal,
                wireframe: false,
                chunk_borders: false,
                streaming_paused: false,
                lod_highlight: false,
            },
            stats: FrameTiming {
                frames: FrameStats::new(),
                summary: None,
                world_memory: WorldMemory::default(),
                occlusion_time: Duration::ZERO,
                log_frames,
                phases: [Duration::ZERO; 4],
                phase_frames: 0,
                render_stats: RenderStats::default(),
            },
        };
        if welcome.state.dead {
            client.screen = Screen::Dead;
        }
        client.apply_view_distance();
        client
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
        self.streaming.streamer.set_view_distance(view_distance);
        self.renderer.set_view_distance(view_distance);
        self.apply_lod();
    }

    /// Дальний рельеф по настройкам: кольца уровней, полоса перехода от чанков и туман.
    fn apply_lod(&mut self) {
        let (edge, blend) = lod_blend(&self.settings);
        let rings = self.settings.lod_rings();
        // Плитки нужны с начала полосы перехода, а для дальнего каскада теней — и под чанками.
        let shadow_tiles = rings.and(self.settings.render_quality().shadow_tiles());
        self.streaming
            .lod
            .configure(LodReach::new(edge, blend, shadow_tiles), rings);
        self.renderer.set_shadow_tiles(shadow_tiles);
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

    /// Выход из мира: сервер узнаёт последнее положение игрока; встроенный сервер
    /// сохраняет мир и останавливается (блокирует до окончания записи).
    fn save(&mut self) {
        if self.screen == Screen::Inventory {
            self.act(Action::CloseInventory);
        }
        self.send_move();
        if let Some(mut server) = self.server.take() {
            server.stop();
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
    /// Пауза одиночной игры останавливает сервер (сетевую — нет).
    fn set_screen(&mut self, screen: Screen) {
        if self.screen == Screen::Inventory && screen != Screen::Inventory {
            // Не поместившееся выбрасывает сервер, предмет придёт снимком.
            let _ = self.gameplay.close_inventory();
            self.open_container = None;
            self.container = None;
            self.act(Action::CloseInventory);
            self.audio.play(Sound::InventoryClose);
        }
        if screen == Screen::Inventory && self.screen != Screen::Inventory {
            self.audio.play(Sound::InventoryOpen);
        }
        if screen == Screen::Paused && self.screen != Screen::Paused {
            self.pause_page = hud::PausePage::Main;
        }
        self.screen = screen;
        self.sync_pause();
        self.input.reset();
        self.attack_held = false;
        self.mining = None;
        self.set_cursor_grab(screen == Screen::Playing);
    }

    /// Блок сломан: у себя — сразу (крошки, звук), правила и добыча — на сервере.
    fn break_block(&mut self) {
        let Some(hit) = self.target.as_ref() else {
            return;
        };
        let pos = hit.block;
        let block = self.world.block(pos);
        if block == BlockId::AIR || (block == BlockId::BEDROCK && !self.gameplay.is_creative()) {
            return;
        }
        self.particles.break_block(pos, block);
        if let Some(material) = block.def().material {
            self.audio.play(Sound::Break(material));
        }
        let seq = self.act(Action::Break(pos));
        self.predict(pos, BlockId::AIR, seq);
    }

    /// Что открыто в верхней части окна инвентаря.
    fn station(&self) -> Option<Station> {
        self.station_view().map(|view| view.station())
    }

    fn station_view(&self) -> Option<StationView> {
        if self.open_container.is_some() {
            // Пока сервер не прислал содержимое — пустой сундук или печь.
            return self.container.as_ref().map(|container| match container {
                Container::Chest(slots) => StationView::Chest(
                    **slots,
                    self.open_container
                        .map_or("Сундук", |pos| self.world.block(pos).def().name),
                ),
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

    /// Куда смотрит игрок — для действий на сервере.
    fn aim(&self) -> Aim {
        Aim {
            eye: self.camera.position,
            forward: self.camera.forward(),
            block: self.target.as_ref().map(|hit| (hit.block, hit.normal)),
        }
    }

    /// Моб под прицелом, если он ближе блока под прицелом.
    fn aimed_mob(&self) -> Option<MobView> {
        let (origin, direction) = (self.camera.position, self.camera.forward());
        let (mob, distance) = self
            .entities
            .mobs
            .iter()
            .filter(|mob| mob.death == 0.0)
            .filter_map(|mob| {
                let (min, max) = mob.aabb();
                ray_box(origin, direction, min, max)
                    .filter(|&t| t <= REACH)
                    .map(|t| (*mob, t))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        let block_distance = self.target.as_ref().and_then(|hit| {
            ray_box(
                origin,
                direction,
                hit.block.as_vec3(),
                hit.block.as_vec3() + Vec3::ONE,
            )
        });
        block_distance
            .is_none_or(|block| block >= distance)
            .then_some(mob)
    }

    /// Покормить животное под прицелом его едой (`MobKind::food`). `true` — просьба ушла на сервер.
    fn feed_mob(&mut self) -> bool {
        let held = self
            .gameplay
            .inventory
            .selected_stack()
            .map(|stack| stack.item);
        let Some(held) = held else {
            return false;
        };
        match self.aimed_mob() {
            Some(mob) if mob.kind.is_passive() && mob.kind.food() == held => {
                self.act(Action::FeedMob(mob.id));
                true
            }
            _ => false,
        }
    }

    /// Правая кнопка. Решает сервер (дверь, кровать, сундук, верстак, мотыга, семена, еда,
    /// блок); здесь — то, что видно сразу: окно сундука или верстака, поставленный блок.
    fn use_item(&mut self) {
        if self.feed_mob() {
            return;
        }
        let aim = self.aim();
        let seq = self.act(Action::Use(aim));
        let held = self
            .gameplay
            .inventory
            .selected_stack()
            .map(|stack| stack.item);
        if let Some((pos, _)) = aim.block
            && let Some(usage) = gameplay::block_use(&self.world, pos, held, self.gameplay.mode)
        {
            // Остальное (дверь, люк, костёр, кровать) меняет сервер — блок поверх не ставится.
            match usage {
                BlockUse::Container => {
                    self.set_screen(Screen::Inventory);
                    self.open_container = Some(pos);
                }
                BlockUse::CraftingTable => {
                    self.set_screen(Screen::Inventory);
                    self.gameplay.open_crafting(3);
                }
                _ => {}
            }
            return;
        }
        // Броня надевается сразу, как и на сервере (`Server::use_item`).
        if self.gameplay.equip_selected() {
            self.audio.play(Sound::Pickup);
            self.selection_changed = Instant::now();
            return;
        }
        self.predict_place(seq);
    }

    /// Обычный блок встаёт сразу, до ответа сервера; кровать, дверь и лестница — по ответу.
    fn predict_place(&mut self, seq: u32) {
        let Some(hit) = self.target.as_ref() else {
            return;
        };
        let Some(block) = self.gameplay.block_to_place() else {
            return;
        };
        if matches!(
            block.def().shape,
            BlockShape::Bed { .. } | BlockShape::Door { .. } | BlockShape::Ladder { .. }
        ) {
            return;
        }
        let Some((target, block)) = gameplay::placement(
            &self.world,
            hit.block,
            hit.normal,
            block,
            self.camera.forward(),
        ) else {
            return;
        };
        let loaded = self
            .streaming
            .streamer
            .is_loaded(column_of(ChunkPos::split(target).0));
        let blocks_player = block.is_solid()
            && (self.player.intersects_block(target)
                || self
                    .entities
                    .players
                    .iter()
                    .any(|other| Player::new(other.position).intersects_block(target)));
        if loaded && !blocks_player {
            self.predict(target, block, seq);
            self.gameplay.consume_placed();
            if let Some(material) = block.def().material {
                self.audio.play(Sound::Place(material));
            }
        }
    }

    fn pick_block(&mut self) {
        if let Some(hit) = self.target.as_ref() {
            let block = self.world.block(hit.block);
            self.gameplay.pick_block(block);
            self.act(Action::PickBlock(block));
            self.selection_changed = Instant::now();
        }
    }

    /// Строка сети в меню паузы: у своего мира — кнопка или адрес для друзей.
    fn network_hud(&self) -> Option<String> {
        self.server
            .as_ref()
            .map(|_| self.network_address.clone().unwrap_or_default())
    }

    /// Свой мир открывается для друзей: встроенный сервер принимает подключения.
    fn open_to_network(&mut self) {
        let Some(server) = &mut self.server else {
            return;
        };
        match server.open_to_network(tcp::DEFAULT_PORT) {
            Ok(address) => {
                let ip = tcp::local_address().unwrap_or_else(|| address.ip());
                let address = format!("{ip}:{}", address.port());
                self.network_address = Some(address.clone());
                tracing::info!(%address, "Мир открыт для сети");
                self.notify(format!("Мир открыт для сети: {address}"));
            }
            Err(err) => {
                tracing::error!("Не удалось открыть мир для сети: {err}");
                self.notify(format!("Не удалось открыть для сети: {err}"));
            }
        }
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

    /// Погода — на сервере; осадки у игрока (по биому или выбранные) — здесь.
    fn change_weather(&mut self, change: WeatherChange) {
        match change {
            WeatherChange::Precipitation(step) => self.weather_view.cycle_precipitation(step),
            change => {
                self.act(Action::Creative(CreativeCommand::Weather(change)));
            }
        }
    }

    /// Режим меняет сервер; полёт выключается, когда приходит выживание.
    fn toggle_mode(&mut self) {
        self.act(Action::ToggleMode);
    }

    fn notify(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), Instant::now()));
    }

    /// Шаг конвейера мира: заказать нужные столбцы, встроить готовые результаты рабочих потоков,
    /// отправить изменённые чанки на мешинг.
    fn update_world(&mut self) {
        if !self.debug.streaming_paused {
            self.streaming.streamer.update(
                &mut self.world,
                &self.streaming.tasks,
                self.camera.position,
            );
            self.request_decor();
            self.request_foliage_tint();
            for tile in self
                .streaming
                .lod
                .update(self.streaming.streamer.center(), &self.streaming.tasks)
            {
                self.renderer.remove_lod_tile(tile);
            }
        }
        // Столбцы с правками игроков — в дальний рельеф.
        for column in self.streaming.streamer.take_edited() {
            self.streaming.lod.compress(column, &self.streaming.tasks);
        }
        if let Some(center) = self.streaming.streamer.center() {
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
        // Сгенерированные столбцы ждут изменений игроков с сервера.
        self.send_column_requests();

        self.streaming.light_scheduler.dispatch(
            &mut self.world,
            &self.streaming.streamer,
            &self.streaming.tasks,
            LIGHT_DISPATCH_BUDGET,
        );
        let removed = self.streaming.mesh_scheduler.dispatch(
            &mut self.world,
            &self.streaming.streamer,
            &self.streaming.tasks,
            MESH_DISPATCH_BUDGET,
        );
        for (pos, visibility) in removed {
            self.renderer.remove_chunk_mesh(pos);
            self.renderer.set_chunk_visibility(pos, visibility);
        }

        let idle = self.streaming.streamer.pending_columns() == 0
            && self.streaming.light_scheduler.in_flight() == 0
            && self.streaming.mesh_scheduler.in_flight() == 0
            && self.world.light_dirty_count() == 0
            && self.world.dirty_count() == 0;
        if idle && let Some(start) = self.streaming.initial_loading.take() {
            tracing::info!(
                elapsed = ?start.elapsed(),
                columns = self.streaming.streamer.loaded_columns(),
                chunks = self.world.chunk_count(),
                "Начальная область загружена"
            );
        }
    }

    /// Множитель небесного света: время суток и тучи.
    fn daylight(&self) -> f32 {
        self.clock.daylight() * self.weather.daylight_factor()
    }

    /// Туман на рассвете после дождя (`Phenomenon::Mist`): густой в низинах, с высоты
    /// холмов его почти нет.
    fn mist(&self) -> f32 {
        let strength = self
            .weather
            .phenomena
            .strength(Phenomenon::Mist, self.clock.seconds);
        let height = self.camera.position.y - (SEA_LEVEL + MIST_LOW) as f32;
        strength * (1.0 - (height / MIST_HIGH).clamp(0.0, 1.0))
    }

    /// Северное сияние: обычное в холодных биомах, большое (`Phenomenon::Aurora`) — везде
    /// и ярче.
    fn aurora(&self) -> f32 {
        let great = self
            .weather
            .phenomena
            .strength(Phenomenon::Aurora, self.clock.seconds);
        self.surroundings.aurora + great * GREAT_AURORA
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

    /// Ослабление света в руке за блок: фонарь в руке светит дальше факела.
    fn held_falloff(&self) -> f32 {
        let lantern = self
            .gameplay
            .inventory
            .selected_stack()
            .is_some_and(|stack| stack.item == ItemId::LANTERN);
        if lantern { LANTERN_FALLOFF } else { 1.0 }
    }

    /// Дымка биома под камерой: раз в полсекунды берётся биом, к его дымке текущая плавно
    /// подтягивается за несколько секунд — на границе биомов без скачка.
    fn update_haze(&mut self, dt: f32) {
        if self.surroundings.haze_sampled.elapsed() >= HAZE_SAMPLE_PERIOD {
            self.surroundings.haze_sampled = Instant::now();
            let camera = self.camera.position.floor().as_ivec3();
            let biome = self.generator.biome_at(camera.x, camera.z);
            self.surroundings.haze_target = biome.haze();
            self.surroundings.aurora_target = biome.aurora();
            self.surroundings.fireflies = biome.fireflies();
            self.weather_view.biome_precipitation = biome.precipitation();
            self.surroundings.soundscape = biome.soundscape();
        }
        let blend = 1.0 - (-dt * 0.7).exp();
        let ((color, density), (target_color, target_density)) =
            (&mut self.surroundings.haze, self.surroundings.haze_target);
        for (channel, target) in color.iter_mut().zip(target_color) {
            *channel += (target - *channel) * blend;
        }
        *density += (target_density - *density) * blend;
        self.surroundings.aurora +=
            (self.surroundings.aurora_target - self.surroundings.aurora) * blend;
    }

    /// Карта оттенков травы и листвы центрируется на игроке и заказывается заново, когда
    /// он отходит от её центра на четверть стороны.
    fn request_foliage_tint(&mut self) {
        let side = TINT_MAP_SIZE as i32 * TINT_TEXEL;
        let camera = self.camera.position.floor().as_ivec3();
        let camera = IVec2::new(camera.x, camera.z);
        if let Some(origin) = self.streaming.foliage_tint
            && (camera - (origin + IVec2::splat(side / 2)))
                .abs()
                .max_element()
                < side / 4
        {
            return;
        }
        // Угол по сетке в 64 блока: при движении туда-обратно карта не пересчитывается.
        let origin = (camera - IVec2::splat(side / 2)).div_euclid(IVec2::splat(64)) * 64;
        self.streaming.foliage_tint = Some(origin);
        self.streaming
            .tasks
            .submit(WorldJob::FoliageTint(origin), 0);
    }

    /// Игрок перешёл в другой столбец: чанки, вошедшие в радиус декора без травы,
    /// перестраиваются с ней (и с пиксельными растениями); вышедшие дальше радиуса на
    /// столбец (запас — чтобы на границе не перестраивать туда-обратно) — без них.
    fn request_decor(&mut self) {
        let center = self.streaming.streamer.center();
        if center == self.streaming.decor_center {
            return;
        }
        self.streaming.decor_center = center;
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
        for pos in self.renderer.decor_chunks_outside(center, DECOR_RADIUS + 1) {
            self.world.mark_dirty_if_loaded(pos);
        }
    }

    fn apply_task_results(&mut self) {
        let started = Instant::now();
        while started.elapsed() < RESULTS_BUDGET {
            let Some(result) = self.streaming.tasks.try_recv() else {
                break;
            };
            match result {
                WorldJobResult::Generated { column, chunks } => {
                    self.streaming
                        .streamer
                        .on_generated(&mut self.world, column, chunks);
                }
                WorldJobResult::Lit {
                    column,
                    revision,
                    light,
                } => {
                    if self.streaming.light_scheduler.accept(column, revision)
                        && self.streaming.streamer.is_loaded(column)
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
                    if self.streaming.mesh_scheduler.accept(pos, revision) {
                        self.renderer.upload_chunk_mesh(pos, &mesh, decor);
                    }
                }
                WorldJobResult::Lod {
                    tile,
                    revision,
                    mesh,
                } => {
                    if self.streaming.lod.accept(tile, revision) {
                        self.renderer.upload_lod_tile(tile, &mesh);
                    }
                }
                WorldJobResult::LodEdit {
                    column,
                    revision,
                    edit,
                } => {
                    self.streaming
                        .lod
                        .accept_edit(column, revision, *edit, &self.streaming.tasks);
                }
                WorldJobResult::FoliageTint { origin, pixels } => {
                    if self.streaming.foliage_tint == Some(origin) {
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
        self.poll_server();
        // Пауза останавливает игрока; пока столбец под ним не загружен, мир под ним пуст.
        // Время и погоду ведёт сервер, здесь они только идут между его снимками.
        let ground_column = column_of(ChunkPos::split(self.player.position.floor().as_ivec3()).0);
        let dt = frame_time.as_secs_f32().min(MAX_FRAME_DT);
        if self.screen != Screen::Paused {
            if !self.time_frozen {
                self.clock.advance(dt);
            }
            let strike = self.strike.take();
            self.weather_view.update(
                dt,
                &self.weather,
                strike,
                &self.world,
                self.player.eye_position(),
                &mut self.audio,
            );
            if let Some(sleep) = &mut self.sleep {
                sleep.update(dt);
                let movement = self.input.movement();
                if movement.forward != 0.0 || movement.strafe != 0.0 || movement.jump {
                    self.leave_bed();
                }
            } else if self.streaming.streamer.is_loaded(ground_column)
                && self.screen != Screen::Dead
            {
                let before = self.player.position;
                let was_on_ground = self.player.on_ground;
                self.player.glider = !self.gameplay.is_creative()
                    && self.gameplay.inventory.selected_stack().map(|stack| stack.item)
                        == Some(ItemId::GLIDER);
                self.player
                    .update(&self.world, &self.input.movement(), self.camera.yaw, dt);
                if was_on_ground
                    && !self.player.on_ground
                    && self.player.velocity.y > 0.0
                    && !self.player.flying
                {
                    let below = (before - Vec3::Y * 0.1).floor().as_ivec3();
                    if let Some(material) = self.world.block(below).def().material {
                        self.audio.play(Sound::Jump(material));
                    }
                }
                self.play_footsteps(before);
                self.land();
            }
            self.effects.damage_flash = (self.effects.damage_flash - dt * 1.5).max(0.0);
            self.mob_hearts(dt);
            self.particles.density = self.settings.particle_density();
            self.update_particles(dt);
            self.update_hands(dt);
            self.entity_effects(dt);
        }
        self.send_move_if_due();
        self.audio.update(dt);
        if self.sleep.is_none() {
            self.effects.wake_fade = sleep::wake_fade(self.effects.wake_fade, dt);
        }
        let simulated = Instant::now();
        self.camera.position = self.sleep.map_or_else(
            || self.player.eye_position() + self.hand.view_bob(self.camera.forward()),
            |sleep| sleep.eye(),
        );
        let underwater = self
            .world
            .liquid_at(self.camera.position)
            .is_some_and(BlockId::is_water);
        self.update_ambience(underwater);
        if underwater && !self.effects.was_underwater {
            self.audio.play(Sound::Splash);
            let surface = self.camera.position.floor() + Vec3::new(0.0, 1.0, 0.0);
            self.particles.splash(Vec3::new(
                self.camera.position.x,
                surface.y,
                self.camera.position.z,
            ));
        }
        self.effects.was_underwater = underwater;
        if underwater && self.screen != Screen::Paused {
            // Выдох у лица: чаще, когда воздух кончается.
            let mouth = self.camera.position + self.camera.forward() * 0.3 - Vec3::Y * 0.15;
            let rate = if self.vitals.air < MAX_AIR * 0.3 {
                6.0
            } else {
                1.5
            };
            self.particles
                .bubbles(mouth, rate, frame_time.as_secs_f32().min(MAX_FRAME_DT));
        }
        self.update_haze(frame_time.as_secs_f32().min(MAX_FRAME_DT));
        let (haze, haze_density) = self.surroundings.haze;
        let sky = self.sky_color();
        let overcast = self.weather.rain();
        self.renderer.set_atmosphere(Atmosphere {
            sky_color: std::array::from_fn(|i| sky[i] * haze[i]),
            daylight: self.daylight() + self.weather_view.flash() * 0.6,
            time: self.clock.seconds,
            sun_angle: self.clock.sun_angle(),
            underwater,
            water_surface: self.water_surface(underwater),
            // В дождь туман ближе; в туманное утро — ещё ближе в низинах.
            haze_density: haze_density * (1.0 - 0.4 * overcast) * (1.0 - 0.6 * self.mist()),
            mist: self.mist(),
            held_light: self.held_light(),
            held_falloff: self.held_falloff(),
            overcast,
            wetness: self.weather_view.wetness(),
            rain: self.weather_view.rain(),
            aurora: self.aurora(),
        });
        self.renderer
            .set_weather(self.weather_view.strips(self.camera.position, underwater));
        self.update_world();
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
        self.renderer.set_particles(self.particle_instances());
        self.renderer.set_models(self.models());
        let mut world_items = self.dropped_items();
        world_items.extend(self.held_items());
        self.renderer.set_items(world_items, self.hand_items());
        self.renderer
            .set_outline(self.target.as_ref().map(|hit| hit.block));
        let cracks = self.crack_boxes();
        self.renderer.set_cracks(&cracks);
        let camera_chunk = self
            .camera
            .position
            .floor()
            .as_ivec3()
            .div_euclid(IVec3::splat(CHUNK_SIZE as i32));
        self.renderer
            .set_chunk_borders(self.debug.chunk_borders.then_some(camera_chunk));
        self.build_ui();
        let ui_done = Instant::now();
        let camera_block = self.camera.position.floor().as_ivec3();
        self.renderer
            .set_occlusion_enabled(!self.world.block(camera_block).is_opaque());
        self.renderer
            .update_gi_world(&self.world, self.camera.position);
        self.stats.render_stats = self.renderer.render(&self.camera);
        if let Some(time) = self.stats.render_stats.occlusion_time {
            self.stats.occlusion_time = time;
        }
        // Отрисовка без ожидания свободного кадра поверхности.
        let render_time = ui_done
            .elapsed()
            .saturating_sub(self.stats.render_stats.surface_wait);
        for (phase, time) in self.stats.phases.iter_mut().zip([
            simulated - now,
            world_done - simulated,
            ui_done - world_done,
            render_time,
        ]) {
            *phase += time;
        }
        self.stats.phase_frames += 1;

        match self.stats.render_stats.outcome {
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
        let cpu_time = now
            .elapsed()
            .saturating_sub(self.stats.render_stats.surface_wait);
        if self.stats.render_stats.outcome == FrameOutcome::Presented
            && let Some(summary) = self.stats.frames.record(
                frame_time,
                cpu_time,
                self.stats.render_stats.surface_wait,
                self.stats.render_stats.gpu_time,
            )
        {
            if self.stats.log_frames {
                let frames = self.stats.phase_frames.max(1);
                let [simulation, world, ui, render] = self
                    .stats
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
                    self.stats.render_stats.visible_chunks,
                    self.stats.render_stats.total_chunks,
                    self.stats.render_stats.occluded_chunks,
                    self.stats.occlusion_time.as_secs_f32() * 1000.0,
                    self.stats.render_stats.triangles / 1000,
                );
                self.stats.phases = [Duration::ZERO; 4];
                self.stats.phase_frames = 0;
            }
            self.stats.summary = Some(summary);
            self.stats.world_memory = self.world.memory_usage();
        }
    }

    /// `Q`: выбросить предмет из выбранного слота вперёд.
    fn throw_selected(&mut self) {
        if self.gameplay.inventory.take_selected().is_some() {
            let aim = self.aim();
            self.act(Action::Throw(aim));
            self.audio.play(Sound::Throw);
        }
    }

    /// Удар по мобу под прицелом, если он ближе блока. `false` — мобов на прицеле нет.
    fn attack_mob(&mut self) -> bool {
        let Some(mob) = self.aimed_mob() else {
            return false;
        };
        self.act(Action::AttackMob(mob.id));
        true
    }

    /// Освещённость точки с учётом времени суток — для спрайтов и моделей.
    fn brightness_at(&self, position: Vec3) -> f32 {
        let light = self.world.light_at(position.floor().as_ivec3());
        let sky = 0.8f32.powi(15 - lighting::sky_of(light) as i32) * self.daylight();
        let block = 0.8f32.powi(15 - lighting::block_of(light) as i32);
        sky.max(block).max(0.06)
    }

    /// Высота поверхности воды над камерой под водой (не дальше 64 блоков вверх).
    fn water_surface(&self, underwater: bool) -> f32 {
        if !underwater {
            return 0.0;
        }
        let mut cell = self.camera.position.floor().as_ivec3();
        for _ in 0..64 {
            let above = self.world.block(cell + IVec3::Y);
            if !above.is_water() {
                // Поверхность — по высоте верхней клетки воды (течение ниже источника).
                let block = self.world.block(cell);
                let height = block.liquid().map_or(16, |liquid| liquid.height(block));
                return cell.y as f32 + f32::from(height) / 16.0;
            }
            cell += IVec3::Y;
        }
        cell.y as f32
    }

    /// Трещины: свой добываемый блок и блоки, которые добывают другие игроки (по
    /// снимкам), — по частям формы блока.
    fn crack_boxes(&self) -> Vec<CrackBox> {
        let own = self
            .mining
            .map(|(pos, progress)| (pos, crack_stage(progress)));
        let others = self
            .entities
            .players
            .iter()
            .filter_map(|player| player.mining);
        let mut boxes = Vec::new();
        for (pos, stage) in own.into_iter().chain(others) {
            if self.world.block(pos) == BlockId::AIR {
                continue;
            }
            for cuboid in shape::target_boxes(&self.world, pos).iter() {
                let (min, max) = cuboid.world(pos);
                boxes.push(CrackBox { min, max, stage });
            }
        }
        boxes
    }

    fn respawn(&mut self) {
        self.act(Action::Respawn);
        self.effects.damage_flash = 0.0;
        self.set_screen(Screen::Playing);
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
            && let Some(material) = self.world.block(pos).def().material
        {
            self.audio.play(Sound::Hit(material));
            // Кирка по камню и рудам высекает искры.
            let pickaxe = held.is_some_and(|item| {
                matches!(item.def().kind, ItemKind::Tool(ToolKind::Pickaxe, _))
            });
            if pickaxe
                && material == Material::Stone
                && let Some(hit) = &self.target
            {
                // Точка попадания взгляда на грани.
                let normal = hit.normal.as_vec3();
                let face = pos.as_vec3() + Vec3::splat(0.5) + normal * 0.5;
                let (eye, forward) = (self.camera.position, self.camera.forward());
                let along = forward.dot(normal);
                let point = if along.abs() > 1e-3 {
                    eye + forward * ((face - eye).dot(normal) / along)
                } else {
                    face
                };
                let point = point.clamp(pos.as_vec3(), pos.as_vec3() + Vec3::ONE);
                self.particles.pick_sparks(point, normal);
            }
        }
        if progress >= 1.0 {
            self.break_block();
            self.mining = None;
        } else {
            self.mining = Some((pos, progress));
            // Крошки с грани под прицелом, около десятка в секунду.
            if self.effects.rng.next() % 1000 < (dt * 12_000.0) as u64
                && let Some(hit) = &self.target
            {
                let normal = hit.normal.as_vec3();
                let point = pos.as_vec3() + Vec3::splat(0.5) + normal * 0.5;
                self.particles
                    .mining(pos, self.world.block(pos), point, normal);
            }
        }
    }

    fn build_ui(&mut self) {
        self.poll_map();
        let on_map = self.screen == Screen::Map;
        let map_rect = (on_map && self.map.shown.is_some())
            .then(|| hud::map_rect(self.renderer.ui_begin().size()));
        self.renderer.set_map_rect(map_rect);
        let map_hover = on_map.then(|| self.map_hover()).flatten();
        let map_marks = if on_map { self.map_marks() } else { Vec::new() };
        let map_labels = if on_map { self.map_labels() } else { Vec::new() };
        let mut ui = self.renderer.ui_begin();
        let debug_lines = self.debug.overlay_visible.then(|| self.overlay_lines());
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
                scale: self.map.scale,
                building: self.map.job.is_some(),
                hover: map_hover.as_deref(),
                creative: self.gameplay.is_creative(),
                marks: &map_marks,
                labels: &map_labels,
            }),
            vitals: (!self.gameplay.is_creative()).then_some((
                self.vitals.health.ceil() as u8,
                self.vitals.food.ceil() as u8,
            )),
            air: (self.vitals.air < MAX_AIR).then(|| self.vitals.air.ceil() as u8),
            warmth: (self.vitals.warmth < MAX_WARMTH).then(|| self.vitals.warmth.ceil() as u8),
            water: (self.vitals.water < MAX_WATER).then(|| self.vitals.water.ceil() as u8),
            damage_flash: self.effects.damage_flash,
            sleep_fade: self
                .sleep
                .map_or(self.effects.wake_fade, |sleep| sleep.fade()),
            station: self.station_view(),
            weather: self.weather_hud(),
            network: self.network_hud(),
            pause_page: self.pause_page,
            chat: self.chat_lines(),
            chat_input: (self.screen == Screen::Chat).then_some(self.chat.input.as_str()),
            name_tags: self.name_tags(ui.size()),
        };
        // F1 прячет интерфейс только в игре: экраны паузы, инвентаря и чата видны всегда.
        if !(self.debug.interface_hidden && self.screen == Screen::Playing) {
            hud::draw(&mut ui, &view);
        }
        self.renderer.set_ui(&ui);
    }

    /// Окно снова видно: рисование возобновляется без скачка времени кадра.
    fn set_occluded(&mut self, occluded: bool) {
        if self.occluded == occluded {
            return;
        }
        self.occluded = occluded;
        tracing::debug!(occluded, "Видимость окна изменилась");
        self.sync_pause();
        if !occluded {
            self.last_frame = Instant::now();
            self.stats.frames = FrameStats::new();
            self.window.request_redraw();
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.mode.is_some() {
            return;
        }

        let mut shell = Shell::new(event_loop, self.options.vsync);
        if let Some(name) = &self.options.player_name {
            if crate::server::valid_name(name) {
                shell.settings.player_name = name.clone();
            } else {
                tracing::warn!(%name, "Имя - до 16 букв, цифр, _ и -; используется имя из настроек");
            }
        }
        shell.window.request_redraw();
        self.mode = Some(match (&self.options.world, &self.options.connect) {
            (_, Some(address)) => self.connect(shell, address.clone()),
            (Some(launch), None) => Mode::Game(Box::new(State::new(
                shell,
                launch,
                self.options.log_frames,
                self.options.dev,
            ))),
            (None, None) => Mode::Menu(Box::new(MenuMode::new(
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
        if let Some(Mode::Menu(menu)) = &self.mode
            && let Some(result) = menu.pending.as_ref().and_then(PendingJoin::poll)
        {
            self.finish_join(result);
        }
        let (window, retry_at) = match self.mode.as_mut() {
            None => return,
            Some(Mode::Menu(menu)) => {
                if menu.shell.occluded {
                    // Свёрнутое меню не рисует, но ждёт итога подключения.
                    event_loop.set_control_flow(match menu.pending {
                        Some(_) => ControlFlow::WaitUntil(Instant::now() + OCCLUDED_NETWORK_PERIOD),
                        None => ControlFlow::Wait,
                    });
                    return;
                }
                (&menu.shell.window, &mut menu.retry_at)
            }
            Some(Mode::Game(state)) => {
                if state.occluded {
                    // Кадры не рисуются, но связь с сервером идёт: сообщения не копятся,
                    // сервер видит, что игрок на месте.
                    state.network_idle();
                    if state.net.disconnected.is_some() {
                        self.leave_world();
                        return;
                    }
                    event_loop.set_control_flow(ControlFlow::WaitUntil(
                        Instant::now() + OCCLUDED_NETWORK_PERIOD,
                    ));
                    return;
                }
                if state.retry_at.is_none() && !state.vsync {
                    state.redraw();
                    if state.net.disconnected.is_some() {
                        self.leave_world();
                    }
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
                Request::None if state.net.disconnected.is_some() => self.leave_world(),
                Request::None => {}
                Request::ToMenu => self.leave_world(),
                Request::Exit => event_loop.exit(),
            },
            Some(Mode::Menu(menu)) => match menu.window_event(event) {
                MenuRequest::Play(launch) => self.enter_world(&launch),
                MenuRequest::Join { address, name } => self.join_server(address, name),
                MenuRequest::CancelJoin => menu.pending = None,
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
