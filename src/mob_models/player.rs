//! Риг другого игрока: человечек ростом 1.8 и надетая броня на его костях.

use super::mobs::{EYE, lid};
use super::rig::{
    BODY, Bone, BoneBox, HEAD, HUMAN_LIDS, LEFT_ARM, LEFT_LEG, RIGHT_ARM, RIGHT_LEG, Role, bone, part, root,
};
use crate::{
    items::{ArmorSlot, ItemKind},
    net::protocol::PlayerView,
};

const HAIR: [u8; 3] = [70, 45, 25];
const FACE: [u8; 3] = [222, 172, 132];
const JEANS: [u8; 3] = [45, 55, 110];
/// Рубашки игроков: цвет — по номеру игрока, чтобы друзей было легко различать.
pub const SHIRTS: [[u8; 3]; 6] = [
    [200, 60, 55],
    [60, 120, 200],
    [70, 165, 80],
    [215, 170, 50],
    [150, 80, 180],
    [230, 125, 40],
];

/// Шея — опора головы; верх ног и рук — опоры их качания.
const NECK: [f32; 3] = [0.0, 1.33, 0.0];
const HIP: f32 = 0.68;
const SHOULDER: f32 = 1.33;

/// Голова смотрит за взглядом, левая рука качается навстречу ногам, правая держит предмет.
pub const PLAYER_BONES: [Bone; 7] = [
    root([0.0, 1.0, 0.0]),
    bone(NECK, BODY, Role::Head),
    bone([-0.115, HIP, 0.0], BODY, Role::Leg { side: -1.0, hind: false }),
    bone([0.115, HIP, 0.0], BODY, Role::Leg { side: 1.0, hind: false }),
    bone([-0.34, SHOULDER, 0.0], BODY, Role::SwingArm(-0.8)),
    bone([0.34, SHOULDER, 0.0], BODY, Role::RightArm),
    bone([0.0, 1.63, -0.235], HEAD, Role::Lids),
];

/// Правая рука: центр и размер — от них кисть с предметом (`player_item`).
pub const RIGHT_ARM_BOX: ([f32; 3], [f32; 3]) = ([0.34, 1.0, 0.0], [0.2, 0.66, 0.2]);

pub fn player_parts(shirt: [u8; 3]) -> [BoneBox; 11] {
    let (arm_center, arm_size) = RIGHT_ARM_BOX;
    [
        part(HEAD, [0.0, 1.56, 0.0], [0.46, 0.46, 0.46], FACE),
        part(HEAD, [0.0, 1.76, 0.02], [0.48, 0.1, 0.48], HAIR),
        part(HEAD, [-0.1, 1.6, -0.235], [0.08, 0.06, 0.02], EYE),
        part(HEAD, [0.1, 1.6, -0.235], [0.08, 0.06, 0.02], EYE),
        part(BODY, [0.0, 1.0, 0.0], [0.46, 0.66, 0.24], shirt),
        part(LEFT_LEG, [-0.115, 0.34, 0.0], [0.22, 0.68, 0.22], JEANS),
        part(RIGHT_LEG, [0.115, 0.34, 0.0], [0.22, 0.68, 0.22], JEANS),
        part(LEFT_ARM, [-0.34, 1.0, 0.0], [0.2, 0.66, 0.2], shirt),
        part(RIGHT_ARM, arm_center, arm_size, shirt),
        lid(HUMAN_LIDS, [-0.1, 1.6, -0.235], [0.08, 0.06, 0.02], FACE),
        lid(HUMAN_LIDS, [0.1, 1.6, -0.235], [0.08, 0.06, 0.02], FACE),
    ]
}

/// Надетая на игрока броня — коробки чуть больше частей тела под ними, на тех же костях:
/// шлем открывает лицо, нагрудник с наплечниками, поножи с поясом до колен, ботинки.
pub fn armor_parts(player: &PlayerView, out: &mut Vec<BoneBox>) {
    for (slot, item) in ArmorSlot::ALL.into_iter().zip(player.armor) {
        let Some(item) = item.filter(|item| matches!(item.def().kind, ItemKind::Armor(..))) else {
            continue;
        };
        let c = item.armor_color();
        match slot {
            ArmorSlot::Head => out.extend([
                part(HEAD, [0.0, 1.735, 0.0], [0.52, 0.17, 0.52], c),
                part(HEAD, [0.0, 1.56, 0.13], [0.52, 0.3, 0.27], c),
            ]),
            ArmorSlot::Chest => out.extend([
                part(BODY, [0.0, 1.03, 0.0], [0.5, 0.6, 0.28], c),
                part(LEFT_ARM, [-0.34, 1.2, 0.0], [0.24, 0.26, 0.24], c),
                part(RIGHT_ARM, [0.34, 1.2, 0.0], [0.24, 0.26, 0.24], c),
            ]),
            ArmorSlot::Legs => out.extend([
                part(BODY, [0.0, 0.72, 0.0], [0.5, 0.1, 0.28], c),
                part(LEFT_LEG, [-0.115, 0.48, 0.0], [0.25, 0.4, 0.25], c),
                part(RIGHT_LEG, [0.115, 0.48, 0.0], [0.25, 0.4, 0.25], c),
            ]),
            ArmorSlot::Feet => out.extend([
                part(LEFT_LEG, [-0.115, 0.11, -0.01], [0.25, 0.22, 0.27], c),
                part(RIGHT_LEG, [0.115, 0.11, -0.01], [0.25, 0.22, 0.27], c),
            ]),
        }
    }
}
