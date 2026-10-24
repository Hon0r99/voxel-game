//! Модель рельефа: климат из нескольких шумов и сплайны высоты над ним, затем реки и озёра.
//!
//! - Континентальность — океаны, побережья, глубь материков (масштаб ~1.5 км).
//! - Эрозия — насколько местность изрезана: низкая — горы, высокая — равнины.
//! - Хребты (`ridges`) — «сложенный» шум: пики и долины поперёк горных районов.
//! - Реки — нулевая линия своего шума: русло ниже уровня моря и долина к нему;
//!   у гористого побережья русло глубже и шире — фьорд.
//! - Озёра — по клеткам: в клетке может быть озеро со своим уровнем воды, котловина
//!   плавно переходит в окружающий рельеф.
//! - Эффектные формы — только в своих зонах: в жарком сухом климате — плато-месы с
//!   террасами, сухие каньоны и останцы-шпили; в изрезанных нагорьях и на месах —
//!   навесы и арки (сила трёхмерной плотности `Relief::overhang`, её считает генерация).
//!
//! Всё — чистые функции координат, как и остальная генерация.

use super::{SEA_LEVEL, TerrainGenerator, piecewise_linear, smoothstep};
use crate::world::{
    WORLD_MAX_Y,
    noise::{SplitMix64, derive_seed, hash2},
};

/// Климат в точке — то, из чего строится рельеф; показывается в F3.
#[derive(Clone, Copy, Debug)]
pub struct Climate {
    pub continentalness: f32,
    pub erosion: f32,
    /// Пики и долины: 1 — гребень, −1 — дно долины.
    pub ridges: f32,
    /// Шум рек: у нуля — русло.
    pub river: f32,
    pub temperature: f32,
    pub humidity: f32,
    /// Искривлённые координаты точки (`warped`) — считаются один раз на точку.
    pub(super) warped: (f32, f32),
}

impl Climate {
    /// Жаркий сухой климат: 0..1.
    pub fn aridity(&self) -> f32 {
        smoothstep(0.0, 0.2, self.temperature) * smoothstep(0.1, -0.1, self.humidity)
    }

    /// Болотный климат (сыро, умеренно тепло, но не джунгли): 0..1.
    pub fn swampiness(&self) -> f32 {
        smoothstep(0.2, 0.27, self.humidity)
            * smoothstep(-0.05, 0.0, self.temperature)
            * smoothstep(0.15, 0.1, self.temperature)
    }
}

/// Рельеф столбца без округления: высота поверхности и уровень воды над ней.
#[derive(Clone, Copy, Debug)]
pub struct Relief {
    pub height: f32,
    /// Уровень воды: море или озеро. Ниже рельефа — воды нет.
    pub water: i32,
    /// Сила трёхмерной плотности у поверхности (навесы, арки): 0 — обычный рельеф.
    pub overhang: f32,
    /// Озеро залито лавой (вулканическое нагорье).
    pub lava: bool,
    pub climate: Climate,
}

/// Террасы: ровные ступени высотой `step` с крутыми уступами.
fn terrace(height: f32, step: f32) -> f32 {
    let level = (height - SEA_LEVEL as f32) / step;
    let floor = level.floor();
    SEA_LEVEL as f32 + (floor + smoothstep(0.75, 1.0, level - floor)) * step
}

/// Генерировать ли плато-месы (биом `Badlands`). Временно выключено: на их месте —
/// обычный рельеф и пустыня.
pub(super) const MESA_ENABLED: bool = false;

/// Сетка озёр: в каждой клетке — возможное озеро с таким шансом и радиусом.
struct LakeGrid {
    cell: i32,
    chance: f64,
    min_radius: f32,
    max_radius: f32,
    salt: u64,
    /// Только в вулканической зоне (лавовые пруды).
    lava_only: bool,
}

/// Озёра по всей суше.
const LAKES: LakeGrid = LakeGrid {
    cell: 320,
    chance: 0.25,
    min_radius: 18.0,
    max_radius: 48.0,
    salt: 300,
    lava_only: false,
};
/// Небольшие лавовые пруды вулканического нагорья — чаще озёр.
const LAVA_POOLS: LakeGrid = LakeGrid {
    cell: 128,
    chance: 0.5,
    min_radius: 6.0,
    max_radius: 14.0,
    salt: 301,
    lava_only: true,
};
/// Котловина переходит в окружающий рельеф до такой доли радиуса.
const LAKE_BLEND: f32 = 1.6;

/// Озеро: радиус, уровень и лава ли в нём вместо воды.
struct Lake {
    radius: f32,
    level: i32,
    lava: bool,
}
/// Озёра выше этого уровня бывают только лавовые: вода так высоко не держится.
const LAKE_MAX_LEVEL: i32 = 140;
/// С такой силы вулканической зоны в центре озеро — лавовое.
const LAVA_LAKE_ZONE: f32 = 0.5;
/// Ниже такой климатической части зоны в точке лавовых прудов рядом нет.
const VOLCANIC_POOL_CLIMATE: f32 = 0.3;

/// Шаг решётки климата в блоках: между узлами — билинейная интерполяция. Все шумы
/// климата плавные (масштабы 350–1600 блоков), а считать их в каждой точке было
/// главной ценой рельефа.
const CLIMATE_STEP: i32 = 4;
/// Узлов в кэше потока (прямое отображение по младшим битам координат узла).
const CLIMATE_CACHE: usize = 64 * 64;

/// Узел кэша климата: seed, координаты узла и климат в нём.
type CachedNode = Option<(u64, i32, i32, Climate)>;

thread_local! {
    /// Посчитанные узлы климата. Только ускоряет — результат функции от кэша не зависит.
    static CLIMATE_NODES: std::cell::RefCell<Vec<CachedNode>> =
        std::cell::RefCell::new(vec![None; CLIMATE_CACHE]);
}

impl Climate {
    fn lerp(a: &Climate, b: &Climate, t: f32) -> Climate {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Climate {
            continentalness: mix(a.continentalness, b.continentalness),
            erosion: mix(a.erosion, b.erosion),
            ridges: mix(a.ridges, b.ridges),
            river: mix(a.river, b.river),
            temperature: mix(a.temperature, b.temperature),
            humidity: mix(a.humidity, b.humidity),
            warped: (mix(a.warped.0, b.warped.0), mix(a.warped.1, b.warped.1)),
        }
    }
}

impl TerrainGenerator {
    /// Климат в точке: билинейно между узлами решётки `CLIMATE_STEP`.
    pub fn climate(&self, x: i32, z: i32) -> Climate {
        let (nx, nz) = (x.div_euclid(CLIMATE_STEP), z.div_euclid(CLIMATE_STEP));
        let step = CLIMATE_STEP as f32;
        let (tx, tz) = (
            x.rem_euclid(CLIMATE_STEP) as f32 / step,
            z.rem_euclid(CLIMATE_STEP) as f32 / step,
        );
        // Точки в узлах и на линиях решётки (карта, дальний рельеф) — без лишних узлов.
        if tz == 0.0 {
            let node = self.climate_node(nx, nz);
            return if tx == 0.0 {
                node
            } else {
                Climate::lerp(&node, &self.climate_node(nx + 1, nz), tx)
            };
        }
        let near = Climate::lerp(
            &self.climate_node(nx, nz),
            &self.climate_node(nx + 1, nz),
            tx,
        );
        let far = Climate::lerp(
            &self.climate_node(nx, nz + 1),
            &self.climate_node(nx + 1, nz + 1),
            tx,
        );
        Climate::lerp(&near, &far, tz)
    }

    /// Климат в узле решётки — через кэш потока.
    fn climate_node(&self, nx: i32, nz: i32) -> Climate {
        let slot = (nx & 63) as usize | ((nz & 63) as usize) << 6;
        CLIMATE_NODES.with(|cache| {
            let mut cache = cache.borrow_mut();
            if let Some((seed, cx, cz, climate)) = cache[slot]
                && (seed, cx, cz) == (self.seed, nx, nz)
            {
                return climate;
            }
            let climate = self.exact_climate(nx * CLIMATE_STEP, nz * CLIMATE_STEP);
            cache[slot] = Some((self.seed, nx, nz, climate));
            climate
        })
    }

    fn exact_climate(&self, x: i32, z: i32) -> Climate {
        let (wx, wz) = self.warped(x, z);
        let continentalness = self.continents.fbm2(wx / 1600.0, wz / 1600.0, 5) * 1.7 + 0.1;
        let erosion = self.erosion.fbm2(wx / 800.0, wz / 800.0, 4) * 1.7;
        let ridges = self.ridges.fbm2(wx / 420.0, wz / 420.0, 4) * 1.7;
        let river = self.rivers.fbm2(wx / 900.0, wz / 900.0, 4);
        let (fx, fz) = (x as f32, z as f32);
        Climate {
            continentalness,
            erosion,
            ridges: 1.0 - (3.0 * ridges.abs().min(1.0) - 2.0).abs(),
            river,
            temperature: self.temperature.fbm2(fx / 800.0, fz / 800.0, 3),
            humidity: self.humidity.fbm2(fx / 600.0, fz / 600.0, 3),
            warped: (wx, wz),
        }
    }

    /// Координаты, искривлённые низкочастотным шумом: берега и русла без «шумовой» гладкости.
    fn warped(&self, x: i32, z: i32) -> (f32, f32) {
        let (fx, fz) = (x as f32, z as f32);
        (
            fx + 90.0 * self.warp_x.fbm2(fx / 350.0, fz / 350.0, 3),
            fz + 90.0 * self.warp_z.fbm2(fx / 350.0, fz / 350.0, 3),
        )
    }

    /// Высота и уровень воды столбца.
    pub(super) fn relief(&self, x: i32, z: i32) -> Relief {
        let climate = self.climate(x, z);
        let land = self.land_height(x, z, &climate);
        let height = self.carve_river(land, &climate);
        let overhang = self.overhang(x, z, &climate);
        match self.lake_at(x, z, &climate) {
            Some((lake, distance)) => {
                // Дно — чаша глубиной до трети радиуса, к краю зоны — исходный рельеф,
                // но не ниже уровня воды: берег держит воду.
                let depth = 2.0 + lake.radius / 3.0 * (1.0 - distance / lake.radius).max(0.0);
                let bottom = lake.level as f32 - depth;
                let shore = height.max(lake.level as f32 + 1.0);
                let t = smoothstep(0.75, LAKE_BLEND, distance / lake.radius);
                // Навесы у озера вскрыли бы берег под водой — их здесь нет.
                Relief {
                    height: bottom + (shore - bottom) * t,
                    water: lake.level,
                    overhang: 0.0,
                    lava: lake.lava,
                    climate,
                }
            }
            None => Relief {
                height,
                water: SEA_LEVEL,
                overhang,
                lava: false,
                climate,
            },
        }
    }

    /// Рельеф суши по климату (без рек и озёр).
    fn land_height(&self, x: i32, z: i32, climate: &Climate) -> f32 {
        let (fx, fz) = (x as f32, z as f32);
        let c = climate.continentalness;
        let base = piecewise_linear(
            c,
            &[
                (-1.0, 16.0),
                (-0.5, 28.0),
                (-0.25, 42.0),
                (-0.1, 55.0),
                (-0.03, 61.0),
                (0.02, 64.5),
                (0.2, 70.0),
                (0.5, 82.0),
                (1.0, 100.0),
            ],
        );
        let inland = smoothstep(-0.02, 0.3, c);
        // Изрезанность: при низкой эрозии — горы, при высокой — равнины.
        let rugged = (1.0 - smoothstep(-0.45, 0.3, climate.erosion)) * inland;
        let flat = smoothstep(0.1, 0.6, climate.erosion);

        let hills = self.hills.fbm2(fx / 180.0, fz / 180.0, 4)
            * (3.0 + 15.0 * (1.0 - flat))
            * (0.3 + 0.7 * inland);
        // Горные цепи — вдоль длинных извилистых нулевых линий своего шума, высота цепи
        // меняется по длине; внутри — острые гребни. Изрезанные районы вне цепей — нагорья.
        let (wx, wz) = climate.warped;
        let chain = 1.0
            - smoothstep(
                0.0,
                0.2,
                self.chains.fbm2(wx / 1400.0, wz / 1400.0, 3).abs(),
            );
        let massif = 0.6
            + 0.4
                * self
                    .massifs
                    .fbm2(fx / 700.0, fz / 700.0, 2)
                    .clamp(-1.0, 1.0);
        let crest = self.ridged(fx / 300.0, fz / 300.0);
        let chain_height = chain * chain * 230.0 * massif * (1.0 - 0.6 * flat);
        let highland = 70.0 * rugged;
        let mountains = libm::powf(crest, 1.3) * (chain_height * inland + highland);
        let peaks_and_valleys =
            climate.ridges.max(0.0) * 40.0 * rugged + climate.ridges * 8.0 * inland * (1.0 - flat);

        let height = base + hills + mountains + peaks_and_valleys;
        let height = self.mesa(x, z, height, climate);
        let height = self.swamp(x, z, height, climate);
        height.min((WORLD_MAX_Y - 24) as f32)
    }

    /// Болото: низина у моря сглажена в кочки вокруг уровня воды — между ними мелкие
    /// заводи в блок-два.
    fn swamp(&self, x: i32, z: i32, height: f32, climate: &Climate) -> f32 {
        let sea = SEA_LEVEL as f32;
        let wet = climate.swampiness()
            * (1.0 - smoothstep(sea + 4.0, sea + 14.0, height))
            * smoothstep(sea - 8.0, sea - 2.0, height);
        if wet <= 0.0 {
            return height;
        }
        let (fx, fz) = (x as f32, z as f32);
        let hummocks = sea
            + 0.4
            + 1.8 * self.details.noise2(fx / 19.0 + 900.0, fz / 19.0)
            + 0.8 * self.details.noise2(fx / 7.0 - 300.0, fz / 7.0);
        height + (hummocks - height) * wet
    }

    /// Насколько точка — в зоне плато-мес (жарко, сухо, глубь суши): 0..1.
    /// Пока `MESA_ENABLED` выключен — всегда 0: нет ни плато, ни биома `Badlands`.
    pub(super) fn mesa_zone(&self, x: i32, z: i32, climate: &Climate) -> f32 {
        if !MESA_ENABLED {
            return 0.0;
        }
        let patches = self.plateaus.fbm2(x as f32 / 900.0, z as f32 / 900.0, 2);
        climate.aridity()
            * smoothstep(0.0, 0.2, climate.continentalness)
            * smoothstep(-0.3, 0.0, patches)
    }

    /// Вулканическое нагорье: тёплые изрезанные районы, редкими пятнами; 0..1.
    pub(super) fn volcanic_zone(&self, x: i32, z: i32, climate: &Climate) -> f32 {
        let climate_factor = Self::volcanic_climate(climate);
        // Шум пятен — только там, где климат вообще допускает вулканы.
        if climate_factor <= 0.0 {
            return 0.0;
        }
        let patches = self
            .plateaus
            .fbm2(x as f32 / 1100.0 + 300.0, z as f32 / 1100.0, 2);
        climate_factor * smoothstep(0.0, 0.2, patches)
    }

    /// Климатическая часть вулканической зоны (тепло, изрезано, суша): 0..1.
    fn volcanic_climate(climate: &Climate) -> f32 {
        let rugged = 1.0 - smoothstep(-0.45, 0.3, climate.erosion);
        rugged
            * smoothstep(-0.05, 0.1, climate.temperature)
            * smoothstep(0.05, 0.25, climate.continentalness)
    }

    /// Плато-месы: рельеф поднят до плато, нарезан террасами, прорезан сухими каньонами,
    /// между террасами — останцы-шпили.
    fn mesa(&self, x: i32, z: i32, height: f32, climate: &Climate) -> f32 {
        let zone = self.mesa_zone(x, z, climate);
        if zone <= 0.0 {
            return height;
        }
        let (fx, fz) = (x as f32, z as f32);
        let plateau = 92.0 + 40.0 * self.plateaus.fbm2(fx / 260.0, fz / 260.0, 3);
        let mut lifted = height.max(plateau);
        // Останцы: редкие высокие столбы.
        let spire = self.spires.noise2(fx / 11.0, fz / 11.0);
        if spire > 0.5 {
            lifted += ((spire - 0.5) / 0.5).sqrt() * 40.0;
        }
        // Сухой каньон по нулевой линии своего шума — с отвесными стенами.
        let (wx, wz) = climate.warped;
        let canyon = self.canyons.fbm2(wx / 500.0, wz / 500.0, 3).abs();
        if canyon < 0.035 {
            let floor = (SEA_LEVEL + 5) as f32;
            let cut = libm::powf(1.0 - canyon / 0.035, 0.4);
            lifted -= (lifted - floor).max(0.0) * cut;
        }
        let terraced = terrace(lifted, 9.0);
        height + (terraced - height) * zone
    }

    /// Сила навесов и арок: в изрезанных нагорьях и на месах, пятнами.
    fn overhang(&self, x: i32, z: i32, climate: &Climate) -> f32 {
        let inland = smoothstep(0.02, 0.3, climate.continentalness);
        if inland <= 0.0 {
            return 0.0;
        }
        let rugged = 1.0 - smoothstep(-0.45, 0.3, climate.erosion);
        let zone = rugged.max(self.mesa_zone(x, z, climate));
        let patches = self.drama.fbm2(x as f32 / 600.0, z as f32 / 600.0, 2);
        // Не у рек: навесы вскрыли бы берега русла.
        let away_from_river = smoothstep(0.02, 0.06, climate.river.abs());
        zone * inland * away_from_river * smoothstep(-0.05, 0.2, patches)
    }

    /// Гребневый мультифрактал: `1 - |шум|` в квадрате, каждая октава весится предыдущей —
    /// острые гребни, гладкие долины между ними. Значения 0..1.
    fn ridged(&self, x: f32, z: f32) -> f32 {
        let (mut sum, mut norm) = (0.0, 0.0);
        let (mut amplitude, mut frequency, mut weight) = (1.0, 1.0, 1.0);
        for octave in 0..5 {
            let offset = octave as f32 * 31.7;
            let n = 1.0
                - self
                    .mountains
                    .noise2(x * frequency + offset, z * frequency - offset)
                    .abs();
            let n = n * n * weight;
            weight = (n * 1.8).clamp(0.0, 1.0);
            sum += n * amplitude;
            norm += amplitude;
            amplitude *= 0.5;
            frequency *= 2.1;
        }
        sum / norm
    }

    /// Русло реки и долина к нему. Реки текут на уровне моря; в горах долина
    /// становится каньоном, у гористого побережья — глубоким фьордом.
    fn carve_river(&self, height: f32, climate: &Climate) -> f32 {
        let c = climate.continentalness;
        let rugged = 1.0 - smoothstep(-0.45, 0.3, climate.erosion);
        // Фьорды — где горы подходят к морю.
        let fjord = (1.0 - smoothstep(0.0, 0.25, c)) * smoothstep(-0.15, 0.05, c) * rugged;
        let width = 0.006 * (1.0 + 2.5 * fjord);
        let valley = width + 0.012 + 0.03 * smoothstep(-0.2, 0.5, climate.erosion);
        let distance = climate.river.abs();
        if distance >= valley {
            return height;
        }
        // Реки не начинаются в открытом океане.
        let land = smoothstep(-0.12, 0.02, c);
        if land <= 0.0 {
            return height;
        }
        let bed = SEA_LEVEL as f32 - 3.0 - 22.0 * fjord;
        let bank = SEA_LEVEL as f32 + 1.0;
        let carved = if distance < width {
            let t = smoothstep(0.0, width, distance);
            bed + (bank - bed) * t * t
        } else {
            let t = smoothstep(width, valley, distance);
            bank + (height - bank).max(0.0) * libm::powf(t, 1.5)
        };
        let carved = carved.min(height);
        height + (carved - height) * land
    }

    /// Озеро, в зону которого попадает точка, и расстояние до его центра (с искажением
    /// формы). Проверяется только клетка точки и её соседи.
    fn lake_at(&self, x: i32, z: i32, climate: &Climate) -> Option<(Lake, f32)> {
        self.lake_in_grid(&LAKES, x, z).or_else(|| {
            // Пруд — только с центром, где зона выше `LAVA_LAKE_ZONE`; климат плавный и за
            // радиус пруда так не меняется — вдали от вулканов сетку прудов не смотрим.
            (Self::volcanic_climate(climate) > VOLCANIC_POOL_CLIMATE)
                .then(|| self.lake_in_grid(&LAVA_POOLS, x, z))
                .flatten()
        })
    }

    /// Озеро одной сетки, в зону которого попадает точка.
    fn lake_in_grid(&self, grid: &LakeGrid, x: i32, z: i32) -> Option<(Lake, f32)> {
        let (cell_x, cell_z) = (x.div_euclid(grid.cell), z.div_euclid(grid.cell));
        let reach = grid.max_radius * LAKE_BLEND;
        for dz in -1..=1 {
            for dx in -1..=1 {
                let Some((center, radius)) = self.lake_site(grid, cell_x + dx, cell_z + dz)
                else {
                    continue;
                };
                let (ox, oz) = (x as f32 - center.0, z as f32 - center.1);
                if ox.abs() > reach || oz.abs() > reach {
                    continue;
                }
                // Пруд вне вулканической зоны отсеивается до шума берега и рельефа.
                if grid.lava_only {
                    let (cx, cz) = (center.0 as i32, center.1 as i32);
                    if self.volcanic_zone(cx, cz, &self.climate(cx, cz)) <= LAVA_LAKE_ZONE {
                        continue;
                    }
                }
                // Неровный берег: расстояние искажено шумом.
                let wobble = 1.0
                    + 0.4 * self.lake_shape.noise2(x as f32 / 45.0, z as f32 / 45.0)
                    + 0.15 * self.lake_shape.noise2(x as f32 / 14.0, z as f32 / 14.0);
                let distance = (ox * ox + oz * oz).sqrt() * wobble;
                if distance >= radius * LAKE_BLEND {
                    continue;
                }
                let lake = self.lake(center, radius, grid.lava_only)?;
                return Some((lake, distance));
            }
        }
        None
    }

    /// Место возможного озера в клетке (центр и радиус) — без дорогой проверки рельефа.
    fn lake_site(&self, grid: &LakeGrid, cell_x: i32, cell_z: i32) -> Option<((f32, f32), f32)> {
        let mut rng = SplitMix64(hash2(derive_seed(self.seed, grid.salt), cell_x, cell_z));
        if (rng.next() % 1000) as f64 >= grid.chance * 1000.0 {
            return None;
        }
        let margin = grid.max_radius * LAKE_BLEND;
        let span = grid.cell as f32 - 2.0 * margin;
        let unit = |rng: &mut SplitMix64| (rng.next() % 10_000) as f32 / 10_000.0;
        let center = (
            (cell_x * grid.cell) as f32 + margin + span * unit(&mut rng),
            (cell_z * grid.cell) as f32 + margin + span * unit(&mut rng),
        );
        let radius = grid.min_radius + (grid.max_radius - grid.min_radius) * unit(&mut rng);
        Some((center, radius))
    }

    /// Озеро на месте: уровень — чуть ниже самой низкой точки берега, чтобы вода не
    /// висела. Не бывает в море, на реке, в горах и ниже уровня моря; в вулканической
    /// зоне — лавовое, и тогда бывает и выше. `lava_only` — только лавовое (пруд).
    fn lake(&self, center: (f32, f32), radius: f32, lava_only: bool) -> Option<Lake> {
        let (cx, cz) = (center.0 as i32, center.1 as i32);
        let climate = self.climate(cx, cz);
        if climate.river.abs() < 0.06 || climate.continentalness < 0.05 {
            return None;
        }
        let lava = self.volcanic_zone(cx, cz, &climate) > LAVA_LAKE_ZONE;
        if lava_only && !lava {
            return None;
        }
        let mut level = f32::MAX;
        for i in 0..8 {
            let angle = i as f32 * std::f32::consts::TAU / 8.0;
            let (x, z) = (
                cx + (libm::cosf(angle) * radius) as i32,
                cz + (libm::sinf(angle) * radius) as i32,
            );
            let climate = self.climate(x, z);
            level = level.min(self.carve_river(self.land_height(x, z, &climate), &climate));
        }
        let level = level.floor() as i32 - 1;
        let max_level = if lava {
            WORLD_MAX_Y - 40
        } else {
            LAKE_MAX_LEVEL
        };
        (level > SEA_LEVEL + 1 && level < max_level).then_some(Lake {
            radius,
            level,
            lava,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{
        block::BlockId,
        chunk::{Chunk, ChunkPos},
    };
    use glam::IVec3;
    use std::collections::HashMap;

    /// Вода озёр и рек держится берегами: рядом с водой по горизонтали нет воздуха.
    #[test]
    fn lake_and_river_water_does_not_hang() {
        let generator = TerrainGenerator::new(42);
        // Первые несколько озёр около начала мира.
        let lakes: Vec<(i32, i32)> = (-6..6)
            .flat_map(|z| (-6..6).map(move |x| (x, z)))
            .filter_map(|(x, z)| {
                let (center, radius) = generator.lake_site(&LAKES, x, z)?;
                generator.lake(center, radius, false)?;
                Some((center.0 as i32 / 16, center.1 as i32 / 16))
            })
            .take(3)
            .collect();
        assert!(!lakes.is_empty(), "нет озёр около начала мира");
        for (cx, cz) in lakes {
            let chunks: HashMap<ChunkPos, Chunk> = (-4..=4)
                .flat_map(|dz| (-4..=4).map(move |dx| (cx + dx, cz + dz)))
                .flat_map(|(x, z)| generator.generate_column(x, z))
                .collect();
            let block = |pos: IVec3| {
                let (chunk, local) = ChunkPos::split(pos);
                chunks
                    .get(&chunk)
                    .map_or(BlockId::AIR, |chunk| chunk.get_local(local))
            };
            let mut lake_water = 0;
            for z in (cz - 3) * 16..(cz + 4) * 16 {
                for x in (cx - 3) * 16..(cx + 4) * 16 {
                    for y in SEA_LEVEL - 30..140 {
                        let pos = IVec3::new(x, y, z);
                        if block(pos) != BlockId::WATER {
                            continue;
                        }
                        lake_water += (y > SEA_LEVEL) as u32;
                        for side in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
                            assert_ne!(block(pos + side), BlockId::AIR, "вода висит у {pos}");
                        }
                    }
                }
            }
            assert!(lake_water > 0);
        }
    }

    /// В вулканической зоне бывают лавовые озёра; лава, как и вода, держится берегами.
    #[test]
    fn lava_lakes_exist_and_do_not_hang() {
        let generator = TerrainGenerator::new(42);
        let (center, level) = (-150..150)
            .flat_map(|z| (-150..150).map(move |x| (x, z)))
            .find_map(|(x, z)| {
                let (center, radius) = generator.lake_site(&LAVA_POOLS, x, z)?;
                let lake = generator.lake(center, radius, true)?;
                lake.lava.then_some((center, lake.level))
            })
            .expect("лавовый пруд в квадрате 38 км");
        let (cx, cz) = (center.0 as i32 / 16, center.1 as i32 / 16);
        let chunks: HashMap<ChunkPos, Chunk> = (-4..=4)
            .flat_map(|dz| (-4..=4).map(move |dx| (cx + dx, cz + dz)))
            .flat_map(|(x, z)| generator.generate_column(x, z))
            .collect();
        let block = |pos: IVec3| {
            let (chunk, local) = ChunkPos::split(pos);
            chunks
                .get(&chunk)
                .map_or(BlockId::AIR, |chunk| chunk.get_local(local))
        };
        let mut lava = 0;
        for z in (cz - 3) * 16..(cz + 4) * 16 {
            for x in (cx - 3) * 16..(cx + 4) * 16 {
                for y in level - 30..=level {
                    let pos = IVec3::new(x, y, z);
                    if block(pos) != BlockId::LAVA {
                        continue;
                    }
                    lava += 1;
                    for side in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z, IVec3::NEG_Y] {
                        assert_ne!(block(pos + side), BlockId::AIR, "лава висит у {pos}");
                        assert!(!block(pos + side).is_water(), "лава у воды в {pos}");
                    }
                }
            }
        }
        assert!(lava > 20, "{lava}");
    }

    #[test]
    fn spawn_is_on_dry_land() {
        let generator = TerrainGenerator::new(42);
        let spawn = generator.spawn_point();
        let relief = generator.relief(spawn.x, spawn.z);
        assert!(relief.height > relief.water as f32);
    }

    /// Распределение высот на квадрате 8×8 км:
    /// `cargo test --release terrain_histogram -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn terrain_histogram() {
        let generator = TerrainGenerator::new(42);
        let mut heights = Vec::new();
        let mut water = 0;
        for z in (-4096..4096).step_by(16) {
            for x in (-4096..4096).step_by(16) {
                let relief = generator.relief(x, z);
                if relief.height < relief.water as f32 {
                    water += 1;
                } else {
                    heights.push(relief.height);
                }
            }
        }
        heights.sort_by(f32::total_cmp);
        let total = heights.len() + water;
        let percentile = |p: f32| heights[((heights.len() - 1) as f32 * p) as usize];
        println!("под водой {:.0}%", water as f32 * 100.0 / total as f32);
        println!(
            "суша: p10 {:.0}, p50 {:.0}, p90 {:.0}, p99 {:.0}, макс {:.0}",
            percentile(0.1),
            percentile(0.5),
            percentile(0.9),
            percentile(0.99),
            heights.last().unwrap()
        );
        for band in (60..300).step_by(20) {
            let count = heights
                .iter()
                .filter(|&&h| h >= band as f32 && h < (band + 20) as f32)
                .count();
            println!(
                "  {band}–{}: {:.1}%",
                band + 20,
                count as f32 * 100.0 / total as f32
            );
        }
    }
}

#[cfg(test)]
mod relief_map {
    use super::*;

    /// Гипсометрическая карта для настройки рельефа: цвет по высоте, вода по глубине.
    /// `cargo test --release relief_map -- --ignored`, `MAP_SCALE=n` — блоков на пиксель
    /// (по умолчанию 8) → `target/relief-map.png`.
    #[test]
    #[ignore]
    fn relief_map() {
        const SIZE: i32 = 1024;
        let scale: i32 = std::env::var("MAP_SCALE")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(8);
        let generator = TerrainGenerator::new(42);
        let rows: Vec<Vec<Relief>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..SIZE)
                .collect::<Vec<_>>()
                .chunks(64)
                .map(|rows| {
                    let generator = &generator;
                    let rows = rows.to_vec();
                    scope.spawn(move || {
                        rows.iter()
                            .map(|&row| {
                                (0..SIZE)
                                    .map(|column| {
                                        generator.relief(
                                            (column - SIZE / 2) * scale,
                                            (row - SIZE / 2) * scale,
                                        )
                                    })
                                    .collect()
                            })
                            .collect::<Vec<Vec<Relief>>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .flat_map(|handle| handle.join().unwrap())
                .collect()
        });
        let stops = [
            (63.0, [70.0, 140.0, 60.0]),
            (80.0, [120.0, 170.0, 80.0]),
            (110.0, [200.0, 190.0, 110.0]),
            (150.0, [170.0, 120.0, 70.0]),
            (200.0, [130.0, 110.0, 105.0]),
            (260.0, [250.0, 250.0, 250.0]),
        ];
        let mut pixels = Vec::with_capacity((SIZE * SIZE * 4) as usize);
        for (row, line) in rows.iter().enumerate() {
            for (column, relief) in line.iter().enumerate() {
                let color = if relief.height < relief.water as f32 {
                    let depth = ((relief.water as f32 - relief.height) / 40.0).min(1.0);
                    let lake = relief.water != SEA_LEVEL;
                    if lake {
                        [40.0, 170.0 - 60.0 * depth, 220.0]
                    } else {
                        [
                            50.0 - 30.0 * depth,
                            110.0 - 70.0 * depth,
                            200.0 - 80.0 * depth,
                        ]
                    }
                } else {
                    let h = relief.height;
                    let index = stops
                        .iter()
                        .position(|(level, _)| h < *level)
                        .unwrap_or(stops.len());
                    let base = if index == 0 {
                        stops[0].1
                    } else if index == stops.len() {
                        stops[stops.len() - 1].1
                    } else {
                        let ((l0, c0), (l1, c1)) = (stops[index - 1], stops[index]);
                        let t = (h - l0) / (l1 - l0);
                        std::array::from_fn(|k| c0[k] + (c1[k] - c0[k]) * t)
                    };
                    // Светотень с северо-запада.
                    let west = if column > 0 {
                        line[column - 1].height
                    } else {
                        h
                    };
                    let north = if row > 0 {
                        rows[row - 1][column].height
                    } else {
                        h
                    };
                    let shade =
                        (1.0 + (2.0 * h - west - north) / scale as f32 * 0.08).clamp(0.6, 1.4);
                    base.map(|c| c * shade)
                };
                pixels.extend(color.map(|c| c.clamp(0.0, 255.0) as u8));
                pixels.push(255);
            }
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/relief-map.png");
        crate::world::map::save_png(&path, SIZE as u32, &pixels).unwrap();
        println!("карта высот: {}", path.display());
    }
}

#[cfg(test)]
mod zones {
    use super::*;

    /// Доли особых зон на квадрате 16×16 км и ближайшие к началу мира места с ними —
    /// куда смотреть превью: `cargo test --release terrain_zones -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn terrain_zones() {
        let generator = TerrainGenerator::new(42);
        let (mut arid, mut mesa, mut overhang, mut total) = (0, 0, 0, 0);
        for z in (-8192..8192).step_by(64) {
            for x in (-8192..8192).step_by(64) {
                let climate = generator.climate(x, z);
                total += 1;
                arid += (climate.aridity() > 0.5) as u32;
                mesa += (generator.mesa_zone(x, z, &climate) > 0.5) as u32;
                overhang += (generator.overhang(x, z, &climate) > 0.5) as u32;
            }
        }
        let share = |count: u32| count as f32 * 100.0 / total as f32;
        let nearest = |found: &dyn Fn(i32, i32) -> bool| {
            (0..200).find_map(|ring: i32| {
                (-ring..=ring)
                    .flat_map(|i| [(i, -ring), (i, ring), (-ring, i), (ring, i)])
                    .map(|(x, z)| (x * 32, z * 32))
                    .find(|&(x, z)| found(x, z))
            })
        };
        // Доли биомов по сетке с шагом 64 блока.
        let mut biomes: std::collections::HashMap<&str, u32> = Default::default();
        for z in (-8192..8192).step_by(64) {
            for x in (-8192..8192).step_by(64) {
                *biomes
                    .entry(generator.column_info(x, z).biome.name())
                    .or_default() += 1;
            }
        }
        let mut biomes: Vec<_> = biomes.into_iter().collect();
        biomes.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        for (name, count) in &biomes {
            println!("  {name}: {:.1}%", share(*count));
        }
        println!("биомов: {}", biomes.len());
        if std::env::var("BIOME_SPOTS").is_ok() {
            for (name, _) in &biomes {
                let spot = nearest(&|x, z| generator.column_info(x, z).biome.name() == *name);
                println!("  ближайшее «{name}»: {spot:?}");
            }
        }
        println!(
            "сухо {:.1}%, месы {:.1}%, навесы {:.1}%",
            share(arid),
            share(mesa),
            share(overhang)
        );
        println!(
            "ближайшее ущелье {:?}",
            nearest(&|x, z| generator
                .ravine(x, z, generator.column_info(x, z))
                .is_some())
        );
        let lake = (0..12)
            .flat_map(|ring: i32| {
                (-ring..=ring).flat_map(move |i| [(i, -ring), (i, ring), (-ring, i), (ring, i)])
            })
            .find_map(|(x, z)| generator.cave_lake_in_cell(x, z));
        println!(
            "ближайшее подземное озеро {:?}",
            lake.map(|lake| lake.center)
        );
        println!(
            "ближайшая меса {:?}",
            nearest(&|x, z| generator.mesa_zone(x, z, &generator.climate(x, z)) > 0.9)
        );
        println!(
            "ближайшие навесы не в пустыне {:?}",
            nearest(&|x, z| {
                let climate = generator.climate(x, z);
                generator.overhang(x, z, &climate) > 0.8 && climate.aridity() < 0.1
            })
        );
    }
}
