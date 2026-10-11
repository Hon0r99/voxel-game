//! Погода: ясно, дождь или гроза. Смена — по таймеру со случайной длительностью; сила
//! дождя и грозы плавно подтягивается к цели, поэтому небо темнеет и светлеет за десятки
//! секунд. Что именно выпадает (дождь, снег или ничего), решает биом под игроком.

use glam::Vec2;

use crate::world::noise::SplitMix64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sky {
    Clear,
    Rain,
    Thunder,
}

impl Sky {
    pub fn name(self) -> &'static str {
        match self {
            Sky::Clear => "ясно",
            Sky::Rain => "дождь",
            Sky::Thunder => "гроза",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Sky::Clear => "clear",
            Sky::Rain => "rain",
            Sky::Thunder => "thunder",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        [Sky::Clear, Sky::Rain, Sky::Thunder]
            .into_iter()
            .find(|sky| sky.key() == key)
    }

    /// Цели силы дождя и грозы.
    fn targets(self) -> (f32, f32) {
        match self {
            Sky::Clear => (0.0, 0.0),
            Sky::Rain => (1.0, 0.0),
            Sky::Thunder => (1.0, 1.0),
        }
    }
}

/// Сколько длится ясная погода и непогода, секунды (сутки — 20 минут).
const CLEAR_DURATION: (f32, f32) = (600.0, 2400.0);
const STORM_DURATION: (f32, f32) = (240.0, 720.0);
/// Доля непогоды, которая будет грозой.
const THUNDER_CHANCE: f32 = 0.3;
/// За сколько секунд дождь набирает силу или стихает.
const FADE_SECONDS: f32 = 25.0;
/// Пауза между ударами молнии, секунды.
const STRIKE_INTERVAL: (f32, f32) = (3.0, 14.0);
/// Расстояние от игрока до удара, блоки.
const STRIKE_DISTANCE: (f32, f32) = (24.0, 160.0);
/// Молнии бьют, только когда гроза набрала силу.
const STRIKE_THRESHOLD: f32 = 0.5;

#[derive(Clone, Debug, PartialEq)]
pub struct Weather {
    pub sky: Sky,
    /// Секунды до следующей смены погоды.
    pub remaining: f32,
    rain: f32,
    thunder: f32,
    /// Секунды до следующей молнии.
    next_strike: f32,
    rng: SplitMix64,
}

impl Weather {
    /// Новый мир начинается с ясной погоды.
    pub fn new(seed: u64) -> Self {
        let mut weather = Self {
            sky: Sky::Clear,
            remaining: 0.0,
            rain: 0.0,
            thunder: 0.0,
            next_strike: 0.0,
            rng: SplitMix64(seed ^ 0x0077_6561_7468_6572),
        };
        weather.remaining = weather.duration(Sky::Clear);
        weather.next_strike = weather.range(STRIKE_INTERVAL);
        weather
    }

    /// Сила дождя (тучи, потемнение): 0 — ясно, 1 — ливень.
    pub fn rain(&self) -> f32 {
        self.rain
    }

    /// Сила грозы: ещё темнее, молнии.
    pub fn thunder(&self) -> f32 {
        self.thunder
    }

    /// Множитель небесного света: тучи гасят день; в грозу темно настолько, что
    /// появляются зомби, а на солнце они не горят уже под обычным дождём.
    pub fn daylight_factor(&self) -> f32 {
        1.0 - 0.35 * self.rain - 0.3 * self.thunder
    }

    /// Продвигает погоду; возвращает смещение от игрока по (x, z), если ударила молния.
    pub fn update(&mut self, dt: f32) -> Option<Vec2> {
        self.remaining -= dt;
        if self.remaining <= 0.0 {
            let roll = self.unit();
            let next = match self.sky {
                Sky::Clear if roll < THUNDER_CHANCE => Sky::Thunder,
                Sky::Clear => Sky::Rain,
                Sky::Rain | Sky::Thunder => Sky::Clear,
            };
            self.sky = next;
            self.remaining = self.duration(next);
        }

        let (rain, thunder) = self.sky.targets();
        let step = dt / FADE_SECONDS;
        self.rain = approach(self.rain, rain, step);
        self.thunder = approach(self.thunder, thunder, step);

        if self.thunder < STRIKE_THRESHOLD {
            return None;
        }
        self.next_strike -= dt;
        if self.next_strike > 0.0 {
            return None;
        }
        self.next_strike = self.range(STRIKE_INTERVAL);
        let angle = self.unit() * std::f32::consts::TAU;
        let distance = self.range(STRIKE_DISTANCE);
        Some(Vec2::from_angle(angle) * distance)
    }

    /// Ставит погоду сразу, без перехода (творческий режим).
    pub fn set(&mut self, sky: Sky) {
        self.sky = sky;
        self.remaining = self.duration(sky);
        (self.rain, self.thunder) = sky.targets();
        self.next_strike = 1.0;
    }

    /// Следующая погода по кругу ясно → дождь → гроза (творческий режим).
    pub fn cycle(&mut self) -> Sky {
        let next = match self.sky {
            Sky::Clear => Sky::Rain,
            Sky::Rain => Sky::Thunder,
            Sky::Thunder => Sky::Clear,
        };
        self.set(next);
        next
    }

    /// Строка для `world.meta`: погода, остаток, силы, пауза до молнии, состояние генератора.
    pub fn serialize(&self) -> String {
        format!(
            "{},{},{},{},{},{}",
            self.sky.key(),
            self.remaining,
            self.rain,
            self.thunder,
            self.next_strike,
            self.rng.0
        )
    }

    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split(',');
        let sky = Sky::from_key(parts.next()?)?;
        let mut float = || -> Option<f32> { parts.next()?.trim().parse().ok() };
        let remaining = float()?;
        let rain = float()?.clamp(0.0, 1.0);
        let thunder = float()?.clamp(0.0, 1.0);
        let next_strike = float()?;
        let rng = SplitMix64(parts.next()?.trim().parse().ok()?);
        parts.next().is_none().then_some(Self {
            sky,
            remaining,
            rain,
            thunder,
            next_strike,
            rng,
        })
    }

    fn unit(&mut self) -> f32 {
        (self.rng.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    fn range(&mut self, (min, max): (f32, f32)) -> f32 {
        min + (max - min) * self.unit()
    }

    fn duration(&mut self, sky: Sky) -> f32 {
        match sky {
            Sky::Clear => self.range(CLEAR_DURATION),
            Sky::Rain | Sky::Thunder => self.range(STORM_DURATION),
        }
    }
}

fn approach(value: f32, target: f32, step: f32) -> f32 {
    if value < target {
        (value + step).min(target)
    } else {
        (value - step).max(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weather_changes_and_fades_smoothly() {
        let mut weather = Weather::new(42);
        assert_eq!(weather.sky, Sky::Clear);
        // Сразу после смены дождь только начинается, через полминуты — в полную силу.
        weather.remaining = 0.01;
        weather.update(0.02);
        assert_ne!(weather.sky, Sky::Clear);
        assert!(weather.rain() < 0.05);
        for _ in 0..300 {
            weather.update(0.1);
        }
        assert_eq!(weather.rain(), 1.0);
        assert!(weather.daylight_factor() < 0.7);
    }

    #[test]
    fn lightning_strikes_only_in_thunderstorms_and_around_the_player() {
        let mut weather = Weather::new(7);
        // Ясная погода держится дольше пяти минут — и без молний.
        for _ in 0..6000 {
            assert!(weather.update(0.05).is_none());
        }
        assert_eq!(weather.sky, Sky::Clear);
        weather.set(Sky::Rain);
        for _ in 0..2400 {
            assert!(weather.update(0.05).is_none());
        }

        let mut strikes = 0;
        weather.set(Sky::Thunder);
        for _ in 0..2400 {
            if let Some(offset) = weather.update(0.05) {
                strikes += 1;
                let distance = offset.length();
                assert!((STRIKE_DISTANCE.0 - 0.01..=STRIKE_DISTANCE.1 + 0.01).contains(&distance));
            }
        }
        // За две минуты грозы — с десяток ударов.
        assert!((5..=50).contains(&strikes), "ударов: {strikes}");
    }

    #[test]
    fn weather_round_trips_through_text() {
        let mut weather = Weather::new(3);
        weather.set(Sky::Thunder);
        weather.update(1.5);
        let parsed = Weather::parse(&weather.serialize()).unwrap();
        assert_eq!(parsed, weather);
        assert!(Weather::parse("rain,1,2").is_none());
        assert!(Weather::parse("snow,1,1,1,1,1").is_none());
    }
}
