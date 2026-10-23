//! Как выглядят мобы и другие игроки: риг из костей с коробками на каждого вида
//! (`rig`, `mobs`, `player`) и поза костей (`Shape`) — её у мобов слоями складывает
//! `animator` (с действиями на месте из `actions`).

mod actions;
mod animator;
mod faces;
mod mobs;
mod player;
mod rig;

use std::{
    f32::consts::{FRAC_PI_2, PI},
    sync::LazyLock,
};

use glam::{Mat4, Vec3};

use crate::{
    hand,
    net::protocol::{MobView, PlayerView},
    renderer::{ItemDraw, ItemShape, ModelBox},
    simulation::mobs::MobKind,
};
use actions::Action;
pub use animator::{ANIM_DETAIL_RANGE, Around, MobAnimator, Spring};
pub use player::PlayerAnimator;
#[cfg(test)]
pub use player::{PLAYER_SHEET_COLUMNS, player_sheet};
#[cfg(test)]
pub use animator::{SHEET_COLUMNS, sheet};
use rig::{BoneTransform, MAX_BONES, Pose, RIGHT_ARM, Role};

/// Модель вида: кости, коробки на них и повадки — какие действия на месте, отмахивается ли
/// хвостом от мух, ложится ли после долгого покоя, переваливается ли на ходу, покачивается ли.
struct MobModel {
    bones: &'static [rig::Bone],
    boxes: &'static [rig::BoneBox],
    actions: &'static [Action],
    swish: bool,
    lies_down: bool,
    waddle: bool,
    shambles: bool,
    /// Морды из пикселей (`faces`).
    faces: &'static [faces::Face],
}

/// Модели видов по порядку `MobKind` (как `MOBS` в `simulation::mobs`).
static MODELS: [MobModel; MobKind::ALL.len()] = [
    MobModel {
        bones: &mobs::PIG_BONES,
        boxes: &mobs::PIG_BOXES,
        actions: &[Action::Root, Action::Root, Action::Shake],
        swish: true,
        lies_down: false,
        waddle: false,
        shambles: false,
        faces: &mobs::PIG_FACES,
    },
    MobModel {
        bones: &mobs::SHEEP_BONES,
        boxes: &mobs::SHEEP_BOXES,
        actions: &[Action::Graze, Action::Graze, Action::Shift],
        swish: false,
        lies_down: false,
        waddle: false,
        shambles: false,
        faces: &mobs::SHEEP_FACES,
    },
    MobModel {
        bones: &mobs::COW_BONES,
        boxes: &mobs::COW_BOXES,
        actions: &[Action::Graze, Action::Graze, Action::Shift],
        swish: true,
        lies_down: true,
        waddle: false,
        shambles: false,
        faces: &mobs::COW_FACES,
    },
    MobModel {
        bones: &mobs::ZOMBIE_BONES,
        boxes: &mobs::ZOMBIE_BOXES,
        actions: &[Action::HeadTilt],
        swish: false,
        lies_down: false,
        waddle: false,
        shambles: true,
        faces: &mobs::ZOMBIE_FACES,
    },
    MobModel {
        bones: &mobs::DEER_BONES,
        boxes: &mobs::DEER_BOXES,
        actions: &[Action::Graze, Action::Alert, Action::Alert],
        swish: false,
        lies_down: false,
        waddle: false,
        shambles: false,
        faces: &mobs::DEER_FACES,
    },
    MobModel {
        bones: &mobs::GOAT_BONES,
        boxes: &mobs::GOAT_BOXES,
        actions: &[Action::Graze, Action::HeadShake, Action::Butt],
        swish: false,
        lies_down: false,
        waddle: false,
        shambles: false,
        faces: &mobs::GOAT_FACES,
    },
    MobModel {
        bones: &mobs::DUCK_BONES,
        boxes: &mobs::DUCK_BOXES,
        actions: &[Action::Peck, Action::Peck, Action::Preen],
        swish: false,
        lies_down: false,
        waddle: true,
        shambles: false,
        faces: &mobs::DUCK_FACES,
    },
];

fn model(kind: MobKind) -> &'static MobModel {
    &MODELS[kind as usize]
}

/// Коробки морд каждого вида по порядку `MobKind`: строятся из картинок один раз.
static FACE_PARTS: LazyLock<Vec<Vec<rig::BoneBox>>> = LazyLock::new(|| {
    MODELS
        .iter()
        .map(|model| {
            let mut parts = Vec::new();
            for face in model.faces {
                face.boxes(&mut parts);
            }
            parts
        })
        .collect()
});

/// Коробки лица игрока.
static PLAYER_FACE_PARTS: LazyLock<Vec<rig::BoneBox>> = LazyLock::new(|| {
    let mut parts = Vec::new();
    player::PLAYER_FACE.boxes(&mut parts);
    parts
});

/// Поза модели: что слои анимации задали костям по ролям. Углы в радианах.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    walk_phase: f32,
    /// Размах шага ног (`animator::STRIDE` — обычный шаг, 0 — ноги в покое) и доля галопа:
    /// задние ноги толкаются парой.
    stride: f32,
    gallop: f32,
    /// Отставание тела от поворота `yaw` (голова смотрит по `yaw`).
    yaw_lag: f32,
    /// Тело: наклон (нос вверх — больше нуля), —, крен; сдвиг; масштаб дыхания.
    body_rotation: Vec3,
    body_offset: Vec3,
    body_scale: f32,
    /// Голова относительно тела: наклон (вверх — больше нуля), поворот по `yaw`, крен.
    head_rotation: Vec3,
    head_scale: f32,
    /// Ноги поджаты в прыжке; подогнуты (лёг); приподняты (по порядку `Gesture::legs`).
    tuck: f32,
    fold: f32,
    legs: [f32; 4],
    /// Хвост: поднят, виляет.
    tail: Vec3,
    /// Уши (левое, правое): вперёд, тянутся вбок, взмах вверх.
    ears: [Vec3; 2],
    /// Веки: 0 — открыты, 1 — закрыты.
    lids: f32,
    /// Крылья в стороны.
    wings: f32,
    /// Правая рука игрока вперёд сверх качания (предмет, замах); покачивание и замах рук
    /// зомби.
    arm_raise: f32,
    arm_sway: f32,
    arm_strike: f32,
    /// Руки игрока: обе вперёд-вверх (падение, гребки) и в стороны (в воздухе).
    arms_lift: f32,
    arms_spread: f32,
}

impl Shape {
    pub const REST: Self = Self {
        walk_phase: 0.0,
        stride: 0.0,
        gallop: 0.0,
        yaw_lag: 0.0,
        body_rotation: Vec3::ZERO,
        body_offset: Vec3::ZERO,
        body_scale: 1.0,
        head_rotation: Vec3::ZERO,
        head_scale: 1.0,
        tuck: 0.0,
        fold: 0.0,
        legs: [0.0; 4],
        tail: Vec3::ZERO,
        ears: [Vec3::ZERO; 2],
        lids: 0.0,
        wings: 0.0,
        arm_raise: 0.0,
        arm_sway: 0.0,
        arm_strike: 0.0,
        arms_lift: 0.0,
        arms_spread: 0.0,
    };
}

/// Поза костей по их ролям.
fn pose(bones: &[rig::Bone], shape: Shape) -> Pose {
    let swing = shape.walk_phase.sin() * shape.stride;
    let mut pose = [BoneTransform::REST; MAX_BONES];
    for (transform, bone) in pose.iter_mut().zip(bones) {
        match bone.role {
            Role::Body => {
                transform.rotation = shape.body_rotation;
                transform.offset = shape.body_offset;
                transform.scale = Vec3::new(shape.body_scale, shape.body_scale, 1.0);
            }
            Role::Head => {
                let r = shape.head_rotation;
                transform.rotation = Vec3::new(r.x, -r.y, r.z);
                transform.scale = Vec3::splat(shape.head_scale);
            }
            Role::Leg { side, hind } => {
                // Передняя левая шагает вместе с задней правой; на бегу задние — парой.
                let sign = if hind { side } else { -side };
                let walk = if sign > 0.0 { 0.0 } else { PI };
                let phase = if hind {
                    walk + (animator::gallop_phase(side) - walk) * shape.gallop
                } else {
                    walk
                };
                let slot = usize::from(hind) * 2 + usize::from(side > 0.0);
                // Вперёд — больше нуля: передние поджимаются и приподнимаются вперёд, задние —
                // назад; подогнутые (лёг) — под тело.
                let front = if hind { -1.0 } else { 1.0 };
                transform.rotation.x = shape.stride * (shape.walk_phase + phase).sin()
                    + front * (0.6 * shape.tuck + shape.legs[slot])
                    - front * 1.4 * shape.fold;
            }
            Role::ReachArm(phase) => {
                transform.rotation.x =
                    FRAC_PI_2 + swing * phase * 0.15 + shape.arm_sway * phase + shape.arm_strike;
            }
            // Левая рука игрока.
            Role::SwingArm(phase) => {
                transform.rotation =
                    Vec3::new(swing * phase + shape.arms_lift, 0.0, -shape.arms_spread);
            }
            Role::RightArm => {
                transform.rotation = Vec3::new(
                    swing * 0.8 + shape.arm_raise + shape.arms_lift,
                    0.0,
                    shape.arms_spread,
                );
            }
            Role::Tail { hanging } => {
                transform.rotation = if hanging {
                    Vec3::new(-shape.tail.x, 0.0, shape.tail.y)
                } else {
                    Vec3::new(-shape.tail.x, shape.tail.y, 0.0)
                };
            }
            Role::Ear(side) => {
                let ear = shape.ears[usize::from(side > 0.0)];
                transform.rotation = Vec3::new(-ear.x, ear.y, ear.z * side);
            }
            Role::Lids => transform.scale = Vec3::new(1.0, shape.lids, 1.0),
            Role::Wing(side) => transform.rotation.z = shape.wings * side,
        }
    }
    pose
}

/// Модель в мире: перед модели (−Z) смотрит по направлению `yaw`, как камера; `fall` —
/// поворот на бок вокруг продольной оси (гибель).
fn placement(position: Vec3, yaw: f32, fall: f32, scale: f32) -> Mat4 {
    Mat4::from_translation(position)
        * Mat4::from_rotation_y(-yaw)
        * Mat4::from_rotation_z(fall)
        * Mat4::from_scale(Vec3::splat(scale))
}

/// За сколько секунд погибший моб падает на бок.
const FALL_TIME: f32 = 0.5;

/// Угол опрокидывания погибшего: быстро в начале, как в Minecraft (`√t`), до 90°.
fn death_fall(death: f32) -> f32 {
    (death / FALL_TIME).clamp(0.0, 1.0).sqrt() * std::f32::consts::FRAC_PI_2
}

/// Параллелепипеды моба в мире с освещением `brightness` в позе `shape` (её ведёт
/// `MobAnimator`).
pub fn mob_boxes(mob: &MobView, shape: Shape, brightness: f32, out: &mut Vec<ModelBox>) {
    let MobModel { bones, boxes, .. } = model(mob.kind);
    let root = placement(
        mob.position,
        mob.yaw + shape.yaw_lag,
        death_fall(mob.death),
        mob.scale(),
    );
    let matrices = rig::bone_matrices(bones, &pose(bones, shape), root);
    // Погибший весь красный, пока не исчезнет.
    let hurt = if mob.death > 0.0 {
        1.0
    } else {
        (mob.hurt / 0.5).clamp(0.0, 1.0)
    };
    rig::emit_boxes(boxes, &matrices, brightness, hurt, out);
    rig::emit_boxes(&FACE_PARTS[mob.kind as usize], &matrices, brightness, hurt, out);
}

/// Кости другого игрока в мире в позе `shape` (её ведёт `PlayerAnimator`).
fn player_matrices(player: &PlayerView, shape: Shape) -> [Mat4; MAX_BONES] {
    let bones = &player::PLAYER_BONES;
    let root = if player.sleeping {
        player::sleeping_placement(player)
    } else {
        placement(player.position, player.yaw + shape.yaw_lag, 0.0, 1.0)
    };
    rig::bone_matrices(bones, &pose(bones, shape), root)
}

/// Параллелепипеды другого игрока с надетой бронёй.
pub fn player_boxes(player: &PlayerView, shape: Shape, brightness: f32, out: &mut Vec<ModelBox>) {
    let shirt = player::SHIRTS[player.id as usize % player::SHIRTS.len()];
    let matrices = player_matrices(player, shape);
    let mut parts = player::player_parts(shirt).to_vec();
    parts.extend_from_slice(&PLAYER_FACE_PARTS);
    player::armor_parts(player, &mut parts);
    rig::emit_boxes(&parts, &matrices, brightness, 0.0, out);
}

/// Предмет в правой руке другого игрока: у кисти, иконка — вдоль взгляда, блок — кубиком.
pub fn player_item(player: &PlayerView, shape: Shape, brightness: f32) -> Option<ItemDraw> {
    let item = player.held?;
    let (center, size) = player::RIGHT_ARM_BOX;
    let (center, size) = (Vec3::from_array(center), Vec3::from_array(size));
    let wrist = center - Vec3::Y * (size.y * 0.5 - 0.05);
    let item_shape = hand::item_shape(item);
    let held = match item_shape {
        ItemShape::Block { .. } | ItemShape::Stairs { .. } => {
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
        shape: item_shape,
        transform: player_matrices(player, shape)[RIGHT_ARM] * Mat4::from_translation(wrist) * held,
        brightness,
    })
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

    /// Кости в каждом риге: родитель раньше ребёнка, коробки — на существующих костях.
    #[test]
    fn rigs_are_ordered() {
        let player_parts = player::player_parts([0; 3]);
        let rigs = MODELS
            .iter()
            .map(|model| (model.bones, model.boxes))
            .chain([(&player::PLAYER_BONES[..], &player_parts[..])]);
        for (bones, boxes) in rigs {
            assert!(bones.len() <= MAX_BONES);
            assert_eq!(bones[0].parent, None);
            for (index, bone) in bones.iter().enumerate().skip(1) {
                assert!(bone.parent.is_some_and(|parent| parent < index));
            }
            assert!(boxes.iter().all(|part| part.bone < bones.len()));
        }
    }

    /// Морды: строки картинки одной ширины, у каждого символа есть цвет, опора век — ровно
    /// верхний край глаз (иначе веко опускается мимо глаза).
    #[test]
    fn faces_fit_their_rigs() {
        let faces = MODELS
            .iter()
            .map(|model| (model.bones, model.faces))
            .chain([(&player::PLAYER_BONES[..], std::slice::from_ref(&player::PLAYER_FACE))]);
        for (bones, faces) in faces {
            for face in faces {
                assert!(face.rows.iter().all(|row| row.len() == face.rows[0].len()));
                let mut parts = Vec::new();
                face.boxes(&mut parts);
                assert!(parts.iter().all(|part| part.bone < bones.len()));
                if let Some((lids, _)) = face.lids {
                    assert_eq!(bones[lids].role, Role::Lids);
                    let top = face.eye_top().unwrap();
                    assert!((bones[lids].pivot[1] - top).abs() < 1e-4, "веки {top}");
                }
            }
        }
    }
}

