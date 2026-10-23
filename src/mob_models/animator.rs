//! Состояние анимации моба у клиента: по интерполированному снимку каждый кадр выводит
//! скорость, время на месте, и ведёт пружины — из них складывается поза (`Shape`).

use glam::Vec3;

use super::{Shape, idle_head};
use crate::net::protocol::MobView;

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
        let omega = std::f32::consts::TAU * frequency;
        let mut left = dt.clamp(0.0, MAX_DT);
        while left > 0.0 {
            let h = left.min(SUBSTEP);
            let force = omega * omega * (target - self.value) - 2.0 * damping * omega * self.velocity;
            self.velocity += force * h;
            self.value += self.velocity * h;
            left -= h;
        }
    }
}

/// Сглаживание скорости по снимкам (интерполяция между ними кусочно-линейная), секунды.
const VELOCITY_SMOOTHING: f32 = 0.15;

/// Анимация одного моба. Живёт у клиента, пока моб в снимках.
#[derive(Clone, Debug)]
pub struct MobAnimator {
    /// Позиция и фаза шага в прошлом кадре.
    position: Vec3,
    walk_phase: f32,
    /// Сглаженная скорость, блоки в секунду.
    velocity: Vec3,
    /// Сколько секунд моб не идёт.
    still: f32,
    /// Амплитуда шага ног: растёт со скоростью, на остановке ноги доходят до покоя.
    stride: Spring,
    /// Голова: наклон и поворот относительно тела.
    head_pitch: Spring,
    head_yaw: Spring,
    /// Поза этого кадра.
    shape: Shape,
}

impl MobAnimator {
    pub fn new(mob: &MobView) -> Self {
        Self {
            position: mob.position,
            walk_phase: mob.walk_phase,
            velocity: Vec3::ZERO,
            still: 0.0,
            stride: Spring::default(),
            head_pitch: Spring::default(),
            head_yaw: Spring::default(),
            shape: Shape {
                walk_phase: mob.walk_phase,
                ..Shape::default()
            },
        }
    }

    /// Фаза шага в прошлом кадре — для следов под ногами.
    pub fn last_walk_phase(&self) -> f32 {
        self.walk_phase
    }

    /// Шаг анимации по новому снимку `mob`; `time` — часы клиента, секунды.
    pub fn update(&mut self, mob: &MobView, time: f32, dt: f32) {
        if dt > 0.0 {
            let raw = (mob.position - self.position) / dt;
            let blend = 1.0 - (-dt / VELOCITY_SMOOTHING).exp();
            self.velocity = self.velocity.lerp(raw, blend);
        }
        let walking = (mob.walk_phase - self.walk_phase).abs() > 1e-3;
        self.still = if walking { 0.0 } else { self.still + dt };
        self.position = mob.position;
        self.walk_phase = mob.walk_phase;

        let speed = self.velocity.with_y(0.0).length();
        let relative = speed / mob.kind.def().speed;
        let stride = if walking || relative > 0.2 {
            STRIDE * relative.clamp(0.3, 1.0)
        } else {
            0.0
        };
        self.stride.step(stride, 3.0, 0.9, dt);

        let (pitch, yaw) = idle_head(mob.kind, mob.id, time, self.still);
        self.head_pitch.step(pitch, 2.0, 0.7, dt);
        self.head_yaw.step(yaw, 1.5, 0.7, dt);

        self.shape = Shape {
            walk_phase: mob.walk_phase,
            stride: self.stride.value.max(0.0),
            head_pitch: self.head_pitch.value,
            head_yaw: self.head_yaw.value,
            arm_raise: 0.0,
        };
    }

    pub fn shape(&self) -> Shape {
        self.shape
    }
}

/// Размах шага ног на обычной скорости, радианы.
pub const STRIDE: f32 = 0.7;

#[cfg(test)]
mod tests {
    use super::*;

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

    /// Остановившийся моб опускает ноги в покой пружиной, а не замирает в шаге.
    #[test]
    fn legs_settle_after_stopping() {
        let mut mob = crate::simulation::mobs::Mob::new(
            crate::simulation::mobs::MobKind::Pig,
            Vec3::new(0.0, 70.0, 0.0),
        );
        let mut animator = MobAnimator::new(&mob.view());
        let dt = 1.0 / 60.0;
        for frame in 0..120 {
            mob.position.x += 2.0 * dt;
            mob.walk_phase += 8.0 * dt;
            animator.update(&mob.view(), frame as f32 * dt, dt);
        }
        assert!(animator.shape().stride > 0.5);
        for frame in 120..240 {
            animator.update(&mob.view(), frame as f32 * dt, dt);
        }
        assert!(animator.shape().stride < 0.02);
    }
}
