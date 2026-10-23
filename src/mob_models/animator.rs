//! Состояние анимации моба у клиента: по интерполированному снимку каждый кадр выводит
//! скорость, разворот, прыжок, ведёт пружины и таймеры — из них слоями складывается поза
//! (`Shape`): походка, дыхание, моргание, уши и хвост, голова раньше тела, взгляд на игрока,
//! действия на месте, приземление, отдёргивание от удара.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use glam::Vec3;

use super::{
    FALL_TIME, Shape,
    actions::{Action, Gesture, bump},
    death_fall, model,
    rig::{FRONT_LEFT, Role},
};
use crate::{net::protocol::MobView, simulation::mobs::MobAction, world::noise::SplitMix64};

/// Самый большой шаг времени пружины: после свёрнутого окна она не «взрывается».
const MAX_DT: f32 = 0.1;
/// Пружина шагает не крупнее этого — устойчиво и для жёстких пружин.
const SUBSTEP: f32 = 1.0 / 120.0;

/// Затухающая пружина: значение догоняет цель с запаздыванием и (при `damping` < 1)
/// перехлёстом. Шаг полунеявным Эйлером.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
}

impl Spring {
    /// Шаг к `target`: `frequency` — собственная частота, Гц; `damping` — доля
    /// критического затухания (1 — без перехлёста).
    pub fn step(&mut self, target: f32, frequency: f32, damping: f32, dt: f32) {
        let omega = TAU * frequency;
        let mut left = dt.clamp(0.0, MAX_DT);
        while left > 0.0 {
            let h = left.min(SUBSTEP);
            let force =
                omega * omega * (target - self.value) - 2.0 * damping * omega * self.velocity;
            self.velocity += force * h;
            self.value += self.velocity * h;
            left -= h;
        }
    }
}

/// Размах шага ног на обычной скорости, радианы.
pub const STRIDE: f32 = 0.7;
/// Ближе — все слои; дальше — только походка (`ANIM_RANGE`), ещё дальше — без анимации.
pub const ANIM_DETAIL_RANGE: f32 = 32.0;
pub const ANIM_RANGE: f32 = 64.0;
/// Сглаживание скорости по снимкам (интерполяция между ними кусочно-линейная), секунды.
const VELOCITY_SMOOTHING: f32 = 0.15;
/// Сколько длится моргание, секунды.
pub const BLINK_TIME: f32 = 0.15;
/// После скольких секунд на месте корова ложится.
const LIE_DOWN_AFTER: f32 = 20.0;
/// Мирный моб замечает игрока ближе этого, враждебный — ближе `HOSTILE_LOOK`.
const PEACEFUL_LOOK: f32 = 8.0;
const HOSTILE_LOOK: f32 = 16.0;
/// Предел поворота шеи, радианы.
const NECK_LIMIT: f32 = 1.2;
/// Сколько длится замах руками зомби (`MobAction::Attack`), секунды.
const STRIKE_TIME: f32 = 0.4;

/// Что аниматор знает о мире вокруг моба.
#[derive(Clone, Copy, Debug, Default)]
pub struct Around {
    /// Часы клиента, секунды.
    pub time: f32,
    /// Глаза ближайшего игрока (в 16 блоках) — на него моб смотрит и от него отдёргивается.
    pub player: Option<Vec3>,
    /// Расстояние до камеры — от него подробность анимации.
    pub distance: f32,
    pub in_water: bool,
}

/// Анимация одного моба. Живёт у клиента, пока моб в снимках.
#[derive(Clone, Debug)]
pub struct MobAnimator {
    rng: SplitMix64,
    /// Фаза моба по `id`: стадо не дышит и не оглядывается хором.
    phase: f32,
    /// Позиция, поворот, фаза шага и вспышка удара в прошлом кадре.
    position: Vec3,
    yaw: f32,
    walk_phase: f32,
    hurt: f32,
    /// Сглаженные скорость (блоки/с), ускорение вперёд и скорость разворота (рад/с).
    velocity: Vec3,
    acceleration: f32,
    yaw_rate: f32,
    /// Сколько секунд моб не идёт.
    still: f32,
    airborne: bool,
    /// Усталость после бега: дышит чаще и глубже, проходит за несколько секунд.
    exertion: f32,
    breath: f32,
    /// Размах шага (растёт со скоростью, на остановке ноги доходят до покоя) и доля галопа.
    stride: Spring,
    gallop: Spring,
    /// Тело отстаёт от поворота (`yaw` + отставание), голова — нет.
    yaw_lag: Spring,
    lean_pitch: Spring,
    lean_roll: Spring,
    head_pitch: Spring,
    head_yaw: Spring,
    ear_flap: [Spring; 2],
    ear_sway: Spring,
    tail: Spring,
    tuck: Spring,
    squat: Spring,
    lie: Spring,
    /// До следующего моргания, подёргивания уха, взмаха хвостом, действия, взгляда на игрока.
    next_blink: f32,
    blink: f32,
    next_twitch: f32,
    next_swish: f32,
    swish: f32,
    next_action: f32,
    action: Option<(Action, f32)>,
    next_look: f32,
    look: f32,
    /// Чем моб был занят в прошлом кадре, сколько секунд с начала замаха, доля паники.
    action_seen: MobAction,
    strike: f32,
    panic: Spring,
    /// Поза этого кадра.
    shape: Shape,
}

impl MobAnimator {
    pub fn new(mob: &MobView) -> Self {
        let mut rng = SplitMix64(u64::from(mob.id).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut seconds = |min: f32, max: f32| min + (rng.next() % 1000) as f32 / 1000.0 * (max - min);
        let (next_blink, next_twitch, next_swish, next_action, next_look) = (
            seconds(0.5, 5.0),
            seconds(1.0, 6.0),
            seconds(1.0, 8.0),
            seconds(1.0, 6.0),
            seconds(1.0, 8.0),
        );
        Self {
            rng,
            phase: (mob.id % 97) as f32 * 0.61,
            position: mob.position,
            yaw: mob.yaw,
            walk_phase: mob.walk_phase,
            hurt: mob.hurt,
            velocity: Vec3::ZERO,
            acceleration: 0.0,
            yaw_rate: 0.0,
            still: 0.0,
            airborne: false,
            exertion: 0.0,
            breath: (mob.id % 13) as f32,
            stride: Spring::default(),
            gallop: Spring::default(),
            yaw_lag: Spring::default(),
            lean_pitch: Spring::default(),
            lean_roll: Spring::default(),
            head_pitch: Spring::default(),
            head_yaw: Spring::default(),
            ear_flap: [Spring::default(); 2],
            ear_sway: Spring::default(),
            tail: Spring::default(),
            tuck: Spring::default(),
            squat: Spring::default(),
            lie: Spring::default(),
            next_blink,
            blink: f32::INFINITY,
            next_twitch,
            next_swish,
            swish: f32::INFINITY,
            next_action,
            action: None,
            next_look,
            look: 0.0,
            action_seen: mob.action,
            strike: f32::INFINITY,
            panic: Spring::default(),
            shape: Shape {
                walk_phase: mob.walk_phase,
                ..Shape::REST
            },
        }
    }

    /// Фаза шага в прошлом кадре — для следов под ногами.
    pub fn last_walk_phase(&self) -> f32 {
        self.walk_phase
    }

    pub fn shape(&self) -> Shape {
        self.shape
    }

    /// Случайная длительность в `[min, max]` секунд.
    fn seconds(&mut self, min: f32, max: f32) -> f32 {
        min + (self.rng.next() % 1000) as f32 / 1000.0 * (max - min)
    }

    /// Шаг анимации по новому снимку `mob`.
    pub fn update(&mut self, mob: &MobView, around: &Around, dt: f32) {
        let model = model(mob.kind);
        let alive = mob.death == 0.0;

        // Движение по снимкам.
        let previous_speed = self.velocity.with_y(0.0).length();
        let yaw_delta = wrap_angle(mob.yaw - self.yaw);
        if dt > 0.0 {
            let mut raw = (mob.position - self.position) / dt;
            // Телепорт или появление издалека — не скорость.
            if raw.length() > 30.0 {
                raw = Vec3::ZERO;
            }
            let blend = 1.0 - (-dt / VELOCITY_SMOOTHING).exp();
            self.velocity = self.velocity.lerp(raw, blend);
            let speed = self.velocity.with_y(0.0).length();
            self.acceleration += ((speed - previous_speed) / dt - self.acceleration) * blend;
            self.yaw_rate += (yaw_delta / dt - self.yaw_rate) * blend;
        }
        let walking = (mob.walk_phase - self.walk_phase).abs() > 1e-3;
        self.still = if walking { 0.0 } else { self.still + dt };
        self.position = mob.position;
        self.yaw = mob.yaw;
        self.walk_phase = mob.walk_phase;
        let hit = mob.hurt > self.hurt + 0.05 && alive;
        self.hurt = mob.hurt;
        if mob.action == MobAction::Attack && self.action_seen != MobAction::Attack {
            self.strike = 0.0;
        }
        self.action_seen = mob.action;
        self.strike += dt;
        let fleeing = mob.action == MobAction::Flee && alive;
        self.panic.step(if fleeing { 1.0 } else { 0.0 }, 1.5, 1.0, dt);
        let panic = self.panic.value.clamp(0.0, 1.0);

        let speed = self.velocity.with_y(0.0).length();
        let relative = speed / mob.kind.def().speed;
        let calm = if alive {
            (self.still - 0.5).clamp(0.0, 1.0)
        } else {
            0.0
        };

        // 1. Походка: размах растёт со скоростью, на бегу шире и задние ноги толкаются парой.
        let run = ((relative - 1.2) / 0.6).clamp(0.0, 1.0);
        let stride = if alive && (walking || relative > 0.2) {
            STRIDE * relative.clamp(0.3, 1.0) + 0.25 * run
        } else {
            0.0
        };
        self.stride.step(stride, 3.0, 0.9, dt);
        self.gallop.step(run, 1.5, 1.0, dt);
        let stride = self.stride.value.max(0.0);
        let gallop = self.gallop.value.clamp(0.0, 1.0);
        let step = (stride / STRIDE).min(1.5);
        let leg_phase = mob.walk_phase * if mob.baby { 1.6 } else { 1.0 };

        let mut shape = Shape {
            walk_phase: leg_phase,
            stride,
            gallop,
            ..Shape::REST
        };
        if around.distance > ANIM_RANGE {
            shape.stride = 0.0;
            self.shape = shape;
            return;
        }
        if around.distance > ANIM_DETAIL_RANGE {
            self.shape = shape;
            return;
        }
        let time = around.time + self.phase * 10.0;

        // Тело подпрыгивает дважды за цикл, качается с боку на бок; утка переваливается.
        let bounce = step * (0.02 + 0.03 * gallop) * (0.5 - 0.5 * (2.0 * leg_phase).cos());
        shape.body_offset.y += bounce;
        let sway = if model.waddle { 0.14 } else { 0.035 };
        shape.body_rotation.z += sway * step * leg_phase.sin();
        shape.head_rotation.x -= 0.05 * step * (2.0 * leg_phase).cos();
        if mob.baby {
            // Детёныш на бегу подскакивает.
            shape.body_offset.y += 0.06 * gallop.max(step * 0.3) * leg_phase.sin().abs();
            shape.head_scale = 1.4;
        }

        // 2. Дыхание: на месте медленно, после бега чаще и глубже.
        let exertion = if walking { run } else { 0.0 };
        let recover = if exertion > self.exertion { 1.0 } else { 6.0 };
        self.exertion += (exertion - self.exertion) * (dt / recover).min(1.0);
        self.breath += TAU * (0.22 + 0.55 * self.exertion) * dt;
        let breath = self.breath.sin();
        if alive {
            shape.body_scale = 1.0 + (0.012 + 0.015 * self.exertion) * breath;
            shape.head_rotation.x += 0.025 * (self.breath - 0.6).sin() * calm;
        }

        // 3. Моргание раз в 2–6 с; погибший закрывает глаза.
        self.next_blink -= dt;
        if self.next_blink <= 0.0 {
            self.blink = 0.0;
            self.next_blink = self.seconds(2.0, 6.0);
        }
        self.blink += dt;
        shape.lids = if !alive {
            1.0
        } else if self.blink < BLINK_TIME {
            (PI * self.blink / BLINK_TIME).sin()
        } else {
            0.0
        };

        // 7. Действие на месте: выбор по таймеру, пока моб стоит.
        let mut gesture = Gesture::default();
        let mut busy = 0.0;
        if calm > 0.0 && !model.actions.is_empty() {
            match &mut self.action {
                Some((action, elapsed)) => {
                    *elapsed += dt;
                    if *elapsed >= action.duration() {
                        self.action = None;
                        self.next_action = self.seconds(2.0, 7.0);
                    }
                }
                None => {
                    self.next_action -= dt;
                    if self.next_action <= 0.0 {
                        let index = (self.rng.next() % model.actions.len() as u64) as usize;
                        self.action = Some((model.actions[index], 0.0));
                    }
                }
            }
            if let Some((action, elapsed)) = self.action {
                busy = action.envelope(elapsed) * calm;
                gesture = action.gesture(elapsed).scaled(busy);
            }
        } else {
            self.action = None;
            self.next_action = self.next_action.max(1.0);
        }

        // 6. Взгляд на игрока: мирный иногда смотрит на подошедшего, зомби — всегда.
        let neck_height = model.bones[1].pivot[1] * mob.scale();
        let target = around.player.and_then(|eye| {
            let head = mob.position + Vec3::Y * neck_height;
            let offset = eye - head;
            let horizontal = offset.with_y(0.0).length();
            let yaw = wrap_angle(offset.x.atan2(-offset.z) - mob.yaw);
            (yaw.abs() < 2.0).then_some((horizontal, yaw, offset.y.atan2(horizontal)))
        });
        let hostile = !mob.kind.is_passive();
        self.next_look -= dt;
        self.look -= dt;
        if self.next_look <= 0.0 {
            self.next_look = self.seconds(6.0, 14.0);
            self.look = self.seconds(2.0, 4.5);
        }
        let looking = target.filter(|&(distance, _, _)| {
            alive
                && if hostile {
                    distance < HOSTILE_LOOK
                } else {
                    distance < PEACEFUL_LOOK && self.look > 0.0 && calm > 0.0 && busy < 0.5
                }
        });
        let around_yaw = 0.45 * (time * 0.37).sin() * (time * 0.13 + self.phase).sin();
        let (look_yaw, look_pitch) = match looking {
            Some((_, yaw, pitch)) => (yaw.clamp(-NECK_LIMIT, NECK_LIMIT), pitch.clamp(-0.7, 0.6)),
            None => (around_yaw * calm * (1.0 - busy), 0.0),
        };

        // 5. Голова раньше тела: тело догоняет поворот с запаздыванием и кренится внутрь.
        self.yaw_lag.value = (self.yaw_lag.value - yaw_delta).clamp(-0.9, 0.9);
        self.yaw_lag.step(0.0, 1.8, 0.75, dt);
        shape.yaw_lag = self.yaw_lag.value;
        let roll = (-self.yaw_rate * speed * 0.06).clamp(-0.3, 0.3);
        let chase = if mob.action == MobAction::Chase { 0.08 } else { 0.0 };
        let pitch = -0.14 * gallop - chase - (self.acceleration * 0.04).clamp(-0.12, 0.12);
        // 9. Удар: отдёргивание прочь от того, кто ударил (направление с сервера, иначе —
        // от ближайшего игрока).
        if hit {
            let forward = Vec3::new(mob.yaw.sin(), 0.0, -mob.yaw.cos());
            let right = Vec3::new(mob.yaw.cos(), 0.0, mob.yaw.sin());
            let from = Vec3::new(mob.hit_from.x, 0.0, mob.hit_from.y);
            let push = Some(-from)
                .filter(|push| *push != Vec3::ZERO)
                .or_else(|| {
                    around
                        .player
                        .map(|eye| (mob.position - eye).with_y(0.0).normalize_or_zero())
                })
                .filter(|push| *push != Vec3::ZERO)
                .unwrap_or(-forward);
            self.lean_pitch.velocity -= push.dot(forward) * 5.0;
            self.lean_roll.velocity -= push.dot(right) * 5.0;
            self.head_pitch.velocity += 4.0;
            for ear in &mut self.ear_flap {
                ear.velocity -= 8.0;
            }
        }
        self.lean_pitch.step(pitch, 2.5, 0.5, dt);
        self.lean_roll.step(roll, 2.5, 0.5, dt);
        shape.body_rotation += Vec3::new(self.lean_pitch.value, 0.0, self.lean_roll.value);

        // В панике бежит с поднятой головой.
        self.head_pitch
            .step(look_pitch + gesture.head.x + 0.3 * panic, 2.2, 0.6, dt);
        self.head_yaw.step(look_yaw + gesture.head.y, 1.8, 0.65, dt);
        shape.head_rotation += Vec3::new(
            self.head_pitch.value,
            (self.head_yaw.value - self.yaw_lag.value).clamp(-NECK_LIMIT - 0.3, NECK_LIMIT + 0.3),
            gesture.head.z,
        );
        shape.body_rotation += gesture.body;
        shape.body_offset += gesture.body_offset;
        shape.legs = gesture.legs;
        shape.wings = gesture.wings;

        // Зомби покачивается, голова свешивается то на один бок, то на другой.
        if model.shambles && alive {
            shape.body_rotation.z += 0.05 * (time * 0.8).sin();
            shape.head_rotation.z += 0.12 * (time * 0.5).sin();
            shape.arm_sway = 0.06 * (time * 1.3).sin();
        }
        // Замах руками: вверх, затем рывком вниз, корпус подаётся вперёд.
        if self.strike < STRIKE_TIME && alive {
            let t = self.strike / STRIKE_TIME;
            shape.arm_strike = 0.8 * (TAU * t).sin() * (1.0 - t);
            shape.body_rotation.x -= 0.15 * (PI * t).sin();
        }

        // 4. Уши: тянутся за разворотом и прыжком, хлопают, подёргиваются; на бегу прижаты.
        self.next_twitch -= dt;
        if self.next_twitch <= 0.0 {
            self.next_twitch = self.seconds(1.5, 6.0);
            let ear = (self.rng.next() % 2) as usize;
            self.ear_flap[ear].velocity += if self.rng.next().is_multiple_of(2) {
                14.0
            } else {
                -14.0
            };
        }
        let flap = (-self.velocity.y * 0.06).clamp(-0.4, 0.4) - 0.2 * gallop + gesture.ear_flap;
        for ear in &mut self.ear_flap {
            ear.step(flap, 4.0, 0.35, dt);
        }
        self.ear_sway
            .step((-self.yaw_rate * 0.15).clamp(-0.5, 0.5), 4.0, 0.4, dt);
        for (side, ear) in shape.ears.iter_mut().enumerate() {
            *ear = Vec3::new(
                gesture.ear_pitch - 0.6 * gallop.max(panic),
                self.ear_sway.value,
                self.ear_flap[side].value,
            );
        }

        // Хвост: тянется за разворотом, на бегу поднят; корова и свинья отмахиваются от мух.
        if model.swish && alive {
            self.next_swish -= dt;
            if self.next_swish <= 0.0 {
                self.next_swish = self.seconds(3.0, 9.0);
                self.swish = 0.0;
            }
        }
        self.swish += dt;
        let swish = if self.swish < 1.4 {
            0.7 * (self.swish * 9.0).sin() * (PI * self.swish / 1.4).sin()
        } else {
            0.0
        };
        self.tail
            .step((-self.yaw_rate * 0.3).clamp(-0.6, 0.6), 3.0, 0.3, dt);
        shape.tail = Vec3::new(
            0.5 * gallop.max(panic) + 0.1 * step,
            self.tail.value + swish,
            0.0,
        );

        // 8. Прыжок и приземление: в воздухе ноги поджаты, после падения тело приседает.
        let vertical = self.velocity.y;
        let was_airborne = self.airborne;
        self.airborne = if self.airborne {
            vertical.abs() > 1.0
        } else {
            vertical.abs() > 1.5
        } && alive;
        if was_airborne && !self.airborne && vertical < -0.5 {
            self.squat.velocity += vertical.min(-2.0) * 0.35;
        }
        self.tuck.step(if self.airborne { 1.0 } else { 0.0 }, 4.0, 0.8, dt);
        self.squat.step(0.0, 4.0, 0.4, dt);
        shape.tuck = self.tuck.value.clamp(0.0, 1.0);
        shape.body_offset.y += self.squat.value.clamp(-0.2, 0.15);

        // Корова после долгого покоя ложится: ноги подгибаются, тело опускается.
        let lie = model.lies_down && alive && self.still > LIE_DOWN_AFTER;
        self.lie.step(if lie { 1.0 } else { 0.0 }, 0.6, 1.0, dt);
        let lie = self.lie.value.clamp(0.0, 1.0);
        if lie > 0.0 {
            let leg = model
                .bones
                .get(FRONT_LEFT)
                .filter(|bone| matches!(bone.role, Role::Leg { .. }))
                .map_or(0.0, |bone| bone.pivot[1]);
            shape.fold = lie;
            shape.body_offset.y -= leg * 0.8 * lie;
        }

        // Гибель: ноги дрыгаются, пока тело валится на бок, у земли оно подскакивает.
        if !alive {
            let kick = 0.6 * (mob.death * 30.0).sin() * (1.0 - mob.death).max(0.0);
            shape.legs = [kick, -kick, -kick, kick];
            let fall = death_fall(mob.death);
            let bounce = 0.08 * bump(mob.death, FALL_TIME, FALL_TIME + 0.25);
            // Вверх в мире — в осях лежащего тела.
            shape.body_offset += Vec3::new(fall.sin(), fall.cos(), 0.0) * bounce;
        }

        // На воде покачивается на волне.
        if around.in_water && alive {
            shape.body_offset.y += 0.03 * (time * 1.7).sin();
            shape.body_rotation.z += 0.05 * (time * 1.1).sin();
        }

        self.shape = shape;
    }
}

/// Угол в `[−π, π]`.
pub fn wrap_angle(angle: f32) -> f32 {
    (angle + PI).rem_euclid(TAU) - PI
}

/// Фаза задних ног на бегу: толкаются парой, правая чуть позже.
pub fn gallop_phase(side: f32) -> f32 {
    FRAC_PI_2 + if side > 0.0 { 0.35 } else { 0.0 }
}

/// Столбцы листа превью анимаций (`sheet`).
#[cfg(test)]
pub const SHEET_COLUMNS: [&str; 7] = ["покой", "шаг", "бег", "моргание", "удар", "действие", "прыжок"];

/// Позы моба для листа превью — по столбцу `SHEET_COLUMNS`: моб в начале координат, лицом
/// по `yaw` = 0, игрок спереди.
#[cfg(test)]
pub fn sheet(kind: crate::simulation::mobs::MobKind, baby: bool) -> Vec<(MobView, Shape)> {
    const DT: f32 = 1.0 / 60.0;
    let speed = kind.def().speed;
    let mut base = crate::simulation::mobs::Mob::new(kind, Vec3::ZERO).view();
    base.id = 7;
    base.yaw = 0.0;
    base.baby = baby;
    let around = Around {
        player: Some(Vec3::new(0.0, 1.6, -3.0)),
        distance: 5.0,
        ..Around::default()
    };
    // Прогон: `seconds` секунд со скоростью `speed` (и подъёмом `rise`), часы с `clock`.
    let advance = |mob: &mut MobView,
                   animator: &mut MobAnimator,
                   clock: &mut f32,
                   seconds: f32,
                   speed: f32,
                   rise: f32| {
        for _ in 0..(seconds / DT) as usize {
            mob.position += Vec3::new(0.0, rise, -speed) * DT;
            mob.walk_phase += speed * 4.0 * DT;
            *clock += DT;
            let around = Around {
                time: *clock,
                ..around
            };
            animator.update(mob, &around, DT);
        }
    };
    // Шагающего снимаем, когда ноги разведены шире всего.
    let widest = |mob: &mut MobView, animator: &mut MobAnimator, clock: &mut f32, speed: f32| {
        for _ in 0..120 {
            if mob.walk_phase.sin() > 0.95 {
                break;
            }
            advance(mob, animator, clock, DT, speed, 0.0);
        }
    };
    (0..SHEET_COLUMNS.len())
        .map(|column| {
            let mut mob = base;
            let mut animator = MobAnimator::new(&mob);
            animator.next_action = f32::INFINITY;
            animator.next_blink = f32::INFINITY;
            let mut clock = 3.0;
            match column {
                0 => advance(&mut mob, &mut animator, &mut clock, 2.0, 0.0, 0.0),
                1 => {
                    advance(&mut mob, &mut animator, &mut clock, 1.5, speed, 0.0);
                    widest(&mut mob, &mut animator, &mut clock, speed);
                }
                2 => {
                    advance(&mut mob, &mut animator, &mut clock, 2.0, speed * 2.0, 0.0);
                    widest(&mut mob, &mut animator, &mut clock, speed * 2.0);
                }
                3 => {
                    advance(&mut mob, &mut animator, &mut clock, 1.0, 0.0, 0.0);
                    animator.blink = 0.0;
                    advance(&mut mob, &mut animator, &mut clock, BLINK_TIME * 0.5, 0.0, 0.0);
                }
                4 => {
                    advance(&mut mob, &mut animator, &mut clock, 1.0, 0.0, 0.0);
                    mob.hurt = 0.5;
                    advance(&mut mob, &mut animator, &mut clock, 0.12, 0.0, 0.0);
                }
                5 => {
                    advance(&mut mob, &mut animator, &mut clock, 1.5, 0.0, 0.0);
                    let actions = model(kind).actions;
                    if let Some(&action) = actions.last() {
                        animator.action = Some((action, action.duration() * 0.3));
                        animator.next_action = 0.0;
                    }
                    advance(&mut mob, &mut animator, &mut clock, 0.6, 0.0, 0.0);
                }
                _ => {
                    advance(&mut mob, &mut animator, &mut clock, 0.6, speed, 0.0);
                    advance(&mut mob, &mut animator, &mut clock, 0.3, speed, 5.0);
                }
            }
            let shape = animator.shape();
            mob.position = Vec3::ZERO;
            (mob, shape)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simulation::mobs::{Mob, MobAction, MobKind};

    /// Пружина приходит к цели, перехлёст не больше заданного затуханием.
    #[test]
    fn spring_settles_with_bounded_overshoot() {
        let mut spring = Spring::default();
        let mut peak = 0.0f32;
        for _ in 0..300 {
            spring.step(1.0, 2.0, 0.7, 1.0 / 60.0);
            peak = peak.max(spring.value);
        }
        assert!((spring.value - 1.0).abs() < 1e-3);
        assert!(peak < 1.1, "перехлёст {peak}");

        let mut critical = Spring::default();
        for _ in 0..300 {
            critical.step(1.0, 2.0, 1.0, 1.0 / 60.0);
            assert!(critical.value <= 1.0 + 1e-4);
        }
    }

    /// Крупный шаг (кадр 0.1 с) и даже свёрнутое окно (10 с) не раскачивают жёсткую пружину.
    #[test]
    fn spring_is_stable_with_large_steps() {
        let mut spring = Spring::default();
        for _ in 0..100 {
            spring.step(1.0, 8.0, 0.5, 0.1);
            assert!(spring.value.abs() < 2.0);
        }
        assert!((spring.value - 1.0).abs() < 1e-2);
        spring.step(-1.0, 8.0, 0.5, 10.0);
        assert!(spring.value.abs() < 2.0);
    }

    const DT: f32 = 1.0 / 60.0;

    fn near() -> Around {
        Around {
            distance: 5.0,
            ..Around::default()
        }
    }

    /// Прогон: `frames` кадров, на каждом моб сдвигается на `speed` блоков в секунду.
    fn run(mob: &mut Mob, animator: &mut MobAnimator, start: usize, frames: usize, speed: f32) {
        for frame in start..start + frames {
            mob.position.x += speed * DT;
            mob.walk_phase += speed * 4.0 * DT;
            let around = Around {
                time: frame as f32 * DT,
                ..near()
            };
            animator.update(&mob.view(), &around, DT);
        }
    }

    /// Стоящий моб — ноги в покое; на ходу шагает; остановившийся опускает ноги пружиной.
    #[test]
    fn legs_rest_when_standing_and_settle_after_stopping() {
        let mut mob = Mob::new(MobKind::Pig, Vec3::new(0.0, 70.0, 0.0));
        let mut animator = MobAnimator::new(&mob.view());
        run(&mut mob, &mut animator, 0, 60, 0.0);
        assert_eq!(animator.shape().stride, 0.0);
        run(&mut mob, &mut animator, 60, 120, 2.0);
        assert!(animator.shape().stride > 0.5);
        run(&mut mob, &mut animator, 180, 120, 0.0);
        assert!(animator.shape().stride < 0.02);
    }

    /// На бегу размах шире, задние ноги переходят в галоп, тело наклоняется вперёд.
    #[test]
    fn running_gallops_and_leans_forward() {
        let mut mob = Mob::new(MobKind::Deer, Vec3::new(0.0, 70.0, 0.0));
        let mut animator = MobAnimator::new(&mob.view());
        run(&mut mob, &mut animator, 0, 120, 2.6);
        let walk = animator.shape();
        run(&mut mob, &mut animator, 120, 180, 5.2);
        let gallop = animator.shape();
        assert!(gallop.stride > walk.stride + 0.1);
        assert!(gallop.gallop > 0.8 && walk.gallop < 0.1);
        assert!(gallop.body_rotation.x < walk.body_rotation.x - 0.05);
    }

    /// Моргание случается раз в несколько секунд и длится доли секунды.
    #[test]
    fn blinks_are_short_and_happen() {
        let mut mob = Mob::new(MobKind::Cow, Vec3::new(0.0, 70.0, 0.0));
        let mut animator = MobAnimator::new(&mob.view());
        let (mut closed, mut blinks, mut was_closed) = (0, 0, false);
        for frame in 0..600 {
            run(&mut mob, &mut animator, frame, 1, 0.0);
            let lids = animator.shape().lids;
            assert!((0.0..=1.0).contains(&lids));
            let is_closed = lids > 0.0;
            closed += usize::from(is_closed);
            blinks += usize::from(is_closed && !was_closed);
            was_closed = is_closed;
        }
        // За 10 с — от 1 до 5 морганий, каждое не дольше `BLINK_TIME`.
        assert!((1..=5).contains(&blinks), "морганий {blinks}");
        assert!(closed <= blinks * ((BLINK_TIME / DT) as usize + 1));
    }

    /// У разных мобов разные фазы: стадо не дышит и не моргает хором.
    #[test]
    fn mobs_have_their_own_phases() {
        let shapes: Vec<Shape> = (0..4)
            .map(|id| {
                let mut mob = Mob::new(MobKind::Sheep, Vec3::new(0.0, 70.0, 0.0));
                mob.id = id;
                let mut animator = MobAnimator::new(&mob.view());
                run(&mut mob, &mut animator, 0, 300, 0.0);
                animator.shape()
            })
            .collect();
        for pair in shapes.windows(2) {
            assert_ne!(pair[0].body_scale, pair[1].body_scale);
            assert_ne!(pair[0].head_rotation, pair[1].head_rotation);
        }
    }

    /// На месте овца иногда пасётся (голова к траве), на ходу — никогда; зомби не пасётся.
    #[test]
    fn grazing_happens_only_when_standing() {
        let lowest_head = |kind: MobKind, speed: f32| {
            let mut mob = Mob::new(kind, Vec3::new(0.0, 70.0, 0.0));
            let mut animator = MobAnimator::new(&mob.view());
            let mut lowest = 0.0f32;
            for frame in 0..1800 {
                run(&mut mob, &mut animator, frame, 1, speed);
                lowest = lowest.min(animator.shape().head_rotation.x);
            }
            lowest
        };
        assert!(lowest_head(MobKind::Sheep, 0.0) < -0.5);
        assert!(lowest_head(MobKind::Sheep, 2.0) > -0.3);
        assert!(lowest_head(MobKind::Zombie, 0.0) > -0.3);
    }

    /// Зомби поворачивает голову к игроку сбоку, мирный далёкого игрока не замечает.
    #[test]
    fn zombie_looks_at_nearby_player() {
        let look = |kind: MobKind, player: Vec3| {
            let mut mob = Mob::new(kind, Vec3::new(0.0, 70.0, 0.0));
            mob.yaw = 0.0;
            let mut animator = MobAnimator::new(&mob.view());
            for frame in 0..300 {
                let around = Around {
                    time: frame as f32 * DT,
                    player: Some(player),
                    ..near()
                };
                animator.update(&mob.view(), &around, DT);
            }
            animator.shape().head_rotation.y
        };
        // Игрок справа (+X): поворот головы по `yaw` положительный.
        assert!(look(MobKind::Zombie, Vec3::new(5.0, 71.6, -1.0)) > 0.8);
        assert!(look(MobKind::Sheep, Vec3::new(30.0, 71.6, 0.0)).abs() < 0.5);
    }

    /// Удар спереди запрокидывает тело назад.
    #[test]
    fn hit_from_the_front_recoils_backward() {
        let mut mob = Mob::new(MobKind::Pig, Vec3::new(0.0, 70.0, 0.0));
        mob.yaw = 0.0;
        let mut animator = MobAnimator::new(&mob.view());
        let around = Around {
            player: Some(Vec3::new(0.0, 71.6, -2.0)),
            ..near()
        };
        animator.update(&mob.view(), &around, DT);
        mob.hurt = 0.5;
        let mut peak = 0.0f32;
        for _ in 0..30 {
            animator.update(&mob.view(), &around, DT);
            peak = peak.max(animator.shape().body_rotation.x);
        }
        assert!(peak > 0.1, "наклон назад {peak}");
    }

    /// Удар с сервера пришёл справа — тело кренится влево, хотя ближайший игрок спереди.
    #[test]
    fn hit_direction_from_server_wins() {
        let mut mob = Mob::new(MobKind::Pig, Vec3::new(0.0, 70.0, 0.0));
        mob.yaw = 0.0;
        let mut animator = MobAnimator::new(&mob.view());
        let around = Around {
            player: Some(Vec3::new(0.0, 71.6, -2.0)),
            ..near()
        };
        animator.update(&mob.view(), &around, DT);
        mob.hurt = 0.5;
        let mut view = mob.view();
        view.hit_from = glam::Vec2::X;
        let mut peak = 0.0f32;
        for _ in 0..30 {
            animator.update(&view, &around, DT);
            peak = peak.max(animator.shape().body_rotation.z);
        }
        // Толчок влево (−X): верх тела уходит влево — поворот по Z больше нуля.
        assert!(peak > 0.1, "крен {peak}");
    }

    /// Ударивший зомби вскидывает руки и бьёт; панике — голова вверх.
    #[test]
    fn zombie_strikes_and_animals_panic_with_head_up() {
        let mut mob = Mob::new(MobKind::Zombie, Vec3::new(0.0, 70.0, 0.0));
        let mut view = mob.view();
        let mut animator = MobAnimator::new(&view);
        animator.update(&view, &near(), DT);
        view.action = MobAction::Attack;
        let (mut up, mut down) = (0.0f32, 0.0f32);
        for _ in 0..30 {
            animator.update(&view, &near(), DT);
            up = up.max(animator.shape().arm_strike);
            down = down.min(animator.shape().arm_strike);
        }
        assert!(up > 0.3 && down < -0.1, "замах {up} {down}");

        mob = Mob::new(MobKind::Sheep, Vec3::new(0.0, 70.0, 0.0));
        view = mob.view();
        view.action = MobAction::Flee;
        let mut animator = MobAnimator::new(&view);
        for _ in 0..120 {
            animator.update(&view, &near(), DT);
        }
        assert!(animator.shape().head_rotation.x > 0.2);
    }

    /// Погибший дрыгает ногами, пока валится, и закрывает глаза.
    #[test]
    fn dying_mob_kicks_and_closes_eyes() {
        let mob = Mob::new(MobKind::Pig, Vec3::new(0.0, 70.0, 0.0));
        let mut view = mob.view();
        let mut animator = MobAnimator::new(&view);
        let mut kicked = 0.0f32;
        for frame in 1..30 {
            view.death = frame as f32 * DT;
            animator.update(&view, &near(), DT);
            kicked = kicked.max(animator.shape().legs[0].abs());
        }
        assert!(kicked > 0.3);
        assert_eq!(animator.shape().lids, 1.0);
    }

    /// Корова после долгого покоя ложится: ноги подгибаются, тело ниже.
    #[test]
    fn cow_lies_down_after_long_rest() {
        let mut mob = Mob::new(MobKind::Cow, Vec3::new(0.0, 70.0, 0.0));
        let mut animator = MobAnimator::new(&mob.view());
        run(&mut mob, &mut animator, 0, 600, 0.0);
        assert_eq!(animator.shape().fold, 0.0);
        run(&mut mob, &mut animator, 600, 1200, 0.0);
        assert!(animator.shape().fold > 0.9);
        assert!(animator.shape().body_offset.y < -0.4);
    }

    /// Далёкий моб без анимации, средний — только шагает.
    #[test]
    fn far_mobs_animate_less() {
        let shape_at = |distance: f32| {
            let mut mob = Mob::new(MobKind::Pig, Vec3::new(0.0, 70.0, 0.0));
            let mut animator = MobAnimator::new(&mob.view());
            for frame in 0..120 {
                mob.position.x += 2.0 * DT;
                mob.walk_phase += 8.0 * DT;
                let around = Around {
                    time: frame as f32 * DT,
                    distance,
                    ..Around::default()
                };
                animator.update(&mob.view(), &around, DT);
            }
            animator.shape()
        };
        let middle = shape_at(40.0);
        assert!(middle.stride > 0.5);
        assert_eq!(middle.body_scale, 1.0);
        assert_eq!(middle.body_offset, Vec3::ZERO);
        assert_eq!(shape_at(100.0).stride, 0.0);
    }
}
