//! Время суток: сутки длятся 20 минут, как в Minecraft.

use std::f32::consts::TAU;

/// Длительность суток в секундах.
pub const DAY_LENGTH: f64 = 1200.0;
/// Новый мир начинается ранним утром.
const START_OF_NEW_WORLD: f64 = DAY_LENGTH * 0.04;

// Цвет неба у горизонта; зенит, зарю и зарево добавляет рендерер (`SkyLook`).
const DAY_SKY: [f32; 3] = [0.46, 0.69, 0.90];
const NIGHT_SKY: [f32; 3] = [0.009, 0.015, 0.042];
/// Сиреневая дымка вокруг восхода и заката: сама заря — только со стороны солнца.
const SUNSET_SKY: [f32; 3] = [0.62, 0.40, 0.42];
/// Ночью небесный свет не гаснет полностью — лунный свет.
const NIGHT_DAYLIGHT: f32 = 0.2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldClock {
    /// Секунды с создания мира.
    pub seconds: f64,
}

impl Default for WorldClock {
    fn default() -> Self {
        Self {
            seconds: START_OF_NEW_WORLD,
        }
    }
}

impl WorldClock {
    pub fn advance(&mut self, dt: f32) {
        self.seconds += dt as f64;
    }

    /// Переводит часы вперёд к следующей части суток (для тестов в творческом режиме).
    /// Возвращает её название.
    pub fn skip_to_next_phase(&mut self) -> &'static str {
        const PHASES: [(f64, &str); 4] = [
            (0.04, "Утро"),
            (0.25, "Полдень"),
            (0.48, "Закат"),
            (0.75, "Полночь"),
        ];
        let day = (self.seconds / DAY_LENGTH).floor();
        let now = self.time_of_day() as f64;
        let (fraction, name, next_day) = PHASES
            .iter()
            .find(|(fraction, _)| *fraction > now + 1e-4)
            .map(|&(fraction, name)| (fraction, name, 0.0))
            .unwrap_or((PHASES[0].0, PHASES[0].1, 1.0));
        self.seconds = (day + next_day + fraction) * DAY_LENGTH;
        name
    }

    /// Ночь: в кровати можно проспать до утра.
    pub fn is_night(&self) -> bool {
        self.daylight() < 0.5
    }

    /// Сон до ближайшего утра (то же время, что и начало нового мира).
    pub fn sleep_until_morning(&mut self) {
        let day = (self.seconds / DAY_LENGTH).floor();
        let morning = day * DAY_LENGTH + START_OF_NEW_WORLD;
        self.seconds = if morning > self.seconds {
            morning
        } else {
            morning + DAY_LENGTH
        };
    }

    /// Доля суток: 0 — восход, 0.25 — полдень, 0.5 — закат, 0.75 — полночь.
    pub fn time_of_day(&self) -> f32 {
        (self.seconds / DAY_LENGTH).fract() as f32
    }

    /// Угол солнца над восточным горизонтом.
    pub fn sun_angle(&self) -> f32 {
        self.time_of_day() * TAU
    }

    /// Синус высоты солнца: 1 в полдень, −1 в полночь.
    fn sun_elevation(&self) -> f32 {
        self.sun_angle().sin()
    }

    /// Множитель небесного света.
    pub fn daylight(&self) -> f32 {
        let day = smoothstep(-0.1, 0.2, self.sun_elevation());
        NIGHT_DAYLIGHT + (1.0 - NIGHT_DAYLIGHT) * day
    }

    /// Линейный цвет неба у горизонта с тёплым оттенком на восходе и закате.
    pub fn sky_color(&self) -> [f32; 3] {
        let elevation = self.sun_elevation();
        let day = smoothstep(-0.12, 0.25, elevation);
        let sunset = (-((elevation - 0.03) / 0.12).powi(2)).exp() * 0.65;
        std::array::from_fn(|i| {
            let base = NIGHT_SKY[i] + (DAY_SKY[i] - NIGHT_SKY[i]) * day;
            base + (SUNSET_SKY[i] - base) * sunset
        })
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleeping_at_night_wakes_up_next_morning() {
        let mut clock = WorldClock {
            seconds: DAY_LENGTH * 3.0 + DAY_LENGTH * 0.8,
        };
        assert!(clock.is_night());
        clock.sleep_until_morning();
        assert_eq!(clock.seconds, DAY_LENGTH * 4.0 + START_OF_NEW_WORLD);
        assert!(!clock.is_night());
    }

    fn at(fraction: f64) -> WorldClock {
        WorldClock {
            seconds: DAY_LENGTH * (3.0 + fraction),
        }
    }

    #[test]
    fn noon_is_bright_and_midnight_is_dark() {
        assert!((at(0.25).daylight() - 1.0).abs() < 1e-4);
        assert!((at(0.75).daylight() - NIGHT_DAYLIGHT).abs() < 1e-4);
        assert!(at(0.75).sky_color()[2] < 0.05);
        assert!(at(0.25).sky_color()[2] > 0.8);
    }

    #[test]
    fn sunset_tints_sky_orange() {
        let [r, _, b] = at(0.5).sky_color();
        assert!(r > b, "закат должен быть тёплым");
    }
}
