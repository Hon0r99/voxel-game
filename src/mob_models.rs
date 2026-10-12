//! Как выглядят мобы и другие игроки: набор параллелепипедов на каждого, с качанием ног
//! при ходьбе.

use glam::{Mat4, Vec3};

use crate::{
    hand,
    net::protocol::{MobView, PlayerView},
    renderer::{ItemDraw, ItemShape, ModelBox},
    simulation::mobs::MobKind,
};

/// Часть модели в координатах моба (блоки, перед — по −Z); качается вокруг своего верхнего края.
struct Part {
    center: [f32; 3],
    size: [f32; 3],
    color: [u8; 3],
    swing: Swing,
}

#[derive(Clone, Copy)]
enum Swing {
    None,
    /// Нога качается вокруг верхнего края; знак задаёт фазу.
    Leg(f32),
    /// Рука вытянута вперёд (зомби) и слегка покачивается.
    Arm(f32),
    /// Голова наклоняется за взглядом вокруг шеи (нижнего края).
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
    }
}

const PIG_PARTS: [Part; 9] = [
    part([0.0, 0.62, 0.05], [0.62, 0.5, 0.88], PIG, Swing::None),
    part([0.0, 0.75, -0.6], [0.5, 0.5, 0.5], PIG, Swing::None),
    part([0.0, 0.66, -0.88], [0.26, 0.19, 0.06], SNOUT, Swing::None),
    part([-0.13, 0.86, -0.86], [0.07, 0.07, 0.02], EYE, Swing::None),
    part([0.13, 0.86, -0.86], [0.07, 0.07, 0.02], EYE, Swing::None),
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
        Swing::None,
    ),
    // Шерстяная шапка на голове.
    part([0.0, 1.22, -0.55], [0.44, 0.1, 0.3], WOOL, Swing::None),
    part([-0.1, 1.1, -0.795], [0.07, 0.07, 0.02], EYE, Swing::None),
    part([0.1, 1.1, -0.795], [0.07, 0.07, 0.02], EYE, Swing::None),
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
    part([0.0, 1.15, -0.72], [0.5, 0.48, 0.36], COW_HIDE, Swing::None),
    part([0.0, 1.02, -0.92], [0.32, 0.2, 0.06], MUZZLE, Swing::None),
    part([-0.3, 1.42, -0.72], [0.1, 0.14, 0.08], HORN, Swing::None),
    part([0.3, 1.42, -0.72], [0.1, 0.14, 0.08], HORN, Swing::None),
    part([-0.13, 1.22, -0.905], [0.07, 0.07, 0.02], EYE, Swing::None),
    part([0.13, 1.22, -0.905], [0.07, 0.07, 0.02], EYE, Swing::None),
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

const ZOMBIE_PARTS: [Part; 8] = [
    part([0.0, 1.66, 0.0], [0.48, 0.48, 0.48], SKIN, Swing::None),
    part([-0.1, 1.7, -0.245], [0.08, 0.06, 0.02], EYE, Swing::None),
    part([0.1, 1.7, -0.245], [0.08, 0.06, 0.02], EYE, Swing::None),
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
}

/// Параллелепипеды моба в мире с освещением `brightness`.
pub fn mob_boxes(mob: &MobView, brightness: f32, out: &mut Vec<ModelBox>) {
    let parts: &[Part] = match mob.kind {
        MobKind::Pig => &PIG_PARTS,
        MobKind::Sheep => &SHEEP_PARTS,
        MobKind::Cow => &COW_PARTS,
        MobKind::Zombie => &ZOMBIE_PARTS,
    };
    let pose = Pose {
        position: mob.position,
        yaw: mob.yaw,
        pitch: 0.0,
        scale: mob.scale(),
        walk_phase: mob.walk_phase,
        arm_raise: 0.0,
    };
    let hurt = (mob.hurt / 0.5).clamp(0.0, 1.0);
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
        _ => {
            Mat4::from_translation(Vec3::new(0.0, 0.08, -0.22))
                * Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2)
                * Mat4::from_scale(Vec3::splat(0.55))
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
        let top = center + Vec3::Y * size.y * 0.5;
        // Поворот вокруг оси X в верхней точке части; голова — вокруг шеи.
        let (pivot, angle) = match part.swing {
            Swing::None => (top, 0.0),
            Swing::Leg(phase) => (top, stride * phase),
            Swing::Arm(phase) => (top, std::f32::consts::FRAC_PI_2 + stride * phase * 0.15),
            Swing::Head => (Vec3::from_array(NECK), pose.pitch),
            Swing::RightArm => (top, right_arm_angle(pose)),
        };
        let swing = arm_matrix(pivot, angle);
        out.push(ModelBox {
            transform: body * swing * Mat4::from_translation(center) * Mat4::from_scale(size),
            color: part.color,
            brightness,
            hurt,
        });
    }
}
