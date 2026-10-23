//! Риги мобов: кости и коробки каждого вида.

use super::rig::{
    BACK_LEFT, BACK_RIGHT, BODY, Bone, BoneBox, DUCK_TAIL, FRONT_LEFT, FRONT_RIGHT, HEAD,
    LEFT_ARM, LEFT_LEG, RIGHT_ARM, RIGHT_LEG, Role, TAIL, bone, part, root,
};

pub const EYE: [u8; 3] = [20, 20, 20];

/// Скелет четвероногого: тело, голова на шее `neck`, ноги с опорой в верхнем крае (`front` и
/// `back` — левые, правые зеркально; шаг по диагонали), хвост.
const fn quadruped(
    body: [f32; 3],
    neck: [f32; 3],
    front: [f32; 3],
    back: [f32; 3],
    tail: [f32; 3],
) -> [Bone; 7] {
    [
        root(body),
        bone(neck, BODY, Role::Head),
        bone(front, BODY, Role::Leg(1.0)),
        bone(mirror(front), BODY, Role::Leg(-1.0)),
        bone(back, BODY, Role::Leg(-1.0)),
        bone(mirror(back), BODY, Role::Leg(1.0)),
        bone(tail, BODY, Role::Fixed),
    ]
}

/// Точка, отражённая на правую сторону модели.
const fn mirror(p: [f32; 3]) -> [f32; 3] {
    [-p[0], p[1], p[2]]
}

const PIG: [u8; 3] = [240, 165, 165];
const SNOUT: [u8; 3] = [225, 125, 140];

pub const PIG_BONES: [Bone; 7] = quadruped(
    [0.0, 0.62, 0.05],
    [0.0, 0.62, -0.38],
    [-0.18, 0.38, -0.25],
    [-0.18, 0.38, 0.36],
    [0.0, 0.8, 0.49],
);

pub const PIG_BOXES: [BoneBox; 9] = [
    part(BODY, [0.0, 0.62, 0.05], [0.62, 0.5, 0.88], PIG),
    part(HEAD, [0.0, 0.75, -0.6], [0.5, 0.5, 0.5], PIG),
    part(HEAD, [0.0, 0.66, -0.88], [0.26, 0.19, 0.06], SNOUT),
    part(HEAD, [-0.13, 0.86, -0.86], [0.07, 0.07, 0.02], EYE),
    part(HEAD, [0.13, 0.86, -0.86], [0.07, 0.07, 0.02], EYE),
    part(FRONT_LEFT, [-0.18, 0.19, -0.25], [0.24, 0.38, 0.24], PIG),
    part(FRONT_RIGHT, [0.18, 0.19, -0.25], [0.24, 0.38, 0.24], PIG),
    part(BACK_LEFT, [-0.18, 0.19, 0.36], [0.24, 0.38, 0.24], PIG),
    part(BACK_RIGHT, [0.18, 0.19, 0.36], [0.24, 0.38, 0.24], PIG),
];

const WOOL: [u8; 3] = [235, 235, 228];
const SHEEP_SKIN: [u8; 3] = [215, 190, 170];

pub const SHEEP_BONES: [Bone; 7] = quadruped(
    [0.0, 0.86, 0.05],
    [0.0, 0.92, -0.4],
    [-0.17, 0.56, -0.25],
    [-0.17, 0.56, 0.36],
    [0.0, 1.02, 0.51],
);

pub const SHEEP_BOXES: [BoneBox; 10] = [
    part(BODY, [0.0, 0.86, 0.05], [0.62, 0.6, 0.92], WOOL),
    part(HEAD, [0.0, 1.05, -0.58], [0.4, 0.4, 0.42], SHEEP_SKIN),
    // Шерстяная шапка на голове.
    part(HEAD, [0.0, 1.22, -0.55], [0.44, 0.1, 0.3], WOOL),
    part(HEAD, [-0.1, 1.1, -0.795], [0.07, 0.07, 0.02], EYE),
    part(HEAD, [0.1, 1.1, -0.795], [0.07, 0.07, 0.02], EYE),
    part(FRONT_LEFT, [-0.17, 0.28, -0.25], [0.2, 0.56, 0.2], SHEEP_SKIN),
    part(FRONT_RIGHT, [0.17, 0.28, -0.25], [0.2, 0.56, 0.2], SHEEP_SKIN),
    part(BACK_LEFT, [-0.17, 0.28, 0.36], [0.2, 0.56, 0.2], SHEEP_SKIN),
    part(BACK_RIGHT, [0.17, 0.28, 0.36], [0.2, 0.56, 0.2], SHEEP_SKIN),
    part(TAIL, [0.0, 0.95, 0.53], [0.14, 0.14, 0.08], WOOL),
];

const COW_HIDE: [u8; 3] = [85, 58, 40];
const COW_PATCH: [u8; 3] = [230, 228, 220];
const HORN: [u8; 3] = [225, 222, 205];
const MUZZLE: [u8; 3] = [200, 165, 150];

pub const COW_BONES: [Bone; 7] = quadruped(
    [0.0, 0.98, 0.05],
    [0.0, 1.0, -0.55],
    [-0.22, 0.64, -0.32],
    [-0.22, 0.64, 0.44],
    [0.0, 1.25, 0.6],
);

pub const COW_BOXES: [BoneBox; 12] = [
    part(BODY, [0.0, 0.98, 0.05], [0.74, 0.68, 1.1], COW_HIDE),
    // Белое пятно на боках и спине.
    part(BODY, [0.0, 1.05, 0.2], [0.76, 0.5, 0.42], COW_PATCH),
    part(HEAD, [0.0, 1.15, -0.72], [0.5, 0.48, 0.36], COW_HIDE),
    part(HEAD, [0.0, 1.02, -0.92], [0.32, 0.2, 0.06], MUZZLE),
    part(HEAD, [-0.3, 1.42, -0.72], [0.1, 0.14, 0.08], HORN),
    part(HEAD, [0.3, 1.42, -0.72], [0.1, 0.14, 0.08], HORN),
    part(HEAD, [-0.13, 1.22, -0.905], [0.07, 0.07, 0.02], EYE),
    part(HEAD, [0.13, 1.22, -0.905], [0.07, 0.07, 0.02], EYE),
    part(FRONT_LEFT, [-0.22, 0.32, -0.32], [0.24, 0.64, 0.24], COW_HIDE),
    part(FRONT_RIGHT, [0.22, 0.32, -0.32], [0.24, 0.64, 0.24], COW_HIDE),
    part(BACK_LEFT, [-0.22, 0.32, 0.44], [0.24, 0.64, 0.24], COW_HIDE),
    part(BACK_RIGHT, [0.22, 0.32, 0.44], [0.24, 0.64, 0.24], COW_HIDE),
];

const DEER_HIDE: [u8; 3] = [150, 98, 58];
const DEER_BELLY: [u8; 3] = [225, 205, 175];
const ANTLER: [u8; 3] = [205, 185, 150];
const DEER_NOSE: [u8; 3] = [55, 40, 32];

pub const DEER_BONES: [Bone; 7] = quadruped(
    [0.0, 1.02, 0.05],
    [0.0, 1.12, -0.42],
    [-0.16, 0.78, -0.32],
    [-0.16, 0.78, 0.4],
    [0.0, 1.23, 0.55],
);

pub const DEER_BOXES: [BoneBox; 16] = [
    part(BODY, [0.0, 1.02, 0.05], [0.5, 0.48, 1.0], DEER_HIDE),
    // Светлое брюхо и хвост.
    part(BODY, [0.0, 0.8, 0.05], [0.44, 0.06, 0.8], DEER_BELLY),
    part(TAIL, [0.0, 1.14, 0.58], [0.14, 0.18, 0.08], DEER_BELLY),
    // Шея и голова.
    part(HEAD, [0.0, 1.3, -0.48], [0.2, 0.4, 0.2], DEER_HIDE),
    part(HEAD, [0.0, 1.5, -0.66], [0.3, 0.3, 0.42], DEER_HIDE),
    part(HEAD, [0.0, 1.44, -0.89], [0.16, 0.12, 0.06], DEER_NOSE),
    part(HEAD, [-0.1, 1.56, -0.875], [0.06, 0.06, 0.02], EYE),
    part(HEAD, [0.1, 1.56, -0.875], [0.06, 0.06, 0.02], EYE),
    // Рога: стойки и отростки в стороны.
    part(HEAD, [-0.11, 1.78, -0.6], [0.06, 0.28, 0.06], ANTLER),
    part(HEAD, [0.11, 1.78, -0.6], [0.06, 0.28, 0.06], ANTLER),
    part(HEAD, [-0.22, 1.9, -0.6], [0.22, 0.06, 0.06], ANTLER),
    part(HEAD, [0.22, 1.9, -0.6], [0.22, 0.06, 0.06], ANTLER),
    part(FRONT_LEFT, [-0.16, 0.39, -0.32], [0.13, 0.78, 0.13], DEER_HIDE),
    part(FRONT_RIGHT, [0.16, 0.39, -0.32], [0.13, 0.78, 0.13], DEER_HIDE),
    part(BACK_LEFT, [-0.16, 0.39, 0.4], [0.13, 0.78, 0.13], DEER_HIDE),
    part(BACK_RIGHT, [0.16, 0.39, 0.4], [0.13, 0.78, 0.13], DEER_HIDE),
];

const GOAT_FUR: [u8; 3] = [212, 206, 194];
const GOAT_BEARD: [u8; 3] = [150, 140, 125];
const GOAT_HORN: [u8; 3] = [120, 105, 90];

pub const GOAT_BONES: [Bone; 7] = quadruped(
    [0.0, 0.8, 0.05],
    [0.0, 0.92, -0.34],
    [-0.16, 0.54, -0.25],
    [-0.16, 0.54, 0.34],
    [0.0, 0.98, 0.48],
);

pub const GOAT_BOXES: [BoneBox; 13] = [
    part(BODY, [0.0, 0.8, 0.05], [0.52, 0.5, 0.86], GOAT_FUR),
    part(HEAD, [0.0, 1.08, -0.54], [0.3, 0.34, 0.4], GOAT_FUR),
    // Бородка и рога, загнутые назад.
    part(HEAD, [0.0, 0.86, -0.7], [0.1, 0.16, 0.06], GOAT_BEARD),
    part(HEAD, [-0.1, 1.32, -0.48], [0.08, 0.2, 0.08], GOAT_HORN),
    part(HEAD, [0.1, 1.32, -0.48], [0.08, 0.2, 0.08], GOAT_HORN),
    part(HEAD, [-0.1, 1.4, -0.36], [0.08, 0.08, 0.18], GOAT_HORN),
    part(HEAD, [0.1, 1.4, -0.36], [0.08, 0.08, 0.18], GOAT_HORN),
    part(HEAD, [-0.09, 1.14, -0.745], [0.06, 0.06, 0.02], EYE),
    part(HEAD, [0.09, 1.14, -0.745], [0.06, 0.06, 0.02], EYE),
    part(FRONT_LEFT, [-0.16, 0.27, -0.25], [0.17, 0.54, 0.17], GOAT_FUR),
    part(FRONT_RIGHT, [0.16, 0.27, -0.25], [0.17, 0.54, 0.17], GOAT_FUR),
    part(BACK_LEFT, [-0.16, 0.27, 0.34], [0.17, 0.54, 0.17], GOAT_FUR),
    part(BACK_RIGHT, [0.16, 0.27, 0.34], [0.17, 0.54, 0.17], GOAT_FUR),
];

const DUCK_BODY: [u8; 3] = [150, 120, 90];
const DUCK_HEAD: [u8; 3] = [40, 110, 60];
const DUCK_WING: [u8; 3] = [110, 85, 60];
const DUCK_BEAK: [u8; 3] = [235, 160, 40];

/// Утка: тело-лодочка, лапы, крылья по бокам, хвост; голова на шее.
pub const DUCK_BONES: [Bone; 7] = [
    root([0.0, 0.3, 0.02]),
    bone([0.0, 0.45, -0.2], BODY, Role::Head),
    bone([-0.08, 0.16, 0.0], BODY, Role::Leg(1.0)),
    bone([0.08, 0.16, 0.0], BODY, Role::Leg(-1.0)),
    bone([-0.19, 0.42, 0.04], BODY, Role::Fixed),
    bone([0.19, 0.42, 0.04], BODY, Role::Fixed),
    bone([0.0, 0.36, 0.27], BODY, Role::Fixed),
];

/// Утка: тело-лодочка, зелёная голова, оранжевый клюв и лапы.
pub const DUCK_BOXES: [BoneBox; 11] = [
    part(BODY, [0.0, 0.3, 0.02], [0.36, 0.28, 0.56], DUCK_BODY),
    part(DUCK_TAIL, [0.0, 0.36, 0.33], [0.2, 0.1, 0.12], DUCK_WING),
    part(LEFT_ARM, [-0.19, 0.33, 0.04], [0.04, 0.18, 0.38], DUCK_WING),
    part(RIGHT_ARM, [0.19, 0.33, 0.04], [0.04, 0.18, 0.38], DUCK_WING),
    part(HEAD, [0.0, 0.5, -0.2], [0.14, 0.18, 0.12], DUCK_HEAD),
    part(HEAD, [0.0, 0.64, -0.26], [0.22, 0.22, 0.24], DUCK_HEAD),
    part(HEAD, [0.0, 0.6, -0.43], [0.12, 0.06, 0.12], DUCK_BEAK),
    part(HEAD, [-0.08, 0.68, -0.385], [0.04, 0.04, 0.02], EYE),
    part(HEAD, [0.08, 0.68, -0.385], [0.04, 0.04, 0.02], EYE),
    part(LEFT_LEG, [-0.08, 0.08, 0.0], [0.06, 0.16, 0.08], DUCK_BEAK),
    part(RIGHT_LEG, [0.08, 0.08, 0.0], [0.06, 0.16, 0.08], DUCK_BEAK),
];

const SKIN: [u8; 3] = [90, 150, 80];
const SHIRT: [u8; 3] = [45, 150, 160];
const PANTS: [u8; 3] = [60, 60, 150];

/// Зомби: человечек с вытянутыми вперёд руками.
pub const ZOMBIE_BONES: [Bone; 6] = [
    root([0.0, 1.07, 0.0]),
    bone([0.0, 1.42, 0.0], BODY, Role::Head),
    bone([-0.12, 0.72, 0.0], BODY, Role::Leg(1.0)),
    bone([0.12, 0.72, 0.0], BODY, Role::Leg(-1.0)),
    bone([-0.36, 1.42, 0.0], BODY, Role::ReachArm(1.0)),
    bone([0.36, 1.42, 0.0], BODY, Role::ReachArm(-1.0)),
];

pub const ZOMBIE_BOXES: [BoneBox; 8] = [
    part(HEAD, [0.0, 1.66, 0.0], [0.48, 0.48, 0.48], SKIN),
    part(HEAD, [-0.1, 1.7, -0.245], [0.08, 0.06, 0.02], EYE),
    part(HEAD, [0.1, 1.7, -0.245], [0.08, 0.06, 0.02], EYE),
    part(BODY, [0.0, 1.07, 0.0], [0.48, 0.7, 0.26], SHIRT),
    part(LEFT_LEG, [-0.12, 0.36, 0.0], [0.24, 0.72, 0.24], PANTS),
    part(RIGHT_LEG, [0.12, 0.36, 0.0], [0.24, 0.72, 0.24], PANTS),
    part(LEFT_ARM, [-0.36, 1.07, 0.0], [0.22, 0.7, 0.22], SKIN),
    part(RIGHT_ARM, [0.36, 1.07, 0.0], [0.22, 0.7, 0.22], SKIN),
];
