//! Риги мобов: кости и коробки каждого вида.

use super::faces::Face;
use super::rig::{
    BACK_LEFT, BACK_RIGHT, BODY, Bone, BoneBox, DUCK_LIDS, DUCK_TAIL, FRONT_LEFT, FRONT_RIGHT,
    HEAD, HUMAN_LIDS, LEFT_ARM, LEFT_EAR, LEFT_LEG, QUAD_LIDS, RIGHT_ARM, RIGHT_EAR, RIGHT_LEG,
    Role, TAIL, bone, part, root, tilted,
};

pub const EYE: [u8; 3] = [20, 20, 20];

/// Точка, отражённая на правую сторону модели.
const fn mirror(p: [f32; 3]) -> [f32; 3] {
    [-p[0], p[1], p[2]]
}

/// Поворот покоя, отражённый на правую сторону: повороты вокруг Y и Z меняют знак.
const fn mirror_rotation(r: [f32; 3]) -> [f32; 3] {
    [r[0], -r[1], -r[2]]
}

/// Где у четвероногого опоры костей; левые части, правые — зеркально.
struct Quadruped {
    body: [f32; 3],
    neck: [f32; 3],
    /// Верх передней и задней левой ноги.
    front: [f32; 3],
    back: [f32; 3],
    tail: [f32; 3],
    hanging_tail: bool,
    /// Верхний край глаз — опора век.
    lids: [f32; 3],
    /// Опора левого уха и его наклон в покое.
    ear: [f32; 3],
    ear_rest: [f32; 3],
}

/// Скелет четвероногого: тело, голова на шее, ноги с опорой в верхнем крае, хвост, веки и
/// уши на голове (порядок — константы `rig`).
const fn quadruped(q: Quadruped) -> [Bone; 10] {
    [
        root(q.body),
        bone(q.neck, BODY, Role::Head),
        bone(q.front, BODY, Role::Leg { side: -1.0, hind: false }),
        bone(mirror(q.front), BODY, Role::Leg { side: 1.0, hind: false }),
        bone(q.back, BODY, Role::Leg { side: -1.0, hind: true }),
        bone(mirror(q.back), BODY, Role::Leg { side: 1.0, hind: true }),
        bone(q.tail, BODY, Role::Tail { hanging: q.hanging_tail }),
        bone(q.lids, HEAD, Role::Lids),
        tilted(q.ear, q.ear_rest, HEAD, Role::Ear(-1.0)),
        tilted(mirror(q.ear), mirror_rotation(q.ear_rest), HEAD, Role::Ear(1.0)),
    ]
}

const PIG: [u8; 3] = [240, 165, 165];
const SNOUT: [u8; 3] = [225, 125, 140];

pub const PIG_BONES: [Bone; 10] = quadruped(Quadruped {
    body: [0.0, 0.62, 0.05],
    neck: [0.0, 0.62, -0.38],
    front: [-0.18, 0.38, -0.25],
    back: [-0.18, 0.38, 0.36],
    tail: [0.0, 0.8, 0.49],
    hanging_tail: false,
    lids: [0.0, 0.875, -0.86],
    // Уши лежат на макушке и свисают вперёд над глазами.
    ear: [-0.17, 1.02, -0.75],
    ear_rest: [-0.6, 0.0, 0.25],
});

pub const PIG_BOXES: [BoneBox; 10] = [
    part(BODY, [0.0, 0.62, 0.05], [0.62, 0.5, 0.88], PIG),
    part(HEAD, [0.0, 0.75, -0.6], [0.5, 0.5, 0.5], PIG),
    part(HEAD, [0.0, 0.66, -0.88], [0.26, 0.19, 0.06], SNOUT),
    part(FRONT_LEFT, [-0.18, 0.19, -0.25], [0.24, 0.38, 0.24], PIG),
    part(FRONT_RIGHT, [0.18, 0.19, -0.25], [0.24, 0.38, 0.24], PIG),
    part(BACK_LEFT, [-0.18, 0.19, 0.36], [0.24, 0.38, 0.24], PIG),
    part(BACK_RIGHT, [0.18, 0.19, 0.36], [0.24, 0.38, 0.24], PIG),
    part(TAIL, [0.0, 0.83, 0.53], [0.06, 0.1, 0.08], SNOUT),
    part(LEFT_EAR, [-0.19, 1.02, -0.85], [0.16, 0.04, 0.2], PIG),
    part(RIGHT_EAR, [0.19, 1.02, -0.85], [0.16, 0.04, 0.2], PIG),
];

const WOOL: [u8; 3] = [235, 235, 228];
const SHEEP_SKIN: [u8; 3] = [215, 190, 170];

pub const SHEEP_BONES: [Bone; 10] = quadruped(Quadruped {
    body: [0.0, 0.86, 0.05],
    neck: [0.0, 0.92, -0.4],
    front: [-0.17, 0.56, -0.25],
    back: [-0.17, 0.56, 0.36],
    tail: [0.0, 1.02, 0.51],
    hanging_tail: false,
    lids: [0.0, 1.1, -0.79],
    ear: [-0.2, 1.13, -0.62],
    ear_rest: [0.0, 0.0, 0.45],
});

pub const SHEEP_BOXES: [BoneBox; 10] = [
    part(BODY, [0.0, 0.86, 0.05], [0.62, 0.6, 0.92], WOOL),
    part(HEAD, [0.0, 1.05, -0.58], [0.4, 0.4, 0.42], SHEEP_SKIN),
    // Шерстяная шапка на голове.
    part(HEAD, [0.0, 1.22, -0.55], [0.44, 0.1, 0.3], WOOL),
    part(FRONT_LEFT, [-0.17, 0.28, -0.25], [0.2, 0.56, 0.2], SHEEP_SKIN),
    part(FRONT_RIGHT, [0.17, 0.28, -0.25], [0.2, 0.56, 0.2], SHEEP_SKIN),
    part(BACK_LEFT, [-0.17, 0.28, 0.36], [0.2, 0.56, 0.2], SHEEP_SKIN),
    part(BACK_RIGHT, [0.17, 0.28, 0.36], [0.2, 0.56, 0.2], SHEEP_SKIN),
    part(TAIL, [0.0, 0.95, 0.53], [0.14, 0.14, 0.08], WOOL),
    part(LEFT_EAR, [-0.27, 1.13, -0.62], [0.14, 0.05, 0.1], SHEEP_SKIN),
    part(RIGHT_EAR, [0.27, 1.13, -0.62], [0.14, 0.05, 0.1], SHEEP_SKIN),
];

const COW_HIDE: [u8; 3] = [85, 58, 40];
const COW_PATCH: [u8; 3] = [230, 228, 220];
const COW_TUFT: [u8; 3] = [45, 32, 24];
const HORN: [u8; 3] = [225, 222, 205];
const MUZZLE: [u8; 3] = [200, 165, 150];

pub const COW_BONES: [Bone; 10] = quadruped(Quadruped {
    body: [0.0, 0.98, 0.05],
    neck: [0.0, 1.0, -0.55],
    front: [-0.22, 0.64, -0.32],
    back: [-0.22, 0.64, 0.44],
    tail: [0.0, 1.25, 0.6],
    hanging_tail: true,
    lids: [0.0, 1.265, -0.9],
    ear: [-0.25, 1.27, -0.66],
    ear_rest: [0.0, 0.0, 0.2],
});

pub const COW_BOXES: [BoneBox; 14] = [
    part(BODY, [0.0, 0.98, 0.05], [0.74, 0.68, 1.1], COW_HIDE),
    // Белое пятно на боках и спине.
    part(BODY, [0.0, 1.05, 0.2], [0.76, 0.5, 0.42], COW_PATCH),
    part(HEAD, [0.0, 1.15, -0.72], [0.5, 0.48, 0.36], COW_HIDE),
    part(HEAD, [0.0, 1.02, -0.92], [0.32, 0.2, 0.06], MUZZLE),
    part(HEAD, [-0.3, 1.42, -0.72], [0.1, 0.14, 0.08], HORN),
    part(HEAD, [0.3, 1.42, -0.72], [0.1, 0.14, 0.08], HORN),
    part(FRONT_LEFT, [-0.22, 0.32, -0.32], [0.24, 0.64, 0.24], COW_HIDE),
    part(FRONT_RIGHT, [0.22, 0.32, -0.32], [0.24, 0.64, 0.24], COW_HIDE),
    part(BACK_LEFT, [-0.22, 0.32, 0.44], [0.24, 0.64, 0.24], COW_HIDE),
    part(BACK_RIGHT, [0.22, 0.32, 0.44], [0.24, 0.64, 0.24], COW_HIDE),
    // Хвост свисает, на конце — кисточка.
    part(TAIL, [0.0, 0.97, 0.63], [0.08, 0.56, 0.06], COW_HIDE),
    part(TAIL, [0.0, 0.66, 0.63], [0.12, 0.14, 0.09], COW_TUFT),
    part(LEFT_EAR, [-0.33, 1.27, -0.66], [0.16, 0.08, 0.05], COW_HIDE),
    part(RIGHT_EAR, [0.33, 1.27, -0.66], [0.16, 0.08, 0.05], COW_HIDE),
];

const DEER_HIDE: [u8; 3] = [150, 98, 58];
const DEER_BELLY: [u8; 3] = [225, 205, 175];
const ANTLER: [u8; 3] = [205, 185, 150];
const DEER_NOSE: [u8; 3] = [55, 40, 32];

pub const DEER_BONES: [Bone; 10] = quadruped(Quadruped {
    body: [0.0, 1.02, 0.05],
    neck: [0.0, 1.12, -0.42],
    front: [-0.16, 0.78, -0.32],
    back: [-0.16, 0.78, 0.4],
    tail: [0.0, 1.23, 0.55],
    hanging_tail: false,
    lids: [0.0, 1.6, -0.87],
    // Уши торчат вверх и в стороны, позади рогов.
    ear: [-0.12, 1.64, -0.5],
    ear_rest: [0.0, 0.0, 0.55],
});

pub const DEER_BOXES: [BoneBox; 16] = [
    part(BODY, [0.0, 1.02, 0.05], [0.5, 0.48, 1.0], DEER_HIDE),
    // Светлое брюхо и хвост.
    part(BODY, [0.0, 0.8, 0.05], [0.44, 0.06, 0.8], DEER_BELLY),
    part(TAIL, [0.0, 1.14, 0.58], [0.14, 0.18, 0.08], DEER_BELLY),
    // Шея и голова.
    part(HEAD, [0.0, 1.3, -0.48], [0.2, 0.4, 0.2], DEER_HIDE),
    part(HEAD, [0.0, 1.5, -0.66], [0.3, 0.3, 0.42], DEER_HIDE),
    part(HEAD, [0.0, 1.44, -0.89], [0.16, 0.12, 0.06], DEER_NOSE),
    // Рога: стойки и отростки в стороны.
    part(HEAD, [-0.11, 1.78, -0.6], [0.06, 0.28, 0.06], ANTLER),
    part(HEAD, [0.11, 1.78, -0.6], [0.06, 0.28, 0.06], ANTLER),
    part(HEAD, [-0.22, 1.9, -0.6], [0.22, 0.06, 0.06], ANTLER),
    part(HEAD, [0.22, 1.9, -0.6], [0.22, 0.06, 0.06], ANTLER),
    part(FRONT_LEFT, [-0.16, 0.39, -0.32], [0.13, 0.78, 0.13], DEER_HIDE),
    part(FRONT_RIGHT, [0.16, 0.39, -0.32], [0.13, 0.78, 0.13], DEER_HIDE),
    part(BACK_LEFT, [-0.16, 0.39, 0.4], [0.13, 0.78, 0.13], DEER_HIDE),
    part(BACK_RIGHT, [0.16, 0.39, 0.4], [0.13, 0.78, 0.13], DEER_HIDE),
    part(LEFT_EAR, [-0.12, 1.73, -0.5], [0.1, 0.18, 0.05], DEER_HIDE),
    part(RIGHT_EAR, [0.12, 1.73, -0.5], [0.1, 0.18, 0.05], DEER_HIDE),
];

const GOAT_FUR: [u8; 3] = [212, 206, 194];
const GOAT_BEARD: [u8; 3] = [150, 140, 125];
const GOAT_HORN: [u8; 3] = [120, 105, 90];

pub const GOAT_BONES: [Bone; 10] = quadruped(Quadruped {
    body: [0.0, 0.8, 0.05],
    neck: [0.0, 0.92, -0.34],
    front: [-0.16, 0.54, -0.25],
    back: [-0.16, 0.54, 0.34],
    tail: [0.0, 0.98, 0.48],
    hanging_tail: false,
    lids: [0.0, 1.15, -0.74],
    ear: [-0.15, 1.14, -0.5],
    ear_rest: [0.0, 0.0, 0.35],
});

pub const GOAT_BOXES: [BoneBox; 14] = [
    part(BODY, [0.0, 0.8, 0.05], [0.52, 0.5, 0.86], GOAT_FUR),
    part(HEAD, [0.0, 1.08, -0.54], [0.3, 0.34, 0.4], GOAT_FUR),
    // Бородка и рога, загнутые назад.
    part(HEAD, [0.0, 0.86, -0.7], [0.1, 0.16, 0.06], GOAT_BEARD),
    part(HEAD, [-0.1, 1.32, -0.48], [0.08, 0.2, 0.08], GOAT_HORN),
    part(HEAD, [0.1, 1.32, -0.48], [0.08, 0.2, 0.08], GOAT_HORN),
    part(HEAD, [-0.1, 1.4, -0.36], [0.08, 0.08, 0.18], GOAT_HORN),
    part(HEAD, [0.1, 1.4, -0.36], [0.08, 0.08, 0.18], GOAT_HORN),
    part(FRONT_LEFT, [-0.16, 0.27, -0.25], [0.17, 0.54, 0.17], GOAT_FUR),
    part(FRONT_RIGHT, [0.16, 0.27, -0.25], [0.17, 0.54, 0.17], GOAT_FUR),
    part(BACK_LEFT, [-0.16, 0.27, 0.34], [0.17, 0.54, 0.17], GOAT_FUR),
    part(BACK_RIGHT, [0.16, 0.27, 0.34], [0.17, 0.54, 0.17], GOAT_FUR),
    part(TAIL, [0.0, 1.0, 0.51], [0.08, 0.12, 0.06], GOAT_FUR),
    part(LEFT_EAR, [-0.22, 1.14, -0.5], [0.14, 0.05, 0.08], GOAT_FUR),
    part(RIGHT_EAR, [0.22, 1.14, -0.5], [0.14, 0.05, 0.08], GOAT_FUR),
];

const DUCK_BODY: [u8; 3] = [150, 120, 90];
const DUCK_HEAD: [u8; 3] = [40, 110, 60];
const DUCK_WING: [u8; 3] = [110, 85, 60];
const DUCK_BEAK: [u8; 3] = [235, 160, 40];

/// Утка: тело-лодочка, лапы, крылья по бокам, хвост; голова на шее, веки на голове.
pub const DUCK_BONES: [Bone; 8] = [
    root([0.0, 0.3, 0.02]),
    bone([0.0, 0.45, -0.2], BODY, Role::Head),
    bone([-0.08, 0.16, 0.0], BODY, Role::Leg { side: -1.0, hind: false }),
    bone([0.08, 0.16, 0.0], BODY, Role::Leg { side: 1.0, hind: false }),
    bone([-0.19, 0.42, 0.04], BODY, Role::Wing(-1.0)),
    bone([0.19, 0.42, 0.04], BODY, Role::Wing(1.0)),
    bone([0.0, 0.36, 0.27], BODY, Role::Tail { hanging: false }),
    bone([0.0, 0.706, -0.38], HEAD, Role::Lids),
];

/// Утка: тело-лодочка, зелёная голова, оранжевый клюв и лапы.
pub const DUCK_BOXES: [BoneBox; 9] = [
    part(BODY, [0.0, 0.3, 0.02], [0.36, 0.28, 0.56], DUCK_BODY),
    part(DUCK_TAIL, [0.0, 0.36, 0.33], [0.2, 0.1, 0.12], DUCK_WING),
    part(LEFT_ARM, [-0.19, 0.33, 0.04], [0.04, 0.18, 0.38], DUCK_WING),
    part(RIGHT_ARM, [0.19, 0.33, 0.04], [0.04, 0.18, 0.38], DUCK_WING),
    part(HEAD, [0.0, 0.5, -0.2], [0.14, 0.18, 0.12], DUCK_HEAD),
    part(HEAD, [0.0, 0.64, -0.26], [0.22, 0.22, 0.24], DUCK_HEAD),
    part(HEAD, [0.0, 0.6, -0.43], [0.12, 0.06, 0.12], DUCK_BEAK),
    part(LEFT_LEG, [-0.08, 0.08, 0.0], [0.06, 0.16, 0.08], DUCK_BEAK),
    part(RIGHT_LEG, [0.08, 0.08, 0.0], [0.06, 0.16, 0.08], DUCK_BEAK),
];

const SKIN: [u8; 3] = [90, 150, 80];
const SHIRT: [u8; 3] = [45, 150, 160];
const PANTS: [u8; 3] = [60, 60, 150];

/// Зомби: человечек с вытянутыми вперёд руками.
pub const ZOMBIE_BONES: [Bone; 7] = [
    root([0.0, 1.07, 0.0]),
    bone([0.0, 1.42, 0.0], BODY, Role::Head),
    bone([-0.12, 0.72, 0.0], BODY, Role::Leg { side: -1.0, hind: false }),
    bone([0.12, 0.72, 0.0], BODY, Role::Leg { side: 1.0, hind: false }),
    bone([-0.36, 1.42, 0.0], BODY, Role::ReachArm(1.0)),
    bone([0.36, 1.42, 0.0], BODY, Role::ReachArm(-1.0)),
    bone([0.0, 1.72, -0.24], HEAD, Role::Lids),
];

pub const ZOMBIE_BOXES: [BoneBox; 6] = [
    part(HEAD, [0.0, 1.66, 0.0], [0.48, 0.48, 0.48], SKIN),
    part(BODY, [0.0, 1.07, 0.0], [0.48, 0.7, 0.26], SHIRT),
    part(LEFT_LEG, [-0.12, 0.36, 0.0], [0.24, 0.72, 0.24], PANTS),
    part(RIGHT_LEG, [0.12, 0.36, 0.0], [0.24, 0.72, 0.24], PANTS),
    part(LEFT_ARM, [-0.36, 1.07, 0.0], [0.22, 0.7, 0.22], SKIN),
    part(RIGHT_ARM, [0.36, 1.07, 0.0], [0.22, 0.7, 0.22], SKIN),
];

const WHITE: [u8; 3] = [238, 236, 230];

/// Свинья: белки к переносице, румяные щёки; на рыле — ноздри.
pub const PIG_FACES: [Face; 2] = [
    Face {
        bone: HEAD,
        top: [0.0, 1.0, -0.85],
        pixel: 0.0625,
        rows: &["........", "........", ".ew..we.", "........", ".p....p."],
        colors: &[(b'e', EYE), (b'w', WHITE), (b'p', [235, 140, 150])],
        lids: Some((QUAD_LIDS, PIG)),
    },
    Face {
        bone: HEAD,
        top: [0.0, 0.755, -0.91],
        pixel: 0.065,
        rows: &["....", "n..n"],
        colors: &[(b'n', [150, 70, 90])],
        lids: None,
    },
];

/// Овца: чёлка шерсти, глаза, тёмный нос и рот.
pub const SHEEP_FACES: [Face; 1] = [Face {
    bone: HEAD,
    top: [0.0, 1.25, -0.79],
    pixel: 0.05,
    rows: &[
        "ffffffff",
        ".ffffff.",
        "........",
        ".ew..we.",
        "........",
        "..nnnn..",
        "...mm...",
    ],
    colors: &[
        (b'f', WOOL),
        (b'e', EYE),
        (b'w', WHITE),
        (b'n', [150, 110, 100]),
        (b'm', [110, 75, 70]),
    ],
    lids: Some((QUAD_LIDS, SHEEP_SKIN)),
}];

/// Корова: белая проточина на лбу, глаза; на морде — ноздри и рот.
pub const COW_FACES: [Face; 2] = [
    Face {
        bone: HEAD,
        top: [0.0, 1.39, -0.9],
        pixel: 0.0625,
        rows: &["...cc...", "...cc...", ".ewccwe.", "...cc..."],
        colors: &[(b'c', COW_PATCH), (b'e', EYE), (b'w', WHITE)],
        lids: Some((QUAD_LIDS, COW_HIDE)),
    },
    Face {
        bone: HEAD,
        top: [0.0, 1.12, -0.95],
        pixel: 0.064,
        rows: &[".....", "n...n", ".mmm."],
        colors: &[(b'n', [90, 55, 50]), (b'm', [160, 120, 110])],
        lids: None,
    },
];

/// Олень: большие тёмные глаза с бликом; на носу — ноздри.
pub const DEER_FACES: [Face; 2] = [
    Face {
        bone: HEAD,
        top: [0.0, 1.65, -0.87],
        pixel: 0.05,
        rows: &["......", "ew..we", "e....e"],
        colors: &[(b'e', EYE), (b'w', WHITE)],
        lids: Some((QUAD_LIDS, DEER_HIDE)),
    },
    Face {
        bone: HEAD,
        top: [0.0, 1.5, -0.92],
        pixel: 0.04,
        rows: &["....", "n..n"],
        colors: &[(b'n', [20, 14, 10])],
        lids: None,
    },
];

/// Коза: жёлтые глаза с поперечным зрачком, ноздри, рот.
pub const GOAT_FACES: [Face; 1] = [Face {
    bone: HEAD,
    top: [0.0, 1.25, -0.74],
    pixel: 0.05,
    rows: &["......", "......", "ye..ey", "......", "......", ".n..n.", "..mm.."],
    colors: &[
        (b'y', [215, 180, 70]),
        (b'e', EYE),
        (b'n', [120, 110, 100]),
        (b'm', [140, 128, 115]),
    ],
    lids: Some((QUAD_LIDS, GOAT_FUR)),
}];

/// Утка: глаза-бусинки.
pub const DUCK_FACES: [Face; 1] = [Face {
    bone: HEAD,
    top: [0.0, 0.75, -0.38],
    pixel: 0.044,
    rows: &[".....", "e...e"],
    colors: &[(b'e', EYE)],
    lids: Some((DUCK_LIDS, DUCK_HEAD)),
}];

/// Зомби: нахмуренные брови, пустые глаза, нос, раскрытый рот.
pub const ZOMBIE_FACES: [Face; 1] = [Face {
    bone: HEAD,
    top: [0.0, 1.9, -0.24],
    pixel: 0.06,
    rows: &[
        "........",
        "........",
        ".bb..bb.",
        ".ee..ee.",
        "........",
        "...nn...",
        "..mmmm..",
    ],
    colors: &[
        (b'b', [40, 80, 35]),
        (b'e', EYE),
        (b'n', [70, 120, 60]),
        (b'm', [30, 45, 25]),
    ],
    lids: Some((HUMAN_LIDS, SKIN)),
}];
