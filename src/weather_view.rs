//! Погода вокруг игрока: осадки по биому, намокание, молнии и шум дождя. Состояние погоды
//! (`simulation::weather`) общее для мира, а здесь — то, что из него видно и слышно в месте,
//! где стоит игрок.

use std::time::{Duration, Instant};

use glam::{IVec2, IVec3, Vec2, Vec3};

use crate::{
    audio::Audio,
    renderer::{WeatherKind, WeatherStrip},
    simulation::weather::Weather,
    world::{WORLD_MAX_Y, World, generation::Precipitation, noise::SplitMix64},
};

/// Радиус столбов осадков вокруг камеры, блоки.
const RAIN_RADIUS: i32 = 10;
/// Столбы осадков — от этой глубины под камерой до высоты над ней.
const RAIN_BELOW: f32 = 10.0;
const RAIN_ABOVE: f32 = 12.0;
/// Выше этой высоты вместо дождя идёт снег.
const SNOW_HEIGHT: i32 = 190;
/// Как часто перечитываются высоты осадков вокруг камеры.
const HEIGHTS_PERIOD: Duration = Duration::from_millis(200);
/// Радиус, по которому решается, слышен ли дождь открыто или через крышу.
const HEARING_RADIUS: i32 = 4;
/// Толща над головой, с которой начинается фон пещеры, и за сколько блоков он нарастает.
const CAVE_ROOF_MIN: i32 = 6;
const CAVE_ROOF_FADE: f32 = 10.0;
/// Высота, с которой на открытом месте слышен ветер, и за сколько блоков он нарастает.
const WIND_ALTITUDE_MIN: i32 = 90;
const WIND_ALTITUDE_FADE: f32 = 60.0;
/// Сколько горит молния, секунды.
const BOLT_LIFETIME: f32 = 0.7;
/// Молния начинается в тучах над точкой удара.
const BOLT_HEIGHT: f32 = 110.0;

/// Отрезки молнии: ствол сверху вниз и ветви.
struct Bolt {
    segments: Vec<(Vec3, Vec3, f32)>,
    age: f32,
}

impl Bolt {
    /// Ломаная от туч до `ground` со случайными изломами и ветвями.
    fn new(ground: Vec3, rng: &mut SplitMix64) -> Self {
        let mut unit = || (rng.next() >> 40) as f32 / (1u64 << 24) as f32;
        let mut segments = Vec::new();
        let top = (ground.y + BOLT_HEIGHT).min(WORLD_MAX_Y as f32 + 40.0);
        let mut point = Vec3::new(ground.x, top, ground.z);
        let mut branches = Vec::new();
        while point.y > ground.y {
            let step = 3.0 + 4.0 * unit();
            let jitter = Vec2::new(unit() - 0.5, unit() - 0.5) * 5.0;
            // К земле излом стягивается к точке удара.
            let pull = 1.0 - ((point.y - ground.y) / BOLT_HEIGHT).clamp(0.0, 1.0);
            let mut next = Vec3::new(
                point.x + jitter.x,
                (point.y - step).max(ground.y),
                point.z + jitter.y,
            );
            next.x += (ground.x - next.x) * pull * 0.5;
            next.z += (ground.z - next.z) * pull * 0.5;
            if next.y <= ground.y {
                next = ground;
            }
            segments.push((point, next, 0.35));
            if unit() < 0.18 && point.y - ground.y > 25.0 {
                branches.push(point);
            }
            point = next;
        }
        for start in branches {
            let direction = Vec2::from_angle(unit() * std::f32::consts::TAU);
            let mut point = start;
            for _ in 0..3 + (unit() * 4.0) as usize {
                let step = 3.0 + 3.0 * unit();
                let next = point
                    + Vec3::new(
                        direction.x * 2.5 + (unit() - 0.5) * 3.0,
                        -step,
                        direction.y * 2.5 + (unit() - 0.5) * 3.0,
                    );
                segments.push((point, next, 0.18));
                point = next;
            }
        }
        Self { segments, age: 0.0 }
    }

    /// Яркость: вспышка, пара мерцаний и угасание.
    fn brightness(&self) -> f32 {
        let fade = 1.0 - self.age / BOLT_LIFETIME;
        let flicker = if (self.age * 18.0) as u32 % 3 == 1 {
            0.35
        } else {
            1.0
        };
        (fade * flicker).max(0.0)
    }
}

pub struct WeatherView {
    /// Тип осадков в биоме под игроком (берётся вместе с дымкой биома).
    pub biome_precipitation: Precipitation,
    /// Осадки, выбранные в творческом режиме вместо биомных; `None` — по биому.
    pub precipitation_override: Option<Precipitation>,
    /// Сила дождя и снега у игрока: плавно догоняют погоду, на границе пустыни — затихают.
    rain: f32,
    snow: f32,
    wetness: f32,
    bolts: Vec<Bolt>,
    /// Вспышка последней молнии на небе (0..1).
    flash: f32,
    /// Высоты осадков вокруг камеры: угол сетки и значения по строкам.
    heights_origin: IVec2,
    heights: Vec<Option<i32>>,
    heights_read: Option<Instant>,
    rng: SplitMix64,
}

impl WeatherView {
    pub fn new(seed: u64) -> Self {
        Self {
            biome_precipitation: Precipitation::Rain,
            precipitation_override: None,
            rain: 0.0,
            snow: 0.0,
            wetness: 0.0,
            bolts: Vec::new(),
            flash: 0.0,
            heights_origin: IVec2::ZERO,
            heights: Vec::new(),
            heights_read: None,
            rng: SplitMix64(seed ^ 0x626f_6c74),
        }
    }

    /// Намокание открытых поверхностей для шейдера.
    pub fn wetness(&self) -> f32 {
        self.wetness
    }

    /// Сила дождя у игрока (не снега): круги от капель на воде.
    pub fn rain(&self) -> f32 {
        self.rain
    }

    /// Вспышка молнии: подсвечивает небо и мир.
    pub fn flash(&self) -> f32 {
        self.flash
    }

    /// Строка для отладочной панели.
    pub fn describe(&self) -> String {
        format!(
            "дождь {:.2}, снег {:.2}, намокание {:.2}",
            self.rain, self.snow, self.wetness
        )
    }

    /// Продвигает видимую погоду на кадр. `strike` — смещение удара молнии от камеры.
    pub fn update(
        &mut self,
        dt: f32,
        weather: &Weather,
        strike: Option<Vec2>,
        world: &World,
        camera: Vec3,
        audio: &mut Audio,
    ) {
        let precipitation = self
            .precipitation_override
            .unwrap_or(self.biome_precipitation);
        let (rain_target, snow_target) = match precipitation {
            Precipitation::None => (0.0, 0.0),
            Precipitation::Rain => (weather.rain(), 0.0),
            Precipitation::Snow => (0.0, weather.rain()),
        };
        let blend = 1.0 - (-dt * 0.8).exp();
        self.rain += (rain_target - self.rain) * blend;
        self.snow += (snow_target - self.snow) * blend;
        // Мокнет за полминуты, сохнет за пару минут.
        let wet_rate = if self.rain > self.wetness {
            1.0 / 30.0
        } else {
            1.0 / 120.0
        };
        self.wetness += (self.rain - self.wetness).clamp(-wet_rate * dt, wet_rate * dt);

        if let Some(offset) = strike {
            let x = (camera.x + offset.x).floor() as i32;
            let z = (camera.z + offset.y).floor() as i32;
            // Над незагруженной землёй — только вспышка в тучах.
            if let Some(ground) = world.precipitation_height(x, z) {
                let ground = Vec3::new(x as f32 + 0.5, ground as f32, z as f32 + 0.5);
                self.bolts.push(Bolt::new(ground, &mut self.rng));
            }
            self.flash = 1.0;
            audio.play_thunder(offset.length());
        }
        for bolt in &mut self.bolts {
            bolt.age += dt;
        }
        self.bolts.retain(|bolt| bolt.age < BOLT_LIFETIME);
        let bolt_flash = self
            .bolts
            .iter()
            .map(Bolt::brightness)
            .fold(0.0f32, f32::max);
        self.flash = (self.flash - dt * 4.0).max(bolt_flash);

        let camera_block = camera.floor().as_ivec3();
        self.read_heights(world, camera_block);
        self.update_sound(camera_block, audio);
    }

    fn read_heights(&mut self, world: &World, camera: IVec3) {
        let origin = IVec2::new(camera.x, camera.z) - IVec2::splat(RAIN_RADIUS);
        let fresh = self
            .heights_read
            .is_some_and(|read| read.elapsed() < HEIGHTS_PERIOD);
        if fresh && origin == self.heights_origin {
            return;
        }
        self.heights_read = Some(Instant::now());
        self.heights_origin = origin;
        let side = 2 * RAIN_RADIUS + 1;
        self.heights.clear();
        for dz in 0..side {
            for dx in 0..side {
                self.heights
                    .push(world.precipitation_height(origin.x + dx, origin.y + dz));
            }
        }
    }

    fn height(&self, x: i32, z: i32) -> Option<i32> {
        let local = IVec2::new(x, z) - self.heights_origin;
        let side = 2 * RAIN_RADIUS + 1;
        if local.min_element() < 0 || local.max_element() >= side {
            return None;
        }
        self.heights[(local.y * side + local.x) as usize]
    }

    /// Шум дождя: открыто, если вокруг дождь доходит до высоты камеры, иначе — глухо через
    /// крышу; глубоко под землёй не слышен.
    fn update_sound(&self, camera: IVec3, audio: &mut Audio) {
        let mut open = 0;
        let mut total = 0;
        for dz in -HEARING_RADIUS..=HEARING_RADIUS {
            for dx in -HEARING_RADIUS..=HEARING_RADIUS {
                if let Some(height) = self.height(camera.x + dx, camera.z + dz) {
                    total += 1;
                    open += usize::from(height <= camera.y + 1);
                }
            }
        }
        let open_share = if total == 0 {
            0.0
        } else {
            open as f32 / total as f32
        };
        let roof = self
            .height(camera.x, camera.z)
            .map_or(0, |height| (height - camera.y).max(0));
        let depth_fade = (1.0 - (roof - 4) as f32 / 16.0).clamp(0.0, 1.0);
        let loudness = self.rain * 0.45;
        audio.set_rain(
            loudness * open_share,
            loudness * (1.0 - open_share) * depth_fade,
        );
        // Пещера — когда над головой толща породы и вокруг нет открытого неба; ветер — на
        // открытом месте, тем сильнее, чем выше над равнинами.
        let cave =
            ((roof - CAVE_ROOF_MIN) as f32 / CAVE_ROOF_FADE).clamp(0.0, 1.0) * (1.0 - open_share);
        let altitude = ((camera.y - WIND_ALTITUDE_MIN) as f32 / WIND_ALTITUDE_FADE).clamp(0.0, 1.0);
        audio.set_ambience(cave, open_share * altitude.max(self.rain * 0.5));
    }

    /// Следующий (`step` > 0) или предыдущий выбор осадков: по биому → дождь → снег →
    /// без осадков.
    pub fn cycle_precipitation(&mut self, step: i32) {
        const ORDER: [Option<Precipitation>; 4] = [
            None,
            Some(Precipitation::Rain),
            Some(Precipitation::Snow),
            Some(Precipitation::None),
        ];
        let index = ORDER
            .iter()
            .position(|&choice| choice == self.precipitation_override)
            .unwrap_or(0) as i32;
        self.precipitation_override = ORDER[(index + step).rem_euclid(ORDER.len() as i32) as usize];
    }

    /// Сколько брызг капель в секунду разбивается вокруг игрока.
    pub fn splash_rate(&self) -> f32 {
        if self.rain > self.snow {
            self.rain * 90.0
        } else {
            0.0
        }
    }

    /// Точка земли под открытым небом рядом с камерой для брызг по случайным `u`, `v` (0..1):
    /// только там, где идёт дождь и земля видна (не глубоко под камерой).
    pub fn splash_point(&self, camera: Vec3, u: f32, v: f32) -> Option<Vec3> {
        const SPLASH_RADIUS: f32 = 8.0;
        let x = (camera.x + (u * 2.0 - 1.0) * SPLASH_RADIUS).floor() as i32;
        let z = (camera.z + (v * 2.0 - 1.0) * SPLASH_RADIUS).floor() as i32;
        let height = self.height(x, z)?;
        let y = height as f32;
        let visible = y > camera.y - RAIN_BELOW && y < camera.y + RAIN_ABOVE;
        (visible && height < SNOW_HEIGHT).then(|| Vec3::new(x as f32 + 0.5, y, z as f32 + 0.5))
    }

    /// Полосы осадков вокруг камеры и молнии.
    pub fn strips(&self, camera: Vec3, underwater: bool) -> Vec<WeatherStrip> {
        let mut strips: Vec<WeatherStrip> = Vec::new();
        for bolt in &self.bolts {
            let brightness = bolt.brightness();
            strips.extend(
                bolt.segments
                    .iter()
                    .map(|&(a, b, width)| WeatherStrip::bolt(a, b, width, brightness)),
            );
        }
        let amount = self.rain.max(self.snow);
        if underwater || amount < 0.02 {
            return strips;
        }
        let center = camera.floor().as_ivec3();
        let (bottom_limit, top) = (camera.y - RAIN_BELOW, camera.y + RAIN_ABOVE);
        for dz in -RAIN_RADIUS..=RAIN_RADIUS {
            for dx in -RAIN_RADIUS..=RAIN_RADIUS {
                if dx * dx + dz * dz > RAIN_RADIUS * RAIN_RADIUS {
                    continue;
                }
                let (x, z) = (center.x + dx, center.z + dz);
                let Some(height) = self.height(x, z) else {
                    continue;
                };
                let bottom = (height as f32).max(bottom_limit);
                if bottom >= top {
                    continue;
                }
                let forced_rain = self.precipitation_override == Some(Precipitation::Rain);
                let kind = if self.snow > self.rain || (height >= SNOW_HEIGHT && !forced_rain) {
                    WeatherKind::Snow
                } else {
                    WeatherKind::Rain
                };
                strips.push(WeatherStrip::column(x, z, bottom, top, kind, amount));
            }
        }
        strips
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bolt_reaches_the_ground_from_the_clouds() {
        let mut rng = SplitMix64(9);
        for _ in 0..20 {
            let ground = Vec3::new(10.5, 70.0, -4.5);
            let bolt = Bolt::new(ground, &mut rng);
            let trunk: Vec<_> = bolt.segments.iter().filter(|s| s.2 > 0.3).collect();
            assert_eq!(trunk.last().unwrap().1, ground);
            assert!(trunk[0].0.y >= ground.y + 100.0);
            // Ствол непрерывен.
            for pair in trunk.windows(2) {
                assert_eq!(pair[0].1, pair[1].0);
            }
        }
    }
}
