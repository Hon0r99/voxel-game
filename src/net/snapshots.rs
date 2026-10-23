//! Сущности на клиенте: снимки сервера приходят 20 раз в секунду, а кадры чаще — между
//! двумя последними снимками положение интерполируется с небольшой задержкой.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use glam::Vec3;

use super::protocol::{EntitySnapshot, FallingView, ItemView, MobView, PlayerView};

/// Насколько клиент показывает прошлое: два интервала снимков — даже при опоздавшем
/// снимке есть, между чем интерполировать.
const DELAY: Duration = Duration::from_millis(100);
const KEEP: usize = 8;

#[derive(Default)]
pub struct Snapshots {
    buffer: VecDeque<(Instant, EntitySnapshot)>,
}

/// Сущности на момент кадра.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sampled {
    pub mobs: Vec<MobView>,
    pub items: Vec<ItemView>,
    pub players: Vec<PlayerView>,
    /// По последнему снимку, с продолжением падения (`FallingView`).
    pub falling: Vec<FallingView>,
}

impl Snapshots {
    pub fn push(&mut self, snapshot: EntitySnapshot) {
        self.push_at(Instant::now(), snapshot);
    }

    fn push_at(&mut self, at: Instant, snapshot: EntitySnapshot) {
        self.buffer.push_back((at, snapshot));
        while self.buffer.len() > KEEP {
            self.buffer.pop_front();
        }
    }

    pub fn sample(&self) -> Sampled {
        self.sample_at(Instant::now())
    }

    fn sample_at(&self, now: Instant) -> Sampled {
        let Some((last_at, last)) = self.buffer.back() else {
            return Sampled::default();
        };
        let time = now.checked_sub(DELAY).unwrap_or(now);
        // Пара снимков вокруг `time`; раньше первого — первый, позже последнего — последний
        // (без экстраполяции: лучше остановиться, чем улететь).
        let pair = self
            .buffer
            .iter()
            .zip(self.buffer.iter().skip(1))
            .find(|((_, _), (next_at, _))| *next_at >= time);
        let (from, to, t) = match pair {
            Some(((from_at, from), (to_at, to))) => {
                let span = (*to_at - *from_at).as_secs_f32();
                let t = if span > 0.0 {
                    ((time.max(*from_at) - *from_at).as_secs_f32() / span).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                (from, to, t)
            }
            None => (last, last, 1.0),
        };
        Sampled {
            mobs: to
                .mobs
                .iter()
                .map(|mob| match from.mobs.iter().find(|old| old.id == mob.id) {
                    Some(old) => MobView {
                        position: old.position.lerp(mob.position, t),
                        yaw: lerp_angle(old.yaw, mob.yaw, t),
                        walk_phase: old.walk_phase + (mob.walk_phase - old.walk_phase) * t,
                        death: old.death + (mob.death - old.death) * t,
                        ..*mob
                    },
                    None => *mob,
                })
                .collect(),
            items: to
                .items
                .iter()
                .map(
                    |item| match from.items.iter().find(|old| old.id == item.id) {
                        Some(old) => ItemView {
                            position: old.position.lerp(item.position, t),
                            ..*item
                        },
                        None => *item,
                    },
                )
                .collect(),
            players: to
                .players
                .iter()
                .map(
                    |player| match from.players.iter().find(|old| old.id == player.id) {
                        Some(old) => PlayerView {
                            position: lerp(old.position, player.position, t),
                            yaw: lerp_angle(old.yaw, player.yaw, t),
                            pitch: old.pitch + (player.pitch - old.pitch) * t,
                            walk_phase: old.walk_phase + (player.walk_phase - old.walk_phase) * t,
                            ..*player
                        },
                        None => *player,
                    },
                )
                .collect(),
            falling: extrapolate_falling(&last.falling, now.saturating_duration_since(*last_at)),
        }
    }
}

/// Падение с момента снимка: по скорости и ускорению свободного падения, не дольше двух
/// интервалов снимков (дальше — ждать следующего).
fn extrapolate_falling(falling: &[FallingView], since: Duration) -> Vec<FallingView> {
    const GRAVITY: f32 = 20.0;
    let t = since.as_secs_f32().min(DELAY.as_secs_f32());
    falling
        .iter()
        .map(|view| FallingView {
            position: view.position + Vec3::Y * (view.velocity * t - 0.5 * GRAVITY * t * t),
            velocity: view.velocity - GRAVITY * t,
            ..*view
        })
        .collect()
}

fn lerp(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    // Телепорт не размазывается по всему пути.
    if a.distance(b) > 8.0 { b } else { a.lerp(b, t) }
}

/// Угол по кратчайшей дуге.
fn lerp_angle(a: f32, b: f32, t: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    let delta = (b - a + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI;
    a + delta * t
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simulation::mobs::MobKind;

    fn snapshot(tick: u64, x: f32) -> EntitySnapshot {
        EntitySnapshot {
            tick,
            mobs: vec![MobView {
                id: 1,
                kind: MobKind::Pig,
                position: Vec3::new(x, 0.0, 0.0),
                yaw: 3.1,
                hurt: 0.0,
                walk_phase: 0.0,
                death: 0.0,
                baby: false,
                love: false,
                action: Default::default(),
                hit_from: glam::Vec2::ZERO,
            }],
            items: Vec::new(),
            players: Vec::new(),
            falling: Vec::new(),
        }
    }

    #[test]
    fn positions_are_interpolated_between_snapshots() {
        let start = Instant::now();
        let mut snapshots = Snapshots::default();
        assert!(snapshots.sample_at(start).mobs.is_empty());
        snapshots.push_at(start, snapshot(1, 0.0));
        snapshots.push_at(start + Duration::from_millis(50), snapshot(2, 1.0));

        // Задержка 100 мс: через 125 мс после первого снимка — середина между ними.
        let middle = snapshots.sample_at(start + Duration::from_millis(125));
        assert!((middle.mobs[0].position.x - 0.5).abs() < 1e-3);
        // Позже последнего снимка — стоит на нём.
        let late = snapshots.sample_at(start + Duration::from_secs(1));
        assert_eq!(late.mobs[0].position.x, 1.0);
        // Раньше первого — на первом.
        let early = snapshots.sample_at(start + Duration::from_millis(60));
        assert_eq!(early.mobs[0].position.x, 0.0);
    }

    #[test]
    fn angles_take_the_short_way() {
        let half = lerp_angle(3.0, -3.0, 0.5);
        assert!(half.abs() > 3.0, "{half}");
    }
}
