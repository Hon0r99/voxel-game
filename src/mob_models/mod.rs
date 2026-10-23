//! Как выглядят мобы и другие игроки: риг из костей с коробками на каждого вида
//! (`rig`, `mobs`, `player`) и поза костей по состоянию из снимка.

mod mobs;
mod player;
mod rig;

use glam::{Mat4, Vec3};

use crate::{
    hand,
    net::protocol::{MobView, PlayerView},
    renderer::{ItemDraw, ItemShape, ModelBox},
    simulation::mobs::MobKind,
};
use rig::{BoneTransform, MAX_BONES, Pose, RIGHT_ARM, Role};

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

/// Модель вида: кости, коробки на них, как пасётся.
struct MobModel {
    bones: &'static [rig::Bone],
    boxes: &'static [rig::BoneBox],
    graze: Graze,
}

/// Модели видов по порядку `MobKind` (как `MOBS` в `simulation::mobs`).
static MODELS: [MobModel; MobKind::ALL.len()] = [
    MobModel {
        bones: &mobs::PIG_BONES,
        boxes: &mobs::PIG_BOXES,
        graze: Graze::Root,
    },
    MobModel {
        bones: &mobs::SHEEP_BONES,
        boxes: &mobs::SHEEP_BOXES,
        graze: Graze::Grass,
    },
    MobModel {
        bones: &mobs::COW_BONES,
        boxes: &mobs::COW_BOXES,
        graze: Graze::Grass,
    },
    MobModel {
        bones: &mobs::ZOMBIE_BONES,
        boxes: &mobs::ZOMBIE_BOXES,
        graze: Graze::Never,
    },
    MobModel {
        bones: &mobs::DEER_BONES,
        boxes: &mobs::DEER_BOXES,
        graze: Graze::Grass,
    },
    MobModel {
        bones: &mobs::GOAT_BONES,
        boxes: &mobs::GOAT_BOXES,
        graze: Graze::Grass,
    },
    MobModel {
        bones: &mobs::DUCK_BONES,
        boxes: &mobs::DUCK_BOXES,
        graze: Graze::Root,
    },
];

fn model(kind: MobKind) -> &'static MobModel {
    &MODELS[kind as usize]
}

/// Что задаёт позу: фаза шага, голова, правая рука.
#[derive(Clone, Copy, Debug, Default)]
struct Motion {
    walk_phase: f32,
    /// Наклон головы (вниз — меньше нуля) и поворот относительно тела, радианы.
    head_pitch: f32,
    head_yaw: f32,
    /// Поворот правой руки вперёд сверх качания (предмет, замах), радианы.
    arm_raise: f32,
}

/// Размах шага ног.
fn stride(walk_phase: f32) -> f32 {
    walk_phase.sin() * 0.7
}

/// Поза костей по их ролям.
fn pose(bones: &[rig::Bone], motion: Motion) -> Pose {
    let stride = stride(motion.walk_phase);
    let mut pose = [BoneTransform::REST; MAX_BONES];
    for (transform, bone) in pose.iter_mut().zip(bones) {
        transform.rotation = match bone.role {
            Role::Body | Role::Fixed => Vec3::ZERO,
            Role::Head => Vec3::new(motion.head_pitch, -motion.head_yaw, 0.0),
            Role::Leg(phase) | Role::SwingArm(phase) => Vec3::X * stride * phase,
            Role::ReachArm(phase) => {
                Vec3::X * (std::f32::consts::FRAC_PI_2 + stride * phase * 0.15)
            }
            Role::RightArm => Vec3::X * (stride * 0.8 + motion.arm_raise),
        };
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
    let MobModel { bones, boxes, .. } = model(mob.kind);
    let (head_pitch, head_yaw) = idle_head(mob.kind, mob.id, idle);
    let motion = Motion {
        walk_phase: mob.walk_phase,
        head_pitch,
        head_yaw,
        arm_raise: 0.0,
    };
    let root = placement(mob.position, mob.yaw, death_fall(mob.death), mob.scale());
    let matrices = rig::bone_matrices(bones, &pose(bones, motion), root);
    // Погибший весь красный, пока не исчезнет.
    let hurt = if mob.death > 0.0 {
        1.0
    } else {
        (mob.hurt / 0.5).clamp(0.0, 1.0)
    };
    rig::emit_boxes(boxes, &matrices, brightness, hurt, out);
}

/// Кости другого игрока в мире; `swing` — доля его замаха (`None` — не машет).
fn player_matrices(player: &PlayerView, swing: Option<f32>) -> [Mat4; MAX_BONES] {
    let holding = if player.held.is_some() { 0.3 } else { 0.0 };
    let swing = swing.map_or(0.0, |t| 1.6 * (t * std::f32::consts::PI).sin());
    let motion = Motion {
        walk_phase: player.walk_phase,
        head_pitch: player.pitch,
        head_yaw: 0.0,
        arm_raise: holding + swing,
    };
    let bones = &player::PLAYER_BONES;
    let root = placement(player.position, player.yaw, 0.0, 1.0);
    rig::bone_matrices(bones, &pose(bones, motion), root)
}

/// Параллелепипеды другого игрока с надетой бронёй.
pub fn player_boxes(
    player: &PlayerView,
    swing: Option<f32>,
    brightness: f32,
    out: &mut Vec<ModelBox>,
) {
    let shirt = player::SHIRTS[player.id as usize % player::SHIRTS.len()];
    let matrices = player_matrices(player, swing);
    let mut parts = player::player_parts(shirt).to_vec();
    player::armor_parts(player, &mut parts);
    rig::emit_boxes(&parts, &matrices, brightness, 0.0, out);
}

/// Предмет в правой руке другого игрока: у кисти, иконка — вдоль взгляда, блок — кубиком.
pub fn player_item(player: &PlayerView, swing: Option<f32>, brightness: f32) -> Option<ItemDraw> {
    let item = player.held?;
    let (center, size) = player::RIGHT_ARM_BOX;
    let (center, size) = (Vec3::from_array(center), Vec3::from_array(size));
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
        transform: player_matrices(player, swing)[RIGHT_ARM] * Mat4::from_translation(wrist) * held,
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
}
