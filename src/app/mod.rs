mod remote;

#[cfg(test)]
pub use remote::handshake;

use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use glam::{IVec2, IVec3, Vec2, Vec3};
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
    audio::{Ambience, Audio, Sound},
    containers::{Container, has_container},
    frame_stats::{FrameStats, FrameSummary},
    gameplay::{self, Gameplay},
    hand::{self, Hand},
    hud::{
        self, CraftingView, HudView, InventoryTarget, PauseAction, Screen, Station, StationView,
        WeatherChange, WeatherHud,
    },
    input::InputState,
    items::{ClickButton, ItemId, ItemKind, ToolKind},
    menu::{Menu, MenuRequest},
    mob_models::{Idle, mob_boxes, player_boxes, player_item},
    net::{
        ClientLink,
        protocol::{
            Action, Aim, ClientMessage, CreativeCommand, EntityId, MobView, PlayerId, Welcome,
        },
        snapshots::{Sampled, Snapshots},
        tcp,
    },
    renderer::{
        Atmosphere, Camera, CrackBox, DebugView, FrameOutcome, ItemDraw, MAP_SIZE, ModelBox,
        ParticleInstance, RenderStats, Renderer, TINT_MAP_SIZE, TINT_TEXEL, has_glyph,
    },
    server::{ServerConfig, ServerHandle},
    settings::{SETTINGS_FILE, SettingChange, Settings},
    simulation::{
        particles::Particles,
        player::Player,
        sleep::{self, Sleep},
        time::WorldClock,
        vitals::{MAX_AIR, Vitals},
        weather::Weather,
    },
    streaming::{
        ChunkStreamer, LightScheduler, LodStreamer, MeshScheduler, WorldJob, WorldJobResult,
        WorldTasks, column_of, spawn_world_tasks,
    },
    weather_view::WeatherView,
    world::{
        MAX_CHUNK_Y, MIN_CHUNK_Y, WORLD_MAX_Y, WORLD_MIN_Y, World, WorldMemory,
        block::{BlockId, BlockShape, Material},
        chunk::{CHUNK_SIZE, ChunkPos},
        fixtures,
        generation::{Precipitation, SEA_LEVEL, Soundscape, TerrainGenerator, WorldOptions},
        lighting,
        map::{self, MapView},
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
        let reason = state.disconnected.take();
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
        self.mode = Some(self.connect(shell, &address));
    }

    fn connect(&self, shell: Shell, address: &str) -> Mode {
        match State::connect(shell, address, self.options.log_frames, self.options.dev) {
            Ok(mut state) => {
                state.set_cursor_grab(state.screen == Screen::Playing);
                state.window.request_redraw();
                Mode::Game(Box::new(state))
            }
            Err(error) => {
                let (shell, reason) = *error;
                tracing::warn!(%address, %reason, "Не удалось войти на сервер");
                let mut menu = MenuMode::new(shell, self.options.saves_dir.clone());
                menu.menu.show_join_error(reason);
                menu.shell.window.request_redraw();
                Mode::Menu(Box::new(menu))
            }
        }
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
        renderer.set_wind(settings.wind());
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
        let mut menu = Menu::new(saves);
        menu.set_network(&shell.settings);
        Self {
            shell,
            menu,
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
                    SettingChange::Effects(_) => {
                        let wind = self.shell.settings.wind();
                        self.shell.renderer.set_wind(wind);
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
    /// Мир клиента: сгенерирован здесь же, изменения игроков — с сервера.
    world: World,
    /// Название мира (имя каталога) — для заголовка окна.
    name: String,
    /// Встроенный сервер одиночной игры; `None` — игра на чужом сервере.
    server: Option<ServerHandle>,
    link: ClientLink,
    /// Куда сохранять картинки карты.
    map_dir: PathBuf,
    /// Адрес для друзей, если свой мир открыт для сети.
    network_address: Option<String>,
    seed: u64,
    streamer: ChunkStreamer,
    light_scheduler: LightScheduler,
    lod: LodStreamer,
    /// Центр, для которого чанкам рядом уже заказан травяной декор.
    decor_center: Option<IVec2>,
    mesh_scheduler: MeshScheduler,
    tasks: WorldTasks,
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
    strike: Option<Vec2>,
    /// Здоровье, сытость, воздух — с сервера.
    vitals: Vitals,
    particles: Particles,
    /// Сундук или печь, открытые в окне инвентаря, и их содержимое с сервера.
    open_container: Option<IVec3>,
    container: Option<Container>,
    /// Мобы, предметы и другие игроки: снимки сервера и их состояние на этот кадр.
    snapshots: Snapshots,
    entities: Sampled,
    /// Свой номер на сервере и имена других игроков.
    player_id: PlayerId,
    others: HashMap<PlayerId, String>,
    /// Сообщения чата (и входы-выходы игроков) и когда они пришли; набираемое сообщение.
    chat: VecDeque<(String, Instant)>,
    chat_input: String,
    /// Номер последнего отправленного действия, последнего подтверждённого и клетки,
    /// изменённые до подтверждения.
    seq: u32,
    acked: u32,
    predicted: HashMap<IVec3, u32>,
    /// Последний принятый перенос с сервера.
    teleport: u32,
    last_move: Instant,
    /// Когда сервер присылал что-нибудь последний раз.
    last_heard: Instant,
    /// Падение, о котором сервер ещё не знает.
    pending_fall: Option<f32>,
    /// Пауза, о которой знает сервер.
    paused_sent: bool,
    /// Сервер закрыл подключение — выйти в меню.
    disconnected: Option<String>,
    /// Случайность косметики: сердечки, крошки.
    rng: SplitMix64,
    /// Игрок лежит в кровати (по слову сервера) и засыпает.
    sleep: Option<Sleep>,
    /// Игрок попросил встать с кровати и ждёт ответа сервера.
    leaving_bed: bool,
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
    /// Рука от первого лица и замахи других игроков: последний счётчик и сколько секунд
    /// прошло с начала замаха.
    hand: Hand,
    remote_swings: HashMap<PlayerId, (u16, f32)>,
    /// Фаза шага других игроков с прошлого кадра (крошки из-под ног бегущих) и вспышка
    /// удара мобов (новый удар — частицы).
    remote_steps: HashMap<PlayerId, f32>,
    mob_hurt: HashMap<EntityId, f32>,
    /// Фаза шага моба в прошлом кадре и сколько секунд он стоит — для анимации на месте.
    mob_still: HashMap<EntityId, (f32, f32)>,
    selection_changed: Instant,
    /// Короткая подсказка над хотбаром (режим, скорость полёта, время) и когда она появилась.
    notice: Option<(String, Instant)>,
    /// Последнее нажатие пробела — двойное включает полёт в творческом режиме.
    last_jump_press: Option<Instant>,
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
    /// F1: интерфейс, прицел и рука спрятаны (для снимков экрана).
    interface_hidden: bool,
    /// Отладка: режим отображения (F5), каркас (F6), границы чанков (F7), пауза загрузки
    /// мира (F8) — смотреть отсечение и LOD со стороны.
    debug_view: DebugView,
    wireframe: bool,
    chunk_borders: bool,
    streaming_paused: bool,
    /// Когда повторить кадр, если поверхность была недоступна.
    retry_at: Option<Instant>,

    last_frame: Instant,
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

    /// Сетевая игра на чужом сервере. Не вышло — окно и рендерер возвращаются с причиной.
    fn connect(
        shell: Shell,
        address: &str,
        log_frames: bool,
        dev: bool,
    ) -> Result<Self, Box<(Shell, String)>> {
        let name = shell.settings.player_name.clone();
        let link = match tcp::connect(address) {
            Ok(link) => link,
            Err(err) => {
                return Err(Box::new((shell, format!("Не удалось подключиться: {err}"))));
            }
        };
        let welcome = match remote::handshake(&link, &name) {
            Ok(welcome) => welcome,
            Err(reason) => return Err(Box::new((shell, reason))),
        };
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

        let mut client = Self {
            window,
            renderer,
            world: World::default(),
            name: welcome.world_name.clone(),
            server,
            link,
            map_dir,
            network_address: None,
            seed,
            streamer: ChunkStreamer::remote(settings.view_distance),
            light_scheduler: LightScheduler::default(),
            lod: LodStreamer::new(),
            decor_center: None,
            mesh_scheduler: MeshScheduler::default(),
            tasks,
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
            player_id: welcome.player,
            others: welcome.players.iter().cloned().collect(),
            chat: VecDeque::new(),
            chat_input: String::new(),
            seq: 0,
            acked: 0,
            predicted: HashMap::new(),
            teleport: 0,
            last_move: Instant::now(),
            last_heard: Instant::now(),
            pending_fall: None,
            paused_sent: false,
            disconnected: None,
            rng: SplitMix64(seed),
            sleep: None,
            leaving_bed: false,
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
            hand: Hand::default(),
            remote_swings: HashMap::new(),
            remote_steps: HashMap::new(),
            mob_hurt: HashMap::new(),
            mob_still: HashMap::new(),
            selection_changed: Instant::now(),
            notice: None,
            last_jump_press: None,
            lod_highlight: false,
            generator: generator.clone(),
            map_scale: 4,
            map_shown: None,
            map_job: None,
            occluded,
            overlay_visible: false,
            interface_hidden: false,
            debug_view: DebugView::Normal,
            wireframe: false,
            chunk_borders: false,
            streaming_paused: false,
            retry_at: None,
            last_frame: Instant::now(),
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

    /// Покормить пшеницей животное под прицелом. `true` — просьба ушла на сервер.
    fn feed_mob(&mut self) -> bool {
        let held = self
            .gameplay
            .inventory
            .selected_stack()
            .map(|stack| stack.item);
        if held != Some(ItemId::WHEAT) {
            return false;
        }
        match self.aimed_mob() {
            Some(mob) if mob.kind.is_passive() => {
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
        if let Some((pos, _)) = aim.block {
            let block = self.world.block(pos);
            let held = self
                .gameplay
                .inventory
                .selected_stack()
                .map(|stack| stack.item);
            if fixtures::door_at(&self.world, pos).is_some()
                || sleep::bed_at(&self.world, pos).is_some()
                || gameplay::campfire_toggle(block, held).is_some()
                || block.trapdoor_part().is_some()
            {
                return;
            }
            if has_container(block) {
                self.set_screen(Screen::Inventory);
                self.open_container = Some(pos);
                return;
            }
            if block == BlockId::CRAFTING_TABLE && !self.gameplay.is_creative() {
                self.set_screen(Screen::Inventory);
                self.gameplay.open_crafting(3);
                return;
            }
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
            self.gameplay.inventory.selected = slot;
            self.act(Action::SelectSlot(slot as u8));
        }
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
                if matches!(button, MouseButton::Left | MouseButton::Right) {
                    self.hand.swing();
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
                    (InventoryTarget::Container(slot), Some(_)) => {
                        if let Some(container) = &mut self.container {
                            container.click(slot, &mut self.gameplay.cursor_stack, button);
                        }
                        self.act(Action::InventoryClick { target, button });
                    }
                    (InventoryTarget::Panel | InventoryTarget::Outside, _) => {}
                    _ => {
                        self.gameplay.inventory_click(target, button);
                        self.act(Action::InventoryClick { target, button });
                    }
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
            Screen::Chat => {}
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
                let network = self.network_hud();
                if let Some(action) = hud::pause_action(
                    size,
                    &self.settings,
                    creative,
                    weather.as_ref(),
                    network.as_deref(),
                    point,
                ) {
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
            PauseAction::OpenToNetwork => self.open_to_network(),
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
                    SettingChange::Effects(_) => self.renderer.set_wind(self.settings.wind()),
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
            // Время и погода — общие для всех игроков: меняет сервер, подсказку присылает он же.
            KeyCode::KeyT => {
                self.act(Action::Creative(CreativeCommand::NextDayPhase));
            }
            KeyCode::KeyG => {
                self.act(Action::Creative(CreativeCommand::ToggleTimeFrozen));
            }
            KeyCode::KeyH => self.teleport_to_surface(),
            KeyCode::KeyR => {
                self.act(Action::Creative(CreativeCommand::CycleWeather));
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
        if let Err(err) = std::fs::create_dir_all(&self.map_dir) {
            tracing::error!("Не удалось создать каталог для карты: {err}");
        }
        let path = self.map_dir.join(&name);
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
                (KeyCode::Enter | KeyCode::NumpadEnter, Screen::Playing) => {
                    self.chat_input.clear();
                    return self.set_screen(Screen::Chat);
                }
                (KeyCode::KeyE, Screen::Inventory) => return self.set_screen(Screen::Playing),
                (KeyCode::F1, _) => {
                    self.interface_hidden = !self.interface_hidden;
                    self.renderer.set_crosshair_visible(!self.interface_hidden);
                }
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
        // Сгенерированные столбцы ждут изменений игроков с сервера.
        self.send_column_requests();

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
                    if let Some(material) = self.world.block(below).def().material {
                        self.audio.play(Sound::Jump(material));
                    }
                }
                self.play_footsteps(before);
                self.land();
            }
            self.damage_flash = (self.damage_flash - dt * 1.5).max(0.0);
            self.mob_hearts(dt);
            self.particles.density = self.settings.particle_density();
            self.update_particles(dt);
            self.update_hands(dt);
            self.entity_effects(dt);
        }
        self.send_move_if_due();
        self.audio.update(dt);
        if self.sleep.is_none() {
            self.wake_fade = sleep::wake_fade(self.wake_fade, dt);
        }
        let simulated = Instant::now();
        self.camera.position = self
            .sleep
            .map_or_else(|| self.player.eye_position(), |sleep| sleep.eye());
        let underwater = self
            .world
            .liquid_at(self.camera.position)
            .is_some_and(BlockId::is_water);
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
        if underwater && self.screen != Screen::Paused {
            // Выдох у лица: чаще, когда воздух кончается.
            let mouth = self.camera.position + self.camera.forward() * 0.3 - Vec3::Y * 0.15;
            let rate = if self.vitals.air < MAX_AIR * 0.3 { 6.0 } else { 1.5 };
            self.particles
                .bubbles(mouth, rate, frame_time.as_secs_f32().min(MAX_FRAME_DT));
        }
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
            water_surface: self.water_surface(underwater),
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

    /// Приземление: пыль и звук — сразу; урон считает сервер по высоте из `Move`.
    fn land(&mut self) {
        let Some(fall) = self.player.take_fall_distance() else {
            return;
        };
        let feet = self.player.position;
        let below = self.world.block((feet - Vec3::Y * 0.1).floor().as_ivec3());
        self.particles.landing(feet, below, fall);
        if fall > LANDING_SOUND_HEIGHT
            && let Some(material) = below.def().material
        {
            self.audio.play(Sound::Land(material));
        }
        self.pending_fall = Some(self.pending_fall.map_or(fall, |pending| pending.max(fall)));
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

    /// Над влюблёнными животными изредка всплывают сердечки.
    fn mob_hearts(&mut self, dt: f32) {
        for index in 0..self.entities.mobs.len() {
            let mob = self.entities.mobs[index];
            if mob.love && (self.rng.next() % 1000) as f32 / 1000.0 < dt * 2.0 {
                let height = mob.kind.size().1 * mob.scale();
                self.particles.hearts(mob.position + Vec3::Y * height, 1);
            }
        }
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
        let others = self.entities.players.iter().filter_map(|player| player.mining);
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

    /// Рука от первого лица и замахи других игроков (по счётчикам из снимков).
    fn update_hands(&mut self, dt: f32) {
        let held = self
            .gameplay
            .inventory
            .selected_stack()
            .map(|stack| stack.item);
        let speed = if self.player.on_ground && !self.player.flying {
            self.player.velocity.with_y(0.0).length()
        } else {
            0.0
        };
        self.hand.update(dt, held, speed, self.mining.is_some());

        let players = &self.entities.players;
        self.remote_swings
            .retain(|id, _| players.iter().any(|player| player.id == *id));
        for player in players {
            let entry = self
                .remote_swings
                .entry(player.id)
                .or_insert((player.swings, f32::INFINITY));
            if entry.0 != player.swings {
                *entry = (player.swings, 0.0);
            } else {
                entry.1 += dt;
            }
        }
    }

    /// Доля замаха другого игрока.
    fn remote_swing(&self, id: PlayerId) -> Option<f32> {
        self.remote_swings
            .get(&id)
            .and_then(|&(_, elapsed)| hand::swing_progress(elapsed))
    }

    /// Предметы в руках других игроков.
    fn held_items(&self) -> Vec<ItemDraw> {
        self.entities
            .players
            .iter()
            .filter(|player| !player.sleeping)
            .filter_map(|player| {
                let brightness = self.brightness_at(player.position + Vec3::Y * 1.0);
                player_item(player, self.remote_swing(player.id), brightness)
            })
            .collect()
    }

    /// Своя рука: не во сне и не после смерти. Факел в руке светит на неё сам.
    fn hand_items(&self) -> Vec<ItemDraw> {
        if self.sleep.is_some() || self.screen == Screen::Dead || self.interface_hidden {
            return Vec::new();
        }
        let eye = self.camera.position;
        let held = 0.8f32.powi(15 - i32::from(self.held_light()));
        let brightness = self.brightness_at(eye).max(if self.held_light() > 0 { held } else { 0.0 });
        self.hand.draws(eye, self.camera.forward(), brightness)
    }

    /// Модели мобов и других игроков.
    fn models(&self) -> Vec<ModelBox> {
        let mut boxes = Vec::new();
        for mob in &self.entities.mobs {
            let brightness = self.brightness_at(mob.position + Vec3::Y * 0.5);
            let idle = Idle {
                time: (self.clock.seconds % 3600.0) as f32,
                still: self.mob_still.get(&mob.id).map_or(0.0, |&(_, still)| still),
            };
            mob_boxes(mob, brightness, idle, &mut boxes);
        }
        for player in &self.entities.players {
            let brightness = self.brightness_at(player.position + Vec3::Y * 1.5);
            player_boxes(player, self.remote_swing(player.id), brightness, &mut boxes);
        }
        boxes
    }

    /// Строка в чат (сообщения, входы и выходы игроков).
    fn push_chat(&mut self, text: String) {
        tracing::info!("чат: {text}");
        self.chat.push_back((text, Instant::now()));
        while self.chat.len() > CHAT_HISTORY {
            self.chat.pop_front();
        }
    }

    /// Видимые строки чата: при наборе — последние, иначе — свежие, с затуханием.
    fn chat_lines(&self) -> Vec<(String, f32)> {
        if self.screen == Screen::Chat {
            let skip = self.chat.len().saturating_sub(CHAT_OPEN_LINES);
            return self
                .chat
                .iter()
                .skip(skip)
                .map(|(text, _)| (text.clone(), 1.0))
                .collect();
        }
        self.chat
            .iter()
            .filter_map(|(text, at)| {
                let left = CHAT_SHOWN - at.elapsed().as_secs_f32();
                (left > 0.0).then(|| (text.clone(), (left / 2.0).min(1.0)))
            })
            .collect()
    }

    /// Имена других игроков над головами — в пикселях интерфейса.
    fn name_tags(&self, size: (f32, f32)) -> Vec<((f32, f32), String)> {
        let view_projection = self.camera.view_projection(size.0 / size.1);
        self.entities
            .players
            .iter()
            .filter(|player| player.position.distance(self.camera.position) < NAME_TAG_RANGE)
            .filter_map(|player| {
                let name = self.others.get(&player.id)?;
                let head = player.position + Vec3::Y * 2.1;
                let clip = view_projection * head.extend(1.0);
                if clip.w <= 0.0 {
                    return None;
                }
                let (x, y) = (clip.x / clip.w, clip.y / clip.w);
                if x.abs() > 1.0 || y.abs() > 1.0 {
                    return None;
                }
                let point = ((x * 0.5 + 0.5) * size.0, (0.5 - y * 0.5) * size.1);
                Some((point, name.clone()))
            })
            .collect()
    }

    /// Клавиша на экране чата: текст, стирание, отправка.
    fn chat_key(&mut self, code: KeyCode, text: Option<&str>) {
        match code {
            KeyCode::Enter | KeyCode::NumpadEnter => {
                let message = self.chat_input.trim().to_string();
                if !message.is_empty() {
                    self.link.send(ClientMessage::Chat(message));
                }
                self.chat_input.clear();
                self.set_screen(Screen::Playing);
            }
            KeyCode::Backspace => {
                self.chat_input.pop();
            }
            _ => {
                for c in text.unwrap_or_default().chars() {
                    if self.chat_input.chars().count() < MAX_CHAT_INPUT
                        && (c == ' ' || (!c.is_control() && has_glyph(c)))
                    {
                        self.chat_input.push(c);
                    }
                }
            }
        }
    }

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

    /// Выпавшие предметы с освещением в их точке: объёмные модели вращаются и покачиваются,
    /// у стопки — 2–3 копии; падающие сыпучие блоки — в натуральную величину.
    fn dropped_items(&self) -> Vec<ItemDraw> {
        let mut draws = Vec::new();
        for item in &self.entities.items {
            let brightness = self.brightness_at(item.position);
            draws.extend(hand::dropped_item(item, brightness));
        }
        for falling in &self.entities.falling {
            let brightness = self.brightness_at(falling.position + Vec3::Y * 0.5);
            draws.extend(hand::falling_block(falling, brightness));
        }
        draws
    }

    fn respawn(&mut self) {
        self.act(Action::Respawn);
        self.damage_flash = 0.0;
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
        let block = self.world.block(below);
        if let Some(material) = block.def().material {
            self.audio.play(Sound::Step(material));
            let crumbs = step_crumbs(material, self.input.movement().sprint);
            self.particles
                .step(self.player.position, block, self.player.velocity, crumbs);
        }
    }

    /// Частицы от чужих действий по снимкам: крошки из-под ног бегущих игроков (шаг —
    /// каждые полпериода фазы ходьбы) и брызги удара по мобу (вспышка удара выросла).
    fn entity_effects(&mut self, dt: f32) {
        let players = &self.entities.players;
        self.remote_steps
            .retain(|id, _| players.iter().any(|player| player.id == *id));
        for index in 0..self.entities.players.len() {
            let player = self.entities.players[index];
            let before = self
                .remote_steps
                .insert(player.id, player.walk_phase)
                .unwrap_or(player.walk_phase);
            let step = (player.walk_phase / std::f32::consts::PI).floor()
                != (before / std::f32::consts::PI).floor();
            // Фаза растёт на 3 за блок пути (`Server::move_player`).
            let speed = (player.walk_phase - before) / 3.0 / dt.max(1e-3);
            if step && !player.sleeping {
                let below = self
                    .world
                    .block((player.position - Vec3::Y * 0.1).floor().as_ivec3());
                if let Some(material) = below.def().material {
                    let crumbs = step_crumbs(material, speed > SPRINT_SPEED);
                    let forward = Vec3::new(player.yaw.sin(), 0.0, -player.yaw.cos());
                    self.particles
                        .step(player.position, below, forward * speed, crumbs);
                }
            }
        }

        let mobs = &self.entities.mobs;
        self.mob_hurt
            .retain(|id, _| mobs.iter().any(|mob| mob.id == *id));
        self.mob_still
            .retain(|id, _| mobs.iter().any(|mob| mob.id == *id));
        for mob in mobs {
            let entry = self
                .mob_still
                .entry(mob.id)
                .or_insert((mob.walk_phase, 0.0));
            entry.1 = if (mob.walk_phase - entry.0).abs() > 1e-3 {
                0.0
            } else {
                entry.1 + dt
            };
            entry.0 = mob.walk_phase;
        }
        for index in 0..self.entities.mobs.len() {
            let mob = self.entities.mobs[index];
            let before = self.mob_hurt.insert(mob.id, mob.hurt).unwrap_or(mob.hurt);
            if mob.hurt > before + 0.05 {
                let height = mob.kind.size().1 * mob.scale();
                self.particles.hit(mob.position + Vec3::Y * height * 0.6);
            }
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
            weather: self.weather_hud(),
            network: self.network_hud(),
            chat: self.chat_lines(),
            chat_input: (self.screen == Screen::Chat).then_some(self.chat_input.as_str()),
            name_tags: self.name_tags(ui.size()),
        };
        // F1 прячет интерфейс только в игре: экраны паузы, инвентаря и чата видны всегда.
        if !(self.interface_hidden && self.screen == Screen::Playing) {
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
            self.frame_stats = FrameStats::new();
            self.window.request_redraw();
        }
    }

    /// Строки отладочного оверлея. Статистика кадра обновляется раз в секунду,
    /// остальное — каждый кадр.
    fn overlay_lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "{WINDOW_TITLE}  мир {}  seed {}  игроков {}",
            self.name,
            self.seed,
            self.others.len() + 1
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
                    let slot = self.gameplay.inventory.selected as u8;
                    self.act(Action::SelectSlot(slot));
                    self.selection_changed = Instant::now();
                    self.audio.play(Sound::SlotSwitch);
                }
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
            } if self.screen == Screen::Chat && code != KeyCode::Escape => {
                self.chat_key(code, text.as_deref());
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
            (_, Some(address)) => self.connect(shell, &address.clone()),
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
                    // Кадры не рисуются, но связь с сервером идёт: сообщения не копятся,
                    // сервер видит, что игрок на месте.
                    state.network_idle();
                    if state.disconnected.is_some() {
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
                    if state.disconnected.is_some() {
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
                Request::None if state.disconnected.is_some() => self.leave_world(),
                Request::None => {}
                Request::ToMenu => self.leave_world(),
                Request::Exit => event_loop.exit(),
            },
            Some(Mode::Menu(menu)) => match menu.window_event(event) {
                MenuRequest::Play(launch) => self.enter_world(&launch),
                MenuRequest::Join { address, name } => self.join_server(address, name),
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
