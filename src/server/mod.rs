//! Сервер — единственный источник истины об игре: блоки, мобы, предметы, инвентари,
//! здоровье, время и погода. Работает в своём потоке; одиночная игра подключается к нему
//! каналами внутри процесса, сетевая — по TCP. Клиенты генерируют мир сами и получают
//! только изменения игроков. Устройство — docs/multiplayer.md.

mod actions;
mod dev;
mod marks;
#[cfg(test)]
mod tests;

use std::{
    collections::{HashMap, HashSet},
    io,
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use glam::{IVec2, IVec3, Vec3};

use crate::{
    containers::{Container, Containers},
    gameplay::{GameMode, Gameplay},
    items::{ArmorSlot, ItemId, ItemStack},
    net::{
        ClientLink, ConnectionId, ServerInput,
        protocol::{
            ClientMessage, EntitySnapshot, Event, FallingView, PROTOCOL_VERSION, PlayerId, PlayerMove,
            PlayerState, PlayerView, ServerMessage, Welcome,
        },
        tcp::Listener,
    },
    simulation::{
        entities::Entities,
        falling::{Falling, Landing},
        farming::Farming,
        leaves::LeafDecay,
        liquids::{LiquidEvent, Liquids},
        mobs::{MobContext, Mobs},
        player::Player,
        random_ticks::RandomTicks,
        sleep::{self, Sleep},
        snowfall::Snowfall,
        lightning,
        phenomena,
        rainfall::Rainfall,
        time::WorldClock,
        vitals::{self, Exposure, Vitals},
        weather::{Sky, Weather},
    },
    storage::{PlayerRecord, WorldMeta, WorldStorage, encode_column},
    streaming::{
        ChunkStreamer, ColumnPos, LightScheduler, WorldJobResult, WorldTasks, column_of,
        spawn_world_tasks_with,
    },
    world::{
        World,
        chunk::ChunkPos,
        generation::{TerrainGenerator, WorldOptions},
        map::{self, Exploration},
        noise::SplitMix64,
    },
};

/// Шаг симуляции: 20 тиков в секунду.
const TICK: Duration = Duration::from_millis(50);
const TICK_SECONDS: f32 = 0.05;
/// Радиус мира, который сервер держит вокруг каждого игрока, в столбцах: мобы исчезают
/// дальше 96 блоков, появляются не дальше 56.
pub const SIMULATION_DISTANCE: i32 = 7;
/// Больше подписок на столбцы у игрока не бывает: круг дальности обзора 32 — около
/// 3200 столбцов. Расстояние от игрока не проверяется: после телепорта запросы могут
/// прийти раньше его нового положения.
const MAX_SUBSCRIPTIONS: usize = 6000;
/// Сколько игроков может ждать один дальний столбец с диска (защита от повторов).
const MAX_FAR_WAITERS: usize = 16;
/// Радиусы снимков сущностей и событий вокруг игрока, блоки.
const MOB_RANGE: f32 = 112.0;
const ITEM_RANGE: f32 = 64.0;
const EVENT_RANGE: f32 = 32.0;
/// Погода меняется плавно — её снимок реже, чем тик.
const WEATHER_PERIOD: u64 = 5;
/// Удар молнии видят и слышат игроки не дальше стольких блоков.
const STRIKE_RANGE: f32 = 512.0;
/// Метеорит видят игроки ближе этого (по горизонтали).
const METEOR_RANGE: f32 = 1024.0;
/// Разведка карты вокруг игроков — раз в столько тиков (секунда).
const EXPLORE_PERIOD: u64 = 20;
const AUTOSAVE_INTERVAL: Duration = Duration::from_secs(60);
/// Время одного прохода цикла на встраивание результатов и отправку света.
const RESULTS_BUDGET: Duration = Duration::from_millis(4);
const LIGHT_BUDGET: Duration = Duration::from_millis(2);
const MAX_NAME_CHARS: usize = 16;
/// Столько без сообщений от игрока — связь пропала; без приветствия — меньше.
const CLIENT_SILENCE: Duration = Duration::from_secs(30);
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
/// Больше этого игрок в выживании за одно сообщение не перемещается (падение — 3 блока
/// за 50 мс, долгий кадр — до секунды падения). Дальше — перенос обратно.
const MAX_STEP: f32 = 64.0;
/// Дальше глаз игрока трещины добычи не показываются (досягаемость `REACH` с запасом).
const MINING_RANGE: f32 = 8.0;
const MAX_CHAT_CHARS: usize = 256;

/// Что открыть и как.
pub struct ServerConfig {
    /// Каталог мира.
    pub dir: PathBuf,
    /// Seed нового мира (у существующего — из `world.meta`).
    pub seed: u64,
    /// Хозяина начать в творческом режиме (`--creative`).
    pub creative: bool,
    /// Имя игрока-хозяина (одиночная игра): его данные — в `world.meta`, остальных —
    /// в `players/`. У выделенного сервера хозяина нет.
    pub owner: Option<String>,
    /// Потоков генерации и света.
    pub world_threads: usize,
    /// Режим разработчика: команды в чате, шаблоны построек с диска.
    pub dev: bool,
    /// Новый мир — плоский (у существующего — из `world.meta`).
    pub flat: bool,
}

/// Запущенный в своём потоке сервер.
pub struct ServerHandle {
    input: Sender<ServerInput>,
    thread: Option<JoinHandle<()>>,
    /// Приём сетевых подключений, если сервер открыт для сети.
    listener: Option<Listener>,
}

impl ServerHandle {
    pub fn start(config: ServerConfig) -> io::Result<Self> {
        let server = Server::open(config)?;
        let (input, receiver) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("server".into())
            .spawn(move || server.run(receiver))?;
        Ok(Self {
            input,
            thread: Some(thread),
            listener: None,
        })
    }

    /// Принимать игроков по сети на `port` всех интерфейсов. Повторный вызов возвращает
    /// уже открытый адрес.
    pub fn open_to_network(&mut self, port: u16) -> io::Result<std::net::SocketAddr> {
        if let Some(listener) = &self.listener {
            return Ok(listener.address());
        }
        let listener = Listener::bind(("0.0.0.0", port), self.input.clone())?;
        let address = listener.address();
        self.listener = Some(listener);
        Ok(address)
    }

    /// Подключение из этого же процесса (одиночная игра, хозяин сетевой).
    pub fn connect_local(&self) -> ClientLink {
        ClientLink::local(self.input.clone())
    }

    /// Сохранить мир и дождаться остановки.
    pub fn stop(&mut self) {
        // Новых игроков не принимать, уже подключённые узнают об остановке от сервера.
        self.listener = None;
        let _ = self.input.send(ServerInput::Shutdown);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!("Поток сервера завершился с паникой");
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Кому отправить сообщение.
#[derive(Clone, Copy, Debug)]
enum Target {
    Player(PlayerId),
    All,
    /// Игрокам ближе `EVENT_RANGE` к точке, кроме `except`.
    Near {
        position: Vec3,
        except: Option<PlayerId>,
    },
}

struct Connection {
    outgoing: Sender<ServerMessage>,
    player: Option<Box<ServerPlayer>>,
    /// Когда от клиента приходило что-нибудь последний раз.
    last_heard: Instant,
    /// Когда подключился — без приветствия долго не держим.
    connected: Instant,
    /// Отправка не удалась — клиент ушёл; подключение закроется в конце прохода.
    closed: bool,
}

/// Игрок на сервере.
struct ServerPlayer {
    id: PlayerId,
    name: String,
    position: Vec3,
    yaw: f32,
    pitch: f32,
    flying: bool,
    moving: bool,
    sprinting: bool,
    walk_phase: f32,
    /// Добываемый блок и стадия трещин (со слов клиента, только для вида).
    mining: Option<(IVec3, u8)>,
    swings: u16,
    gameplay: Gameplay,
    vitals: Vitals,
    dead: bool,
    bed: Option<IVec3>,
    /// Стоянка спальника: возрождение здесь один раз.
    camp: Option<IVec3>,
    /// Где игрок умер последний раз (метка на карте, не сохраняется).
    death: Option<IVec3>,
    sleep: Option<Sleep>,
    open_container: Option<IVec3>,
    /// Верстак, у которого открыта сетка 3×3.
    crafting_table: Option<IVec3>,
    paused: bool,
    /// Последнее выполненное действие.
    ack: u32,
    /// Номер последнего переноса: позиции из более старых `Move` не принимаются.
    teleport: u32,
    /// Подписки на столбцы: `true` — изменения шлются, `false` — ждёт ответа с диска.
    columns: HashMap<ColumnPos, bool>,
    sent_state: Option<PlayerState>,
    sent_container: Option<(IVec3, Container)>,
    /// Выделение, буфер и отмена команд дев-режима.
    dev: dev::DevTools,
}

impl ServerPlayer {
    fn new(id: PlayerId, name: String, record: PlayerRecord) -> Self {
        let mode = if record.creative {
            GameMode::Creative
        } else {
            GameMode::Survival
        };
        let vitals = Vitals::new(record.health, record.food);
        Self {
            id,
            name,
            position: record.position,
            yaw: record.yaw,
            pitch: record.pitch,
            flying: record.flying && mode == GameMode::Creative,
            moving: false,
            sprinting: false,
            walk_phase: 0.0,
            mining: None,
            swings: 0,
            gameplay: Gameplay::new(mode, record.inventory),
            dead: vitals.is_dead(),
            vitals,
            bed: record.bed,
            camp: record.camp,
            death: None,
            sleep: None,
            open_container: None,
            crafting_table: None,
            paused: false,
            ack: 0,
            teleport: 0,
            columns: HashMap::new(),
            sent_state: None,
            sent_container: None,
            dev: dev::DevTools::default(),
        }
    }

    fn record(&self) -> PlayerRecord {
        PlayerRecord {
            position: self.position,
            yaw: self.yaw,
            pitch: self.pitch,
            flying: self.flying,
            creative: self.gameplay.is_creative(),
            inventory: self.gameplay.inventory.clone(),
            health: self.vitals.health,
            food: self.vitals.food,
            bed: self.bed,
            camp: self.camp,
        }
    }

    fn state(&self) -> PlayerState {
        PlayerState {
            ack: self.ack,
            mode: self.gameplay.mode,
            inventory: self.gameplay.inventory.clone(),
            cursor_stack: self.gameplay.cursor_stack,
            craft_grid: self.gameplay.craft_grid,
            craft_size: self.gameplay.craft_size as u8,
            workshop: self.gameplay.workshop,
            health: self.vitals.health,
            food: self.vitals.food,
            air: self.vitals.air,
            warmth: self.vitals.warmth,
            water: self.vitals.water,
            dead: self.dead,
            bed: self.bed,
            camp: self.camp,
            death: self.death,
        }
    }

    /// Тело игрока для проверок по миру (вода, лава, место под блок).
    fn body(&self) -> Player {
        Player::new(self.position)
    }

    fn eye(&self) -> Vec3 {
        self.body().eye_position()
    }

    /// Направление взгляда по углам из последнего `Move` (как у камеры клиента).
    fn look(&self) -> Vec3 {
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch.sin_cos();
        Vec3::new(sin_yaw * cos_pitch, sin_pitch, -cos_yaw * cos_pitch)
    }

    /// Как другие видят игрока. Спящий — в кровати: позиция — верх изголовья, `yaw` — от
    /// изголовья к изножью (клиент укладывает модель).
    fn view(&self) -> PlayerView {
        let (position, yaw) = match &self.sleep {
            Some(sleep) => {
                let along = -sleep::step(sleep.facing).as_vec3();
                (sleep::bed_top(sleep.head), along.x.atan2(-along.z))
            }
            None => (self.position, self.yaw),
        };
        PlayerView {
            id: self.id,
            position,
            yaw,
            pitch: self.pitch,
            sleeping: self.sleep.is_some(),
            walk_phase: self.walk_phase,
            mining: self.mining,
            held: self
                .gameplay
                .inventory
                .selected_stack()
                .map(|stack| stack.item),
            swings: self.swings,
            armor: self
                .gameplay
                .inventory
                .armor
                .map(|stack| stack.map(|stack| stack.item)),
        }
    }

    /// Мобы его видят и бьют.
    fn targetable(&self) -> bool {
        !self.dead && !self.gameplay.is_creative()
    }
}

/// Отличается ли состояние так, что клиенту нужно его прислать: здоровье, сытость и
/// воздух на экране — половинки значков, мелкие изменения не видны.
fn state_differs(a: &PlayerState, b: &PlayerState) -> bool {
    let shown = |state: &PlayerState| {
        (
            state.health.ceil() as i32,
            state.food.ceil() as i32,
            state.air.ceil() as i32,
            state.warmth.ceil() as i32,
            state.water.ceil() as i32,
        )
    };
    a.ack != b.ack
        || a.mode != b.mode
        || a.dead != b.dead
        || a.inventory != b.inventory
        || a.cursor_stack != b.cursor_stack
        || a.craft_grid != b.craft_grid
        || a.craft_size != b.craft_size
        || a.workshop != b.workshop
        || a.bed != b.bed
        || a.death != b.death
        || a.camp != b.camp
        || shown(a) != shown(b)
}

/// Имя игрока — оно же имя файла в `players/`.
pub fn valid_name(name: &str) -> bool {
    let count = name.chars().count();
    (1..=MAX_NAME_CHARS).contains(&count)
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
}

pub struct Server {
    world: World,
    world_name: String,
    storage: Arc<WorldStorage>,
    /// Состояние мира на диске; поля игрока — хозяин мира.
    meta: WorldMeta,
    owner: Option<String>,
    owner_creative: bool,
    /// Режим разработчика: сообщения чата с `/` — команды (`dev.rs`).
    dev: bool,
    /// Куда `/save` пишет шаблоны и откуда `/load` их читает.
    structures_dir: PathBuf,
    fingerprint: u64,
    streamer: ChunkStreamer,
    light_scheduler: LightScheduler,
    tasks: WorldTasks,
    clock: WorldClock,
    time_frozen: bool,
    weather: Weather,
    containers: Containers,
    /// Разведанная игроками часть карты — общая.
    exploration: Exploration,
    /// Флажки и стоянки на карте — общие.
    marks: marks::Marks,
    mobs: Mobs,
    entities: Entities,
    falling: Falling,
    liquids: Liquids,
    leaf_decay: LeafDecay,
    /// Клетки, изменённые с прошлого тика: рядом с ними проверяются сыпучие блоки, листва
    /// и просыпаются жидкости.
    block_updates: Vec<IVec3>,
    farming: Farming,
    random_ticks: RandomTicks,
    snowfall: Snowfall,
    rainfall: Rainfall,
    /// Метеориты в полёте: столбец удара и секунды до него.
    meteors: Vec<(glam::IVec2, f32)>,
    /// Генератор мира — для биома (копится ли снег).
    generator: Arc<TerrainGenerator>,
    rng: SplitMix64,
    connections: HashMap<ConnectionId, Connection>,
    outbox: Vec<(Target, ServerMessage)>,
    /// Столбцы, которые сейчас читаются с диска для клиентов.
    reading: HashSet<ColumnPos>,
    /// Игроки, ждущие дальний столбец (`RequestFarColumn`) с диска.
    far_reads: HashMap<ColumnPos, Vec<PlayerId>>,
    /// Столбцы, где менялись блоки с прошлого сохранения: после него уходят всем
    /// `EditedColumns` (дальний рельеф у клиентов).
    changed_columns: HashSet<ColumnPos>,
    tick: u64,
    next_player: PlayerId,
    last_autosave: Instant,
}

impl Server {
    pub fn open(config: ServerConfig) -> io::Result<Self> {
        let storage = Arc::new(WorldStorage::open(&config.dir)?);
        let world_name = config
            .dir
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let saved = storage.load_meta().unwrap_or_else(|err| {
            tracing::error!("Метаданные мира повреждены, мир начнётся заново: {err}");
            None
        });
        let seed = saved.as_ref().map_or(config.seed, |meta| meta.seed);
        let flat = saved.as_ref().map_or(config.flat, |meta| meta.flat);
        let options = WorldOptions {
            flat,
            dev: config.dev,
        };
        let generator = Arc::new(TerrainGenerator::with_options(seed, options));
        let meta = saved.clone().unwrap_or_else(|| {
            let spawn = generator.spawn_point().as_vec3() + Vec3::new(0.5, 0.0, 0.5);
            WorldMeta {
                seed,
                flat,
                world_time: WorldClock::default().seconds,
                spawn,
                weather: None,
                farms_away: Vec::new(),
                owner: PlayerRecord::new(spawn, config.creative),
            }
        });
        let containers = Containers::from_saved(storage.load_containers().unwrap_or_else(|err| {
            tracing::error!("Не удалось прочитать сундуки и печи: {err}");
            Default::default()
        }));
        let exploration = Exploration::parse(&storage.load_exploration().unwrap_or_else(|err| {
            tracing::error!("Не удалось прочитать разведанную карту: {err}");
            String::new()
        }));
        let marks = marks::Marks::parse(&storage.load_marks().unwrap_or_else(|err| {
            tracing::error!("Не удалось прочитать метки карты: {err}");
            String::new()
        }));
        let mut mobs = Mobs::new(seed);
        mobs.load(storage.load_mobs().unwrap_or_else(|err| {
            tracing::error!("Не удалось прочитать прирученных животных: {err}");
            Vec::new()
        }));
        let mut world = World::default();
        world.record_changes();
        let tasks = spawn_world_tasks_with("server", generator.clone(), config.world_threads);
        tracing::info!(
            seed,
            world = %storage.root().display(),
            restored = saved.is_some(),
            "Сервер открыл мир"
        );
        let mut farming = Farming::new(seed);
        farming.away = meta.farms_away.iter().copied().collect();
        let server = Self {
            world,
            world_name,
            streamer: ChunkStreamer::new(SIMULATION_DISTANCE, storage.clone()),
            storage,
            clock: WorldClock {
                seconds: meta.world_time,
            },
            time_frozen: false,
            weather: meta.weather.clone().unwrap_or_else(|| Weather::new(seed)),
            meta,
            owner: config.owner,
            owner_creative: config.creative,
            dev: config.dev,
            structures_dir: PathBuf::from(crate::world::structure::STRUCTURES_DIR),
            fingerprint: generator.fingerprint(),
            light_scheduler: LightScheduler::default(),
            tasks,
            containers,
            exploration,
            marks,
            mobs,
            entities: Entities::default(),
            falling: Falling::default(),
            liquids: Liquids::default(),
            leaf_decay: LeafDecay::new(seed),
            block_updates: Vec::new(),
            farming,
            random_ticks: RandomTicks::new(seed),
            snowfall: Snowfall::new(seed),
            rainfall: Rainfall::new(seed),
            meteors: Vec::new(),
            generator: generator.clone(),
            rng: SplitMix64(seed ^ 0x7365_7276),
            connections: HashMap::new(),
            outbox: Vec::new(),
            reading: HashSet::new(),
            far_reads: HashMap::new(),
            changed_columns: HashSet::new(),
            tick: 0,
            next_player: 1,
            last_autosave: Instant::now(),
        };
        // Новый мир сразу получает метаданные: в списке миров виден его seed и режим.
        if saved.is_none() {
            server.write_meta();
        }
        Ok(server)
    }

    fn run(mut self, input: Receiver<ServerInput>) {
        let mut next_tick = Instant::now() + TICK;
        'serve: loop {
            let timeout = next_tick.saturating_duration_since(Instant::now());
            let first = match input.recv_timeout(timeout) {
                Ok(event) => Some(event),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            // Всё, что уже пришло, — сразу, без ожидания тика: отклик на действия игроков
            // не зависит от частоты тиков.
            for event in first
                .into_iter()
                .chain(std::iter::from_fn(|| input.try_recv().ok()))
            {
                if matches!(event, ServerInput::Shutdown) {
                    break 'serve;
                }
                self.handle_input(event);
            }
            self.update_world();
            if Instant::now() >= next_tick {
                self.tick();
                next_tick += TICK;
                // Отстали больше чем на секунду (сон ноутбука, отладчик) — без догоняющих тиков.
                if Instant::now() > next_tick + Duration::from_secs(1) {
                    next_tick = Instant::now() + TICK;
                }
            }
            self.flush();
        }
        self.shutdown();
    }

    /// Один проход без ожидания — для тестов: входящее, мир, тик (если `tick`), рассылка.
    #[cfg(test)]
    fn step(&mut self, input: &Receiver<ServerInput>, tick: bool) {
        while let Ok(event) = input.try_recv() {
            self.handle_input(event);
        }
        self.update_world();
        if tick {
            self.tick();
        }
        self.flush();
    }

    fn shutdown(&mut self) {
        let ids: Vec<ConnectionId> = self.connections.keys().copied().collect();
        for id in ids {
            self.queue_to(
                id,
                ServerMessage::Disconnect {
                    reason: "Сервер остановлен".into(),
                },
            );
            self.disconnect(id);
        }
        // Падающие блоки не сохраняются — досыпаются до земли.
        for _ in 0..600 {
            if self.falling.list.is_empty() {
                break;
            }
            self.update_falling(TICK_SECONDS);
        }
        self.save(true);
        tracing::info!("Сервер остановлен, мир сохранён");
    }

    // --- Подключения ---

    fn handle_input(&mut self, event: ServerInput) {
        match event {
            ServerInput::Connected { id, outgoing } => {
                self.connections.insert(
                    id,
                    Connection {
                        outgoing,
                        player: None,
                        last_heard: Instant::now(),
                        connected: Instant::now(),
                        closed: false,
                    },
                );
            }
            ServerInput::Message { id, message } => self.handle_message(id, message),
            ServerInput::Disconnected { id } => self.disconnect(id),
            ServerInput::Shutdown => {}
        }
    }

    /// Сообщение подключению напрямую (до входа игрока).
    fn queue_to(&mut self, id: ConnectionId, message: ServerMessage) {
        if let Some(connection) = self.connections.get_mut(&id)
            && connection.outgoing.send(message).is_err()
        {
            connection.closed = true;
        }
    }

    fn disconnect(&mut self, id: ConnectionId) {
        let Some(connection) = self.connections.remove(&id) else {
            return;
        };
        let Some(mut player) = connection.player else {
            return;
        };
        // Не поместившееся в инвентарь остаётся в мире, а не пропадает.
        for stack in player.gameplay.close_inventory() {
            self.throw_stack(&player, stack, player.look());
        }
        self.store_player(&player);
        tracing::info!(name = %player.name, "Игрок вышел");
        self.send(Target::All, ServerMessage::PlayerLeft(player.id));
    }

    fn handle_message(&mut self, id: ConnectionId, message: ClientMessage) {
        let Some(connection) = self.connections.get_mut(&id) else {
            return;
        };
        connection.last_heard = Instant::now();
        let Some(mut player) = connection.player.take() else {
            if let ClientMessage::Hello { protocol, name } = message {
                self.join(id, protocol, name);
            }
            return;
        };
        match message {
            ClientMessage::Hello { .. } => {}
            ClientMessage::Move(movement) => self.move_player(&mut player, movement),
            ClientMessage::Action { seq, action } => {
                let touched = self.act(&mut player, action);
                player.ack = seq;
                let blocks = touched
                    .into_iter()
                    .map(|pos| (pos, self.world.block(pos)))
                    .collect();
                self.send(
                    Target::Player(player.id),
                    ServerMessage::Ack { seq, blocks },
                );
            }
            ClientMessage::RequestColumn(column) => self.request_column(&mut player, column),
            ClientMessage::ForgetColumn(column) => {
                player.columns.remove(&column);
            }
            ClientMessage::RequestFarColumn(column) => self.request_far_column(player.id, column),
            ClientMessage::Pause(paused) => player.paused = paused,
            ClientMessage::Chat(text) => {
                let text: String = text.trim().chars().take(MAX_CHAT_CHARS).collect();
                if text.starts_with('/') {
                    self.command(&mut player, &text);
                } else if !text.is_empty() {
                    let from = player.name.clone();
                    self.send(Target::All, ServerMessage::Chat { from, text });
                }
            }
            ClientMessage::LabelMark { column, label } => {
                if self.marks.label_flag(column, &label) {
                    self.send_marks();
                }
            }
        }
        if let Some(connection) = self.connections.get_mut(&id) {
            connection.player = Some(player);
        }
    }

    fn join(&mut self, id: ConnectionId, protocol: u32, name: String) {
        let refuse = if protocol != PROTOCOL_VERSION {
            Some(format!(
                "Другая версия игры: протокол {protocol}, у сервера {PROTOCOL_VERSION}"
            ))
        } else if !valid_name(&name) {
            Some("Имя — до 16 букв, цифр, «_» и «-»".to_string())
        } else if self.players().any(|player| player.name == name) {
            Some(format!("Игрок {name} уже на сервере"))
        } else {
            None
        };
        if let Some(reason) = refuse {
            self.queue_to(id, ServerMessage::Disconnect { reason });
            if let Some(connection) = self.connections.get_mut(&id) {
                connection.closed = true;
            }
            return;
        }

        let record = self.load_record(&name);
        let player_id = self.next_player;
        self.next_player += 1;
        let player = ServerPlayer::new(player_id, name.clone(), record);
        let players = self
            .players()
            .map(|other| (other.id, other.name.clone()))
            .collect();
        let welcome = Welcome {
            player: player_id,
            seed: self.meta.seed,
            fingerprint: self.fingerprint,
            flat: self.meta.flat,
            world_name: self.world_name.clone(),
            position: player.position,
            yaw: player.yaw,
            pitch: player.pitch,
            flying: player.flying,
            state: player.state(),
            clock: self.clock.seconds,
            weather: self.weather.clone(),
            players,
        };
        self.queue_to(id, ServerMessage::Welcome(Box::new(welcome)));
        self.queue_to(id, ServerMessage::EditedColumns(self.edited_columns()));
        self.queue_to(id, ServerMessage::Explored(self.exploration.regions()));
        self.queue_to(id, ServerMessage::Marks(self.marks.list().to_vec()));
        self.send(
            Target::All,
            ServerMessage::PlayerJoined {
                id: player_id,
                name: name.clone(),
            },
        );
        tracing::info!(%name, "Игрок вошёл");
        if let Some(connection) = self.connections.get_mut(&id) {
            connection.player = Some(Box::new(player));
        }
    }

    /// Данные игрока: хозяин — из `world.json`, остальные — из `players/`, новые — у точки
    /// возрождения.
    fn load_record(&self, name: &str) -> PlayerRecord {
        if self.owner.as_deref() == Some(name) {
            let mut record = self.meta.owner.clone();
            if self.owner_creative {
                record.creative = true;
            }
            return record;
        }
        let stored = self.storage.load_player(name).unwrap_or_else(|err| {
            tracing::error!(%name, "Данные игрока повреждены, он начнёт заново: {err}");
            None
        });
        stored.unwrap_or_else(|| PlayerRecord::new(self.meta.spawn, self.meta.owner.creative))
    }

    fn players(&self) -> impl Iterator<Item = &ServerPlayer> {
        self.connections
            .values()
            .filter_map(|connection| connection.player.as_deref())
    }

    /// Для каждого игрока по очереди — с доступом ко всему серверу.
    fn for_each_player(&mut self, mut f: impl FnMut(&mut Self, &mut ServerPlayer)) {
        let ids: Vec<ConnectionId> = self
            .connections
            .iter()
            .filter(|(_, connection)| connection.player.is_some())
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            let Some(mut player) = self
                .connections
                .get_mut(&id)
                .and_then(|connection| connection.player.take())
            else {
                continue;
            };
            f(self, &mut player);
            if let Some(connection) = self.connections.get_mut(&id) {
                connection.player = Some(player);
            }
        }
    }

    fn send(&mut self, target: Target, message: ServerMessage) {
        self.outbox.push((target, message));
    }

    fn event(&mut self, target: Target, event: Event) {
        self.send(target, ServerMessage::Event(event));
    }

    // --- Движение и столбцы ---

    fn move_player(&mut self, player: &mut ServerPlayer, movement: PlayerMove) {
        if movement.teleport != player.teleport
            || !movement.position.is_finite()
            || !movement.yaw.is_finite()
            || !movement.pitch.is_finite()
        {
            return;
        }
        if !player.gameplay.is_creative()
            && !player.dead
            && player.sleep.is_none()
            && movement.position.distance(player.position) > MAX_STEP
        {
            tracing::warn!(name = %player.name, "Слишком далёкий шаг, игрок возвращён");
            let back = player.position;
            self.teleport(player, back);
            return;
        }
        if player.sleep.is_none() && !player.dead {
            let stride = (movement.position - player.position).with_y(0.0).length();
            if stride < 10.0 {
                player.walk_phase += stride * 3.0;
            }
            player.position = movement.position;
        }
        player.yaw = movement.yaw;
        player.pitch = movement.pitch;
        player.flying = movement.flying && player.gameplay.is_creative();
        player.moving = movement.moving;
        player.sprinting = movement.sprinting;
        player.swings = movement.swings;
        // Трещины — только у блока в досягаемости живого игрока.
        player.mining = movement.mining.filter(|&(pos, stage)| {
            stage < 10
                && !player.dead
                && (pos.as_vec3() + Vec3::splat(0.5)).distance(player.eye()) < MINING_RANGE
        });
        if let Some(fall) = movement.fall.filter(|fall| fall.is_finite())
            && !player.gameplay.is_creative()
            && !player.dead
        {
            let damage = player.vitals.land(fall);
            if damage > 0.0 {
                self.event(
                    Target::Player(player.id),
                    Event::Hurt {
                        knockback: Vec3::ZERO,
                        sound: Some(crate::sound::Sound::HurtHeavy),
                    },
                );
                self.check_death(player);
            }
        }
    }

    fn request_column(&mut self, player: &mut ServerPlayer, column: ColumnPos) {
        if player.columns.len() >= MAX_SUBSCRIPTIONS && !player.columns.contains_key(&column) {
            tracing::warn!(name = %player.name, "Слишком много подписок на столбцы");
            return;
        }
        if self.streamer.is_loaded(column) {
            self.send_column(player.id, column, None);
            player.columns.insert(column, true);
        } else if self.reading.contains(&column) || self.streamer.read_stored(column) {
            self.reading.insert(column);
            player.columns.insert(column, false);
        } else {
            // Сохранений нет: столбец таков, как сгенерирован.
            self.send(
                Target::Player(player.id),
                ServerMessage::Column {
                    column,
                    data: Vec::new(),
                },
            );
            player.columns.insert(column, true);
        }
    }

    /// Дальний столбец для дальнего рельефа: один ответ, без подписки на его изменения.
    /// Чтение с диска — через тот же FIFO, что у подписок (`reading` общий).
    fn request_far_column(&mut self, player: PlayerId, column: ColumnPos) {
        if self.streamer.is_loaded(column) {
            let data = self.column_data(column, None);
            self.send(
                Target::Player(player),
                ServerMessage::FarColumn { column, data },
            );
        } else if self.reading.contains(&column) || self.streamer.read_stored(column) {
            self.reading.insert(column);
            let waiting = self.far_reads.entry(column).or_default();
            if waiting.len() < MAX_FAR_WAITERS && !waiting.contains(&player) {
                waiting.push(player);
            }
        } else {
            self.send(
                Target::Player(player),
                ServerMessage::FarColumn {
                    column,
                    data: Vec::new(),
                },
            );
        }
    }

    /// Столбцы, изменённые с прошлого сохранения, — всем игрокам: их дальний рельеф
    /// перезапросит те, что в горизонте. Ответы на запросы берутся из памяти или читаются
    /// после записи этого сохранения (тот же FIFO), так что правки не теряются.
    fn announce_changed_columns(&mut self) {
        if self.changed_columns.is_empty() {
            return;
        }
        let mut columns: Vec<ColumnPos> = self.changed_columns.drain().collect();
        columns.sort_by_key(|column| (column.y, column.x));
        self.send(Target::All, ServerMessage::EditedColumns(columns));
    }

    /// Столбцы с правками игроков: сохранённые и загруженные изменённые.
    fn edited_columns(&self) -> Vec<ColumnPos> {
        let mut columns: HashSet<ColumnPos> = self.streamer.saved_columns().collect();
        columns.extend(self.world.modified_columns());
        let mut columns: Vec<ColumnPos> = columns.into_iter().collect();
        columns.sort_by_key(|column| (column.y, column.x));
        columns
    }

    /// Изменения столбца игроку: из памяти, если столбец загружен, иначе — прочитанные.
    fn send_column(
        &mut self,
        player: PlayerId,
        column: ColumnPos,
        stored: Option<&[(ChunkPos, crate::world::chunk::Chunk)]>,
    ) {
        let data = self.column_data(column, stored);
        self.send(
            Target::Player(player),
            ServerMessage::Column { column, data },
        );
    }

    /// Изменённые чанки столбца в формате сохранений: из памяти, если столбец загружен,
    /// иначе — прочитанные.
    fn column_data(
        &self,
        column: ColumnPos,
        stored: Option<&[(ChunkPos, crate::world::chunk::Chunk)]>,
    ) -> Vec<u8> {
        let in_memory;
        let chunks = if self.streamer.is_loaded(column) {
            in_memory = self.world.modified_chunks_in_column(column);
            &in_memory[..]
        } else {
            stored.unwrap_or_default()
        };
        if chunks.is_empty() {
            return Vec::new();
        }
        encode_column(chunks).unwrap_or_else(|err| {
            tracing::error!(?column, "Не удалось сжать столбец: {err}");
            Vec::new()
        })
    }

    /// Загрузка мира вокруг игроков, генерация, свет, ответы с диска. Каждый проход цикла.
    fn update_world(&mut self) {
        let positions: Vec<Vec3> = self.players().map(|player| player.position).collect();
        if !positions.is_empty() || self.streamer.loaded_columns() > 0 {
            self.streamer
                .update_around(&mut self.world, &self.tasks, &positions);
        } else {
            self.streamer.process_io(&mut self.world);
        }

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
                WorldJobResult::Meshed { .. }
                | WorldJobResult::Lod { .. }
                | WorldJobResult::LodEdit { .. }
                | WorldJobResult::FoliageTint { .. } => {}
            }
        }
        self.light_scheduler
            .dispatch(&mut self.world, &self.streamer, &self.tasks, LIGHT_BUDGET);
        self.world.clear_dirty();

        for (column, stored) in self.streamer.take_reads() {
            self.reading.remove(&column);
            let waiting: Vec<PlayerId> = self
                .players()
                .filter(|player| player.columns.get(&column) == Some(&false))
                .map(|player| player.id)
                .collect();
            for id in waiting {
                self.send_column(id, column, Some(&stored));
            }
            if let Some(waiting) = self.far_reads.remove(&column) {
                let data = self.column_data(column, Some(&stored));
                for id in waiting {
                    self.send(
                        Target::Player(id),
                        ServerMessage::FarColumn {
                            column,
                            data: data.clone(),
                        },
                    );
                }
            }
            for connection in self.connections.values_mut() {
                if let Some(player) = &mut connection.player
                    && let Some(active) = player.columns.get_mut(&column)
                {
                    *active = true;
                }
            }
        }
    }

    // --- Тик ---

    fn tick(&mut self) {
        self.tick += 1;
        let dt = TICK_SECONDS;
        // Одиночная игра в паузе стоит; в сетевой пауза одного ничего не останавливает.
        let active = self.players().any(|player| !player.paused);
        if active {
            if !self.time_frozen {
                self.clock.advance(dt);
            }
            if let Some(offset) = self.weather.update(dt) {
                self.lightning(offset);
            }
            let rain = self.weather.rain();
            if let Some(offset) = self.weather.phenomena.update(self.clock.seconds, rain) {
                self.meteor(offset);
            }
            self.update_meteors(dt);
            self.update_containers(dt);
            let centers: Vec<IVec3> = self
                .players()
                .map(|player| player.position.floor().as_ivec3())
                .collect();
            self.farming
                .update(&mut self.world, &self.generator, &centers, dt, self.clock.seconds);
            self.random_ticks.dry = self.weather.rain() < crate::simulation::rainfall::PUDDLE_RAIN;
            self.random_ticks.update(&mut self.world, &centers, dt);
            self.snowfall.update(
                &mut self.world,
                &self.generator,
                self.weather.rain(),
                &centers,
                dt,
            );
            self.rainfall.update(
                &mut self.world,
                &self.generator,
                self.weather.rain(),
                &centers,
                dt,
            );
            self.update_players(dt);
            if self.tick.is_multiple_of(EXPLORE_PERIOD) {
                self.explore();
            }
            self.close_far_crafting();
            self.update_blocks(dt);
            self.update_entities(dt);
            self.update_mobs(dt);
        }
        self.send_snapshots();
        self.drop_silent();
        if self.last_autosave.elapsed() >= AUTOSAVE_INTERVAL {
            self.save(false);
        }
    }

    /// Молния бьёт на смещении `offset` от случайного игрока вне паузы: меняет мир в точке
    /// (`lightning::strike`, если столбец загружен), ранит и поджигает мобов рядом; видят
    /// её игроки ближе `STRIKE_RANGE`.
    fn lightning(&mut self, offset: glam::Vec2) {
        let centers: Vec<Vec3> = self
            .players()
            .filter(|player| !player.paused)
            .map(|player| player.position)
            .collect();
        if centers.is_empty() {
            return;
        }
        let center = centers[(self.rng.next() % centers.len() as u64) as usize];
        let point = glam::Vec2::new(center.x, center.z) + offset;
        let column = point.floor().as_ivec2();
        let loaded = self.loaded(IVec3::new(column.x, 0, column.y));
        if loaded && let Some(top) = self.world.precipitation_height(column.x, column.y) {
            let hit = IVec3::new(column.x, top - 1, column.y);
            let effect = lightning::strike(&mut self.world, hit, &mut self.rng);
            tracing::debug!(?hit, ?effect, "Молния");
            let ground = hit.as_vec3() + Vec3::new(0.5, 1.0, 0.5);
            for mob in &mut self.mobs.list {
                if mob.position.distance(ground) <= lightning::MOB_RADIUS {
                    mob.strike(lightning::MOB_DAMAGE, ground);
                }
            }
        }
        let near: Vec<PlayerId> = self
            .players()
            .filter(|player| {
                glam::Vec2::new(player.position.x, player.position.z).distance(point)
                    <= STRIKE_RANGE
            })
            .map(|player| player.id)
            .collect();
        for id in near {
            self.event(Target::Player(id), Event::Strike(column));
        }
    }

    /// Метеорит появляется в небе на смещении `offset` от случайного игрока вне паузы:
    /// видят его игроки ближе `METEOR_RANGE`, упадёт он через `METEOR_FALL_SECONDS`.
    fn meteor(&mut self, offset: glam::Vec2) {
        let centers: Vec<Vec3> = self
            .players()
            .filter(|player| !player.paused)
            .map(|player| player.position)
            .collect();
        if centers.is_empty() {
            return;
        }
        let center = centers[(self.rng.next() % centers.len() as u64) as usize];
        let point = glam::Vec2::new(center.x, center.z) + offset;
        let column = point.floor().as_ivec2();
        self.meteors.push((column, phenomena::METEOR_FALL_SECONDS));
        let near: Vec<PlayerId> = self
            .players()
            .filter(|player| {
                glam::Vec2::new(player.position.x, player.position.z).distance(point)
                    <= METEOR_RANGE
            })
            .map(|player| player.id)
            .collect();
        for id in near {
            self.event(Target::Player(id), Event::Meteor(column));
        }
    }

    /// Метеориты долетают: кратер (`phenomena::crater`), если вокруг всё загружено; мобы
    /// рядом ранены и горят.
    fn update_meteors(&mut self, dt: f32) {
        for meteor in &mut self.meteors {
            meteor.1 -= dt;
        }
        let landed: Vec<glam::IVec2> = self
            .meteors
            .iter()
            .filter(|meteor| meteor.1 <= 0.0)
            .map(|meteor| meteor.0)
            .collect();
        self.meteors.retain(|meteor| meteor.1 > 0.0);
        for column in landed {
            let reach = 16;
            let loaded = [(-1, -1), (-1, 1), (1, -1), (1, 1)].iter().all(|&(x, z)| {
                self.loaded(IVec3::new(column.x + x * reach, 0, column.y + z * reach))
            });
            let Some(top) = self.world.precipitation_height(column.x, column.y) else {
                continue;
            };
            if !loaded {
                continue;
            }
            let hit = IVec3::new(column.x, top - 1, column.y);
            let formed = phenomena::crater(&mut self.world, hit, &mut self.rng);
            tracing::debug!(?hit, formed, "Метеорит");
            let ground = hit.as_vec3() + Vec3::new(0.5, 1.0, 0.5);
            for mob in &mut self.mobs.list {
                if mob.position.distance(ground) <= phenomena::METEOR_MOB_RADIUS {
                    mob.strike(phenomena::METEOR_MOB_DAMAGE, ground);
                }
            }
        }
    }

    /// Все метки карты — всем.
    fn send_marks(&mut self) {
        let list = self.marks.list().to_vec();
        self.send(Target::All, ServerMessage::Marks(list));
    }

    /// Живые игроки в выживании разведывают карту вокруг себя: чем выше над рельефом, тем
    /// дальше (`map::explore_radius`); новые области — всем.
    fn explore(&mut self) {
        let mut changed: Vec<map::ExploredRegion> = Vec::new();
        let seen: Vec<Vec3> = self
            .players()
            .filter(|player| !player.dead && !player.gameplay.is_creative())
            .map(|player| player.position)
            .collect();
        for feet in seen {
            let ground = self
                .generator
                .surface_level(feet.x.floor() as i32, feet.z.floor() as i32);
            let Some(radius) = map::explore_radius(feet, ground) else {
                continue;
            };
            for region in self.exploration.reveal(feet.x, feet.z, radius) {
                changed.retain(|old| old.region != region.region);
                changed.push(region);
            }
        }
        if !changed.is_empty() {
            self.send(Target::All, ServerMessage::Explored(changed));
        }
    }

    /// Клиенты шлют положение 20 раз в секунду, свёрнутые — 10: долгая тишина — связь
    /// пропала. Подключение без приветствия держится недолго.
    fn drop_silent(&mut self) {
        let silent: Vec<ConnectionId> = self
            .connections
            .iter()
            .filter(|(_, connection)| {
                let limit = if connection.player.is_some() {
                    CLIENT_SILENCE
                } else {
                    HELLO_TIMEOUT
                };
                connection.last_heard.elapsed() > limit
                    || (connection.player.is_none() && connection.connected.elapsed() > limit)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in silent {
            tracing::info!(id, "Клиент не отвечает, отключение");
            self.queue_to(
                id,
                ServerMessage::Disconnect {
                    reason: "Нет ответа от клиента".into(),
                },
            );
            self.disconnect(id);
        }
    }

    /// Множитель небесного света: время суток и тучи.
    fn daylight(&self) -> f32 {
        self.clock.daylight() * self.weather.daylight_factor()
    }

    /// Печи горят и без игроков рядом; при смене огня блок меняется на горящий или потухший.
    fn update_containers(&mut self, dt: f32) {
        use crate::world::block::{BlockId, Lit};
        for (pos, lit) in self.containers.tick(dt) {
            let block = self.world.block(pos);
            if block.base() == BlockId::FURNACE {
                self.world.set_block(pos, block.with(Lit(lit)));
            }
        }
    }

    /// Здоровье, сытость, воздух; сон: когда спят все, наступает утро.
    fn update_players(&mut self, dt: f32) {
        self.for_each_player(|server, player| {
            // Спящий не голодает.
            if let Some(sleep) = &mut player.sleep {
                sleep.update(dt);
                return;
            }
            if player.dead || player.gameplay.is_creative() {
                return;
            }
            let body = player.body();
            let feet = player.position;
            let (cold, heat, parch, wet) = vitals::climate(vitals::Climate {
                world: &server.world,
                biome: server
                    .generator
                    .biome_at(feet.x.floor() as i32, feet.z.floor() as i32),
                feet,
                eye: player.eye(),
                night: server.clock.is_night(),
                daylight: server.clock.daylight(),
                rain: server.weather.rain(),
                armor: &player.gameplay.inventory.armor,
            });
            let exposure = Exposure {
                moving: player.moving,
                sprinting: player.moving && player.sprinting,
                head_in_water: body.head_in_water(&server.world),
                contact: body.contact(&server.world),
                diving: player.gameplay.inventory.armor[ArmorSlot::Head as usize]
                    .is_some_and(|stack| stack.item == ItemId::DIVING_HELMET),
                fireproof: player.gameplay.inventory.armor[ArmorSlot::Feet as usize]
                    .is_some_and(|stack| stack.item == ItemId::OBSIDIAN_BOOTS),
                cold,
                heat,
                parch,
                wet,
            };
            if player.vitals.tick(dt, exposure) > 0.0 {
                server.event(
                    Target::Player(player.id),
                    Event::Hurt {
                        knockback: Vec3::ZERO,
                        sound: None,
                    },
                );
                server.check_death(player);
            }
        });

        let everyone_asleep = self.players().count() > 0
            && self
                .players()
                .all(|player| player.sleep.is_some_and(|mut sleep| sleep.update(0.0)));
        if everyone_asleep {
            let night_start = self.clock.seconds;
            self.clock.sleep_until_morning();
            // Пшеница растёт и пока игроки спят.
            let slept_for = (self.clock.seconds - night_start) as f32;
            let beds: Vec<IVec3> = self
                .players()
                .filter_map(|player| player.sleep.map(|sleep| sleep.head))
                .collect();
            self.farming
                .catch_up(&mut self.world, &self.generator, &beds, slept_for);
            if self.weather.rain() > 0.0 {
                self.weather.set(Sky::Clear);
            }
            self.for_each_player(|server, player| server.wake(player, true));
        }
    }

    /// Верстак сломан или игрок отошёл от него — окно закрывается: сетка возвращается в
    /// инвентарь (остаток выпадает), клиент по `craft_size` 2 закрывает окно сам.
    fn close_far_crafting(&mut self) {
        self.for_each_player(|server, player| {
            let Some(table) = player.crafting_table else {
                return;
            };
            let center = table.as_vec3() + Vec3::splat(0.5);
            if server.world.block(table) == crate::world::block::BlockId::CRAFTING_TABLE
                && center.distance(player.eye()) <= actions::CONTAINER_RANGE
            {
                return;
            }
            player.crafting_table = None;
            for stack in player.gameplay.close_inventory() {
                server.throw_stack(player, stack, player.look());
            }
        });
    }

    /// Встать с кровати: на её выход, если она цела.
    fn wake(&mut self, player: &mut ServerPlayer, slept: bool) {
        let Some(sleep) = player.sleep.take() else {
            return;
        };
        self.send(Target::Player(player.id), ServerMessage::Woke { slept });
        if sleep::bed_at(&self.world, sleep.head).is_some() {
            let exit = sleep::bed_exit(&self.world, sleep.head, sleep.facing);
            self.teleport(player, exit);
        }
    }

    fn teleport(&mut self, player: &mut ServerPlayer, position: Vec3) {
        player.teleport += 1;
        player.position = position;
        self.send(
            Target::Player(player.id),
            ServerMessage::Teleport {
                id: player.teleport,
                position,
            },
        );
    }

    /// Здоровье кончилось: всё, что было при себе, рассыпается на месте смерти.
    fn check_death(&mut self, player: &mut ServerPlayer) {
        if player.dead || !player.vitals.is_dead() {
            return;
        }
        player.dead = true;
        player.death = Some(player.position.floor().as_ivec3());
        self.wake(player, false);
        player.open_container = None;
        player.crafting_table = None;
        let position = player.position + Vec3::Y;
        for stack in player.gameplay.take_all_items() {
            self.drop_item(position, stack, Vec3::Y * 4.0);
        }
    }

    /// Предмет выпадает в мир с небольшим случайным разлётом.
    fn drop_item(&mut self, position: Vec3, stack: ItemStack, velocity: Vec3) {
        let mut jitter = || ((self.rng.next() % 1000) as f32 / 1000.0 - 0.5) * 2.0;
        let spread = Vec3::new(jitter(), 0.0, jitter());
        self.entities.spawn_item(position, stack, velocity + spread);
    }

    /// Блоки, которые меняются сами, — по клеткам, изменённым с прошлого тика: жидкости
    /// растекаются, листва без древесины опадает, сыпучие без опоры падают.
    fn update_blocks(&mut self, dt: f32) {
        let changed = std::mem::take(&mut self.block_updates);
        if self.marks.track_camps(&self.world, &changed) {
            self.send_marks();
        }
        self.liquids.notify(&self.world, &changed, self.tick);
        self.leaf_decay.notify(&self.world, &changed, self.tick);
        let streamer = &self.streamer;
        let loaded = |cell: IVec3| streamer.is_loaded(column_of(ChunkPos::split(cell).0));
        let events = self.liquids.update(&mut self.world, self.tick, loaded);
        let fallen = self.leaf_decay.update(&mut self.world, self.tick, loaded);
        self.falling.check(&mut self.world, changed, loaded);
        for (pos, block) in fallen {
            self.drop_block_loot(pos, block);
        }
        for event in events {
            match event {
                LiquidEvent::Washed(pos, block) => self.drop_block_loot(pos, block),
                LiquidEvent::Hardened(pos) => {
                    let center = pos.as_vec3() + Vec3::splat(0.5);
                    let near = Target::Near {
                        position: center,
                        except: None,
                    };
                    self.event(near, Event::Puff(center));
                    self.sound_at(crate::sound::Sound::Splash, center, None);
                }
            }
        }
        self.update_falling(dt);
    }

    /// Блок разрушился сам (смыт водой, опал): крошки и его добыча.
    fn drop_block_loot(&mut self, pos: IVec3, block: crate::world::block::BlockId) {
        self.broken_event(pos, block, None);
        let roll = crate::world::noise::hash2(pos.y as u64, pos.x, pos.z);
        let center = pos.as_vec3() + Vec3::splat(0.5);
        for (item, count) in crate::items::block_loot(block, roll) {
            self.drop_item(center, ItemStack::new(item, count), Vec3::ZERO);
        }
    }

    /// Падающие блоки встают блоком (со звуком) или рассыпаются предметом.
    fn update_falling(&mut self, dt: f32) {
        let streamer = &self.streamer;
        let loaded = |cell: IVec3| streamer.is_loaded(column_of(ChunkPos::split(cell).0));
        for landing in self.falling.update(&mut self.world, dt, loaded) {
            match landing {
                Landing::Placed(cell, block) => {
                    if let Some(material) = block.def().material {
                        let center = cell.as_vec3() + Vec3::splat(0.5);
                        self.sound_at(crate::sound::Sound::Place(material), center, None);
                    }
                }
                Landing::Dropped(position, stack) => self.drop_item(position, stack, Vec3::ZERO),
            }
        }
    }

    /// Физика выпавших предметов и подбор их ближайшим игроком.
    fn update_entities(&mut self, dt: f32) {
        let (ids, collectors): (Vec<ConnectionId>, Vec<Option<Vec3>>) = self
            .connections
            .iter()
            .filter_map(|(id, connection)| {
                let player = connection.player.as_ref()?;
                Some((*id, (!player.dead).then(|| player.position + Vec3::Y * 0.9)))
            })
            .unzip();
        let mut reachable = self.entities.update(&self.world, dt, &collectors);
        // С конца, чтобы удаление не сдвигало ещё не обработанные индексы.
        reachable.sort_unstable_by_key(|(index, _)| std::cmp::Reverse(*index));
        for (index, collector) in reachable {
            let Some(player) = self
                .connections
                .get_mut(&ids[collector])
                .and_then(|connection| connection.player.as_mut())
            else {
                continue;
            };
            let stack = self.entities.items[index].stack;
            let leftover = player.gameplay.inventory.add_stack(stack);
            let id = player.id;
            if leftover == 0 {
                self.entities.items.swap_remove(index);
            } else {
                self.entities.items[index].stack.count = leftover;
            }
            if leftover < stack.count {
                self.event(
                    Target::Player(id),
                    Event::Sound(crate::sound::Sound::Pickup),
                );
            }
        }
    }

    /// Мобы: ИИ и физика, удары по игрокам, добыча с убитых, детёныши.
    fn update_mobs(&mut self, dt: f32) {
        let (ids, players): (Vec<ConnectionId>, Vec<(Vec3, bool)>) = self
            .connections
            .iter()
            .filter_map(|(id, connection)| {
                let player = connection.player.as_ref()?;
                Some((*id, (player.position, player.targetable())))
            })
            .unzip();
        let generator = self.generator.clone();
        let biome = move |x: i32, z: i32| generator.biome_at(x, z);
        let context = MobContext {
            players: &players,
            daylight: self.daylight(),
            biome: &biome,
            rain: self.weather.rain(),
        };
        let events = self.mobs.update(&self.world, dt, context);
        for (index, damage, direction) in events.hits {
            let Some(mut player) = self
                .connections
                .get_mut(&ids[index])
                .and_then(|connection| connection.player.take())
            else {
                continue;
            };
            // Броня снимает часть урона и изнашивается.
            let inventory = &mut player.gameplay.inventory;
            let taken = damage * (1.0 - inventory.protection());
            if inventory.wear_armor(damage) {
                self.event(Target::Player(player.id), Event::ToolBroke);
            }
            player.vitals.health = (player.vitals.health - taken).max(0.0);
            self.event(
                Target::Player(player.id),
                Event::Hurt {
                    knockback: direction * 6.0 + Vec3::Y * 4.0,
                    sound: Some(crate::sound::Sound::Hurt),
                },
            );
            self.wake(&mut player, false);
            self.check_death(&mut player);
            if let Some(connection) = self.connections.get_mut(&ids[index]) {
                connection.player = Some(player);
            }
        }
        for birth in events.births {
            self.event(
                Target::Near {
                    position: birth,
                    except: None,
                },
                Event::Hearts {
                    position: birth + Vec3::Y * 0.6,
                    count: 7,
                },
            );
        }
        for position in events.vanished {
            self.event(
                Target::Near {
                    position,
                    except: None,
                },
                Event::Puff(position + Vec3::Y * 0.5),
            );
        }
        for (position, stack) in events.drops {
            self.drop_item(position, stack, Vec3::Y * 3.0);
        }
    }

    /// Каждому игроку — сущности вокруг него, время; погода — реже.
    fn send_snapshots(&mut self) {
        let views: Vec<PlayerView> = self.players().map(ServerPlayer::view).collect();
        let snapshots: Vec<(PlayerId, EntitySnapshot)> = self
            .players()
            .map(|player| {
                let near = |position: Vec3, range: f32| position.distance(player.position) < range;
                let snapshot = EntitySnapshot {
                    tick: self.tick,
                    mobs: self
                        .mobs
                        .list
                        .iter()
                        .filter(|mob| near(mob.position, MOB_RANGE))
                        .map(|mob| mob.view())
                        .collect(),
                    items: self
                        .entities
                        .items
                        .iter()
                        .filter(|item| near(item.position, ITEM_RANGE))
                        .map(|item| crate::net::protocol::ItemView {
                            id: item.id,
                            item: item.stack.item,
                            count: item.stack.count,
                            position: item.position,
                            age: item.age,
                        })
                        .collect(),
                    players: views
                        .iter()
                        .filter(|view| view.id != player.id)
                        .copied()
                        .collect(),
                    falling: self
                        .falling
                        .list
                        .iter()
                        .filter(|falling| near(falling.position, ITEM_RANGE))
                        .map(|falling| FallingView {
                            id: falling.id,
                            block: falling.block,
                            position: falling.position,
                            velocity: falling.velocity,
                        })
                        .collect(),
                };
                (player.id, snapshot)
            })
            .collect();
        for (id, snapshot) in snapshots {
            self.send(Target::Player(id), ServerMessage::Entities(snapshot));
        }
        self.send(
            Target::All,
            ServerMessage::Clock {
                seconds: self.clock.seconds,
                frozen: self.time_frozen,
            },
        );
        if self.tick.is_multiple_of(WEATHER_PERIOD) {
            let weather = Box::new(self.weather.clone());
            self.send(Target::All, ServerMessage::Weather(weather));
        }
    }

    // --- Рассылка ---

    /// Очередь сообщений, изменения блоков подписчикам, состояние игроков и открытых
    /// сундуков — тем, у кого оно изменилось.
    fn flush(&mut self) {
        // Сначала очередь: ответ со столбцом должен прийти раньше изменений в нём.
        for (target, message) in std::mem::take(&mut self.outbox) {
            for connection in self.connections.values_mut() {
                let Some(player) = &connection.player else {
                    continue;
                };
                let wanted = match target {
                    Target::Player(id) => player.id == id,
                    Target::All => true,
                    Target::Near { position, except } => {
                        except != Some(player.id)
                            && player.position.distance(position) < EVENT_RANGE
                    }
                };
                if wanted && connection.outgoing.send(message.clone()).is_err() {
                    connection.closed = true;
                }
            }
        }

        let mut changed = self.world.take_changes();
        if !changed.is_empty() {
            changed.sort_unstable_by_key(|pos| (pos.x, pos.y, pos.z));
            changed.dedup();
            self.block_updates.extend_from_slice(&changed);
            self.changed_columns.extend(
                changed
                    .iter()
                    .map(|pos| IVec2::new(pos.x.div_euclid(16), pos.z.div_euclid(16))),
            );
            let changes: Vec<(IVec3, crate::world::block::BlockId)> = changed
                .into_iter()
                .map(|pos| (pos, self.world.block(pos)))
                .collect();
            for connection in self.connections.values_mut() {
                let Some(player) = &connection.player else {
                    continue;
                };
                let visible: Vec<_> = changes
                    .iter()
                    .copied()
                    .filter(|(pos, _)| {
                        let column = IVec2::new(pos.x.div_euclid(16), pos.z.div_euclid(16));
                        player.columns.get(&column) == Some(&true)
                    })
                    .collect();
                if !visible.is_empty()
                    && connection
                        .outgoing
                        .send(ServerMessage::BlockChanges(visible))
                        .is_err()
                {
                    connection.closed = true;
                }
            }
        }

        let containers = &self.containers;
        for connection in self.connections.values_mut() {
            let Some(player) = &mut connection.player else {
                continue;
            };
            let state = player.state();
            // С новым подтверждением — и содержимое сундука: клиент мог отбросить старое,
            // пока его клики не были подтверждены.
            let mut resend_container = false;
            if player
                .sent_state
                .as_ref()
                .is_none_or(|sent| state_differs(sent, &state))
            {
                resend_container = player
                    .sent_state
                    .as_ref()
                    .is_none_or(|sent| sent.ack != state.ack);
                player.sent_state = Some(state.clone());
                if connection
                    .outgoing
                    .send(ServerMessage::PlayerState(Box::new(state)))
                    .is_err()
                {
                    connection.closed = true;
                }
            }

            // Сломан или игрок отошёл — закрывается и у клиента.
            let eye = player.eye();
            let open = player
                .open_container
                .filter(|pos| {
                    (pos.as_vec3() + Vec3::splat(0.5)).distance(eye) <= actions::CONTAINER_RANGE
                })
                .and_then(|pos| Some((pos, containers.get(pos)?.clone())));
            if player.open_container.is_some() && open.is_none() {
                player.open_container = None;
            }
            if open != player.sent_container || (resend_container && open.is_some()) {
                player.sent_container = open.clone();
                if connection
                    .outgoing
                    .send(ServerMessage::Container(open))
                    .is_err()
                {
                    connection.closed = true;
                }
            }
        }

        let closed: Vec<ConnectionId> = self
            .connections
            .iter()
            .filter(|(_, connection)| connection.closed)
            .map(|(id, _)| *id)
            .collect();
        for id in closed {
            self.disconnect(id);
        }
    }

    // --- Сохранение ---

    fn store_player(&mut self, player: &ServerPlayer) {
        let record = player.record();
        if self.owner.as_deref() == Some(player.name.as_str()) {
            self.meta.owner = record;
            self.write_meta();
        } else if let Err(err) = self.storage.save_player(&player.name, &record) {
            tracing::error!(name = %player.name, "Не удалось сохранить игрока: {err}");
        }
    }

    fn write_meta(&self) {
        if let Err(err) = self.storage.save_meta(&self.meta) {
            tracing::error!("Не удалось сохранить метаданные мира: {err}");
        }
    }

    /// Всё на диск. `wait` — дождаться записи столбцов (остановка сервера).
    fn save(&mut self, wait: bool) {
        self.last_autosave = Instant::now();
        self.announce_changed_columns();
        let started = Instant::now();
        self.meta.world_time = self.clock.seconds;
        self.meta.weather = Some(self.weather.clone());
        self.meta.farms_away = self
            .farming
            .away
            .iter()
            .map(|(column, left)| (*column, *left))
            .collect();
        let records: Vec<(String, PlayerRecord)> = self
            .players()
            .map(|player| (player.name.clone(), player.record()))
            .collect();
        for (name, record) in records {
            if self.owner.as_deref() == Some(name.as_str()) {
                self.meta.owner = record;
            } else if let Err(err) = self.storage.save_player(&name, &record) {
                tracing::error!(%name, "Не удалось сохранить игрока: {err}");
            }
        }
        if let Err(err) = self.storage.save_containers(&self.containers.saved()) {
            tracing::error!("Не удалось сохранить сундуки и печи: {err}");
        }
        if let Err(err) = self.storage.save_marks(&self.marks.serialize()) {
            tracing::error!("Не удалось сохранить метки карты: {err}");
        }
        if let Err(err) = self.storage.save_exploration(&self.exploration.serialize()) {
            tracing::error!("Не удалось сохранить разведанную карту: {err}");
        }
        if let Err(err) = self.storage.save_mobs(&self.mobs.saved()) {
            tracing::error!("Не удалось сохранить прирученных животных: {err}");
        }
        self.write_meta();
        if wait {
            self.streamer.flush(&mut self.world);
            tracing::info!(elapsed = ?started.elapsed(), "Мир сохранён");
        } else {
            self.streamer.save_loaded(&self.world);
        }
    }
}
