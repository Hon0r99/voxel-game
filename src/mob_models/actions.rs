//! Действия моба на месте: короткие позы, которые аниматор выбирает по таймеру и `id`
//! (`MobModel::actions`). Каждое — функция времени от начала действия; вход и выход плавные.

use glam::Vec3;

/// Добавка действия к позе (до умножения на вес).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Gesture {
    /// Голова: наклон (вверх — больше нуля), поворот по `yaw`, крен.
    pub head: Vec3,
    /// Тело: наклон, —, крен.
    pub body: Vec3,
    pub body_offset: Vec3,
    /// Насколько приподнята каждая нога (передние левая, правая, задние левая, правая).
    pub legs: [f32; 4],
    /// Уши вперёд (больше нуля) и взмах ушей.
    pub ear_pitch: f32,
    pub ear_flap: f32,
    pub wings: f32,
}

impl Gesture {
    pub fn scaled(self, weight: f32) -> Self {
        Self {
            head: self.head * weight,
            body: self.body * weight,
            body_offset: self.body_offset * weight,
            legs: self.legs.map(|leg| leg * weight),
            ear_pitch: self.ear_pitch * weight,
            ear_flap: self.ear_flap * weight,
            wings: self.wings * weight,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Пасётся: голова к траве, жуёт.
    Graze,
    /// Роется рылом: голова ниже и ходит из стороны в сторону.
    Root,
    /// Встряхивается всем телом, уши хлопают.
    Shake,
    /// Переминается: ноги по очереди приподнимаются.
    Shift,
    /// Настораживается: голова вскинута, быстрый взгляд в сторону, уши вперёд.
    Alert,
    /// Трясёт головой.
    HeadShake,
    /// Бодается в воздух: голова вниз, рывок вперёд.
    Butt,
    /// Клюёт землю.
    Peck,
    /// Отряхивается: крен туда-сюда, крылья в стороны.
    Preen,
    /// Голова свешивается набок.
    HeadTilt,
}

/// Подъём к единице на `[start, end]` (гладкая ступенька).
fn smoothstep(start: f32, end: f32, x: f32) -> f32 {
    let t = ((x - start) / (end - start)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Горбик: 0 вне `[start, end]`, 1 в середине.
pub fn bump(x: f32, start: f32, end: f32) -> f32 {
    if x <= start || x >= end {
        return 0.0;
    }
    (std::f32::consts::PI * (x - start) / (end - start)).sin()
}

impl Action {
    /// Сколько секунд длится.
    pub fn duration(self) -> f32 {
        match self {
            Self::Graze => 3.0,
            Self::Root => 2.5,
            Self::Shake => 0.9,
            Self::Shift => 1.6,
            Self::Alert => 2.6,
            Self::HeadShake => 1.0,
            Self::Butt => 1.4,
            Self::Peck => 1.6,
            Self::Preen => 0.9,
            Self::HeadTilt => 3.0,
        }
    }

    /// Вес в момент `t`: плавный вход и выход.
    pub fn envelope(self, t: f32) -> f32 {
        let duration = self.duration();
        let edge = (duration * 0.2).min(0.3);
        smoothstep(0.0, edge, t) * (1.0 - smoothstep(duration - edge, duration, t))
    }

    /// Поза действия через `t` секунд после начала, полным весом.
    pub fn gesture(self, t: f32) -> Gesture {
        let mut gesture = Gesture::default();
        match self {
            Self::Graze => gesture.head.x = -0.85 + 0.05 * (t * 11.0).sin(),
            Self::Root => {
                gesture.head.x = -0.45 + 0.12 * (t * 9.0).sin();
                gesture.head.y = 0.12 * (t * 4.0).sin();
            }
            Self::Shake => {
                let wave = (t * 24.0).sin();
                gesture.body.z = 0.2 * wave;
                gesture.head.z = 0.3 * (t * 24.0 - 0.6).sin();
                gesture.ear_flap = 0.6 * (t * 24.0 - 1.0).sin();
            }
            Self::Shift => {
                for (index, leg) in gesture.legs.iter_mut().enumerate() {
                    let start = index as f32 * 0.35;
                    *leg = 0.3 * bump(t, start, start + 0.4);
                }
            }
            Self::Alert => {
                gesture.head.x = 0.4;
                gesture.head.y = 0.45 * smoothstep(0.2, 0.45, t) * (1.0 - smoothstep(1.5, 1.9, t));
                gesture.body.x = 0.05;
                gesture.ear_pitch = 0.5;
            }
            Self::HeadShake => {
                gesture.head.y = 0.35 * (t * 22.0).sin();
                gesture.head.z = 0.1 * (t * 22.0).sin();
            }
            Self::Butt => {
                let thrust = bump(t, 0.5, 0.8);
                gesture.head.x = -0.55 * smoothstep(0.0, 0.35, t);
                gesture.body_offset.z = -0.18 * thrust;
                gesture.body.x = -0.1 * thrust;
            }
            Self::Peck => gesture.head.x = -0.9 * (t * 8.0).sin().max(0.0).powi(2),
            Self::Preen => {
                let wave = (t * 28.0).sin();
                gesture.body.z = 0.25 * wave;
                gesture.head.z = 0.2 * (t * 28.0 + 1.0).sin();
                gesture.wings = 0.5 * wave.abs();
            }
            Self::HeadTilt => {
                gesture.head.z = 0.4;
                gesture.head.x = -0.15;
            }
        }
        gesture
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Action; 10] = [
        Action::Graze,
        Action::Root,
        Action::Shake,
        Action::Shift,
        Action::Alert,
        Action::HeadShake,
        Action::Butt,
        Action::Peck,
        Action::Preen,
        Action::HeadTilt,
    ];

    /// Вес действия в [0, 1], ноль на краях — действие входит и выходит без рывка.
    #[test]
    fn actions_fade_in_and_out() {
        for action in ALL {
            let duration = action.duration();
            assert_eq!(action.envelope(0.0), 0.0, "{action:?}");
            assert_eq!(action.envelope(duration), 0.0, "{action:?}");
            assert_eq!(action.envelope(duration * 0.5), 1.0, "{action:?}");
            for step in 0..=100 {
                let weight = action.envelope(duration * step as f32 / 100.0);
                assert!((0.0..=1.0).contains(&weight), "{action:?}");
            }
        }
    }
}
