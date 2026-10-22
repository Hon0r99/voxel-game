//! Погода: ясно, дождь или гроза. Смена — по таймеру со случайной длительностью; сила
//! дождя и грозы плавно подтягивается к цели, поэтому небо темнеет и светлеет за десятки
//! секунд. Что именно выпадает (дождь, снег или ничего), решает биом под игроком.

use glam::Vec2;

use crate::{simulation::phenomena::Phenomena, world::noise::SplitMix64};

/// Изменение погоды из меню паузы творческого режима (творческая команда серверу;
/// `Precipitation` меняет только вид у клиента).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum WeatherChange {
    /// Предыдущая (−1) или следующая (+1) погода.
    Sky(i32),
    /// Сила дождя на шаг.
    Strength(i32),
    /// Время до смены погоды на минуту.
    Duration(i32),
    /// Запретить или разрешить смену погоды.
    ToggleLock,
    /// Осадки: по биому, дождь, снег, без осадков.
    Precipitation(i32),
    /// Молния рядом с игроком.
    Strike,
}

/// Выше этой высоты вместо дождя идёт снег (и копится).
pub const SNOW_HEIGHT: i32 = 190;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
/// Самый слабый дождь, который можно выбрать в меню.
pub const MIN_STRENGTH: f32 = 0.2;
/// Шаг силы дождя и длительности в меню.
const STRENGTH_STEP: f32 = 0.2;
const DURATION_STEP: f32 = 60.0;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Weather {
    pub sky: Sky,
    /// Секунды до следующей смены погоды.
    pub remaining: f32,
    rain: f32,
    thunder: f32,
    /// Секунды до следующей молнии.
    next_strike: f32,
    rng: SplitMix64,
    /// Погода не меняется сама (творческий режим).
    pub locked: bool,
    /// Сила дождя в непогоду (`MIN_STRENGTH..=1`), настраивается в творческом режиме.
    pub strength: f32,
    /// Молния, заказанная из меню: ударит в следующем кадре при любой погоде.
    strike_requested: bool,
    /// Редкие явления: туман, большое сияние, светлячки, метеорит.
    #[serde(default)]
    pub phenomena: Phenomena,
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
            locked: false,
            strength: 1.0,
            strike_requested: false,
            phenomena: Phenomena::new(seed),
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
        if !self.locked {
            self.remaining -= dt;
        }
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

        let (rain, thunder) = self.targets();
        let step = dt / FADE_SECONDS;
        self.rain = approach(self.rain, rain, step);
        self.thunder = approach(self.thunder, thunder, step);

        if self.strike_requested {
            self.strike_requested = false;
        } else if self.thunder < STRIKE_THRESHOLD {
            return None;
        } else {
            self.next_strike -= dt;
            if self.next_strike > 0.0 {
                return None;
            }
        }
        self.next_strike = self.range(STRIKE_INTERVAL);
        let angle = self.unit() * std::f32::consts::TAU;
        let distance = self.range(STRIKE_DISTANCE);
        Some(Vec2::from_angle(angle) * distance)
    }

    /// Цели силы дождя и грозы с учётом выбранной силы дождя.
    fn targets(&self) -> (f32, f32) {
        let (rain, thunder) = self.sky.targets();
        (rain * self.strength, thunder)
    }

    /// Ставит погоду сразу, без перехода (творческий режим).
    pub fn set(&mut self, sky: Sky) {
        self.sky = sky;
        self.remaining = self.duration(sky);
        (self.rain, self.thunder) = self.targets();
        self.next_strike = 1.0;
    }

    /// Следующая (`step` > 0) или предыдущая погода по кругу ясно → дождь → гроза.
    pub fn cycle_by(&mut self, step: i32) -> Sky {
        const ORDER: [Sky; 3] = [Sky::Clear, Sky::Rain, Sky::Thunder];
        let index = ORDER.iter().position(|&sky| sky == self.sky).unwrap_or(0) as i32;
        let next = ORDER[(index + step).rem_euclid(ORDER.len() as i32) as usize];
        self.set(next);
        next
    }

    /// Следующая погода по кругу (клавиша R).
    pub fn cycle(&mut self) -> Sky {
        self.cycle_by(1)
    }

    /// Сила дождя на шаг сильнее или слабее; применяется сразу.
    pub fn adjust_strength(&mut self, steps: i32) {
        self.strength = (self.strength + steps as f32 * STRENGTH_STEP).clamp(MIN_STRENGTH, 1.0);
        self.strength = (self.strength / STRENGTH_STEP).round() * STRENGTH_STEP;
        (self.rain, self.thunder) = self.targets();
    }

    /// Время до смены погоды на минуту больше или меньше (не меньше минуты).
    pub fn adjust_remaining(&mut self, steps: i32) {
        let minutes = (self.remaining / DURATION_STEP).round() + steps as f32;
        self.remaining = minutes.max(1.0) * DURATION_STEP;
    }

    /// Молния в следующем кадре, даже без грозы.
    pub fn request_strike(&mut self) {
        self.strike_requested = true;
    }

    /// Строка погоды из старого `world.meta`: погода, остаток, силы, пауза до молнии,
    /// состояние генератора, запрет смены и сила дождя (двух последних может не быть).
    pub fn from_legacy_text(text: &str) -> Option<Self> {
        let mut parts = text.split(',');
        let sky = Sky::from_key(parts.next()?)?;
        let mut float = || -> Option<f32> { parts.next()?.trim().parse().ok() };
        let remaining = float()?;
        let rain = float()?.clamp(0.0, 1.0);
        let thunder = float()?.clamp(0.0, 1.0);
        let next_strike = float()?;
        let rng = SplitMix64(parts.next()?.trim().parse().ok()?);
        let locked = match parts.next() {
            None => false,
            Some(value) => value.trim().parse::<u8>().ok()? != 0,
        };
        let strength = match parts.next() {
            None => 1.0,
            Some(value) => value.trim().parse::<f32>().ok()?.clamp(MIN_STRENGTH, 1.0),
        };
        parts.next().is_none().then_some(Self {
            sky,
            remaining,
            rain,
            thunder,
            next_strike,
            rng,
            locked,
            strength,
            strike_requested: false,
            phenomena: Phenomena::default(),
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
    fn creative_controls_lock_weaken_and_strike() {
        let mut weather = Weather::new(11);
        weather.set(Sky::Rain);
        weather.locked = true;
        weather.adjust_remaining(-100);
        assert_eq!(weather.remaining, DURATION_STEP);
        for _ in 0..2000 {
            weather.update(0.1);
        }
        assert_eq!(weather.sky, Sky::Rain, "запрет смены держит погоду");

        weather.adjust_strength(-2);
        assert!((weather.rain() - 0.6).abs() < 1e-4);
        weather.adjust_strength(-10);
        assert!((weather.strength - MIN_STRENGTH).abs() < 1e-4);

        assert_eq!(weather.cycle_by(-1), Sky::Clear);
        assert_eq!(weather.cycle_by(-1), Sky::Thunder);
        weather.set(Sky::Clear);
        weather.request_strike();
        assert!(
            weather.update(0.01).is_some(),
            "заказанная молния бьёт и в ясную погоду"
        );
        assert!(weather.update(0.01).is_none());

        let mut locked = weather.clone();
        locked.locked = true;
        locked.adjust_strength(2);
        let json = serde_json::to_string(&locked).unwrap();
        let parsed: Weather = serde_json::from_str(&json).unwrap();
        assert!(parsed.locked);
        assert_eq!(parsed.strength, locked.strength);
    }

    #[test]
    fn weather_round_trips_and_old_text_is_read() {
        let mut weather = Weather::new(3);
        weather.set(Sky::Thunder);
        weather.update(1.5);
        let json = serde_json::to_string(&weather).unwrap();
        assert_eq!(serde_json::from_str::<Weather>(&json).unwrap(), weather);
        let full = Weather::from_legacy_text("thunder,100,1,0.5,3,77,1,0.6").unwrap();
        assert!(full.locked);
        assert_eq!(full.sky, Sky::Thunder);
        assert!(Weather::from_legacy_text("rain,1,2").is_none());
        // Строка прежней версии — без запрета смены и силы дождя.
        let old = Weather::from_legacy_text("rain,100,1,0,3,77").unwrap();
        assert!(!old.locked);
        assert_eq!(old.strength, 1.0);
        assert!(Weather::from_legacy_text("snow,1,1,1,1,1").is_none());
    }
}
