//! Сообщения между клиентом и сервером. Внутри процесса (одиночная игра) они идут по
//! каналам как есть, по сети — кадрами `postcard` (см. `encode_frame`). Устройство — в
//! docs/multiplayer.md.

use glam::{IVec2, IVec3, Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::{
    containers::Container,
    gameplay::GameMode,
    items::{ARMOR_SLOTS, ClickButton, Inventory, InventoryTarget, ItemId, ItemStack},
    simulation::{
        mobs::{MobAction, MobKind},
        weather::{Weather, WeatherChange},
    },
    sound::Sound,
    world::{
        block::{BlockId, Facing},
        map::ExploredRegion,
    },
};

/// Меняется при любом несовместимом изменении сообщений.
pub const PROTOCOL_VERSION: u32 = 33;

/// Самое большое сообщение по сети: столбец со сжатыми изменёнными чанками — десятки
/// килобайт, снимок сущностей — единицы.
pub const MAX_FRAME_BYTES: usize = 8 << 20;

pub type PlayerId = u32;
pub type EntityId = u32;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ClientMessage {
    /// Первое сообщение подключения.
    Hello {
        protocol: u32,
        name: String,
    },
    Move(PlayerMove),
    /// Действие игрока; `seq` растёт с каждым действием, сервер подтверждает его `Ack`.
    Action {
        seq: u32,
        action: Action,
    },
    /// Клиент сгенерировал столбец и ждёт его изменений; потом получает `BlockChanges` в нём.
    RequestColumn(IVec2),
    /// Клиент выгрузил столбец — изменения в нём больше не нужны.
    ForgetColumn(IVec2),
    /// Изменения дальнего столбца для дальнего рельефа: один ответ `FarColumn`, без подписки.
    RequestFarColumn(IVec2),
    /// Игрок открыл или закрыл меню паузы.
    Pause(bool),
    Chat(String),
    /// Подписать флажок карты в столбце (x, z); пустая подпись — убрать.
    LabelMark { column: IVec2, label: String },
}

/// Положение и состояние тела игрока: движение считает клиент.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PlayerMove {
    pub position: Vec3,
    pub velocity: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub flying: bool,
    /// Для усталости: игрок идёт и бежит.
    pub moving: bool,
    pub sprinting: bool,
    /// Высота завершённого с прошлого сообщения падения — урон считает сервер.
    pub fall: Option<f32>,
    /// Последний принятый `Teleport`: позиции, отправленные до него, сервер не принимает.
    pub teleport: u32,
    /// Блок, который игрок добывает, и стадия трещин 0–9 — другие видят трещины.
    pub mining: Option<(IVec3, u8)>,
    /// Сколько замахов рукой начато (с переполнением) — другие видят замах.
    pub swings: u16,
}

/// Куда смотрит игрок, совершая действие.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Aim {
    pub eye: Vec3,
    pub forward: Vec3,
    /// Блок под прицелом и нормаль грани (нулевая — камера внутри блока).
    pub block: Option<(IVec3, IVec3)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Action {
    /// Блок сломан: мгновенно в творческом режиме или по окончании добычи.
    Break(IVec3),
    /// Правая кнопка: дверь, кровать, сундук, верстак, мотыга, семена, еда или блок.
    Use(Aim),
    AttackMob(EntityId),
    FeedMob(EntityId),
    SelectSlot(u8),
    /// Творческий режим: взять блок под прицелом.
    PickBlock(BlockId),
    InventoryClick {
        target: InventoryTarget,
        button: ClickButton,
    },
    /// Окно инвентаря закрыто: сетка крафта и предмет в руке возвращаются в инвентарь.
    CloseInventory,
    /// Выбросить предмет из выбранного слота.
    Throw(Aim),
    Respawn,
    /// Встать с кровати, не дождавшись утра.
    LeaveBed,
    ToggleMode,
    Creative(CreativeCommand),
    /// Поставить флажок на карте в столбце (x, z).
    AddMark(IVec2),
    /// Убрать флажок в столбце (x, z).
    RemoveMark(IVec2),
}

/// Подпись флажка — не длиннее стольких символов.
pub const MAX_MARK_LABEL: usize = 24;

/// Метка на карте мира, общая для всех игроков.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldMark {
    /// У флажка — столбец (y = 0), у стоянки — клетка костра.
    pub pos: IVec3,
    pub kind: MarkKind,
    /// Подпись флажка (у стоянки пусто).
    pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarkKind {
    /// Поставил игрок на экране карты.
    Flag,
    /// Костёр в мире — стоянка.
    Camp,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum CreativeCommand {
    NextDayPhase,
    ToggleTimeFrozen,
    CycleWeather,
    Weather(WeatherChange),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ServerMessage {
    Welcome(Box<Welcome>),
    /// Сервер закрывает подключение.
    Disconnect {
        reason: String,
    },
    /// Изменённые чанки столбца в формате сохранений; пусто — столбец как сгенерирован.
    Column {
        column: IVec2,
        data: Vec<u8>,
    },
    BlockChanges(Vec<(IVec3, BlockId)>),
    /// Все столбцы мира с правками игроков (после `Welcome`) — для дальнего рельефа.
    EditedColumns(Vec<IVec2>),
    /// Ответ на `RequestFarColumn`: изменённые чанки в формате сохранений; пусто — правок нет.
    FarColumn {
        column: IVec2,
        data: Vec<u8>,
    },
    /// Действие `seq` выполнено; итоговые блоки клеток, которые оно затронуло.
    Ack {
        seq: u32,
        blocks: Vec<(IVec3, BlockId)>,
    },
    PlayerState(Box<PlayerState>),
    /// Открытый игроком сундук или печь; `None` — закрыт (или сломан).
    Container(Option<(IVec3, Container)>),
    Entities(EntitySnapshot),
    Clock {
        seconds: f64,
        frozen: bool,
    },
    Weather(Box<Weather>),
    /// Сервер переносит игрока; клиент отвечает этим `id` в `PlayerMove::teleport`.
    Teleport {
        id: u32,
        position: Vec3,
    },
    /// Игрок лёг в кровать изголовьем `head`.
    Sleep {
        head: IVec3,
        facing: Facing,
    },
    /// Игрок встал с кровати; `slept` — проспал до утра.
    Woke {
        slept: bool,
    },
    Event(Event),
    PlayerJoined {
        id: PlayerId,
        name: String,
    },
    PlayerLeft(PlayerId),
    /// Сообщение чата; пустой `from` — ответ сервера на команду.
    Chat {
        from: String,
        text: String,
    },
    /// Выделение дев-режима `(min, max)` включительно — клиент рисует рамку.
    Selection(Option<(IVec3, IVec3)>),
    /// Разведанные области карты (целиком): при входе — все, потом — изменившиеся.
    Explored(Vec<ExploredRegion>),
    /// Все метки карты — при входе и после каждого изменения.
    Marks(Vec<WorldMark>),
}

/// Ответ на `Hello`: всё, чтобы начать игру.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Welcome {
    pub player: PlayerId,
    pub seed: u64,
    /// `TerrainGenerator::fingerprint` сервера — клиент сверяет свой.
    pub fingerprint: u64,
    /// Плоский мир: клиент генерирует его так же.
    pub flat: bool,
    pub world_name: String,
    pub position: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub flying: bool,
    pub state: PlayerState,
    pub clock: f64,
    pub weather: Weather,
    /// Уже подключённые игроки.
    pub players: Vec<(PlayerId, String)>,
}

/// Состояние игрока, которым распоряжается сервер.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerState {
    /// Последнее выполненное действие: предсказания клиента до него уже учтены.
    pub ack: u32,
    pub mode: GameMode,
    pub inventory: Inventory,
    pub cursor_stack: Option<ItemStack>,
    pub craft_grid: [Option<ItemStack>; 9],
    pub craft_size: u8,
    /// Верстак в мастерской: в сетке можно чинить.
    pub workshop: bool,
    pub health: f32,
    pub food: f32,
    pub air: f32,
    /// Тепло и вода (холод и жажда в походе).
    pub warmth: f32,
    pub water: f32,
    pub dead: bool,
    /// Кровать (точка возрождения) и место последней смерти — метки на карте.
    pub bed: Option<IVec3>,
    pub death: Option<IVec3>,
    /// Стоянка спальника (возрождение здесь один раз).
    pub camp: Option<IVec3>,
}

/// Сущности вокруг игрока на момент тика.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EntitySnapshot {
    /// Номер тика сервера — для интерполяции.
    pub tick: u64,
    pub mobs: Vec<MobView>,
    pub items: Vec<ItemView>,
    pub players: Vec<PlayerView>,
    pub falling: Vec<FallingView>,
}

/// Падающий сыпучий блок: клиент рисует его по последнему снимку, продолжая падение по
/// скорости, — без задержки интерполяции, чтобы он не отставал от смены блоков.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FallingView {
    pub id: EntityId,
    pub block: BlockId,
    /// Центр нижней грани.
    pub position: Vec3,
    /// Скорость по вертикали.
    pub velocity: f32,
}

/// Моб глазами клиента: всё, что нужно для модели и прицеливания.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MobView {
    pub id: EntityId,
    pub kind: MobKind,
    pub position: Vec3,
    pub yaw: f32,
    pub hurt: f32,
    pub walk_phase: f32,
    /// Секунд с гибели (ноль — жив): клиент опрокидывает модель на бок.
    pub death: f32,
    pub baby: bool,
    pub love: bool,
    /// Чем занят: клиент показывает панику, преследование, замах.
    pub action: MobAction,
    /// Откуда пришёл последний удар (направление от моба по горизонтали; ноль — неизвестно):
    /// клиент отдёргивает модель прочь.
    pub hit_from: Vec2,
}

impl MobView {
    /// Масштаб модели и тела: детёныш вдвое меньше.
    pub fn scale(&self) -> f32 {
        if self.baby { 0.5 } else { 1.0 }
    }

    pub fn aabb(&self) -> (Vec3, Vec3) {
        let (half_width, height) = self.kind.size();
        let (half_width, height) = (half_width * self.scale(), height * self.scale());
        (
            self.position - Vec3::new(half_width, 0.0, half_width),
            self.position + Vec3::new(half_width, height, half_width),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ItemView {
    pub id: EntityId,
    pub item: ItemId,
    /// Сколько предметов в стопке — от этого число копий модели.
    pub count: u8,
    pub position: Vec3,
    pub age: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerView {
    pub id: PlayerId,
    pub position: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub sleeping: bool,
    pub walk_phase: f32,
    /// Блок, который игрок добывает, и стадия трещин 0–9.
    pub mining: Option<(IVec3, u8)>,
    /// Предмет в руке (выбранный слот).
    pub held: Option<ItemId>,
    /// Счётчик замахов из `PlayerMove::swings`.
    pub swings: u16,
    /// Надетая броня по `ArmorSlot` — для модели.
    pub armor: [Option<ItemId>; ARMOR_SLOTS],
}

/// Разовые события: звуки, частицы, урон.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// Звук у игрока (свой инвентарь, удар, еда).
    Sound(Sound),
    /// Звук в точке мира — слышен рядом.
    SoundAt(Sound, Vec3),
    /// Блок сломан кем-то: крошки и звук.
    BlockBroken {
        pos: IVec3,
        block: BlockId,
    },
    Hearts {
        position: Vec3,
        count: u32,
    },
    Puff(Vec3),
    /// Игрок получил урон: красная вспышка, отбрасывание (у мобов) и звук удара.
    Hurt {
        knockback: Vec3,
        sound: Option<Sound>,
    },
    /// Молния ударила в столбец (x, z) мира.
    Strike(IVec2),
    /// Метеорит появился в небе и упадёт в столбец (x, z) через `METEOR_FALL_SECONDS`.
    Meteor(IVec2),
    /// Инструмент в руке или часть брони сломались.
    ToolBroke,
    Notice(String),
}

/// Сообщение в кадр сети: длина `u32` (little-endian) и `postcard`.
pub fn encode_frame<T: Serialize>(message: &T) -> Vec<u8> {
    let body = postcard::to_stdvec(message).expect("Сообщение не сериализуется");
    let mut frame = Vec::with_capacity(body.len() + 4);
    frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
    frame.extend_from_slice(&body);
    frame
}

pub fn decode<T: for<'de> Deserialize<'de>>(body: &[u8]) -> Result<T, postcard::Error> {
    postcard::from_bytes(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip<T: Serialize + for<'de> Deserialize<'de> + PartialEq + std::fmt::Debug>(
        value: T,
    ) {
        let frame = encode_frame(&value);
        let length = u32::from_le_bytes(frame[..4].try_into().unwrap()) as usize;
        assert_eq!(length, frame.len() - 4);
        assert_eq!(decode::<T>(&frame[4..]).unwrap(), value);
    }

    #[test]
    fn messages_survive_round_trip() {
        let mut inventory = Inventory::default();
        inventory.slots[30] = Some(ItemStack::new(ItemId::TORCH, 12));
        inventory.selected = 4;
        round_trip(ServerMessage::PlayerState(Box::new(PlayerState {
            ack: 7,
            mode: GameMode::Survival,
            inventory,
            cursor_stack: Some(ItemStack::new(ItemId::DIRT, 3)),
            craft_grid: [None; 9],
            craft_size: 2,
            workshop: false,
            health: 17.5,
            food: 20.0,
            air: 10.0,
            warmth: 4.0,
            water: 10.0,
            dead: false,
            bed: Some(IVec3::new(4, 70, -9)),
            death: None,
            camp: Some(IVec3::new(1, 2, 3)),
        })));
        round_trip(ServerMessage::Marks(vec![WorldMark {
            pos: IVec3::new(5, 0, -7),
            kind: MarkKind::Flag,
            label: "Шахта у озера".into(),
        }]));
        round_trip(ServerMessage::Explored(vec![crate::world::map::ExploredRegion {
            region: IVec2::new(-3, 2),
            bits: [1, 0, u64::MAX, 7],
        }]));
        round_trip(ServerMessage::Weather(Box::new(Weather::new(3))));
        round_trip(ServerMessage::EditedColumns(vec![IVec2::new(-4, 9)]));
        round_trip(ClientMessage::RequestFarColumn(IVec2::new(30, -2)));
        round_trip(ServerMessage::BlockChanges(vec![(
            IVec3::new(-5, 70, 12),
            BlockId::TORCH,
        )]));
        round_trip(ClientMessage::Action {
            seq: 3,
            action: Action::InventoryClick {
                target: InventoryTarget::Palette(ItemId::BED),
                button: ClickButton::Secondary,
            },
        });
        round_trip(ClientMessage::Move(PlayerMove {
            position: Vec3::new(1.0, 2.0, 3.0),
            fall: Some(4.5),
            mining: Some((IVec3::new(4, -10, 2), 7)),
            ..PlayerMove::default()
        }));
    }

    #[test]
    fn unknown_ids_are_rejected() {
        let body = postcard::to_stdvec(&u16::MAX).unwrap();
        assert!(decode::<BlockId>(&body).is_err());
        assert!(decode::<ItemId>(&body).is_err());
        assert_eq!(
            decode::<ItemId>(&postcard::to_stdvec(&ItemId::BED.0).unwrap()).unwrap(),
            ItemId::BED
        );
    }
}
