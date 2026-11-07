//! Клиент сервера: приём сообщений, подтверждения предсказанных действий, события,
//! отправка движения. Правила игры — на сервере (`server/`), здесь только их отражение.

use std::{
    collections::HashMap,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

use glam::{IVec2, IVec3, Vec3};

use super::{State, crack_stage};
use crate::{
    gameplay::GameMode,
    hud::Screen,
    net::{
        ClientLink,
        protocol::{
            Action, ClientMessage, Event, PROTOCOL_VERSION, PlayerId, PlayerMove, PlayerState,
            ServerMessage, Welcome,
        },
    },
    simulation::sleep::Sleep,
    sound::Sound,
    storage::decode_column,
    streaming::column_of,
    world::{
        block::BlockId,
        chunk::{Chunk, ChunkPos},
    },
};

/// Связь с сервером: подключение, игроки, номера действий и предсказания, переносы.
pub(super) struct NetSession {
    pub(super) link: ClientLink,
    /// Свой номер на сервере и имена других игроков.
    pub(super) player_id: PlayerId,
    pub(super) others: HashMap<PlayerId, String>,
    /// Номер последнего отправленного действия, последнего подтверждённого и клетки,
    /// изменённые до подтверждения.
    pub(super) seq: u32,
    pub(super) acked: u32,
    pub(super) predicted: HashMap<IVec3, u32>,
    /// Последний принятый перенос с сервера.
    pub(super) teleport: u32,
    pub(super) last_move: Instant,
    /// Когда сервер присылал что-нибудь последний раз.
    pub(super) last_heard: Instant,
    /// Падение, о котором сервер ещё не знает.
    pub(super) pending_fall: Option<f32>,
    /// Пауза, о которой знает сервер.
    pub(super) paused_sent: bool,
    /// Сервер закрыл подключение — выйти в меню.
    pub(super) disconnected: Option<String>,
}

/// Как часто клиент сообщает своё положение.
const MOVE_PERIOD: Duration = Duration::from_millis(50);
/// Сколько ждать приветствия сервера.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
/// Звуки в мире слышны в этом радиусе.
const HEARING: f32 = 24.0;
/// Столько без сообщений сервера — связь потеряна.
const SERVER_SILENCE: Duration = Duration::from_secs(30);

/// Войти на сервер под именем `name`: приветствие или причина отказа.
pub fn handshake(link: &ClientLink, name: &str) -> Result<Welcome, String> {
    link.send(ClientMessage::Hello {
        protocol: PROTOCOL_VERSION,
        name: name.to_string(),
    });
    let started = Instant::now();
    while started.elapsed() < HANDSHAKE_TIMEOUT {
        match link.recv_timeout(Duration::from_millis(100)) {
            Ok(Some(ServerMessage::Welcome(welcome))) => return Ok(*welcome),
            Ok(Some(ServerMessage::Disconnect { reason })) => return Err(reason),
            Ok(_) => {}
            Err(_) => return Err("Сервер закрыл соединение".into()),
        }
    }
    Err("Сервер не ответил".into())
}

/// Подключение к чужому серверу в фоновом потоке: TCP (до 5 с) и приветствие (до 30 с) не
/// держат главный поток — меню рисует «Подключение…» и может его отменить.
pub struct PendingJoin {
    result: Receiver<Result<(ClientLink, Welcome), String>>,
}

impl PendingJoin {
    pub fn start(address: String, name: String) -> Self {
        let (sender, result) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("net-connect".into())
            .spawn(move || {
                let joined = crate::net::tcp::connect(&address)
                    .map_err(|err| format!("Не удалось подключиться: {err}"))
                    .and_then(|link| handshake(&link, &name).map(|welcome| (link, welcome)));
                // Отменённое подключение никто не ждёт: соединение закроется вместе с `link`.
                let _ = sender.send(joined);
            });
        if let Err(err) = spawned {
            let (sender, failed) = mpsc::channel();
            let _ = sender.send(Err(format!("Не удалось начать подключение: {err}")));
            return Self { result: failed };
        }
        Self { result }
    }

    /// Итог подключения, если оно закончилось.
    pub fn poll(&self) -> Option<Result<(ClientLink, Welcome), String>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("Подключение прервалось".into())),
        }
    }
}

impl State {
    /// Отправить действие; возвращает его номер.
    pub(super) fn act(&mut self, action: Action) -> u32 {
        self.net.seq = self.net.seq.wrapping_add(1);
        self.net.link.send(ClientMessage::Action {
            seq: self.net.seq,
            action,
        });
        self.net.seq
    }

    /// Изменить блок у себя до ответа сервера: пока действие `seq` не подтверждено,
    /// чужие изменения этой клетки не применяются.
    pub(super) fn predict(&mut self, pos: IVec3, block: BlockId, seq: u32) {
        if self.column_loaded(pos) {
            self.world.set_block(pos, block);
            self.net.predicted.insert(pos, seq);
        }
    }

    fn column_loaded(&self, pos: IVec3) -> bool {
        self.streaming
            .streamer
            .is_loaded(column_of(ChunkPos::split(pos).0))
    }

    /// Положение игрока — не чаще `MOVE_PERIOD`, сразу после переноса и при падении.
    pub(super) fn send_move_if_due(&mut self) {
        if self.net.last_move.elapsed() >= MOVE_PERIOD || self.net.pending_fall.is_some() {
            self.send_move();
        }
    }

    pub(super) fn send_move(&mut self) {
        self.net.last_move = Instant::now();
        let movement = self.input.movement();
        let moving =
            self.screen == Screen::Playing && (movement.forward != 0.0 || movement.strafe != 0.0);
        self.net.link.send(ClientMessage::Move(PlayerMove {
            position: self.player.position,
            velocity: self.player.velocity,
            yaw: self.camera.yaw,
            pitch: self.camera.pitch,
            on_ground: self.player.on_ground,
            flying: self.player.flying,
            moving,
            sprinting: moving && movement.sprint,
            fall: self.net.pending_fall.take(),
            teleport: self.net.teleport,
            mining: self
                .mining
                .map(|(pos, progress)| (pos, crack_stage(progress))),
            swings: self.hand.swings,
        }));
    }

    /// Просьбы о столбцах, которые клиент сгенерировал или выгрузил.
    pub(super) fn send_column_requests(&mut self) {
        for column in self.streaming.streamer.take_requests() {
            self.net.link.send(ClientMessage::RequestColumn(column));
        }
        for column in self.streaming.streamer.take_forgotten() {
            self.net.link.send(ClientMessage::ForgetColumn(column));
        }
        let streamer = &self.streaming.streamer;
        for column in self
            .streaming
            .lod
            .take_far_requests(|column| streamer.is_loaded(column))
        {
            self.net.link.send(ClientMessage::RequestFarColumn(column));
        }
    }

    /// Всё, что прислал сервер с прошлого кадра.
    pub(super) fn poll_server(&mut self) {
        loop {
            match self.net.link.try_recv() {
                Ok(Some(message)) => {
                    self.net.last_heard = Instant::now();
                    self.handle_message(message);
                }
                Ok(None) => break,
                Err(_) => {
                    self.net
                        .disconnected
                        .get_or_insert_with(|| "Соединение с сервером потеряно".into());
                    break;
                }
            }
        }
        // Сервер шлёт время каждый тик: тишина — значит, он завис или сеть пропала.
        if self.net.last_heard.elapsed() > SERVER_SILENCE {
            self.net
                .disconnected
                .get_or_insert_with(|| "Сервер не отвечает".into());
        }
        self.entities = self.snapshots.sample();
    }

    /// Окно свёрнуто: только связь — приём сообщений и своё положение.
    pub(super) fn network_idle(&mut self) {
        self.poll_server();
        self.send_move_if_due();
    }

    /// Пауза у сервера: меню паузы или свёрнутое окно. Одиночная игра в это время стоит,
    /// сетевая — нет (сервер стоит, только когда в паузе все).
    pub(super) fn sync_pause(&mut self) {
        let paused = self.screen == Screen::Paused || self.occluded;
        if paused != self.net.paused_sent {
            self.net.paused_sent = paused;
            self.net.link.send(ClientMessage::Pause(paused));
        }
    }

    fn handle_message(&mut self, message: ServerMessage) {
        match message {
            ServerMessage::Welcome(_) => {}
            ServerMessage::Disconnect { reason } => {
                tracing::warn!(%reason, "Сервер закрыл соединение");
                self.net.disconnected = Some(reason);
            }
            ServerMessage::Column { column, data } => {
                let stored = decode_remote(column, &data);
                self.streaming
                    .streamer
                    .on_remote_column(&mut self.world, column, stored);
            }
            ServerMessage::EditedColumns(columns) => self.streaming.lod.add_far_columns(columns),
            ServerMessage::FarColumn { column, data } => {
                let stored = decode_remote(column, &data);
                self.streaming
                    .lod
                    .on_far_column(column, stored, &self.streaming.tasks);
            }
            ServerMessage::BlockChanges(changes) => {
                for (pos, block) in changes {
                    if !self.net.predicted.contains_key(&pos) && self.column_loaded(pos) {
                        self.world.set_block(pos, block);
                    }
                }
            }
            ServerMessage::Ack { seq, blocks } => {
                self.net.acked = seq;
                self.net.predicted.retain(|_, pending| *pending > seq);
                for (pos, block) in blocks {
                    if !self.net.predicted.contains_key(&pos) && self.column_loaded(pos) {
                        self.world.set_block(pos, block);
                    }
                }
            }
            ServerMessage::PlayerState(state) => self.apply_state(*state),
            ServerMessage::Container(container) => {
                // Пока клики не подтверждены, своё предсказание важнее.
                if self.predicted_actions() {
                    return;
                }
                match container {
                    Some((pos, container)) if self.open_container == Some(pos) => {
                        self.container = Some(container);
                    }
                    // Сундук сломали, пока он был открыт.
                    None if self.open_container.is_some() && self.container.is_some() => {
                        self.set_screen(Screen::Playing);
                    }
                    _ => {}
                }
            }
            ServerMessage::Entities(snapshot) => self.snapshots.push(snapshot),
            ServerMessage::Clock { seconds, frozen } => {
                self.clock.seconds = seconds;
                self.time_frozen = frozen;
            }
            ServerMessage::Weather(weather) => self.weather = *weather,
            ServerMessage::Teleport { id, position } => {
                self.net.teleport = id;
                self.player.teleport(position);
                self.send_move();
            }
            ServerMessage::Sleep { head, facing } => {
                self.sleep = Some(Sleep::new(head, facing));
                self.leaving_bed = false;
                self.player.velocity = Vec3::ZERO;
                self.attack_held = false;
                self.mining = None;
            }
            ServerMessage::Woke { slept: _ } => {
                if let Some(sleep) = self.sleep.take() {
                    self.effects.wake_fade = sleep.fade();
                }
                self.leaving_bed = false;
            }
            ServerMessage::Event(event) => self.handle_event(event),
            ServerMessage::PlayerJoined { id, name } => {
                self.push_chat(format!("{name} в игре"));
                if id != self.net.player_id {
                    self.net.others.insert(id, name);
                }
            }
            ServerMessage::PlayerLeft(id) => {
                if let Some(name) = self.net.others.remove(&id) {
                    self.push_chat(format!("{name} вышел"));
                }
            }
            ServerMessage::Chat { from, text } if from.is_empty() => self.push_chat(text),
            ServerMessage::Chat { from, text } => self.push_chat(format!("<{from}> {text}")),
            ServerMessage::Selection(selection) => self.renderer.set_selection(selection),
            ServerMessage::Marks(marks) => self.map.marks = marks,
            ServerMessage::Explored(regions) => {
                self.map.exploration.merge(&regions);
                if self.screen == Screen::Map && !self.gameplay.is_creative() {
                    self.map.stale = true;
                }
            }
        }
    }

    /// Есть действия, которые сервер ещё не подтвердил.
    fn predicted_actions(&self) -> bool {
        self.net.acked != self.net.seq
    }

    /// Состояние игрока с сервера. Пока не подтверждены все отправленные действия, оно
    /// старее предсказанного — тогда ждём следующего.
    fn apply_state(&mut self, state: PlayerState) {
        self.net.acked = state.ack;
        self.map.bed = state.bed;
        self.map.death = state.death;
        self.map.camp = state.camp;
        if state.ack != self.net.seq {
            return;
        }
        if state.mode != self.gameplay.mode && state.mode == GameMode::Survival {
            self.player.flying = false;
            self.player.noclip = false;
        }
        // Сервер закрыл верстак (сломан или игрок отошёл) — окно закрывается.
        let table_closed = self.screen == Screen::Inventory
            && self.gameplay.craft_size == 3
            && state.craft_size == 2;
        self.gameplay.mode = state.mode;
        if self.gameplay.inventory.selected != state.inventory.selected {
            self.selection_changed = Instant::now();
        }
        self.gameplay.inventory = state.inventory;
        self.gameplay.cursor_stack = state.cursor_stack;
        self.gameplay.craft_grid = state.craft_grid;
        self.gameplay.craft_size = usize::from(state.craft_size).clamp(2, 3);
        self.gameplay.workshop = state.workshop;
        self.vitals.health = state.health;
        self.vitals.food = state.food;
        self.vitals.air = state.air;
        self.vitals.warmth = state.warmth;
        self.vitals.water = state.water;
        if table_closed {
            self.set_screen(Screen::Playing);
        }
        if state.dead && self.screen != Screen::Dead {
            self.set_screen(Screen::Dead);
        } else if !state.dead && self.screen == Screen::Dead {
            self.set_screen(Screen::Playing);
        }
    }

    fn handle_event(&mut self, event: Event) {
        let near = |position: Vec3, camera: Vec3| position.distance(camera) < HEARING;
        let camera = self.camera.position;
        match event {
            Event::Sound(sound) => self.audio.play(sound),
            Event::SoundAt(sound, position) => {
                if near(position, camera) {
                    self.audio.play(sound);
                }
            }
            Event::BlockBroken { pos, block } => {
                self.particles.break_block(pos, block);
                if near(pos.as_vec3(), camera)
                    && let Some(material) = block.def().material
                {
                    self.audio.play(Sound::Break(material));
                }
            }
            Event::Hearts { position, count } => {
                self.particles.hearts(position, count as usize);
            }
            Event::Puff(position) => self.particles.puff(position),
            Event::Hurt { knockback, sound } => {
                self.effects.damage_flash = 0.35;
                self.player.velocity += knockback;
                if let Some(sound) = sound {
                    self.audio.play(sound);
                }
            }
            Event::Strike(offset) => self.strike = Some(offset),
            Event::Meteor(column) => {
                let camera = self.player.eye_position();
                self.weather_view.meteor(column, &self.world, camera);
            }
            Event::ToolBroke => {
                self.audio.play(Sound::ToolBreak);
                self.selection_changed = Instant::now();
            }
            Event::Notice(text) => self.notify(text),
        }
    }

    /// Встать с кровати: просьба серверу (он ответит `Woke` и переносом).
    pub(super) fn leave_bed(&mut self) {
        if !self.leaving_bed {
            self.leaving_bed = true;
            self.act(Action::LeaveBed);
        }
    }
}

/// Изменённые чанки столбца из сообщения сервера; повреждённые данные — как без правок.
fn decode_remote(column: IVec2, data: &[u8]) -> Vec<(ChunkPos, Chunk)> {
    if data.is_empty() {
        return Vec::new();
    }
    decode_column(column, data).unwrap_or_else(|err| {
        tracing::warn!(?column, "Столбец с сервера повреждён: {err}");
        Vec::new()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::{ServerInput, tcp::Listener};

    #[test]
    fn pending_join_waits_in_background_and_reports_refusal() {
        let (server, input) = mpsc::channel();
        let listener = Listener::bind("127.0.0.1:0", server).unwrap();
        let pending = PendingJoin::start(listener.address().to_string(), "Гость".into());
        // Сервер ещё не ответил: итога нет, а вызывающий поток не ждёт.
        assert!(pending.poll().is_none());
        let ServerInput::Connected { outgoing, .. } =
            input.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!("первым приходит подключение");
        };
        outgoing
            .send(ServerMessage::Disconnect {
                reason: "мест нет".into(),
            })
            .unwrap();
        let started = Instant::now();
        let result = loop {
            if let Some(result) = pending.poll() {
                break result;
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "нет итога подключения"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(result.err().as_deref(), Some("мест нет"));
    }
}
