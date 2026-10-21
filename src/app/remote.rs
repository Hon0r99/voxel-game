//! Клиент сервера: приём сообщений, подтверждения предсказанных действий, события,
//! отправка движения. Правила игры — на сервере (`server/`), здесь только их отражение.

use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

use glam::{IVec3, Vec3};

use super::{State, crack_stage};
use crate::{
    audio::Sound,
    gameplay::GameMode,
    hud::Screen,
    net::{
        ClientLink,
        protocol::{
            Action, ClientMessage, Event, PROTOCOL_VERSION, PlayerMove, PlayerState, ServerMessage,
            Welcome,
        },
    },
    simulation::sleep::Sleep,
    storage::decode_column,
    streaming::column_of,
    world::{block::BlockId, chunk::ChunkPos},
};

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
        self.seq = self.seq.wrapping_add(1);
        self.link.send(ClientMessage::Action {
            seq: self.seq,
            action,
        });
        self.seq
    }

    /// Изменить блок у себя до ответа сервера: пока действие `seq` не подтверждено,
    /// чужие изменения этой клетки не применяются.
    pub(super) fn predict(&mut self, pos: IVec3, block: BlockId, seq: u32) {
        if self.column_loaded(pos) {
            self.world.set_block(pos, block);
            self.predicted.insert(pos, seq);
        }
    }

    fn column_loaded(&self, pos: IVec3) -> bool {
        self.streamer.is_loaded(column_of(ChunkPos::split(pos).0))
    }

    /// Положение игрока — не чаще `MOVE_PERIOD`, сразу после переноса и при падении.
    pub(super) fn send_move_if_due(&mut self) {
        if self.last_move.elapsed() >= MOVE_PERIOD || self.pending_fall.is_some() {
            self.send_move();
        }
    }

    pub(super) fn send_move(&mut self) {
        self.last_move = Instant::now();
        let movement = self.input.movement();
        let moving =
            self.screen == Screen::Playing && (movement.forward != 0.0 || movement.strafe != 0.0);
        self.link.send(ClientMessage::Move(PlayerMove {
            position: self.player.position,
            velocity: self.player.velocity,
            yaw: self.camera.yaw,
            pitch: self.camera.pitch,
            on_ground: self.player.on_ground,
            flying: self.player.flying,
            moving,
            sprinting: moving && movement.sprint,
            fall: self.pending_fall.take(),
            teleport: self.teleport,
            mining: self.mining.map(|(pos, progress)| (pos, crack_stage(progress))),
            swings: self.hand.swings,
        }));
    }

    /// Просьбы о столбцах, которые клиент сгенерировал или выгрузил.
    pub(super) fn send_column_requests(&mut self) {
        for column in self.streamer.take_requests() {
            self.link.send(ClientMessage::RequestColumn(column));
        }
        for column in self.streamer.take_forgotten() {
            self.link.send(ClientMessage::ForgetColumn(column));
        }
    }

    /// Всё, что прислал сервер с прошлого кадра.
    pub(super) fn poll_server(&mut self) {
        loop {
            match self.link.try_recv() {
                Ok(Some(message)) => {
                    self.last_heard = Instant::now();
                    self.handle_message(message);
                }
                Ok(None) => break,
                Err(_) => {
                    self.disconnected
                        .get_or_insert_with(|| "Соединение с сервером потеряно".into());
                    break;
                }
            }
        }
        // Сервер шлёт время каждый тик: тишина — значит, он завис или сеть пропала.
        if self.last_heard.elapsed() > SERVER_SILENCE {
            self.disconnected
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
        if paused != self.paused_sent {
            self.paused_sent = paused;
            self.link.send(ClientMessage::Pause(paused));
        }
    }

    fn handle_message(&mut self, message: ServerMessage) {
        match message {
            ServerMessage::Welcome(_) => {}
            ServerMessage::Disconnect { reason } => {
                tracing::warn!(%reason, "Сервер закрыл соединение");
                self.disconnected = Some(reason);
            }
            ServerMessage::Column { column, data } => {
                let stored = if data.is_empty() {
                    Vec::new()
                } else {
                    decode_column(column, &data).unwrap_or_else(|err| {
                        tracing::warn!(?column, "Столбец с сервера повреждён: {err}");
                        Vec::new()
                    })
                };
                self.streamer
                    .on_remote_column(&mut self.world, column, stored);
            }
            ServerMessage::BlockChanges(changes) => {
                for (pos, block) in changes {
                    if !self.predicted.contains_key(&pos) && self.column_loaded(pos) {
                        self.world.set_block(pos, block);
                    }
                }
            }
            ServerMessage::Ack { seq, blocks } => {
                self.acked = seq;
                self.predicted.retain(|_, pending| *pending > seq);
                for (pos, block) in blocks {
                    if !self.predicted.contains_key(&pos) && self.column_loaded(pos) {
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
                self.teleport = id;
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
                    self.wake_fade = sleep.fade();
                }
                self.leaving_bed = false;
            }
            ServerMessage::Event(event) => self.handle_event(event),
            ServerMessage::PlayerJoined { id, name } => {
                self.push_chat(format!("{name} в игре"));
                if id != self.player_id {
                    self.others.insert(id, name);
                }
            }
            ServerMessage::PlayerLeft(id) => {
                if let Some(name) = self.others.remove(&id) {
                    self.push_chat(format!("{name} вышел"));
                }
            }
            ServerMessage::Chat { from, text } if from.is_empty() => self.push_chat(text),
            ServerMessage::Chat { from, text } => self.push_chat(format!("<{from}> {text}")),
            ServerMessage::Selection(selection) => self.renderer.set_selection(selection),
            ServerMessage::Marks(marks) => self.world_marks = marks,
            ServerMessage::Explored(regions) => {
                self.exploration.merge(&regions);
                if self.screen == Screen::Map && !self.gameplay.is_creative() {
                    self.map_stale = true;
                }
            }
        }
    }

    /// Есть действия, которые сервер ещё не подтвердил.
    fn predicted_actions(&self) -> bool {
        self.acked != self.seq
    }

    /// Состояние игрока с сервера. Пока не подтверждены все отправленные действия, оно
    /// старее предсказанного — тогда ждём следующего.
    fn apply_state(&mut self, state: PlayerState) {
        self.acked = state.ack;
        self.bed_mark = state.bed;
        self.death_mark = state.death;
        self.camp_mark = state.camp;
        if state.ack != self.seq {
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
                self.damage_flash = 0.35;
                self.player.velocity += knockback;
                if let Some(sound) = sound {
                    self.audio.play(sound);
                }
            }
            Event::Strike(offset) => self.strike = Some(offset),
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
            assert!(started.elapsed() < Duration::from_secs(5), "нет итога подключения");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(result.err().as_deref(), Some("мест нет"));
    }
}
