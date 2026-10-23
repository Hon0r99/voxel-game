//! Как выглядят мобы и другие игроки: набор параллелепипедов на каждого, с качанием ног
//! при ходьбе.

use glam::{Mat4, Vec3};

use crate::{
    hand,
    items::{ArmorSlot, ItemKind},
    net::protocol::{MobView, PlayerView},
    renderer::{ItemDraw, ItemShape, ModelBox},
    simulation::mobs::MobKind,
};

/// Часть модели в координатах моба (блоки, перед — по −Z); качается вокруг своего верхнего
/// края или вокруг высоты `hinge` (ботинок качается вместе с ногой — от бедра).
#[derive(Clone, Copy)]
struct Part {
    center: [f32; 3],
    size: [f32; 3],
    color: [u8; 3],
    swing: Swing,
    hinge: Option<f32>,
}

#[derive(Clone, Copy)]
enum Swing {
    None,
    /// Нога качается вокруг верхнего края; знак задаёт фазу.
    Leg(f32),
    /// Рука вытянута вперёд (зомби) и слегка покачивается.
    Arm(f32),
    /// Голова поворачивается и наклоняется вокруг шеи (`Pose::neck`): у игрока — за
    /// взглядом, у мобов — оглядываются, пасутся, роются.
    Head,
    /// Правая рука игрока: качается при ходьбе, с предметом чуть вынесена вперёд, машет.
    RightArm,
}

const PIG: [u8; 3] = [240, 165, 165];
const SNOUT: [u8; 3] = [225, 125, 140];
const SKIN: [u8; 3] = [90, 150, 80];
const SHIRT: [u8; 3] = [45, 150, 160];
const PANTS: [u8; 3] = [60, 60, 150];
const EYE: [u8; 3] = [20, 20, 20];

const fn part(center: [f32; 3], size: [f32; 3], color: [u8; 3], swing: Swing) -> Part {
    Part {
        center,
        size,
        color,
        swing,
        hinge: None,
    }
}

/// Часть брони, качающаяся вокруг высоты `hinge` — оси части тела под ней.
const fn hinged(
    center: [f32; 3],
    size: [f32; 3],
    color: [u8; 3],
    swing: Swing,
    hinge: f32,
) -> Part {
    Part {
        center,
        size,
        color,
        swing,
        hinge: Some(hinge),
    }
}

/// Верх ног и рук игрока — ось их качания (`player_parts`).
const HIP: f32 = 0.68;
const SHOULDER: f32 = 1.33;

/// Надетая на игрока броня — коробки чуть больше частей тела под ними: шлем открывает лицо,
/// нагрудник с наплечниками, поножи с поясом до колен, ботинки на низ ног.
fn armor_parts(player: &PlayerView) -> Vec<Part> {
    let mut parts = Vec::new();
    for (slot, item) in ArmorSlot::ALL.into_iter().zip(player.armor) {
        let Some(item) = item.filter(|item| matches!(item.def().kind, ItemKind::Armor(..))) else {
            continue;
        };
        let c = item.armor_color();
        match slot {
            ArmorSlot::Head => parts.extend([
                part([0.0, 1.735, 0.0], [0.52, 0.17, 0.52], c, Swing::Head),
                part([0.0, 1.56, 0.13], [0.52, 0.3, 0.27], c, Swing::Head),
            ]),
            ArmorSlot::Chest => parts.extend([
                part([0.0, 1.03, 0.0], [0.5, 0.6, 0.28], c, Swing::None),
                hinged(
                    [-0.34, 1.2, 0.0],
                    [0.24, 0.26, 0.24],
                    c,
                    Swing::Leg(-0.8),
                    SHOULDER,
                ),
                hinged(
                    [0.34, 1.2, 0.0],
                    [0.24, 0.26, 0.24],
                    c,
                    Swing::RightArm,
                    SHOULDER,
                ),
            ]),
            ArmorSlot::Legs => parts.extend([
                part([0.0, 0.72, 0.0], [0.5, 0.1, 0.28], c, Swing::None),
                hinged(
                    [-0.115, 0.48, 0.0],
                    [0.25, 0.4, 0.25],
                    c,
                    Swing::Leg(1.0),
                    HIP,
                ),
                hinged(
                    [0.115, 0.48, 0.0],
                    [0.25, 0.4, 0.25],
                    c,
                    Swing::Leg(-1.0),
                    HIP,
                ),
            ]),
            ArmorSlot::Feet => parts.extend([
                hinged(
                    [-0.115, 0.11, -0.01],
                    [0.25, 0.22, 0.27],
                    c,
                    Swing::Leg(1.0),
                    HIP,
                ),
                hinged(
                    [0.115, 0.11, -0.01],
                    [0.25, 0.22, 0.27],
                    c,
                    Swing::Leg(-1.0),
                    HIP,
                ),
            ]),
        }
    }
    parts
}

const PIG_PARTS: [Part; 9] = [
    part([0.0, 0.62, 0.05], [0.62, 0.5, 0.88], PIG, Swing::None),
    part([0.0, 0.75, -0.6], [0.5, 0.5, 0.5], PIG, Swing::Head),
    part([0.0, 0.66, -0.88], [0.26, 0.19, 0.06], SNOUT, Swing::Head),
    part([-0.13, 0.86, -0.86], [0.07, 0.07, 0.02], EYE, Swing::Head),
    part([0.13, 0.86, -0.86], [0.07, 0.07, 0.02], EYE, Swing::Head),
    part(
        [-0.18, 0.19, -0.25],
        [0.24, 0.38, 0.24],
        PIG,
        Swing::Leg(1.0),
    ),
    part(
        [0.18, 0.19, -0.25],
        [0.24, 0.38, 0.24],
        PIG,
        Swing::Leg(-1.0),
    ),
    part(
        [-0.18, 0.19, 0.36],
        [0.24, 0.38, 0.24],
        PIG,
        Swing::Leg(-1.0),
    ),
    part([0.18, 0.19, 0.36], [0.24, 0.38, 0.24], PIG, Swing::Leg(1.0)),
];

const WOOL: [u8; 3] = [235, 235, 228];
const SHEEP_SKIN: [u8; 3] = [215, 190, 170];

const SHEEP_PARTS: [Part; 10] = [
    part([0.0, 0.86, 0.05], [0.62, 0.6, 0.92], WOOL, Swing::None),
    part(
        [0.0, 1.05, -0.58],
        [0.4, 0.4, 0.42],
        SHEEP_SKIN,
        Swing::Head,
    ),
    // Шерстяная шапка на голове.
    part([0.0, 1.22, -0.55], [0.44, 0.1, 0.3], WOOL, Swing::Head),
    part([-0.1, 1.1, -0.795], [0.07, 0.07, 0.02], EYE, Swing::Head),
    part([0.1, 1.1, -0.795], [0.07, 0.07, 0.02], EYE, Swing::Head),
    part(
        [-0.17, 0.28, -0.25],
        [0.2, 0.56, 0.2],
        SHEEP_SKIN,
        Swing::Leg(1.0),
    ),
    part(
        [0.17, 0.28, -0.25],
        [0.2, 0.56, 0.2],
        SHEEP_SKIN,
        Swing::Leg(-1.0),
    ),
    part(
        [-0.17, 0.28, 0.36],
        [0.2, 0.56, 0.2],
        SHEEP_SKIN,
        Swing::Leg(-1.0),
    ),
    part(
        [0.17, 0.28, 0.36],
        [0.2, 0.56, 0.2],
        SHEEP_SKIN,
        Swing::Leg(1.0),
    ),
    // Хвостик.
    part([0.0, 0.95, 0.53], [0.14, 0.14, 0.08], WOOL, Swing::None),
];

const COW_HIDE: [u8; 3] = [85, 58, 40];
const COW_PATCH: [u8; 3] = [230, 228, 220];
const HORN: [u8; 3] = [225, 222, 205];
const MUZZLE: [u8; 3] = [200, 165, 150];

const COW_PARTS: [Part; 12] = [
    part([0.0, 0.98, 0.05], [0.74, 0.68, 1.1], COW_HIDE, Swing::None),
    // Белое пятно на боках и спине.
    part([0.0, 1.05, 0.2], [0.76, 0.5, 0.42], COW_PATCH, Swing::None),
    part([0.0, 1.15, -0.72], [0.5, 0.48, 0.36], COW_HIDE, Swing::Head),
    part([0.0, 1.02, -0.92], [0.32, 0.2, 0.06], MUZZLE, Swing::Head),
    part([-0.3, 1.42, -0.72], [0.1, 0.14, 0.08], HORN, Swing::Head),
    part([0.3, 1.42, -0.72], [0.1, 0.14, 0.08], HORN, Swing::Head),
    part([-0.13, 1.22, -0.905], [0.07, 0.07, 0.02], EYE, Swing::Head),
    part([0.13, 1.22, -0.905], [0.07, 0.07, 0.02], EYE, Swing::Head),
    part(
        [-0.22, 0.32, -0.32],
        [0.24, 0.64, 0.24],
        COW_HIDE,
        Swing::Leg(1.0),
    ),
    part(
        [0.22, 0.32, -0.32],
        [0.24, 0.64, 0.24],
        COW_HIDE,
        Swing::Leg(-1.0),
    ),
    part(
        [-0.22, 0.32, 0.44],
        [0.24, 0.64, 0.24],
        COW_HIDE,
        Swing::Leg(-1.0),
    ),
    part(
        [0.22, 0.32, 0.44],
        [0.24, 0.64, 0.24],
        COW_HIDE,
        Swing::Leg(1.0),
    ),
];

const DEER_HIDE: [u8; 3] = [150, 98, 58];
const DEER_BELLY: [u8; 3] = [225, 205, 175];
const ANTLER: [u8; 3] = [205, 185, 150];
const DEER_NOSE: [u8; 3] = [55, 40, 32];

const DEER_PARTS: [Part; 16] = [
    part([0.0, 1.02, 0.05], [0.5, 0.48, 1.0], DEER_HIDE, Swing::None),
    // Светлое брюхо и хвост.
    part([0.0, 0.8, 0.05], [0.44, 0.06, 0.8], DEER_BELLY, Swing::None),
    part([0.0, 1.14, 0.58], [0.14, 0.18, 0.08], DEER_BELLY, Swing::None),
    // Шея и голова.
    part([0.0, 1.3, -0.48], [0.2, 0.4, 0.2], DEER_HIDE, Swing::Head),
    part([0.0, 1.5, -0.66], [0.3, 0.3, 0.42], DEER_HIDE, Swing::Head),
    part([0.0, 1.44, -0.89], [0.16, 0.12, 0.06], DEER_NOSE, Swing::Head),
    part([-0.1, 1.56, -0.875], [0.06, 0.06, 0.02], EYE, Swing::Head),
    part([0.1, 1.56, -0.875], [0.06, 0.06, 0.02], EYE, Swing::Head),
    // Рога: стойки и отростки в стороны.
    part([-0.11, 1.78, -0.6], [0.06, 0.28, 0.06], ANTLER, Swing::Head),
    part([0.11, 1.78, -0.6], [0.06, 0.28, 0.06], ANTLER, Swing::Head),
    part([-0.22, 1.9, -0.6], [0.22, 0.06, 0.06], ANTLER, Swing::Head),
    part([0.22, 1.9, -0.6], [0.22, 0.06, 0.06], ANTLER, Swing::Head),
    part([-0.16, 0.39, -0.32], [0.13, 0.78, 0.13], DEER_HIDE, Swing::Leg(1.0)),
    part([0.16, 0.39, -0.32], [0.13, 0.78, 0.13], DEER_HIDE, Swing::Leg(-1.0)),
    part([-0.16, 0.39, 0.4], [0.13, 0.78, 0.13], DEER_HIDE, Swing::Leg(-1.0)),
    part([0.16, 0.39, 0.4], [0.13, 0.78, 0.13], DEER_HIDE, Swing::Leg(1.0)),
];

const GOAT_FUR: [u8; 3] = [212, 206, 194];
const GOAT_BEARD: [u8; 3] = [150, 140, 125];
const GOAT_HORN: [u8; 3] = [120, 105, 90];

const GOAT_PARTS: [Part; 13] = [
    part([0.0, 0.8, 0.05], [0.52, 0.5, 0.86], GOAT_FUR, Swing::None),
    part([0.0, 1.08, -0.54], [0.3, 0.34, 0.4], GOAT_FUR, Swing::Head),
    // Бородка и рога, загнутые назад.
    part([0.0, 0.86, -0.7], [0.1, 0.16, 0.06], GOAT_BEARD, Swing::Head),
    part([-0.1, 1.32, -0.48], [0.08, 0.2, 0.08], GOAT_HORN, Swing::Head),
    part([0.1, 1.32, -0.48], [0.08, 0.2, 0.08], GOAT_HORN, Swing::Head),
    part([-0.1, 1.4, -0.36], [0.08, 0.08, 0.18], GOAT_HORN, Swing::Head),
    part([0.1, 1.4, -0.36], [0.08, 0.08, 0.18], GOAT_HORN, Swing::Head),
    part([-0.09, 1.14, -0.745], [0.06, 0.06, 0.02], EYE, Swing::Head),
    part([0.09, 1.14, -0.745], [0.06, 0.06, 0.02], EYE, Swing::Head),
    part([-0.16, 0.27, -0.25], [0.17, 0.54, 0.17], GOAT_FUR, Swing::Leg(1.0)),
    part([0.16, 0.27, -0.25], [0.17, 0.54, 0.17], GOAT_FUR, Swing::Leg(-1.0)),
    part([-0.16, 0.27, 0.34], [0.17, 0.54, 0.17], GOAT_FUR, Swing::Leg(-1.0)),
    part([0.16, 0.27, 0.34], [0.17, 0.54, 0.17], GOAT_FUR, Swing::Leg(1.0)),
];

const DUCK_BODY: [u8; 3] = [150, 120, 90];
const DUCK_HEAD: [u8; 3] = [40, 110, 60];
const DUCK_WING: [u8; 3] = [110, 85, 60];
const DUCK_BEAK: [u8; 3] = [235, 160, 40];

/// Утка: тело-лодочка, зелёная голова, оранжевый клюв и лапы.
const DUCK_PARTS: [Part; 11] = [
    part([0.0, 0.3, 0.02], [0.36, 0.28, 0.56], DUCK_BODY, Swing::None),
    part([0.0, 0.36, 0.33], [0.2, 0.1, 0.12], DUCK_WING, Swing::None),
    part([-0.19, 0.33, 0.04], [0.04, 0.18, 0.38], DUCK_WING, Swing::None),
    part([0.19, 0.33, 0.04], [0.04, 0.18, 0.38], DUCK_WING, Swing::None),
    part([0.0, 0.5, -0.2], [0.14, 0.18, 0.12], DUCK_HEAD, Swing::Head),
    part([0.0, 0.64, -0.26], [0.22, 0.22, 0.24], DUCK_HEAD, Swing::Head),
    part([0.0, 0.6, -0.43], [0.12, 0.06, 0.12], DUCK_BEAK, Swing::Head),
    part([-0.08, 0.68, -0.385], [0.04, 0.04, 0.02], EYE, Swing::Head),
    part([0.08, 0.68, -0.385], [0.04, 0.04, 0.02], EYE, Swing::Head),
    part([-0.08, 0.08, 0.0], [0.06, 0.16, 0.08], DUCK_BEAK, Swing::Leg(1.0)),
    part([0.08, 0.08, 0.0], [0.06, 0.16, 0.08], DUCK_BEAK, Swing::Leg(-1.0)),
];

const ZOMBIE_PARTS: [Part; 8] = [
    part([0.0, 1.66, 0.0], [0.48, 0.48, 0.48], SKIN, Swing::Head),
    part([-0.1, 1.7, -0.245], [0.08, 0.06, 0.02], EYE, Swing::Head),
    part([0.1, 1.7, -0.245], [0.08, 0.06, 0.02], EYE, Swing::Head),
    part([0.0, 1.07, 0.0], [0.48, 0.7, 0.26], SHIRT, Swing::None),
    part(
        [-0.12, 0.36, 0.0],
        [0.24, 0.72, 0.24],
        PANTS,
        Swing::Leg(1.0),
    ),
    part(
        [0.12, 0.36, 0.0],
        [0.24, 0.72, 0.24],
        PANTS,
        Swing::Leg(-1.0),
    ),
    part([-0.36, 1.07, 0.0], [0.22, 0.7, 0.22], SKIN, Swing::Arm(1.0)),
    part([0.36, 1.07, 0.0], [0.22, 0.7, 0.22], SKIN, Swing::Arm(-1.0)),
];

const HAIR: [u8; 3] = [70, 45, 25];
const FACE: [u8; 3] = [222, 172, 132];
const JEANS: [u8; 3] = [45, 55, 110];
/// Рубашки игроков: цвет — по номеру игрока, чтобы друзей было легко различать.
const SHIRTS: [[u8; 3]; 6] = [
    [200, 60, 55],
    [60, 120, 200],
    [70, 165, 80],
    [215, 170, 50],
    [150, 80, 180],
    [230, 125, 40],
];
/// Шея — ось наклона головы.
const NECK: [f32; 3] = [0.0, 1.33, 0.0];

/// Человечек ростом 1.8: голова смотрит за взглядом, руки качаются навстречу ногам.
fn player_parts(shirt: [u8; 3]) -> [Part; 9] {
    [
        part([0.0, 1.56, 0.0], [0.46, 0.46, 0.46], FACE, Swing::Head),
        part([0.0, 1.76, 0.02], [0.48, 0.1, 0.48], HAIR, Swing::Head),
        part([-0.1, 1.6, -0.235], [0.08, 0.06, 0.02], EYE, Swing::Head),
        part([0.1, 1.6, -0.235], [0.08, 0.06, 0.02], EYE, Swing::Head),
        part([0.0, 1.0, 0.0], [0.46, 0.66, 0.24], shirt, Swing::None),
        part(
            [-0.115, 0.34, 0.0],
            [0.22, 0.68, 0.22],
            JEANS,
            Swing::Leg(1.0),
        ),
        part(
            [0.115, 0.34, 0.0],
            [0.22, 0.68, 0.22],
            JEANS,
            Swing::Leg(-1.0),
        ),
        part([-0.34, 1.0, 0.0], [0.2, 0.66, 0.2], shirt, Swing::Leg(-0.8)),
        part([0.34, 1.0, 0.0], [0.2, 0.66, 0.2], shirt, Swing::RightArm),
    ]
}

/// Где стоит модель и как повёрнута.
#[derive(Clone, Copy)]
struct Pose {
    position: Vec3,
    yaw: f32,
    pitch: f32,
    scale: f32,
    walk_phase: f32,
    /// Поворот правой руки вперёд сверх качания (предмет, замах), радианы.
    arm_raise: f32,
    /// Ось поворота головы и поворот головы относительно тела по горизонтали.
    neck: Vec3,
    head_yaw: f32,
    /// Поворот тела на бок вокруг продольной оси (гибель), радианы.
    fall: f32,
}

/// За сколько секунд погибший моб падает на бок.
const FALL_TIME: f32 = 0.5;

/// Угол опрокидывания погибшего: быстро в начале, как в Minecraft (`√t`), до 90°.
fn death_fall(death: f32) -> f32 {
    (death / FALL_TIME).clamp(0.0, 1.0).sqrt() * std::f32::consts::FRAC_PI_2
}

/// Шеи мобов — ось поворота головы, в координатах модели.
const PIG_NECK: [f32; 3] = [0.0, 0.62, -0.38];
const SHEEP_NECK: [f32; 3] = [0.0, 0.92, -0.4];
const COW_NECK: [f32; 3] = [0.0, 1.0, -0.55];
const ZOMBIE_NECK: [f32; 3] = [0.0, 1.42, 0.0];
const DEER_NECK: [f32; 3] = [0.0, 1.12, -0.42];
const GOAT_NECK: [f32; 3] = [0.0, 0.92, -0.34];
const DUCK_NECK: [f32; 3] = [0.0, 0.45, -0.2];

/// Как живёт моб на месте: `time` — часы клиента, `still` — сколько секунд он не идёт.
#[derive(Clone, Copy, Debug, Default)]
pub struct Idle {
    pub time: f32,
    pub still: f32,
}

/// Что делает голова моба на месте, когда опущена.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Graze {
    /// Пасётся: голова к траве.
    Grass,
    /// Роется: голова ниже и покачивается.
    Root,
    /// Не опускает голову.
    Never,
}

/// Модель вида: части, шея (центр поворота головы), как пасётся.
struct MobModel {
    parts: &'static [Part],
    neck: [f32; 3],
    graze: Graze,
}

/// Модели видов по порядку `MobKind` (как `MOBS` в `simulation::mobs`).
static MODELS: [MobModel; MobKind::ALL.len()] = [
    MobModel {
        parts: &PIG_PARTS,
        neck: PIG_NECK,
        graze: Graze::Root,
    },
    MobModel {
        parts: &SHEEP_PARTS,
        neck: SHEEP_NECK,
        graze: Graze::Grass,
    },
    MobModel {
        parts: &COW_PARTS,
        neck: COW_NECK,
        graze: Graze::Grass,
    },
    MobModel {
        parts: &ZOMBIE_PARTS,
        neck: ZOMBIE_NECK,
        graze: Graze::Never,
    },
    MobModel {
        parts: &DEER_PARTS,
        neck: DEER_NECK,
        graze: Graze::Grass,
    },
    MobModel {
        parts: &GOAT_PARTS,
        neck: GOAT_NECK,
        graze: Graze::Grass,
    },
    MobModel {
        parts: &DUCK_PARTS,
        neck: DUCK_NECK,
        graze: Graze::Root,
    },
];

fn model(kind: MobKind) -> &'static MobModel {
    &MODELS[kind as usize]
}

/// Голова моба на месте (наклон, поворот): оглядывается; овца и корова пасутся, свинья
/// роется — каждые ~10 с на 2–3 с, со своей фазой по `id`. На ходу — смотрит вперёд.
fn idle_head(kind: MobKind, id: u32, idle: Idle) -> (f32, f32) {
    // Плавно входит в покой за секунду.
    let calm = (idle.still - 0.5).clamp(0.0, 1.0);
    if calm == 0.0 {
        return (0.0, 0.0);
    }
    let phase = (id % 97) as f32 * 0.61;
    let t = idle.time + phase * 10.0;
    let look = 0.45 * (t * 0.37).sin() * (t * 0.13 + phase).sin();
    // Доля цикла 10 с, в которой голова опущена (с плавными краями).
    let cycle = (t / 10.0).fract();
    let down = smooth_window(cycle, 0.6, 0.9);
    let pitch = match model(kind).graze {
        Graze::Grass => -0.85 * down,
        Graze::Root => (-0.45 + 0.12 * (t * 9.0).sin()) * down,
        Graze::Never => 0.0,
    };
    (pitch * calm, look * (1.0 - down) * calm)
}

/// 0 вне `[start, end]`, 1 внутри, плавные края по 0.05 доли.
fn smooth_window(x: f32, start: f32, end: f32) -> f32 {
    let rise = ((x - start) / 0.05).clamp(0.0, 1.0);
    let fall = ((end - x) / 0.05).clamp(0.0, 1.0);
    rise.min(fall)
}

/// Параллелепипеды моба в мире с освещением `brightness`; `idle` — анимация на месте.
pub fn mob_boxes(mob: &MobView, brightness: f32, idle: Idle, out: &mut Vec<ModelBox>) {
    let MobModel { parts, neck, .. } = model(mob.kind);
    let (pitch, head_yaw) = idle_head(mob.kind, mob.id, idle);
    let pose = Pose {
        position: mob.position,
        yaw: mob.yaw,
        pitch,
        scale: mob.scale(),
        walk_phase: mob.walk_phase,
        arm_raise: 0.0,
        neck: Vec3::from_array(*neck),
        head_yaw,
        fall: death_fall(mob.death),
    };
    // Погибший весь красный, пока не исчезнет.
    let hurt = if mob.death > 0.0 {
        1.0
    } else {
        (mob.hurt / 0.5).clamp(0.0, 1.0)
    };
    model_boxes(parts, pose, brightness, hurt, out);
}

/// Правая рука игрока (центр и размер, как в `player_parts`).
const RIGHT_ARM: ([f32; 3], [f32; 3]) = ([0.34, 1.0, 0.0], [0.2, 0.66, 0.2]);

/// Где стоит другой игрок; `swing` — доля его замаха (`None` — не машет).
fn player_pose(player: &PlayerView, swing: Option<f32>) -> Pose {
    let holding = if player.held.is_some() { 0.3 } else { 0.0 };
    let swing = swing.map_or(0.0, |t| 1.6 * (t * std::f32::consts::PI).sin());
    Pose {
        position: player.position,
        yaw: player.yaw,
        pitch: player.pitch,
        scale: 1.0,
        walk_phase: player.walk_phase,
        arm_raise: holding + swing,
        neck: Vec3::from_array(NECK),
        head_yaw: 0.0,
        fall: 0.0,
    }
}

/// Параллелепипеды другого игрока.
pub fn player_boxes(
    player: &PlayerView,
    swing: Option<f32>,
    brightness: f32,
    out: &mut Vec<ModelBox>,
) {
    let shirt = SHIRTS[player.id as usize % SHIRTS.len()];
    let pose = player_pose(player, swing);
    model_boxes(&player_parts(shirt), pose, brightness, 0.0, out);
    model_boxes(&armor_parts(player), pose, brightness, 0.0, out);
}

/// Предмет в правой руке другого игрока: у кисти, иконка — вдоль взгляда, блок — кубиком.
pub fn player_item(player: &PlayerView, swing: Option<f32>, brightness: f32) -> Option<ItemDraw> {
    let item = player.held?;
    let pose = player_pose(player, swing);
    let (center, size) = RIGHT_ARM;
    let (center, size) = (Vec3::from_array(center), Vec3::from_array(size));
    let top = center + Vec3::Y * size.y * 0.5;
    let wrist = center - Vec3::Y * (size.y * 0.5 - 0.05);
    let shape = hand::item_shape(item);
    let held = match shape {
        ItemShape::Block { .. } => {
            Mat4::from_translation(Vec3::new(0.0, -0.08, -0.1)) * Mat4::from_scale(Vec3::splat(0.25))
        }
        // Хват — у рукояти (`hand::icon_grip`): навершие смотрит вперёд и вверх.
        _ => {
            Mat4::from_translation(Vec3::new(0.0, 0.0, -0.06))
                * Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2)
                * Mat4::from_scale(Vec3::splat(0.55))
                * Mat4::from_translation(-hand::icon_grip(item))
        }
    };
    Some(ItemDraw {
        shape,
        transform: body_matrix(pose)
            * arm_matrix(top, right_arm_angle(pose))
            * Mat4::from_translation(wrist)
            * held,
        brightness,
    })
}

fn body_matrix(pose: Pose) -> Mat4 {
    // Поворот: перед модели (−Z) смотрит по направлению `yaw`, как камера.
    Mat4::from_translation(pose.position)
        * Mat4::from_rotation_y(-pose.yaw)
        * Mat4::from_rotation_z(pose.fall)
        * Mat4::from_scale(Vec3::splat(pose.scale))
}

/// Поворот части вокруг оси X в точке `pivot`.
fn arm_matrix(pivot: Vec3, angle: f32) -> Mat4 {
    Mat4::from_translation(pivot) * Mat4::from_rotation_x(angle) * Mat4::from_translation(-pivot)
}

fn stride(pose: Pose) -> f32 {
    pose.walk_phase.sin() * 0.7
}

fn right_arm_angle(pose: Pose) -> f32 {
    stride(pose) * 0.8 + pose.arm_raise
}

fn model_boxes(parts: &[Part], pose: Pose, brightness: f32, hurt: f32, out: &mut Vec<ModelBox>) {
    let body = body_matrix(pose);
    let stride = stride(pose);

    for part in parts {
        let center = Vec3::from_array(part.center);
        let size = Vec3::from_array(part.size);
        let top = match part.hinge {
            Some(hinge) => center.with_y(hinge),
            None => center + Vec3::Y * size.y * 0.5,
        };
        // Поворот вокруг оси X в верхней точке части; голова — вокруг шеи.
        let (pivot, angle) = match part.swing {
            Swing::None => (top, 0.0),
            Swing::Leg(phase) => (top, stride * phase),
            Swing::Arm(phase) => (top, std::f32::consts::FRAC_PI_2 + stride * phase * 0.15),
            Swing::Head => (pose.neck, pose.pitch),
            Swing::RightArm => (top, right_arm_angle(pose)),
        };
        let swing = match part.swing {
            // Голова: поворот вокруг вертикали, затем наклон.
            Swing::Head => {
                Mat4::from_translation(pivot)
                    * Mat4::from_rotation_y(-pose.head_yaw)
                    * Mat4::from_rotation_x(angle)
                    * Mat4::from_translation(-pivot)
            }
            _ => arm_matrix(pivot, angle),
        };
        out.push(ModelBox {
            transform: body * swing * Mat4::from_translation(center) * Mat4::from_scale(size),
            color: part.color,
            brightness,
            hurt,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dead_mob_falls_on_its_side() {
        assert_eq!(death_fall(0.0), 0.0);
        assert!(death_fall(FALL_TIME * 0.3) > std::f32::consts::FRAC_PI_4);
        assert_eq!(death_fall(FALL_TIME), std::f32::consts::FRAC_PI_2);
        assert_eq!(death_fall(10.0), std::f32::consts::FRAC_PI_2);
    }

    /// На ходу голова прямо; на месте овца иногда опускает голову пастись, зомби — никогда.
    #[test]
    fn idle_heads_graze_only_when_standing() {
        let walking = Idle {
            time: 3.0,
            still: 0.0,
        };
        assert_eq!(idle_head(MobKind::Sheep, 4, walking), (0.0, 0.0));
        let grazes = (0..200).any(|step| {
            let idle = Idle {
                time: step as f32 * 0.1,
                still: 10.0,
            };
            idle_head(MobKind::Sheep, 4, idle).0 < -0.5
        });
        assert!(grazes);
        let zombie_grazes = (0..200).any(|step| {
            let idle = Idle {
                time: step as f32 * 0.1,
                still: 10.0,
            };
            idle_head(MobKind::Zombie, 4, idle).0 != 0.0
        });
        assert!(!zombie_grazes);
    }
}
