//! Редкие явления: раз в десятки игровых суток и только при своём условии — туман в низинах
//! на рассвете после ночного дождя, большое северное сияние (видно во всех биомах), ночь
//! светлячков (гуще всего у болот и рек), падение метеорита. Без уведомлений: пропустил —
//! ничего не потерял. Решает сервер (часть `Weather`, уходит клиентам вместе с погодой);
//! клиент только рисует силу явления (`Phenomena::strength`), метеорит — событием.

use glam::{IVec3, Vec2};

use crate::{
    simulation::time::DAY_LENGTH,
    world::{World, block::BlockId, chunk::ChunkPos, noise::SplitMix64},
};

/// Вид явления.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Phenomenon {
    /// Туман в низинах на рассвете после дождя.
    Mist,
    /// Большое северное сияние: ярче обычного и во всех биомах.
    Aurora,
    /// Ночь светлячков.
    Fireflies,
    /// Метеорит: в `start` падает недалеко от игрока и оставляет кратер с рудой.
    Meteor,
}

impl Phenomenon {
    pub const ALL: [Phenomenon; 4] = [
        Phenomenon::Mist,
        Phenomenon::Aurora,
        Phenomenon::Fireflies,
        Phenomenon::Meteor,
    ];

    /// Имя для команды дев-режима.
    pub fn key(self) -> &'static str {
        match self {
            Phenomenon::Mist => "mist",
            Phenomenon::Aurora => "aurora",
            Phenomenon::Fireflies => "fireflies",
            Phenomenon::Meteor => "meteor",
        }
    }

    /// За сколько секунд явление набирает силу и угасает.
    fn fade(self) -> f64 {
        match self {
            Phenomenon::Mist => 120.0,
            _ => 60.0,
        }
    }
}

/// Явление с окном времени (секунды часов мира).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Occurrence {
    pub kind: Phenomenon,
    pub start: f64,
    pub end: f64,
}

/// Шанс явления на ночь (сияние, светлячки, метеорит) и на рассвет после дождя (туман).
const AURORA_CHANCE: f32 = 1.0 / 24.0;
const FIREFLIES_CHANCE: f32 = 1.0 / 16.0;
const METEOR_CHANCE: f32 = 1.0 / 30.0;
const MIST_CHANCE: f32 = 0.4;
/// Туман бывает, если дождь шёл не раньше чем столько секунд назад и сейчас сухо.
const MIST_AFTER_RAIN: f64 = DAY_LENGTH * 0.5;
/// Дождь сильнее этого считается дождём.
const RAIN_THRESHOLD: f32 = 0.3;
/// Ночные явления — от этой доли суток до утра следующих суток.
const NIGHT_START: f64 = 0.52;
const NIGHT_END: f64 = 1.02;
/// Метеорит падает в случайный момент между этими долями суток.
const METEOR_WINDOW: (f64, f64) = (0.58, 0.92);
/// Метеорит, не упавший вовремя (сервер стоял, игрок спал), отменяется.
const METEOR_STALE: f64 = 60.0;
/// Туман на рассвете: от этой доли суток до этой доли следующих.
const MIST_START: f64 = 0.97;
const MIST_END: f64 = 1.12;
/// Сколько длится явление, вызванное командой.
const ORDERED_DURATION: f64 = DAY_LENGTH * 0.25;
/// Сколько летит метеорит от появления в небе до удара, секунды.
pub const METEOR_FALL_SECONDS: f32 = 2.5;
/// Расстояние от игрока до места падения: дальше полосы, где игроки меняют мир, но в
/// загруженных на сервере столбцах.
pub const METEOR_DISTANCE: (f32, f32) = (64.0, 104.0);

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Phenomena {
    /// Идущие и назначенные явления.
    pub active: Vec<Occurrence>,
    /// Сутки, для ночи и рассвета которых шанс уже брошен.
    night_rolled: i64,
    dawn_rolled: i64,
    /// Когда в последний раз шёл дождь (секунды часов мира).
    last_rain: f64,
    rng: SplitMix64,
}

impl Default for Phenomena {
    fn default() -> Self {
        Self::new(0)
    }
}

impl Phenomena {
    pub fn new(seed: u64) -> Self {
        Self {
            active: Vec::new(),
            night_rolled: i64::MIN,
            dawn_rolled: i64::MIN,
            last_rain: -DAY_LENGTH,
            rng: SplitMix64(seed ^ 0x7068_656e_6f6d),
        }
    }

    /// Продвигает явления к времени `seconds` при силе дождя `rain`. Возвращает смещение
    /// (x, z) от игрока, если пора падать метеориту.
    pub fn update(&mut self, seconds: f64, rain: f32) -> Option<Vec2> {
        let day = (seconds / DAY_LENGTH).floor();
        let time_of_day = seconds / DAY_LENGTH - day;
        let day_index = day as i64;
        if rain > RAIN_THRESHOLD {
            self.last_rain = seconds;
        }
        self.active.retain(|occurrence| {
            let stale =
                occurrence.kind == Phenomenon::Meteor && seconds - occurrence.start > METEOR_STALE;
            occurrence.end > seconds && !stale
        });

        if time_of_day >= 0.5 && self.night_rolled != day_index {
            self.night_rolled = day_index;
            self.roll_night(day);
        }
        // Рассвет суток `day`: конец их ночи. После сна часы перепрыгивают сразу в утро —
        // тогда это рассвет вчерашних суток.
        let dawn = if time_of_day >= MIST_START - 0.07 {
            Some(day)
        } else if time_of_day < MIST_END - 1.0 {
            Some(day - 1.0)
        } else {
            None
        };
        if let Some(dawn) = dawn
            && self.dawn_rolled < dawn as i64
        {
            self.dawn_rolled = dawn as i64;
            let wet = seconds - self.last_rain < MIST_AFTER_RAIN;
            if wet && rain < 0.1 && self.unit() < MIST_CHANCE {
                self.active.push(Occurrence {
                    kind: Phenomenon::Mist,
                    start: (dawn + MIST_START) * DAY_LENGTH,
                    end: (dawn + MIST_END) * DAY_LENGTH,
                });
            }
        }

        let index = self.active.iter().position(|occurrence| {
            occurrence.kind == Phenomenon::Meteor && occurrence.start <= seconds
        })?;
        self.active.remove(index);
        let angle = self.unit() * std::f32::consts::TAU;
        let (near, far) = METEOR_DISTANCE;
        let distance = near + (far - near) * self.unit();
        Some(Vec2::from_angle(angle) * distance)
    }

    /// Бросает шансы ночных явлений суток `day`.
    fn roll_night(&mut self, day: f64) {
        let start = (day + NIGHT_START) * DAY_LENGTH;
        let end = (day + NIGHT_END) * DAY_LENGTH;
        for (kind, chance) in [
            (Phenomenon::Aurora, AURORA_CHANCE),
            (Phenomenon::Fireflies, FIREFLIES_CHANCE),
        ] {
            if self.unit() < chance {
                self.active.push(Occurrence { kind, start, end });
            }
        }
        if self.unit() < METEOR_CHANCE {
            let (from, to) = METEOR_WINDOW;
            let fall = (day + from + (to - from) * self.unit() as f64) * DAY_LENGTH;
            self.active.push(Occurrence {
                kind: Phenomenon::Meteor,
                start: fall,
                end: fall + METEOR_STALE + 1.0,
            });
        }
    }

    /// Явление сейчас (команда дев-режима): метеорит — в следующем тике.
    pub fn order(&mut self, kind: Phenomenon, seconds: f64) {
        self.active.retain(|occurrence| occurrence.kind != kind);
        let end = match kind {
            Phenomenon::Meteor => seconds + METEOR_STALE,
            _ => seconds + ORDERED_DURATION,
        };
        self.active.push(Occurrence {
            kind,
            start: seconds - kind.fade(),
            end,
        });
    }

    /// Сила явления в момент `seconds`: 0..1, плавно нарастает и угасает.
    pub fn strength(&self, kind: Phenomenon, seconds: f64) -> f32 {
        self.active
            .iter()
            .filter(|occurrence| occurrence.kind == kind)
            .map(|occurrence| {
                let rise = (seconds - occurrence.start) / kind.fade();
                let fall = (occurrence.end - seconds) / kind.fade();
                rise.min(fall).clamp(0.0, 1.0) as f32
            })
            .fold(0.0, f32::max)
    }

    fn unit(&mut self) -> f32 {
        (self.rng.next() >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Радиус чаши кратера, блоки.
const CRATER_RADIUS: f32 = 4.5;
/// Центр чаши — на столько блоков выше точки удара.
const CRATER_LIFT: i32 = 2;
/// Мобы ближе этого к месту падения получают урон и загораются.
pub const METEOR_MOB_RADIUS: f32 = 6.0;
pub const METEOR_MOB_DAMAGE: f32 = 10.0;

/// Метеорит падает в верхний блок столба `hit`: выбивает чашу, дно спекается в базальт, на
/// дне — ядро из обсидиана с железом, золотом и хотя бы одним алмазом, трава по краю
/// выгорает. В воду и туда, где мир уже менялся (постройки, шахты), падает без кратера —
/// `false`.
pub fn crater(world: &mut World, hit: IVec3, rng: &mut SplitMix64) -> bool {
    let reach = CRATER_RADIUS.ceil() as i32 + 2;
    let corner = |sign: i32| hit + IVec3::new(sign * reach, sign * reach, sign * reach);
    let (low, high) = (
        ChunkPos::split(corner(-1)).0.0,
        ChunkPos::split(corner(1) + IVec3::Y * CRATER_LIFT).0.0,
    );
    for x in low.x..=high.x {
        for y in low.y..=high.y {
            for z in low.z..=high.z {
                if world.is_modified(ChunkPos(IVec3::new(x, y, z))) {
                    return false;
                }
            }
        }
    }
    if world.block(hit).def().liquid.is_some() || world.block(hit) == BlockId::AIR {
        return false;
    }
    let mut unit = || (rng.next() >> 40) as f32 / (1u64 << 24) as f32;
    let center = (hit + IVec3::Y * CRATER_LIFT).as_vec3();
    let r = CRATER_RADIUS.ceil() as i32;
    // Чаша и спёкшееся дно.
    for dy in -r - 1..=r {
        for dz in -r - 1..=r + 1 {
            for dx in -r - 1..=r + 1 {
                let cell = hit + IVec3::new(dx, dy + CRATER_LIFT, dz);
                let block = world.block(cell);
                if block == BlockId::BEDROCK || block.def().liquid.is_some() {
                    continue;
                }
                let distance = cell.as_vec3().distance(center);
                if distance <= CRATER_RADIUS {
                    if block != BlockId::AIR {
                        world.set_block(cell, BlockId::AIR);
                    }
                } else if distance <= CRATER_RADIUS + 1.0
                    && cell.y < center.y as i32
                    && block.def().solid
                    && unit() < 0.7
                {
                    world.set_block(cell, BlockId::BASALT);
                }
            }
        }
    }
    // Ядро на дне: 3×2×3, алмаз в середине.
    let bottom = hit + IVec3::Y * (CRATER_LIFT - r);
    for dy in -1..=0 {
        for dz in -1..=1 {
            for dx in -1..=1 {
                let cell = bottom + IVec3::new(dx, dy, dz);
                if world.block(cell) == BlockId::BEDROCK {
                    continue;
                }
                let roll = unit();
                let block = if (dx, dy, dz) == (0, -1, 0) || roll < 0.06 {
                    BlockId::DIAMOND_ORE
                } else if roll < 0.22 {
                    BlockId::GOLD_ORE
                } else if roll < 0.55 {
                    BlockId::IRON_ORE
                } else {
                    BlockId::OBSIDIAN
                };
                world.set_block(cell, block);
            }
        }
    }
    // Трава по краю выгорает до земли, растения на ней сгорают.
    let rim = r + 3;
    for dz in -rim..=rim {
        for dx in -rim..=rim {
            let flat = ((dx * dx + dz * dz) as f32).sqrt();
            if flat < CRATER_RADIUS - 1.0 || flat > rim as f32 || unit() < 0.3 {
                continue;
            }
            for dy in (-3..=3).rev() {
                let cell = hit + IVec3::new(dx, dy, dz);
                let block = world.block(cell);
                if matches!(block, BlockId::GRASS | BlockId::PODZOL | BlockId::DRY_GRASS) {
                    let above = cell + IVec3::Y;
                    if world.block(above).def().replaceable
                        && world.block(above).def().liquid.is_none()
                    {
                        world.set_block(above, BlockId::AIR);
                    }
                    world.set_block(cell, BlockId::DIRT);
                    break;
                }
                if block.def().solid {
                    break;
                }
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Прогоняет `days` суток с шагом `step` секунд; `rain` — сила дождя по времени.
    fn run(
        phenomena: &mut Phenomena,
        days: f64,
        step: f64,
        rain: impl Fn(f64) -> f32,
        mut seen: impl FnMut(&Phenomena, f64, Option<Vec2>),
    ) {
        let mut seconds = 0.0;
        while seconds < days * DAY_LENGTH {
            let meteor = phenomena.update(seconds, rain(seconds));
            seen(phenomena, seconds, meteor);
            seconds += step;
        }
    }

    #[test]
    fn night_phenomena_are_rare_and_only_at_night() {
        let mut phenomena = Phenomena::new(5);
        let mut nights = [0usize; 3];
        let mut meteors = 0;
        let mut last_night = [-1i64; 3];
        run(
            &mut phenomena,
            600.0,
            5.0,
            |_| 0.0,
            |p, seconds, meteor| {
                let day = (seconds / DAY_LENGTH).floor() as i64;
                for (slot, kind) in [Phenomenon::Aurora, Phenomenon::Fireflies, Phenomenon::Mist]
                    .into_iter()
                    .enumerate()
                {
                    if p.strength(kind, seconds) > 0.0 && last_night[slot] != day {
                        last_night[slot] = day;
                        nights[slot] += 1;
                    }
                }
                if p.strength(Phenomenon::Aurora, seconds) > 0.5 {
                    let time = (seconds / DAY_LENGTH).fract();
                    assert!(!(0.1..0.5).contains(&time), "сияние днём: {time}");
                }
                if let Some(offset) = meteor {
                    meteors += 1;
                    let distance = offset.length();
                    assert!(
                        (METEOR_DISTANCE.0 - 0.01..=METEOR_DISTANCE.1 + 0.01).contains(&distance)
                    );
                }
            },
        );
        // Окно ночи захватывает и утро следующих суток — считаем по суткам с запасом ×2.
        assert!((6..=2 * 60).contains(&nights[0]), "сияний: {}", nights[0]);
        assert!(
            (10..=2 * 80).contains(&nights[1]),
            "светлячков: {}",
            nights[1]
        );
        assert_eq!(nights[2], 0, "без дождя тумана нет");
        assert!((5..=50).contains(&meteors), "метеоритов: {meteors}");
    }

    #[test]
    fn mist_comes_at_dawn_after_night_rain() {
        let mut phenomena = Phenomena::new(9);
        let mut misty_mornings = 0;
        let mut last = -1i64;
        // Дождь каждую ночь с полуночи до двух часов ночи — к рассвету сухо.
        let rain = |seconds: f64| {
            let time = (seconds / DAY_LENGTH).fract();
            if (0.75..0.85).contains(&time) {
                1.0
            } else {
                0.0
            }
        };
        run(&mut phenomena, 100.0, 5.0, rain, |p, seconds, _| {
            let strength = p.strength(Phenomenon::Mist, seconds);
            if strength > 0.0 {
                let time = (seconds / DAY_LENGTH).fract();
                assert!(
                    time >= MIST_START - 0.01 || time < MIST_END - 1.0,
                    "туман в {time}"
                );
                let day = ((seconds / DAY_LENGTH) + 0.5).floor() as i64;
                if last != day {
                    last = day;
                    misty_mornings += 1;
                }
            }
        });
        assert!(
            (25..=60).contains(&misty_mornings),
            "туманных утр: {misty_mornings}"
        );
    }

    /// Мир 3×2×3 чанка как из генератора (не изменённый): камень до y = 12, сверху трава.
    fn generated_world() -> World {
        use crate::world::chunk::Chunk;
        let mut world = World::default();
        for cy in 0..2 {
            for cx in -1..=1 {
                for cz in -1..=1 {
                    let mut chunk = Chunk::default();
                    if cy == 0 {
                        for x in 0..16 {
                            for z in 0..16 {
                                for y in 0..=12 {
                                    let block = if y == 12 {
                                        BlockId::GRASS
                                    } else {
                                        BlockId::STONE
                                    };
                                    chunk.set_local(IVec3::new(x, y, z), block);
                                }
                            }
                        }
                    }
                    world.insert_chunk(ChunkPos(IVec3::new(cx, cy, cz)), chunk);
                }
            }
        }
        world
    }

    #[test]
    fn meteor_leaves_a_crater_with_ore_but_spares_changed_places() {
        let mut world = generated_world();
        let hit = IVec3::new(8, 12, 8);
        let mut rng = SplitMix64(4);
        assert!(crater(&mut world, hit, &mut rng));
        assert_eq!(world.block(hit), BlockId::AIR, "на месте удара — чаша");
        assert_eq!(world.block(hit + IVec3::Y * 2), BlockId::AIR);
        let bottom = hit + IVec3::Y * (CRATER_LIFT - CRATER_RADIUS.ceil() as i32);
        assert_eq!(world.block(bottom - IVec3::Y), BlockId::DIAMOND_ORE);
        let core: Vec<BlockId> = (-1..=1)
            .flat_map(|dx| (-1..=1).map(move |dz| bottom + IVec3::new(dx, 0, dz)))
            .map(|cell| world.block(cell))
            .collect();
        assert!(core.iter().all(|block| matches!(
            *block,
            BlockId::OBSIDIAN | BlockId::IRON_ORE | BlockId::GOLD_ORE | BlockId::DIAMOND_ORE
        )));
        // Край выгорел, дальше трава цела.
        let rim = (4..=8)
            .filter(|dx| world.block(hit + IVec3::new(*dx, 0, 0)) == BlockId::DIRT)
            .count();
        assert!(rim > 0, "трава у края выгорела");
        assert_eq!(world.block(hit + IVec3::new(14, 0, 0)), BlockId::GRASS);

        // Там, где мир уже менялся (постройка рядом), — без кратера.
        let mut changed = generated_world();
        changed.set_block(hit + IVec3::new(3, 1, 0), BlockId::PLANKS);
        assert!(!crater(&mut changed, hit, &mut rng));
        assert_eq!(changed.block(hit), BlockId::GRASS);
    }

    #[test]
    fn ordered_phenomenon_starts_now_and_round_trips() {
        let mut phenomena = Phenomena::new(1);
        phenomena.order(Phenomenon::Aurora, 100.0);
        assert_eq!(phenomena.strength(Phenomenon::Aurora, 100.0), 1.0);
        phenomena.order(Phenomenon::Meteor, 100.0);
        assert!(
            phenomena.update(100.0, 0.0).is_some(),
            "метеорит падает сразу"
        );
        assert!(phenomena.update(101.0, 0.0).is_none());
        let json = serde_json::to_string(&phenomena).unwrap();
        assert_eq!(serde_json::from_str::<Phenomena>(&json).unwrap(), phenomena);
    }
}
