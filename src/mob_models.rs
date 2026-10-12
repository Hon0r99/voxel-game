//! Как выглядят мобы: набор параллелепипедов на каждого, с качанием ног при ходьбе.

use glam::{Mat4, Vec3};

use crate::{net::protocol::MobView, renderer::ModelBox, simulation::mobs::MobKind};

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

/// Параллелепипеды моба в мире с освещением `brightness`.
pub fn mob_boxes(mob: &MobView, brightness: f32, out: &mut Vec<ModelBox>) {
    let parts: &[Part] = match mob.kind {
        MobKind::Pig => &PIG_PARTS,
        MobKind::Sheep => &SHEEP_PARTS,
        MobKind::Cow => &COW_PARTS,
        MobKind::Zombie => &ZOMBIE_PARTS,
    };
    // Поворот: перед модели (−Z) смотрит по направлению `yaw`, как камера.
    let body = Mat4::from_translation(mob.position)
        * Mat4::from_rotation_y(-mob.yaw)
        * Mat4::from_scale(Vec3::splat(mob.scale()));
    let stride = mob.walk_phase.sin() * 0.7;
    let hurt = (mob.hurt / 0.5).clamp(0.0, 1.0);

    for part in parts {
        let center = Vec3::from_array(part.center);
        let size = Vec3::from_array(part.size);
        let top = center + Vec3::Y * size.y * 0.5;
        // Поворот вокруг оси X в верхней точке части.
        let angle = match part.swing {
            Swing::None => 0.0,
            Swing::Leg(phase) => stride * phase,
            Swing::Arm(phase) => std::f32::consts::FRAC_PI_2 + stride * phase * 0.15,
        };
        let swing = Mat4::from_translation(top)
            * Mat4::from_rotation_x(angle)
            * Mat4::from_translation(-top);
        out.push(ModelBox {
            transform: body * swing * Mat4::from_translation(center) * Mat4::from_scale(size),
            color: part.color,
            brightness,
            hurt,
        });
    }
}
