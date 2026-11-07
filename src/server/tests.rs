//! Сервер с ботами-клиентами через каналы: вход, изменения столбцов, правки блоков,
//! сохранение игроков.

use std::{
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

use glam::{IVec2, IVec3};

use super::*;
use crate::{
    items::ItemId,
    net::protocol::{Action, Aim},
    storage::{decode_column, tests::TempDir},
    streaming::column_of,
    world::{WORLD_MAX_Y, WORLD_MIN_Y, block::BlockId},
};

struct Harness {
    server: Server,
    input: Receiver<ServerInput>,
    sender: Sender<ServerInput>,
}

impl Harness {
    fn new(dir: &std::path::Path, owner: &str) -> Self {
        Self::open(dir, owner, false, false)
    }

    /// `dev` — режим разработчика, `flat` — плоский мир.
    fn open(dir: &std::path::Path, owner: &str, dev: bool, flat: bool) -> Self {
        let server = Server::open(ServerConfig {
            dir: dir.to_path_buf(),
            seed: 11,
            creative: true,
            owner: Some(owner.into()),
            world_threads: 2,
            dev,
            flat,
        })
        .unwrap();
        let (sender, input) = mpsc::channel();
        Self {
            server,
            input,
            sender,
        }
    }

    fn step(&mut self) {
        self.server.step(&self.input, true);
    }

    /// Входит игрок `name`; возвращает подключение и приветствие.
    fn join(&mut self, name: &str) -> (ClientLink, Welcome) {
        let link = ClientLink::local(self.sender.clone());
        link.send(ClientMessage::Hello {
            protocol: PROTOCOL_VERSION,
            name: name.into(),
        });
        let welcome = self.wait(&link, |message| match message {
            ServerMessage::Welcome(welcome) => Some(*welcome),
            _ => None,
        });
        (link, welcome)
    }

    /// Шаги сервера, пока клиент не получит подходящее сообщение.
    fn wait<T>(
        &mut self,
        link: &ClientLink,
        mut pick: impl FnMut(ServerMessage) -> Option<T>,
    ) -> T {
        let started = Instant::now();
        loop {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "сервер не ответил"
            );
            self.step();
            while let Some(message) = link.try_recv().unwrap() {
                if let Some(found) = pick(message) {
                    return found;
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Шаги, пока у сервера не загрузится столбец.
    fn wait_loaded(&mut self, column: IVec2) {
        let started = Instant::now();
        while !self.server.streamer.is_loaded(column) {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "столбец не загрузился"
            );
            self.step();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Единственный вошедший игрок.
    fn player(&mut self) -> &mut ServerPlayer {
        self.server
            .connections
            .values_mut()
            .find_map(|connection| connection.player.as_deref_mut())
            .unwrap()
    }

    /// Верхний твёрдый блок в точке.
    fn ground(&self, x: i32, z: i32) -> IVec3 {
        (WORLD_MIN_Y..WORLD_MAX_Y)
            .rev()
            .map(|y| IVec3::new(x, y, z))
            .find(|cell| self.server.world.block(*cell).is_solid())
            .unwrap()
    }
}

fn column_at(position: glam::Vec3) -> IVec2 {
    column_of(ChunkPos::split(position.floor().as_ivec3()).0)
}

/// Изменённый блок в ответе на запрос столбца.
fn stored_block(column: IVec2, data: &[u8], pos: IVec3) -> Option<BlockId> {
    let (chunk_pos, local) = ChunkPos::split(pos);
    decode_column(column, data)
        .unwrap()
        .into_iter()
        .find(|(p, _)| *p == chunk_pos)
        .map(|(_, chunk)| chunk.get_local(local))
}

#[test]
fn players_join_and_see_each_others_edits() {
    let dir = TempDir::new();
    let mut harness = Harness::new(&dir.0, "Хозяин");
    let (host, welcome) = harness.join("Хозяин");
    assert_eq!(welcome.fingerprint, TerrainGenerator::new(11).fingerprint());
    assert_eq!(welcome.state.mode, GameMode::Creative);

    let column = column_at(welcome.position);
    harness.wait_loaded(column);
    let (guest, guest_welcome) = harness.join("Гость");
    assert_eq!(guest_welcome.players.len(), 1);
    assert_eq!(guest_welcome.state.mode, GameMode::Creative);

    // Гость подписывается на столбец: изменений ещё нет.
    guest.send(ClientMessage::RequestColumn(column));
    let data = harness.wait(&guest, |message| match message {
        ServerMessage::Column { column: c, data } if c == column => Some(data),
        _ => None,
    });
    assert!(data.is_empty());

    // Хозяин ставит стекло на землю под собой.
    let feet = welcome.position.floor().as_ivec3();
    let ground = harness.ground(feet.x + 1, feet.z);
    host.send(ClientMessage::Action {
        seq: 1,
        action: Action::PickBlock(BlockId::GLASS),
    });
    host.send(ClientMessage::Action {
        seq: 2,
        action: Action::Use(Aim {
            eye: welcome.position,
            forward: glam::Vec3::X,
            block: Some((ground, IVec3::Y)),
        }),
    });
    let placed = ground + IVec3::Y;
    let blocks = harness.wait(&host, |message| match message {
        ServerMessage::Ack { seq: 2, blocks } => Some(blocks),
        _ => None,
    });
    assert!(blocks.contains(&(placed, BlockId::GLASS)), "{blocks:?}");

    // Гость получает изменение, потому что подписан на столбец.
    let changes = harness.wait(&guest, |message| match message {
        ServerMessage::BlockChanges(changes) => Some(changes),
        _ => None,
    });
    assert_eq!(changes, vec![(placed, BlockId::GLASS)]);

    // Новый запрос столбца уже содержит правку.
    let placed_column = column_at(placed.as_vec3());
    guest.send(ClientMessage::RequestColumn(placed_column));
    let data = harness.wait(&guest, |message| match message {
        ServerMessage::Column { column: c, data } if c == placed_column => Some(data),
        _ => None,
    });
    assert_eq!(
        stored_block(placed_column, &data, placed),
        Some(BlockId::GLASS)
    );

    // Второй игрок с тем же именем не входит.
    let twin = ClientLink::local(harness.sender.clone());
    twin.send(ClientMessage::Hello {
        protocol: PROTOCOL_VERSION,
        name: "Гость".into(),
    });
    let reason = harness.wait(&twin, |message| match message {
        ServerMessage::Disconnect { reason } => Some(reason),
        _ => None,
    });
    assert!(reason.contains("уже на сервере"), "{reason}");
}

#[test]
fn edits_and_players_survive_restart() {
    let dir = TempDir::new();
    let placed;
    let guest_position;
    {
        let mut harness = Harness::new(&dir.0, "Хозяин");
        let (host, welcome) = harness.join("Хозяин");
        harness.wait_loaded(column_at(welcome.position));
        let feet = welcome.position.floor().as_ivec3();
        let ground = harness.ground(feet.x, feet.z + 1);
        placed = ground + IVec3::Y;
        host.send(ClientMessage::Action {
            seq: 1,
            action: Action::PickBlock(BlockId::PLANKS),
        });
        host.send(ClientMessage::Action {
            seq: 2,
            action: Action::Use(Aim {
                eye: welcome.position,
                forward: glam::Vec3::Z,
                block: Some((ground, IVec3::Y)),
            }),
        });
        harness.wait(&host, |message| match message {
            ServerMessage::Ack { seq: 2, .. } => Some(()),
            _ => None,
        });

        let (guest, guest_welcome) = harness.join("Гость");
        guest_position = guest_welcome.position + glam::Vec3::new(3.0, 0.0, 0.0);
        guest.send(ClientMessage::Move(PlayerMove {
            position: guest_position,
            ..PlayerMove::default()
        }));
        harness.step();
        harness.server.shutdown();
    }

    // Хозяин — в world.json, гость — в players/.
    let mut harness = Harness::new(&dir.0, "Хозяин");
    assert!(dir.0.join("world.json").exists());
    assert!(dir.0.join("players").join("Гость.json").exists());
    let (_guest, welcome) = harness.join("Гость");
    assert!(welcome.position.distance(guest_position) < 1e-3);

    let column = column_at(placed.as_vec3());
    let (host, _) = harness.join("Хозяин");
    host.send(ClientMessage::RequestColumn(column));
    let data = harness.wait(&host, |message| match message {
        ServerMessage::Column { column: c, data } if c == column => Some(data),
        _ => None,
    });
    assert_eq!(stored_block(column, &data, placed), Some(BlockId::PLANKS));
}

/// Дальний рельеф: список столбцов с правками при входе и дальний запрос без подписки.
#[test]
fn far_columns_are_listed_and_served_without_subscription() {
    let dir = TempDir::new();
    // Правка далеко от точки появления — только на диске.
    let far = IVec2::new(200, -200);
    let far_block = IVec3::new(far.x * 16 + 3, 70, far.y * 16 + 5);
    {
        let storage = WorldStorage::open(&dir.0).unwrap();
        let (chunk_pos, _) = ChunkPos::split(far_block);
        let chunk = crate::world::chunk::Chunk::uniform(BlockId::STONE);
        storage.save_columns(&[(far, vec![(chunk_pos, chunk)])]).unwrap();
    }
    let mut harness = Harness::new(&dir.0, "Хозяин");
    let (host, welcome) = harness.join("Хозяин");
    let edited = harness.wait(&host, |message| match message {
        ServerMessage::EditedColumns(columns) => Some(columns),
        _ => None,
    });
    assert_eq!(edited, vec![far]);

    // С диска: ответ с правкой, подписки нет.
    host.send(ClientMessage::RequestFarColumn(far));
    let data = harness.wait(&host, |message| match message {
        ServerMessage::FarColumn { column, data } if column == far => Some(data),
        _ => None,
    });
    assert_eq!(stored_block(far, &data, far_block), Some(BlockId::STONE));
    assert!(!harness.player().columns.contains_key(&far));

    // Загруженный столбец без правок: пустой ответ и никаких `BlockChanges` в нём потом.
    let column = column_at(welcome.position);
    harness.wait_loaded(column);
    let (guest, _) = harness.join("Гость");
    guest.send(ClientMessage::RequestFarColumn(column));
    let data = harness.wait(&guest, |message| match message {
        ServerMessage::FarColumn { column: c, data } if c == column => Some(data),
        _ => None,
    });
    assert!(data.is_empty());

    let feet = welcome.position.floor().as_ivec3();
    let ground = harness.ground(feet.x + 1, feet.z);
    host.send(ClientMessage::Action {
        seq: 1,
        action: Action::PickBlock(BlockId::GLASS),
    });
    host.send(ClientMessage::Action {
        seq: 2,
        action: Action::Use(Aim {
            eye: welcome.position,
            forward: glam::Vec3::X,
            block: Some((ground, IVec3::Y)),
        }),
    });
    harness.wait(&host, |message| match message {
        ServerMessage::Ack { seq: 2, .. } => Some(()),
        _ => None,
    });
    for _ in 0..5 {
        harness.step();
    }
    while let Some(message) = guest.try_recv().unwrap() {
        assert!(
            !matches!(message, ServerMessage::BlockChanges(_)),
            "дальний запрос не подписывает"
        );
    }

    // После сохранения всем — изменённые с прошлого раза столбцы.
    let placed_column = column_at((ground + IVec3::Y).as_vec3());
    harness.server.save(false);
    let changed = harness.wait(&guest, |message| match message {
        ServerMessage::EditedColumns(columns) => Some(columns),
        _ => None,
    });
    assert!(changed.contains(&placed_column), "{changed:?}");
    assert!(!changed.contains(&far));
    harness.server.save(false);
    harness.step();
    while let Some(message) = guest.try_recv().unwrap() {
        assert!(
            !matches!(message, ServerMessage::EditedColumns(_)),
            "без новых изменений список не шлётся"
        );
    }

    // Новый игрок видит в списке и столбец, изменённый в памяти.
    let (late, _) = harness.join("Поздний");
    let edited = harness.wait(&late, |message| match message {
        ServerMessage::EditedColumns(columns) => Some(columns),
        _ => None,
    });
    assert!(edited.contains(&far));
    assert!(edited.contains(&placed_column));
}

#[test]
fn names_are_safe_file_names() {
    assert!(valid_name("Игрок_1"));
    assert!(valid_name("steve-2"));
    assert!(!valid_name(""));
    assert!(!valid_name("../world"));
    assert!(!valid_name("a b"));
    assert!(!valid_name("очень_длинное_имя_игрока"));
}

/// Сервер в своём потоке и клиент, который, как игра, генерирует столбцы сам и спрашивает
/// у сервера их изменения.
#[test]
fn threaded_server_serves_a_generating_client() {
    use crate::{
        app::handshake,
        streaming::{WorldJobResult, spawn_world_tasks},
    };

    let dir = TempDir::new();
    let mut server = ServerHandle::start(ServerConfig {
        dir: dir.0.clone(),
        seed: 3,
        creative: false,
        owner: Some("Хозяин".into()),
        world_threads: 2,
        dev: false,
        flat: false,
    })
    .unwrap();
    let link = server.connect_local();
    let welcome = handshake(&link, "Хозяин").unwrap();
    assert_eq!(welcome.state.mode, GameMode::Survival);

    let generator = Arc::new(TerrainGenerator::new(welcome.seed));
    assert_eq!(welcome.fingerprint, generator.fingerprint());
    let tasks = spawn_world_tasks(generator);
    let mut world = World::default();
    let mut streamer = ChunkStreamer::remote(2);
    streamer.update(&mut world, &tasks, welcome.position);
    let started = Instant::now();
    while streamer.loaded_columns() < 13 {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "мир не загрузился"
        );
        while let Some(WorldJobResult::Generated { column, chunks }) =
            tasks.recv_timeout(Duration::from_millis(1))
        {
            streamer.on_generated(&mut world, column, chunks);
        }
        for column in streamer.take_requests() {
            link.send(ClientMessage::RequestColumn(column));
        }
        while let Some(message) = link.try_recv().unwrap() {
            if let ServerMessage::Column { column, data } = message {
                let stored = if data.is_empty() {
                    Vec::new()
                } else {
                    decode_column(column, &data).unwrap()
                };
                streamer.on_remote_column(&mut world, column, stored);
            }
        }
    }

    // Выживание: ломается земля под ногами, сервер подтверждает воздух.
    let feet = welcome.position.floor().as_ivec3();
    let ground = (WORLD_MIN_Y..WORLD_MAX_Y)
        .rev()
        .map(|y| IVec3::new(feet.x, y, feet.z))
        .find(|cell| world.block(*cell).is_solid())
        .unwrap();
    link.send(ClientMessage::Action {
        seq: 1,
        action: Action::Break(ground),
    });
    let started = Instant::now();
    let blocks = loop {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "нет подтверждения"
        );
        if let Some(ServerMessage::Ack { seq: 1, blocks }) =
            link.recv_timeout(Duration::from_millis(50)).unwrap()
        {
            break blocks;
        }
    };
    assert_eq!(blocks, vec![(ground, BlockId::AIR)]);
    drop(link);
    server.stop();

    // Остановка сохранила правку.
    let storage = WorldStorage::open(&dir.0).unwrap();
    let column = column_at(ground.as_vec3());
    let (chunk_pos, local) = ChunkPos::split(ground);
    let chunks = storage.load_column(column).unwrap();
    let (_, chunk) = chunks.iter().find(|(pos, _)| *pos == chunk_pos).unwrap();
    assert_eq!(chunk.get_local(local), BlockId::AIR);
}

#[test]
fn survival_players_cannot_teleport() {
    let dir = TempDir::new();
    let mut harness = Harness::new(&dir.0, "Хозяин");
    let (host, welcome) = harness.join("Хозяин");
    // Хозяин в творческом режиме — переключиться на выживание.
    host.send(ClientMessage::Action {
        seq: 1,
        action: Action::ToggleMode,
    });
    let state = harness.wait(&host, |message| match message {
        ServerMessage::PlayerState(state) if state.ack == 1 => Some(state),
        _ => None,
    });
    assert_eq!(state.mode, GameMode::Survival);

    let step = welcome.position + glam::Vec3::new(3.0, 0.0, 0.0);
    host.send(ClientMessage::Move(PlayerMove {
        position: step,
        ..PlayerMove::default()
    }));
    host.send(ClientMessage::Move(PlayerMove {
        position: welcome.position + glam::Vec3::new(500.0, 0.0, 0.0),
        ..PlayerMove::default()
    }));
    let (id, position) = harness.wait(&host, |message| match message {
        ServerMessage::Teleport { id, position } => Some((id, position)),
        _ => None,
    });
    assert_eq!(id, 1);
    assert!(position.distance(step) < 1e-4, "{position}");

    // Старые положения после переноса не принимаются, новые — с его номером.
    host.send(ClientMessage::Move(PlayerMove {
        position: step + glam::Vec3::X,
        teleport: 0,
        ..PlayerMove::default()
    }));
    harness.step();
    let player = harness.server.players().next().unwrap();
    assert!(player.position.distance(step) < 1e-4);
}

#[test]
fn survival_players_explore_the_map_and_it_survives_restart() {
    let dir = TempDir::new();
    let feet;
    {
        let mut harness = Harness::new(&dir.0, "Хозяин");
        let (host, welcome) = harness.join("Хозяин");
        feet = welcome.position;
        // В творческом режиме карта не разведывается.
        for _ in 0..(2 * EXPLORE_PERIOD) {
            harness.step();
        }
        assert!(harness.server.exploration.regions().is_empty());
        host.send(ClientMessage::Action {
            seq: 1,
            action: Action::ToggleMode,
        });
        let regions = harness.wait(&host, |message| match message {
            ServerMessage::Explored(regions) if !regions.is_empty() => Some(regions),
            _ => None,
        });
        let mut seen = crate::world::map::Exploration::default();
        seen.merge(&regions);
        assert!(seen.block_explored(feet.x as i32, feet.z as i32));
        assert!(seen.block_explored(feet.x as i32 + 40, feet.z as i32));
        assert!(!seen.block_explored(feet.x as i32 + 400, feet.z as i32));
        harness.server.save(true);
    }
    let mut harness = Harness::new(&dir.0, "Хозяин");
    let (host, _) = harness.join("Хозяин");
    let regions = harness.wait(&host, |message| match message {
        ServerMessage::Explored(regions) => Some(regions),
        _ => None,
    });
    let mut seen = crate::world::map::Exploration::default();
    seen.merge(&regions);
    assert!(seen.block_explored(feet.x as i32, feet.z as i32), "при входе — вся разведка");
}

#[test]
fn ordered_lightning_reaches_the_player_as_a_world_column() {
    let dir = TempDir::new();
    let mut harness = Harness::new(&dir.0, "Хозяин");
    let (host, welcome) = harness.join("Хозяин");
    host.send(ClientMessage::Action {
        seq: 1,
        action: Action::Creative(crate::net::protocol::CreativeCommand::Weather(
            crate::simulation::weather::WeatherChange::Strike,
        )),
    });
    let column = harness.wait(&host, |message| match message {
        ServerMessage::Event(Event::Strike(column)) => Some(column),
        _ => None,
    });
    let feet = glam::Vec2::new(welcome.position.x, welcome.position.z);
    let distance = (column.as_vec2() + 0.5).distance(feet);
    assert!((20.0..=170.0).contains(&distance), "молния в {distance} блоках");
}

#[test]
fn sand_falls_when_support_is_removed() {
    let dir = TempDir::new();
    let mut harness = Harness::new(&dir.0, "Хозяин");
    let (host, welcome) = harness.join("Хозяин");
    harness.wait_loaded(column_at(welcome.position));
    let feet = welcome.position.floor().as_ivec3();
    let ground = harness.ground(feet.x + 2, feet.z);
    let support = ground + IVec3::Y;
    let sand = ground + IVec3::Y * 3;
    harness.server.world.set_block(support, BlockId::DIRT);
    harness.server.world.set_block(support + IVec3::Y, BlockId::AIR);
    harness.server.world.set_block(sand, BlockId::SAND);
    for _ in 0..30 {
        harness.step();
    }
    // Песок над пустотой упал на землю.
    assert_eq!(harness.server.world.block(sand), BlockId::AIR);
    assert_eq!(harness.server.world.block(support + IVec3::Y), BlockId::SAND);

    // Без опоры падает снова, и клиент видит его в снимках.
    harness.server.world.set_block(support, BlockId::AIR);
    let seen = harness.wait(&host, |message| match message {
        ServerMessage::Entities(snapshot) => snapshot.falling.first().map(|view| view.block),
        _ => None,
    });
    assert_eq!(seen, BlockId::SAND);
    for _ in 0..20 {
        harness.step();
    }
    assert_eq!(harness.server.world.block(support), BlockId::SAND);
    assert!(harness.server.falling.list.is_empty());
}

#[test]
fn bedroll_camp_is_a_one_time_respawn_and_flags_are_shared() {
    let dir = TempDir::new();
    let mut harness = Harness::new(&dir.0, "Хозяин");
    let (host, welcome) = harness.join("Хозяин");
    harness.wait_loaded(column_at(welcome.position));
    host.send(ClientMessage::Action {
        seq: 1,
        action: Action::ToggleMode,
    });
    harness.wait(&host, |message| match message {
        ServerMessage::Ack { seq: 1, .. } => Some(()),
        _ => None,
    });
    let feet = welcome.position.floor().as_ivec3();
    let ground = harness.ground(feet.x + 2, feet.z);
    let camp = ground + IVec3::Y;
    for height in 0..3 {
        harness.server.world.set_block(camp + IVec3::Y * height, BlockId::AIR);
    }
    // Днём спальник отмечает стоянку и остаётся в руке.
    harness.server.clock.seconds = 0.0;
    let player = harness.player();
    player.gameplay.inventory.selected = 0;
    player.gameplay.inventory.slots[0] = Some(ItemStack::new(ItemId::BEDROLL, 1));
    let aim = Aim {
        eye: player.eye(),
        forward: glam::Vec3::NEG_Y,
        block: Some((ground, IVec3::Y)),
    };
    host.send(ClientMessage::Action {
        seq: 2,
        action: Action::Use(aim),
    });
    let state = harness.wait(&host, |message| match message {
        ServerMessage::PlayerState(state) if state.ack >= 2 => Some(state),
        _ => None,
    });
    assert_eq!(state.camp, Some(camp));
    let player = harness.player();
    assert!(player.sleep.is_none() || harness.server.clock.is_night());
    assert_eq!(
        harness.player().gameplay.inventory.slots[0],
        Some(ItemStack::new(ItemId::BEDROLL, 1))
    );

    // Гибель: возрождение у стоянки, и она израсходована.
    let player = harness.player();
    player.vitals.health = 0.0;
    player.dead = true;
    host.send(ClientMessage::Action {
        seq: 3,
        action: Action::Respawn,
    });
    let position = harness.wait(&host, |message| match message {
        ServerMessage::Teleport { position, .. } => Some(position),
        _ => None,
    });
    assert!(position.distance(camp.as_vec3() + glam::Vec3::new(0.5, 0.0, 0.5)) < 1e-4);
    assert_eq!(harness.player().camp, None);

    // Флажок на карте видят все; второй клик убирает.
    host.send(ClientMessage::Action {
        seq: 4,
        action: Action::AddMark(IVec2::new(40, -12)),
    });
    let marks = harness.wait(&host, |message| match message {
        ServerMessage::Marks(marks) if !marks.is_empty() => Some(marks),
        _ => None,
    });
    assert_eq!(marks[0].pos, IVec3::new(40, 0, -12));
    // Подпись флажка видят все.
    host.send(ClientMessage::LabelMark {
        column: IVec2::new(40, -12),
        label: "Шахта".into(),
    });
    harness.wait(&host, |message| match message {
        ServerMessage::Marks(marks) if marks.first().is_some_and(|mark| mark.label == "Шахта") => {
            Some(())
        }
        _ => None,
    });
    host.send(ClientMessage::Action {
        seq: 5,
        action: Action::RemoveMark(IVec2::new(40, -12)),
    });
    harness.wait(&host, |message| match message {
        ServerMessage::Marks(marks) if marks.is_empty() => Some(()),
        _ => None,
    });
}

#[test]
fn buckets_scoop_and_pour_liquid_sources() {
    let dir = TempDir::new();
    let mut harness = Harness::new(&dir.0, "Хозяин");
    let (host, welcome) = harness.join("Хозяин");
    harness.wait_loaded(column_at(welcome.position));
    host.send(ClientMessage::Action {
        seq: 1,
        action: Action::ToggleMode,
    });
    let feet = welcome.position.floor().as_ivec3();
    let ground = harness.ground(feet.x + 2, feet.z);
    let pool = ground + IVec3::Y;
    harness.server.world.set_block(pool, BlockId::WATER);
    for height in 1..=4 {
        harness.server.world.set_block(pool + IVec3::Y * height, BlockId::AIR);
    }
    harness.step();
    let player = harness.player();
    assert_eq!(player.gameplay.mode, GameMode::Survival);
    player.gameplay.inventory.selected = 0;
    player.gameplay.inventory.slots[0] = Some(ItemStack::new(ItemId::BUCKET, 2));
    // Игрок висит над водой и смотрит вниз: пустое ведро черпает источник.
    player.position = pool.as_vec3() + glam::Vec3::new(0.5, 1.5, 0.5);
    let eye = player.eye();
    let forward = glam::Vec3::NEG_Y;
    let aim = Aim {
        eye,
        forward,
        block: Some((ground, IVec3::Y)),
    };
    host.send(ClientMessage::Action {
        seq: 2,
        action: Action::Use(aim),
    });
    harness.wait(&host, |message| match message {
        ServerMessage::Ack { seq: 2, .. } => Some(()),
        _ => None,
    });
    assert_eq!(harness.server.world.block(pool), BlockId::AIR);
    let player = harness.player();
    let inventory = &player.gameplay.inventory;
    assert_eq!(inventory.slots[0], Some(ItemStack::new(ItemId::BUCKET, 1)));
    assert!(
        inventory
            .slots
            .contains(&Some(ItemStack::new(ItemId::WATER_BUCKET, 1)))
    );

    // Полное ведро выливает источник на грань блока под прицелом.
    let slot = inventory
        .slots
        .iter()
        .position(|slot| *slot == Some(ItemStack::new(ItemId::WATER_BUCKET, 1)))
        .unwrap();
    player.gameplay.inventory.selected = slot;
    host.send(ClientMessage::Action {
        seq: 3,
        action: Action::Use(aim),
    });
    harness.wait(&host, |message| match message {
        ServerMessage::Ack { seq: 3, .. } => Some(()),
        _ => None,
    });
    assert_eq!(harness.server.world.block(pool), BlockId::WATER);
    let player = harness.player();
    assert_eq!(
        player.gameplay.inventory.slots[slot],
        Some(ItemStack::new(ItemId::BUCKET, 1))
    );
}

#[test]
fn player_cannot_place_block_into_self_and_full_inventory_drops_leftovers() {
    let dir = TempDir::new();
    let mut harness = Harness::new(&dir.0, "Хозяин");
    let (host, welcome) = harness.join("Хозяин");
    harness.wait_loaded(column_at(welcome.position));

    // Игрок стоит на земле; камень по верху земли попал бы ему в ноги.
    let feet = welcome.position.floor().as_ivec3();
    let ground = harness.ground(feet.x, feet.z);
    harness.player().position = ground.as_vec3() + glam::Vec3::new(0.5, 1.0, 0.5);
    let eye = harness.player().eye();
    host.send(ClientMessage::Action {
        seq: 1,
        action: Action::PickBlock(BlockId::STONE),
    });
    host.send(ClientMessage::Action {
        seq: 2,
        action: Action::Use(Aim {
            eye,
            forward: glam::Vec3::NEG_Y,
            block: Some((ground, IVec3::Y)),
        }),
    });
    harness.wait(&host, |message| match message {
        ServerMessage::Ack { seq: 2, .. } => Some(()),
        _ => None,
    });
    assert_ne!(
        harness.server.world.block(ground + IVec3::Y),
        BlockId::STONE
    );

    // Полный инвентарь в выживании: предмет из руки при закрытии окна выпадает в мир.
    let player = harness.player();
    player.gameplay.mode = GameMode::Survival;
    player.gameplay.inventory.slots = [Some(ItemStack::new(ItemId::DIRT, 64)); 36];
    player.gameplay.cursor_stack = Some(ItemStack::new(ItemId::STICK, 3));
    host.send(ClientMessage::Action {
        seq: 3,
        action: Action::CloseInventory,
    });
    harness.wait(&host, |message| match message {
        ServerMessage::Ack { seq: 3, .. } => Some(()),
        _ => None,
    });
    assert!(
        harness
            .server
            .entities
            .items
            .iter()
            .any(|item| item.stack == ItemStack::new(ItemId::STICK, 3))
    );
}

#[test]
fn crafting_table_closes_when_player_walks_away() {
    let dir = TempDir::new();
    let mut harness = Harness::new(&dir.0, "Хозяин");
    let (host, welcome) = harness.join("Хозяин");
    harness.wait_loaded(column_at(welcome.position));

    let feet = welcome.position.floor().as_ivec3();
    let ground = harness.ground(feet.x, feet.z);
    let table = ground + IVec3::new(2, 1, 0);
    harness
        .server
        .world
        .set_block(table, BlockId::CRAFTING_TABLE);
    let player = harness.player();
    player.gameplay.mode = GameMode::Survival;
    player.position = ground.as_vec3() + glam::Vec3::new(0.5, 1.0, 0.5);
    let eye = player.eye();
    host.send(ClientMessage::Action {
        seq: 1,
        action: Action::Use(Aim {
            eye,
            forward: glam::Vec3::X,
            block: Some((table, IVec3::NEG_X)),
        }),
    });
    harness.wait(&host, |message| match message {
        ServerMessage::Ack { seq: 1, .. } => Some(()),
        _ => None,
    });
    let player = harness.player();
    assert_eq!(player.gameplay.craft_size, 3);
    player.gameplay.craft_grid[8] = Some(ItemStack::new(ItemId::STICK, 2));

    // Рядом — окно открыто; отошёл на 20 блоков — закрыто, палки вернулись в инвентарь.
    harness.step();
    assert_eq!(harness.player().gameplay.craft_size, 3);
    harness.player().position.x += 20.0;
    harness.step();
    let player = harness.player();
    assert_eq!(player.gameplay.craft_size, 2);
    assert_eq!(player.gameplay.craft_grid[8], None);
    assert_eq!(
        player.gameplay.inventory.slots[0],
        Some(ItemStack::new(ItemId::STICK, 2))
    );
}

#[test]
fn survival_cannot_break_liquids() {
    let dir = TempDir::new();
    let mut harness = Harness::new(&dir.0, "Хозяин");
    let (host, welcome) = harness.join("Хозяин");
    harness.wait_loaded(column_at(welcome.position));
    let feet = welcome.position.floor().as_ivec3();
    let water = harness.ground(feet.x + 2, feet.z) + IVec3::Y;
    harness.server.world.set_block(water, BlockId::WATER);
    let player = harness.player();
    player.gameplay.mode = GameMode::Survival;
    player.position = water.as_vec3() + glam::Vec3::new(-1.5, 0.0, 0.5);

    // Подделанное клиентом «сломать воду» в выживании не проходит.
    host.send(ClientMessage::Action {
        seq: 1,
        action: Action::Break(water),
    });
    harness.wait(&host, |message| match message {
        ServerMessage::Ack { seq: 1, .. } => Some(()),
        _ => None,
    });
    assert_eq!(harness.server.world.block(water), BlockId::WATER);
}

/// Ответ сервера на команду в чате.
fn command(harness: &mut Harness, link: &ClientLink, text: &str) -> String {
    link.send(ClientMessage::Chat(text.into()));
    harness.wait(link, |message| match message {
        ServerMessage::Chat { from, text } if from.is_empty() => Some(text),
        _ => None,
    })
}

#[test]
fn dev_commands_fill_undo_and_save_templates() {
    let dir = TempDir::new();
    let templates = TempDir::new();
    let mut harness = Harness::open(&dir.0, "Мастер", true, true);
    harness.server.structures_dir = templates.0.clone();
    let (link, welcome) = harness.join("Мастер");
    assert!(welcome.flat);
    harness.wait_loaded(column_at(welcome.position));

    assert!(command(&mut harness, &link, "/pos1 8 70 12").starts_with("Угол 1"));
    let reply = command(&mut harness, &link, "/pos2 10 71 14");
    assert!(reply.ends_with("3×2×3"), "{reply}");
    let cell = IVec3::new(9, 70, 13);
    assert_eq!(
        command(&mut harness, &link, "/fill 1"),
        "Изменено 18 блоков"
    );
    assert_eq!(harness.server.world.block(cell), BlockId::STONE);
    command(&mut harness, &link, "/undo");
    assert_eq!(harness.server.world.block(cell), BlockId::AIR);

    command(&mut harness, &link, "/fill 25");
    let reply = command(&mut harness, &link, "/save cube");
    assert!(reply.starts_with("Шаблон cube (3×2×3)"), "{reply}");
    let data = std::fs::read(templates.0.join("cube.vxs")).unwrap();
    let template = crate::world::structure::Template::decode(&data).unwrap();
    assert_eq!(template.blocks().count(), 18);
    assert!(command(&mut harness, &link, "/list").contains("cube"));
    assert!(command(&mut harness, &link, "/fly").starts_with("Ошибка"));

    // Колодец ставится тем же кодом, что в генерации, и отменяется целиком.
    let reply = command(&mut harness, &link, "/test well");
    assert!(reply.starts_with("Изменено"), "{reply}");
    let water = harness.server.world.block(IVec3::new(9, 64, 9)).is_water();
    assert!(water, "в колодце вода");
    command(&mut harness, &link, "/undo");
    assert_eq!(harness.server.world.block(IVec3::new(9, 64, 9)), BlockId::GRASS);
    assert!(command(&mut harness, &link, "/locate hut").starts_with("Ошибка"));

    // В обычном мире подземелья находятся.
    let normal = TempDir::new();
    let mut world = Harness::open(&normal.0, "Мастер", true, false);
    let (link, _) = world.join("Мастер");
    let reply = command(&mut world, &link, "/locate dungeon");
    assert!(reply.starts_with("dungeon: "), "{reply}");

    // Без режима разработчика команды не выполняются.
    let other = TempDir::new();
    let mut plain = Harness::new(&other.0, "Игрок");
    let (link, _) = plain.join("Игрок");
    assert!(command(&mut plain, &link, "/fill 1").contains("--dev"));
}
