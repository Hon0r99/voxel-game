//! Риг другого игрока: человечек ростом 1.8 и надетая броня на его костях.

use std::f32::consts::{PI, TAU};

use glam::{Mat3, Mat4, Vec3};

use super::Shape;
use super::animator::{Around, BLINK_TIME, STRIDE, Spring, wrap_angle};
use super::faces::Face;
use super::rig::{
    BODY, Bone, BoneBox, HEAD, HUMAN_LIDS, LEFT_ARM, LEFT_LEG, RIGHT_ARM, RIGHT_LEG, Role, bone, part, root,
};
use crate::{
    hand,
    items::{ArmorSlot, ItemKind},
    mob_models::ANIM_DETAIL_RANGE,
    net::protocol::PlayerView,
    world::noise::SplitMix64,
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
    bone([0.0, 1.6175, -0.23], HEAD, Role::Lids),
];

/// Правая рука: центр и размер — от них кисть с предметом (`player_item`).
pub const RIGHT_ARM_BOX: ([f32; 3], [f32; 3]) = ([0.34, 1.0, 0.0], [0.2, 0.66, 0.2]);

pub fn player_parts(shirt: [u8; 3]) -> [BoneBox; 7] {
    let (arm_center, arm_size) = RIGHT_ARM_BOX;
    [
        part(HEAD, [0.0, 1.56, 0.0], [0.46, 0.46, 0.46], FACE),
        part(HEAD, [0.0, 1.76, 0.02], [0.48, 0.1, 0.48], HAIR),
        part(BODY, [0.0, 1.0, 0.0], [0.46, 0.66, 0.24], shirt),
        part(LEFT_LEG, [-0.115, 0.34, 0.0], [0.22, 0.68, 0.22], JEANS),
        part(RIGHT_LEG, [0.115, 0.34, 0.0], [0.22, 0.68, 0.22], JEANS),
        part(LEFT_ARM, [-0.34, 1.0, 0.0], [0.2, 0.66, 0.2], shirt),
        part(RIGHT_ARM, arm_center, arm_size, shirt),
    ]
}

/// Лицо игрока: чёлка, белки и радужки, нос, рот.
pub const PLAYER_FACE: Face = Face {
    bone: HEAD,
    top: [0.0, 1.79, -0.23],
    pixel: 0.0575,
    rows: &[
        "hhhhhhhh",
        "h......h",
        "........",
        ".wi..iw.",
        "........",
        "...nn...",
        "..mmmm..",
    ],
    colors: &[
        (b'h', HAIR),
        (b'w', [240, 240, 240]),
        (b'i', [70, 60, 140]),
        (b'n', [195, 145, 110]),
        (b'm', [140, 70, 60]),
    ],
    lids: Some((HUMAN_LIDS, FACE)),
};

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

/// Скорость ходьбы игрока, блоки в секунду: от неё размах шага модели.
const WALK_SPEED: f32 = 4.3;
/// Падение быстрее этого — руки вскинуты.
const FALLING_SPEED: f32 = 8.0;

/// Анимация другого игрока у клиента: замах и добыча правой рукой с поворотом корпуса, тело
/// отстаёт от взгляда и кренится в повороте, наклон на бегу, в воздухе руки разведены, при
/// падении вскинуты, приземление — присед, в воде — гребки, моргание.
#[derive(Clone, Debug)]
pub struct PlayerAnimator {
    rng: SplitMix64,
    position: Vec3,
    yaw: f32,
    walk_phase: f32,
    /// Счётчик замахов из снимка и сколько секунд с начала последнего.
    swings: u16,
    swing: f32,
    /// Сколько секунд игрок добывает блок.
    mining: f32,
    velocity: Vec3,
    yaw_rate: f32,
    airborne: bool,
    breath: f32,
    stride: Spring,
    yaw_lag: Spring,
    lean_pitch: Spring,
    lean_roll: Spring,
    spread: Spring,
    raise: Spring,
    squat: Spring,
    swim: Spring,
    next_blink: f32,
    blink: f32,
    shape: Shape,
}

impl PlayerAnimator {
    pub fn new(player: &PlayerView) -> Self {
        Self {
            rng: SplitMix64(u64::from(player.id).wrapping_mul(0x2545_f491_4f6c_dd1d)),
            position: player.position,
            yaw: player.yaw,
            walk_phase: player.walk_phase,
            swings: player.swings,
            swing: f32::INFINITY,
            mining: 0.0,
            velocity: Vec3::ZERO,
            yaw_rate: 0.0,
            airborne: false,
            breath: (player.id % 13) as f32,
            stride: Spring::default(),
            yaw_lag: Spring::default(),
            lean_pitch: Spring::default(),
            lean_roll: Spring::default(),
            spread: Spring::default(),
            raise: Spring::default(),
            squat: Spring::default(),
            swim: Spring::default(),
            next_blink: 1.0 + (player.id % 5) as f32,
            blink: f32::INFINITY,
            shape: Shape::REST,
        }
    }

    pub fn shape(&self) -> Shape {
        self.shape
    }

    /// Доля замаха (`None` — не машет): для предмета в руке и звука.
    pub fn swing(&self) -> Option<f32> {
        hand::swing_progress(self.swing)
    }

    pub fn update(&mut self, player: &PlayerView, around: &Around, dt: f32) {
        let yaw_delta = wrap_angle(player.yaw - self.yaw);
        if dt > 0.0 {
            let mut raw = (player.position - self.position) / dt;
            if raw.length() > 30.0 || player.sleeping {
                raw = Vec3::ZERO;
            }
            let blend = 1.0 - (-dt / 0.15f32).exp();
            self.velocity = self.velocity.lerp(raw, blend);
            self.yaw_rate += (yaw_delta / dt - self.yaw_rate) * blend;
        }
        let walking = (player.walk_phase - self.walk_phase).abs() > 1e-3;
        self.position = player.position;
        self.yaw = player.yaw;
        self.walk_phase = player.walk_phase;
        if player.swings != self.swings {
            self.swings = player.swings;
            self.swing = 0.0;
        } else {
            self.swing += dt;
        }
        self.mining = if player.mining.is_some() {
            self.mining + dt
        } else {
            0.0
        };

        let mut shape = Shape {
            walk_phase: player.walk_phase,
            head_rotation: Vec3::X * player.pitch,
            ..Shape::REST
        };
        // Моргание раз в 2–6 с; спящий — с закрытыми глазами.
        self.next_blink -= dt;
        if self.next_blink <= 0.0 {
            self.blink = 0.0;
            self.next_blink = 2.0 + (self.rng.next() % 4000) as f32 / 1000.0;
        }
        self.blink += dt;
        shape.lids = if player.sleeping {
            1.0
        } else if self.blink < BLINK_TIME {
            (PI * self.blink / BLINK_TIME).sin()
        } else {
            0.0
        };
        if player.sleeping {
            self.yaw_lag = Spring::default();
            self.shape = shape;
            return;
        }

        let speed = self.velocity.with_y(0.0).length();
        let relative = speed / WALK_SPEED;
        let stride = if walking || relative > 0.2 {
            STRIDE * relative.clamp(0.3, 1.3)
        } else {
            0.0
        };
        self.stride.step(stride, 3.0, 0.9, dt);
        shape.stride = self.stride.value.max(0.0);

        // Предмет в руке чуть вынесен, замах — с поворотом корпуса, добыча — ритмично.
        let holding = if player.held.is_some() { 0.3 } else { 0.0 };
        let swing = self.swing().map_or(0.0, |t| (t * PI).sin());
        let mining = if self.mining > 0.0 {
            (PI * (self.mining / hand::SWING_TIME).fract()).sin()
        } else {
            0.0
        };
        shape.arm_raise = holding + 1.6 * swing + 1.2 * mining;
        shape.body_rotation.y += 0.35 * swing.max(mining * 0.5);

        if around.distance > ANIM_DETAIL_RANGE {
            self.shape = shape;
            return;
        }

        // Тело отстаёт от взгляда (голова смотрит по `yaw`), кренится в повороте, на бегу
        // наклонено вперёд.
        self.yaw_lag.value = (self.yaw_lag.value - yaw_delta).clamp(-0.8, 0.8);
        self.yaw_lag.step(0.0, 1.6, 0.8, dt);
        shape.yaw_lag = self.yaw_lag.value;
        shape.head_rotation.y = -self.yaw_lag.value;
        let roll = (-self.yaw_rate * speed * 0.03).clamp(-0.2, 0.2);
        let lean = -0.15 * (relative - 1.0).clamp(0.0, 0.3) / 0.3;
        self.lean_roll.step(roll, 2.5, 0.6, dt);
        self.lean_pitch.step(lean, 2.5, 0.8, dt);
        shape.body_rotation.x += self.lean_pitch.value;
        shape.body_rotation.z += self.lean_roll.value;

        // Дыхание.
        self.breath += TAU * 0.25 * dt;
        shape.body_scale = 1.0 + 0.008 * self.breath.sin();

        // В воздухе руки разведены, при быстром падении вскинуты; приземление — присед.
        let vertical = self.velocity.y;
        let was_airborne = self.airborne;
        self.airborne = if self.airborne {
            vertical.abs() > 1.0
        } else {
            vertical.abs() > 1.5
        } && !around.in_water;
        if was_airborne && !self.airborne && vertical < -0.5 {
            self.squat.velocity += vertical.min(-2.0) * 0.3;
        }
        let falling = if vertical < -FALLING_SPEED { 1.0 } else { 0.0 };
        self.spread
            .step(if self.airborne { 0.3 } else { 0.0 }, 3.0, 0.7, dt);
        self.raise.step(falling, 1.5, 0.8, dt);
        self.squat.step(0.0, 4.0, 0.4, dt);
        let raise = self.raise.value.clamp(0.0, 1.0);
        shape.arms_spread = self.spread.value + 0.3 * raise;
        shape.arms_lift = 2.6 * raise;
        shape.body_offset.y += self.squat.value.clamp(-0.15, 0.1);

        // В воде — плавные гребки руками, ноги медленно.
        self.swim
            .step(if around.in_water { 1.0 } else { 0.0 }, 1.5, 1.0, dt);
        let swim = self.swim.value.clamp(0.0, 1.0);
        if swim > 0.0 {
            let stroke = (around.time * 3.5).sin();
            shape.arms_lift += swim * (1.3 + 0.5 * stroke);
            shape.arms_spread += swim * 0.35 * (0.5 + 0.5 * stroke);
            shape.stride *= 1.0 - 0.6 * swim;
        }

        self.shape = shape;
    }
}

/// Кость-корень спящего: лёжа на спине вдоль кровати, голова у изголовья (`PlayerView::position`
/// спящего — верх изголовья, `yaw` — от изголовья к изножью).
pub fn sleeping_placement(player: &PlayerView) -> Mat4 {
    let along = Vec3::new(player.yaw.sin(), 0.0, -player.yaw.cos());
    // Ось модели вверх — к изголовью, лицо (−Z) — вверх.
    let rotation = Mat3::from_cols(along.cross(Vec3::Y), -along, -Vec3::Y);
    Mat4::from_translation(player.position + along * 1.45 + Vec3::Y * 0.13)
        * Mat4::from_mat3(rotation)
}

/// Столбцы листа превью игрока (`player_sheet`).
#[cfg(test)]
pub const PLAYER_SHEET_COLUMNS: [&str; 8] = [
    "покой", "шаг", "замах", "добыча", "прыжок", "падение", "в воде", "спит",
];

/// Позы игрока для листа превью — по столбцу `PLAYER_SHEET_COLUMNS`: в начале координат,
/// лицом по `yaw` = 0, с мечом в руке.
#[cfg(test)]
pub fn player_sheet() -> Vec<(PlayerView, Shape)> {
    const DT: f32 = 1.0 / 60.0;
    let base = PlayerView {
        id: 3,
        position: Vec3::ZERO,
        yaw: 0.0,
        pitch: 0.0,
        sleeping: false,
        walk_phase: 0.0,
        mining: None,
        held: Some(crate::items::ItemId::tool(
            crate::items::ToolKind::Sword,
            crate::items::ToolTier::Iron,
        )),
        swings: 0,
        armor: [None; crate::items::ARMOR_SLOTS],
    };
    let run = |player: &mut PlayerView,
               animator: &mut PlayerAnimator,
               seconds: f32,
               velocity: Vec3,
               in_water: bool| {
        for frame in 0..(seconds / DT) as usize {
            player.position += velocity * DT;
            player.walk_phase += velocity.with_y(0.0).length() * 3.0 * DT;
            let around = Around {
                time: frame as f32 * DT,
                distance: 5.0,
                in_water,
                ..Around::default()
            };
            animator.update(player, &around, DT);
        }
    };
    (0..PLAYER_SHEET_COLUMNS.len())
        .map(|column| {
            let mut player = base;
            let mut animator = PlayerAnimator::new(&player);
            animator.next_blink = f32::INFINITY;
            match column {
                0 => run(&mut player, &mut animator, 1.0, Vec3::ZERO, false),
                1 => {
                    run(&mut player, &mut animator, 1.0, Vec3::Z * -WALK_SPEED, false);
                    while player.walk_phase.sin() < 0.95 {
                        run(&mut player, &mut animator, DT, Vec3::Z * -WALK_SPEED, false);
                    }
                }
                2 => {
                    run(&mut player, &mut animator, 0.5, Vec3::ZERO, false);
                    player.swings = 1;
                    run(&mut player, &mut animator, hand::SWING_TIME * 0.4, Vec3::ZERO, false);
                }
                3 => {
                    player.mining = Some((glam::IVec3::ZERO, 3));
                    run(&mut player, &mut animator, hand::SWING_TIME * 1.5, Vec3::ZERO, false);
                }
                4 => run(&mut player, &mut animator, 0.3, Vec3::Y * 5.0, false),
                5 => run(&mut player, &mut animator, 1.0, Vec3::Y * -12.0, false),
                6 => run(&mut player, &mut animator, 1.2, Vec3::Z * -1.5, true),
                _ => {
                    player.sleeping = true;
                    player.yaw = std::f32::consts::FRAC_PI_2;
                    run(&mut player, &mut animator, 0.5, Vec3::ZERO, false);
                }
            }
            let shape = animator.shape();
            player.position = Vec3::ZERO;
            (player, shape)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    /// Лист превью игрока заодно проверяет позы: замах и добыча поднимают руку, в воздухе руки
    /// разведены, при падении вскинуты, в воде гребут, спящий с закрытыми глазами.
    #[test]
    fn player_poses_follow_state() {
        let sheet = player_sheet();
        let shape = |column: usize| sheet[column].1;
        assert_eq!(shape(0).stride, 0.0);
        assert!(shape(1).stride > 0.5);
        assert!(shape(2).arm_raise > 1.2 && shape(2).body_rotation.y > 0.2);
        assert!(shape(3).arm_raise > 1.0);
        assert!(shape(4).arms_spread > 0.1 && shape(0).arms_spread < 0.01);
        assert!(shape(5).arms_lift > 2.0);
        assert!(shape(6).arms_lift > 0.5);
        assert_eq!(shape(7).lids, 1.0);
    }

    /// Добыча — рука машет снова и снова, пока игрок копает.
    #[test]
    fn mining_arm_swings_repeatedly() {
        let mut player = player_sheet()[0].0;
        player.mining = Some((glam::IVec3::ZERO, 0));
        let mut animator = PlayerAnimator::new(&player);
        let around = Around {
            distance: 5.0,
            ..Around::default()
        };
        let (mut swings, mut rising, mut last) = (0, false, 0.0);
        for _ in 0..60 {
            animator.update(&player, &around, DT);
            let raise = animator.shape().arm_raise;
            if raise < last && rising {
                swings += 1;
            }
            rising = raise > last;
            last = raise;
        }
        assert!(swings >= 3, "взмахов {swings}");
    }

    /// Голова поворачивается сразу, тело догоняет.
    #[test]
    fn head_turns_before_body() {
        let mut player = player_sheet()[0].0;
        let mut animator = PlayerAnimator::new(&player);
        let around = Around {
            distance: 5.0,
            ..Around::default()
        };
        animator.update(&player, &around, DT);
        player.yaw = 0.6;
        animator.update(&player, &around, DT);
        let turning = animator.shape();
        assert!(turning.yaw_lag < -0.5 && turning.head_rotation.y > 0.5);
        for _ in 0..120 {
            animator.update(&player, &around, DT);
        }
        assert!(animator.shape().yaw_lag.abs() < 0.02);
    }

    /// Спящий лежит на кровати: все коробки — невысоко над матрасом, вдоль кровати.
    #[test]
    fn sleeping_player_lies_along_the_bed() {
        let (mut player, shape) = player_sheet()[7];
        player.position = Vec3::new(10.5, 64.56, 3.5);
        let mut boxes = Vec::new();
        super::super::player_boxes(&player, shape, 1.0, &mut boxes);
        let centers: Vec<Vec3> = boxes
            .iter()
            .map(|model| model.transform.transform_point3(Vec3::ZERO))
            .collect();
        assert!(centers.iter().all(|c| c.y > 64.56 && c.y < 64.56 + 0.6));
        // Вдоль `yaw` = π/2 (к +X) — от изголовья к ногам на 1.5 блока и больше.
        let (min, max) = centers.iter().fold((f32::MAX, f32::MIN), |(lo, hi), c| {
            (lo.min(c.x), hi.max(c.x))
        });
        assert!(min > 10.0 && max - min > 1.3, "{min} {max}");
    }
}
