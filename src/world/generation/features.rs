//! Детали рельефа: пещеры, рудные жилы, трава и цветы, деревья.

use glam::IVec3;

use super::{
    Biome, ColumnBuilder, ColumnInfo, STONE_LEVEL, Surface, TerrainGenerator, smoothstep,
    trees::{Blueprint, MAX_REACH, Tree, TreeKind},
};
use crate::world::{
    WORLD_MIN_Y,
    block::{BlockId, BlockShape, Facing},
    chunk::CHUNK_SIZE,
    noise::{SplitMix64, derive_seed, hash2},
};

/// Пещеры ниже этого уровня залиты лавой.
pub(super) const LAVA_LEVEL: i32 = WORLD_MIN_Y + 10;

/// Окаменелость — в одном столбце пустыни из стольких.
const FOSSIL_ONE_IN: u64 = 12;
/// Доля столбцов тайги с черничным кустом.
const BERRY_BUSHES: f32 = 0.006;

/// Деревья ставятся не чаще одного на клетку `TREE_CELL × TREE_CELL`.
const TREE_CELL: i32 = 6;
/// Кусты, валуны и поваленные стволы — не чаще одного на клетку `DECOR_CELL × DECOR_CELL`;
/// они не выступают от места дальше `MAX_REACH`, как и деревья.
const DECOR_CELL: i32 = 10;
/// Насколько выше рельефа искать верх столба для снега (самые высокие кроны).
const SNOW_SCAN_ABOVE: i32 = 40;

/// Дерево для дальнего рельефа: ствол (углы `[min, max)`) и его блок, крона (углы
/// габаритов листвы и блок листвы).
pub struct TreeBox {
    pub trunk: (IVec3, IVec3),
    pub wood: BlockId,
    pub crown: Option<(IVec3, IVec3, BlockId)>,
}

/// Доля листьев кроны, с которых свисает лиана.
const VINE_SHARE: u64 = 9;
/// Самая длинная лиана.
const MAX_VINE: u64 = 8;

/// Лианы с края кроны: с части листьев в свободную соседнюю клетку сбоку свисает плеть
/// до земли или до `MAX_VINE` блоков. Лиана — в одной вертикали, решает только её столбец;
/// лиана не дальше `MAX_REACH` от ствола — соседние столбцы видят то же дерево.
fn hang_vines(column: &mut ColumnBuilder, tree: &Tree, blueprint: &Blueprint) {
    const SIDES: [(IVec3, Facing); 4] = [
        (IVec3::X, Facing::East),
        (IVec3::NEG_X, Facing::West),
        (IVec3::Z, Facing::South),
        (IVec3::NEG_Z, Facing::North),
    ];
    for &(leaf, leaves) in &blueprint.leaves {
        let hash = hash2(tree.seed ^ leaf.y as u64, leaf.x, leaf.z);
        if hash % 100 >= VINE_SHARE {
            continue;
        }
        let (side, facing) = SIDES[(hash >> 8) as usize % 4];
        let start = leaf + side;
        let offset = start - tree.base;
        if offset.x.abs() > MAX_REACH || offset.z.abs() > MAX_REACH {
            continue;
        }
        // Лист в этом столбце должен стоять на месте; в соседнем — по чертежу.
        if column.get(leaf).is_some_and(|block| block != leaves) {
            continue;
        }
        let length = 2 + (hash >> 16) % (MAX_VINE - 1);
        for i in 0..length as i32 {
            let cell = start - IVec3::Y * i;
            if column.get(cell) != Some(BlockId::AIR) {
                break;
            }
            column.set(cell, BlockId::vine(facing));
        }
    }
}

/// Ком (листвы или камня) с неровным краем: эллипсоид с радиусами `rx`, `ry`.
fn push_blob(
    out: &mut Vec<(IVec3, BlockId)>,
    center: IVec3,
    rx: f32,
    ry: f32,
    block: BlockId,
    seed: u64,
) {
    let (reach_x, reach_y) = (rx.ceil() as i32, ry.ceil() as i32);
    for dy in -reach_y..=reach_y {
        for dz in -reach_x..=reach_x {
            for dx in -reach_x..=reach_x {
                let (fx, fy, fz) = (dx as f32 / rx, dy as f32 / ry, dz as f32 / rx);
                let pos = center + IVec3::new(dx, dy, dz);
                let jitter = (hash2(seed ^ pos.y as u64, pos.x, pos.z) % 1000) as f32 / 1000.0;
                if fx * fx + fy * fy + fz * fz < 1.0 - 0.45 * jitter {
                    out.push((pos, block));
                }
            }
        }
    }
}

struct OreKind {
    block: BlockId,
    /// Попыток заложить жилу на столбец чанков.
    attempts: u32,
    min_y: i32,
    max_y: i32,
    /// Шагов случайного блуждания, из которых складывается жила.
    vein_size: u32,
    /// Ставить на каждом шаге куб 2×2×2, а не один блок: крупные линзы пород.
    thick: bool,
}

/// Число попыток пропорционально высоте слоя: плотность руд в камне — как была
/// при мире от 0 до 128; редкие руды — глубже.
const ORES: [OreKind; 4] = [
    OreKind {
        block: BlockId::COAL_ORE,
        attempts: 20,
        min_y: 0,
        max_y: 120,
        vein_size: 12,
        thick: false,
    },
    OreKind {
        block: BlockId::IRON_ORE,
        attempts: 23,
        min_y: WORLD_MIN_Y + 16,
        max_y: 64,
        vein_size: 8,
        thick: false,
    },
    OreKind {
        block: BlockId::GOLD_ORE,
        attempts: 8,
        min_y: WORLD_MIN_Y + 5,
        max_y: 16,
        vein_size: 7,
        thick: false,
    },
    OreKind {
        block: BlockId::DIAMOND_ORE,
        attempts: 5,
        min_y: WORLD_MIN_Y + 5,
        max_y: 0,
        vein_size: 6,
        thick: false,
    },
];

/// Линзы гранита, диорита и андезита в камне выше глубинного сланца.
const STONE_LENSES: [OreKind; 3] = [
    OreKind {
        block: BlockId::GRANITE,
        attempts: 4,
        min_y: 0,
        max_y: 150,
        vein_size: 16,
        thick: true,
    },
    OreKind {
        block: BlockId::DIORITE,
        attempts: 4,
        min_y: 0,
        max_y: 150,
        vein_size: 16,
        thick: true,
    },
    OreKind {
        block: BlockId::ANDESITE,
        attempts: 4,
        min_y: 0,
        max_y: 150,
        vein_size: 16,
        thick: true,
    },
];

/// Куб 2×2×2 от точки.
const CUBE: [IVec3; 8] = [
    IVec3::new(0, 0, 0),
    IVec3::new(1, 0, 0),
    IVec3::new(0, 1, 0),
    IVec3::new(1, 1, 0),
    IVec3::new(0, 0, 1),
    IVec3::new(1, 0, 1),
    IVec3::new(0, 1, 1),
    IVec3::new(1, 1, 1),
];

const DIRECTIONS: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

/// Шаг решётки шумов пещер в блоках: между узлами — трилинейная интерполяция.
/// Шумы плавные (масштабы 12–64 блока), а считать их в каждом блоке было главной
/// ценой генерации.
const CAVE_STEP: i32 = 4;

/// Шумы в узлах решётки над областью: полости («сыр»), два шума туннелей и форма навесов
/// (трёхмерная плотность у поверхности; считается, только если навесы нужны).
pub(super) struct CaveField {
    /// Первый узел (в шагах решётки) и число узлов по осям.
    min: IVec3,
    size: IVec3,
    values: Vec<[f32; 4]>,
}

impl CaveField {
    /// Узлы, покрывающие блоки от `min` до `max` включительно.
    pub(super) fn new(
        generator: &TerrainGenerator,
        min: IVec3,
        max: IVec3,
        overhangs: bool,
    ) -> Self {
        let first = min.div_euclid(IVec3::splat(CAVE_STEP));
        let size = max.div_euclid(IVec3::splat(CAVE_STEP)) - first + IVec3::splat(2);
        let mut values = Vec::with_capacity((size.x * size.y * size.z) as usize);
        for nz in 0..size.z {
            for ny in 0..size.y {
                for nx in 0..size.x {
                    let node = (first + IVec3::new(nx, ny, nz)) * CAVE_STEP;
                    values.push(generator.cave_noise(node, overhangs));
                }
            }
        }
        Self {
            min: first,
            size,
            values,
        }
    }

    /// Шумы на вертикали `(x, z)` внутри области: по горизонтали интерполируются
    /// узлы каждого уровня, по высоте — уже `CaveColumn::sample`.
    pub(super) fn column(&self, x: i32, z: i32) -> CaveColumn {
        let step = CAVE_STEP as f32;
        let (nx, nz) = (
            x.div_euclid(CAVE_STEP) - self.min.x,
            z.div_euclid(CAVE_STEP) - self.min.z,
        );
        let (tx, tz) = (
            x.rem_euclid(CAVE_STEP) as f32 / step,
            z.rem_euclid(CAVE_STEP) as f32 / step,
        );
        let at = |dx: i32, ny: i32, dz: i32| {
            self.values[(((nz + dz) * self.size.y + ny) * self.size.x + nx + dx) as usize]
        };
        let levels = (0..self.size.y)
            .map(|ny| {
                let corners = [at(0, ny, 0), at(1, ny, 0), at(0, ny, 1), at(1, ny, 1)];
                std::array::from_fn(|k| {
                    lerp(
                        lerp(corners[0][k], corners[1][k], tx),
                        lerp(corners[2][k], corners[3][k], tx),
                        tz,
                    )
                })
            })
            .collect();
        CaveColumn {
            first_level: self.min.y,
            levels,
        }
    }
}

/// Подземное озеро: эллипсоидный зал (центр, радиусы) и уровень воды в нём.
pub(super) struct CaveLake {
    pub center: (f32, f32, f32),
    rx: f32,
    ry: f32,
    level: i32,
}

/// Во столько раз шире зала оболочка, где ниже уровня воды другие пещеры не режутся.
const LAKE_SHELL: f32 = 1.7;
/// Подземные озёра — не чаще одного на клетку `CAVE_LAKE_CELL × CAVE_LAKE_CELL`.
const CAVE_LAKE_CELL: i32 = 112;

/// Ущелье в одной вертикали: от `bottom` до `top`, расстояние до оси и полуширина
/// (в единицах шума).
#[derive(Clone, Copy)]
pub(super) struct Ravine {
    bottom: i32,
    top: i32,
    distance: f32,
    width: f32,
}

/// Всё про пещеры одной вертикали (см. `TerrainGenerator::carve`).
pub(super) struct CaveSite<'a> {
    pub noise: CaveColumn,
    x: i32,
    z: i32,
    ravine: Option<Ravine>,
    /// Озёра, чьи залы с оболочкой задевают эту вертикаль (обычно ни одного).
    lakes: Vec<&'a CaveLake>,
}

/// Шумы пещер на одной вертикали по уровням решётки.
pub(super) struct CaveColumn {
    first_level: i32,
    levels: Vec<[f32; 4]>,
}

impl CaveColumn {
    pub(super) fn sample(&self, y: i32) -> [f32; 4] {
        let level = (y.div_euclid(CAVE_STEP) - self.first_level) as usize;
        let t = y.rem_euclid(CAVE_STEP) as f32 / CAVE_STEP as f32;
        let (below, above) = (self.levels[level], self.levels[level + 1]);
        std::array::from_fn(|k| lerp(below[k], above[k], t))
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

impl TerrainGenerator {
    /// Шумы пещер (и навесов) в точке — узле решётки.
    fn cave_noise(&self, pos: IVec3, overhangs: bool) -> [f32; 4] {
        let (fx, fy, fz) = (pos.x as f32, pos.y as f32, pos.z as f32);
        let cheese = self.cave_cheese.noise3(fx / 48.0, fy / 28.0, fz / 48.0)
            + 0.25 * self.cave_cheese.noise3(fx / 16.0, fy / 12.0, fz / 16.0);
        let a = self.cave_tunnel_a.noise3(fx / 64.0, fy / 40.0, fz / 64.0);
        let b = self.cave_tunnel_b.noise3(fx / 64.0, fy / 40.0, fz / 64.0);
        // Навесы: по вертикали шум мельче, чем по горизонтали, — полки и арки.
        let shape = if overhangs {
            self.overhangs.noise3(fx / 36.0, fy / 14.0, fz / 36.0) * 1.6
                + 0.3 * self.overhangs.noise3(fx / 13.0, fy / 7.0, fz / 13.0)
        } else {
            0.0
        };
        [cheese, a, b, shape]
    }

    /// Вырезана ли в этой клетке пещера (воздух, вода подземного озера, лава). Чистая
    /// функция координат: деревья соседних столбцов по ней проверяют, есть ли под ними
    /// земля. Генерация столбца считает то же самое по общей решётке (`carve`) — с теми же
    /// операциями, поэтому результат совпадает.
    pub(super) fn is_cave(&self, x: i32, y: i32, z: i32, info: ColumnInfo) -> bool {
        let pos = IVec3::new(x, y, z);
        let field = CaveField::new(self, pos, pos, false);
        let lakes = self.cave_lakes_near(pos, pos);
        let site = self.cave_site(&field, x, z, info, &lakes);
        self.carve(&site, y, info).is_some()
    }

    /// Пещеры вертикали `(x, z)`: шумы решётки, ущелье и подземные озёра из `lakes`,
    /// которые её задевают.
    pub(super) fn cave_site<'a>(
        &self,
        field: &CaveField,
        x: i32,
        z: i32,
        info: ColumnInfo,
        lakes: &'a [CaveLake],
    ) -> CaveSite<'a> {
        CaveSite {
            noise: field.column(x, z),
            x,
            z,
            ravine: self.ravine(x, z, info),
            lakes: lakes
                .iter()
                .filter(|lake| {
                    let (dx, dz) = (x as f32 - lake.center.0, z as f32 - lake.center.2);
                    dx * dx + dz * dz < (lake.rx * LAKE_SHELL) * (lake.rx * LAKE_SHELL)
                })
                .collect(),
        }
    }

    /// Что вырезано в клетке на высоте `y`: воздух, вода или лава; `None` — порода.
    pub(super) fn carve(&self, site: &CaveSite, y: i32, info: ColumnInfo) -> Option<BlockId> {
        if y <= WORLD_MIN_Y + 4 {
            return None;
        }
        let [cheese, a, b, _] = site.noise.sample(y);
        let open = || {
            Some(if y <= LAVA_LEVEL {
                BlockId::LAVA
            } else {
                BlockId::AIR
            })
        };

        // Подземные озёра: зал, ниже уровня — вода; вокруг воды другие пещеры не режутся,
        // чтобы вода не повисла стеной.
        for lake in &site.lakes {
            let (dx, dz) = (site.x as f32 - lake.center.0, site.z as f32 - lake.center.2);
            let dy = y as f32 - lake.center.1;
            let distance =
                (dx * dx + dz * dz) / (lake.rx * lake.rx) + dy * dy / (lake.ry * lake.ry);
            if distance < 1.0 - 0.12 * cheese {
                return Some(if y <= lake.level {
                    BlockId::WATER
                } else {
                    BlockId::AIR
                });
            }
            if distance < LAKE_SHELL * LAKE_SHELL && y <= lake.level + 1 {
                return None;
            }
        }

        // Ущелье: узкая трещина от поверхности, книзу уже.
        if let Some(ravine) = site.ravine
            && (ravine.bottom..=ravine.top).contains(&y)
        {
            let t = (y - ravine.bottom) as f32 / (ravine.top - ravine.bottom) as f32;
            if ravine.distance < ravine.width * (0.25 + 0.75 * libm::powf(t, 0.7)) {
                return open();
            }
        }

        // Не вскрывать дно океанов и пляжи: вода не течёт и повисла бы стеной.
        if info.height <= info.water + 2 && y > info.height - 6 {
            return None;
        }

        // Полости: крупный 3D-шум, к глубине чаще; у поверхности их нет.
        let depth = info.height - y;
        if depth > 6 {
            let deep = smoothstep(6.0, 40.0, depth as f32);
            if cheese > 0.62 - 0.14 * deep {
                return open();
            }
        }

        // Туннели — пересечение двух нулевых поверхностей шума; могут выходить на поверхность.
        if a.abs() < 0.035 && b.abs() < 0.035 {
            return open();
        }
        None
    }

    /// Ущелье в вертикали `(x, z)`, если оно здесь проходит: по нулевой линии своего шума
    /// в районах, где ущелья есть; не у воды.
    pub(super) fn ravine(&self, x: i32, z: i32, info: ColumnInfo) -> Option<Ravine> {
        if info.height <= info.water + 8 {
            return None;
        }
        let (fx, fz) = (x as f32, z as f32);
        let region = self.ravines.fbm2(fx / 700.0 + 50.0, fz / 700.0, 2);
        if region < 0.2 {
            return None;
        }
        let width = 0.0095 * smoothstep(0.2, 0.35, region);
        let distance = self.ravines.fbm2(fx / 260.0, fz / 260.0, 3).abs();
        if distance >= width {
            return None;
        }
        let depth = 38.0 + 22.0 * self.details.noise2(fx / 90.0, fz / 90.0);
        Some(Ravine {
            bottom: info.height - depth as i32,
            top: info.height + 1,
            distance,
            width,
        })
    }

    /// Подземное озеро клетки своей сетки: зал под землёй с водой до середины.
    pub(super) fn cave_lake_in_cell(&self, cell_x: i32, cell_z: i32) -> Option<CaveLake> {
        let mut rng = SplitMix64(hash2(derive_seed(self.seed, 505), cell_x, cell_z));
        if rng.next() % 100 >= 35 {
            return None;
        }
        let unit = |rng: &mut SplitMix64| (rng.next() % 10_000) as f32 / 10_000.0;
        let rx = 9.0 + 7.0 * unit(&mut rng);
        let ry = 5.0 + 3.0 * unit(&mut rng);
        let margin = rx * LAKE_SHELL + 2.0;
        let span = CAVE_LAKE_CELL as f32 - 2.0 * margin;
        let x = (cell_x * CAVE_LAKE_CELL) as f32 + margin + span * unit(&mut rng);
        let z = (cell_z * CAVE_LAKE_CELL) as f32 + margin + span * unit(&mut rng);
        let y = -44.0 + 60.0 * unit(&mut rng);
        // Вместе с оболочкой — под поверхностью и над лавой.
        let surface = self.terrain(x as i32, z as i32).0;
        if (y + ry * LAKE_SHELL) as i32 + 8 > surface
            || (y - ry * LAKE_SHELL) as i32 <= LAVA_LEVEL + 2
        {
            return None;
        }
        Some(CaveLake {
            center: (x, y, z),
            rx,
            ry,
            level: y.floor() as i32,
        })
    }

    /// Подземные озёра, чьи залы с оболочкой могут задеть блоки от `min` до `max`.
    pub(super) fn cave_lakes_near(&self, min: IVec3, max: IVec3) -> Vec<CaveLake> {
        let reach = (16.0 * LAKE_SHELL) as i32 + 2;
        let mut lakes = Vec::new();
        for cell_z in
            (min.z - reach).div_euclid(CAVE_LAKE_CELL)..=(max.z + reach).div_euclid(CAVE_LAKE_CELL)
        {
            for cell_x in (min.x - reach).div_euclid(CAVE_LAKE_CELL)
                ..=(max.x + reach).div_euclid(CAVE_LAKE_CELL)
            {
                lakes.extend(self.cave_lake_in_cell(cell_x, cell_z));
            }
        }
        lakes
    }

    /// Окаменелость столбца (пустыня и бесплодные земли, один столбец из `FOSSIL_ONE_IN`):
    /// костяные блоки скелета под поверхностью — целиком внутри столбца, поэтому соседи
    /// не нужны. Ставятся только в камень и грунт (в пещере — висят в стене).
    pub(super) fn place_fossils(&self, column: &mut ColumnBuilder, infos: &[ColumnInfo]) {
        for (pos, block) in self.fossil(column.origin, infos) {
            if column.get(pos).is_some_and(|old| old.is_opaque() && old != BlockId::BEDROCK) {
                column.set(pos, block);
            }
        }
    }

    /// Кости скелета в столбце с углом `origin`: позвоночник вдоль оси, рёбра дугой вниз
    /// у каждого второго позвонка, череп кубом на конце.
    fn fossil(&self, origin: IVec3, infos: &[ColumnInfo]) -> Vec<(IVec3, BlockId)> {
        let size = CHUNK_SIZE as i32;
        let center = &infos[(size / 2 * size + size / 2) as usize];
        if !matches!(center.biome, Biome::Desert | Biome::Badlands) {
            return Vec::new();
        }
        let hash = hash2(derive_seed(self.seed, 811), origin.x, origin.z);
        if !hash.is_multiple_of(FOSSIL_ONE_IN) {
            return Vec::new();
        }
        let hash = hash / FOSSIL_ONE_IN;
        let length = 7 + (hash % 3) as i32;
        let depth = 8 + (hash / 3 % 10) as i32;
        let along_x = hash & 0x100 == 0;
        let start = 2 + (hash / 30 % 3) as i32;
        let place = |a: i32, side: i32, dy: i32| {
            let (lx, lz) = if along_x {
                (start + a, size / 2 + side)
            } else {
                (size / 2 + side, start + a)
            };
            origin + IVec3::new(lx, center.height - depth + dy, lz)
        };
        let mut bones = Vec::new();
        for a in 0..length {
            bones.push((place(a, 0, 0), BlockId::BONE_BLOCK));
            if a % 2 == 1 && a + 2 < length {
                for (side, dy) in [(1, 0), (2, -1), (3, -2)] {
                    bones.push((place(a, side, dy), BlockId::BONE_BLOCK));
                    bones.push((place(a, -side, dy), BlockId::BONE_BLOCK));
                }
            }
        }
        for dy in 0..2 {
            for side in 0..2 {
                bones.push((place(length + 1, side, dy), BlockId::BONE_BLOCK));
                bones.push((place(length, side, dy), BlockId::BONE_BLOCK));
            }
        }
        bones
    }

    /// Жилы закладываются в столбце и восьми соседях — жила соседа может зайти в этот столбец.
    pub(super) fn place_ores(&self, column: &mut ColumnBuilder) {
        let center = IVec3::new(
            column.origin.x.div_euclid(CHUNK_SIZE as i32),
            0,
            column.origin.z.div_euclid(CHUNK_SIZE as i32),
        );
        for dz in -1..=1 {
            for dx in -1..=1 {
                let (cx, cz) = (center.x + dx, center.z + dz);
                // Сначала линзы пород, потом руды: руда не заменяет гранит.
                for (kind, ore) in STONE_LENSES.iter().chain(&ORES).enumerate() {
                    for attempt in 0..ore.attempts {
                        let salt = 1000 + kind as u64 * 100 + attempt as u64;
                        let mut rng = SplitMix64(hash2(derive_seed(self.seed, salt), cx, cz));
                        let mut pos = IVec3::new(
                            cx * CHUNK_SIZE as i32 + (rng.next() % CHUNK_SIZE as u64) as i32,
                            ore.min_y + (rng.next() % (ore.max_y - ore.min_y + 1) as u64) as i32,
                            cz * CHUNK_SIZE as i32 + (rng.next() % CHUNK_SIZE as u64) as i32,
                        );
                        let cells: &[IVec3] = if ore.thick { &CUBE } else { &[IVec3::ZERO] };
                        for _ in 0..ore.vein_size {
                            for &cell in cells {
                                let at = pos + cell;
                                // Руды — и в глубинном сланце, линзы пород — только в камне.
                                match column.get(at) {
                                    Some(BlockId::STONE) => column.set(at, ore.block),
                                    Some(BlockId::DEEPSLATE) if !ore.thick => {
                                        column.set(at, ore.block)
                                    }
                                    _ => {}
                                }
                            }
                            pos += DIRECTIONS[(rng.next() % 6) as usize];
                        }
                    }
                }
            }
        }
    }

    /// Высокая трава, папоротники и цветы на почве, сухие кусты на песке; на остальной
    /// открытой траве — низкая трава (её пучки рисуются вблизи).
    pub(super) fn place_ground_cover(&self, column: &mut ColumnBuilder, infos: &[ColumnInfo]) {
        let salt = derive_seed(self.seed, 77);
        for (index, info) in infos.iter().enumerate() {
            // Кувшинки на мелкой воде болота.
            if info.biome == Biome::Swamp && info.height < info.water {
                let x = column.origin.x + (index % CHUNK_SIZE) as i32;
                let z = column.origin.z + (index / CHUNK_SIZE) as i32;
                let above = IVec3::new(x, info.water + 1, z);
                let roll = hash2(salt ^ 5, x, z) % 100;
                if !info.frozen
                    && info.water - info.height <= 3
                    && roll < 14
                    && column.get(above) == Some(BlockId::AIR)
                {
                    column.set(above, BlockId::LILY_PAD);
                }
                continue;
            }
            // Доля трав, доля цветов, какая «трава» растёт в биоме и доля низкой травы на
            // оставшейся траве.
            let (grass, flowers, herb, short) = match info.biome {
                Biome::Plains => (0.25, 0.04, BlockId::TALL_GRASS, 0.75),
                Biome::FlowerMeadow => (0.2, 0.3, BlockId::TALL_GRASS, 0.75),
                Biome::Forest | Biome::BirchForest => (0.12, 0.02, BlockId::TALL_GRASS, 0.6),
                Biome::DarkForest => (0.1, 0.0, BlockId::FERN, 0.45),
                Biome::AutumnForest => (0.1, 0.02, BlockId::TALL_GRASS, 0.5),
                Biome::Jungle => (0.4, 0.0, BlockId::FERN, 0.5),
                Biome::Swamp => (0.3, 0.01, BlockId::TALL_GRASS, 0.6),
                Biome::Savanna => (0.45, 0.015, BlockId::TALL_GRASS, 0.6),
                Biome::Taiga | Biome::SnowyTaiga => (0.12, 0.0, BlockId::FERN, 0.45),
                Biome::OldGrowthTaiga => (0.22, 0.0, BlockId::FERN, 0.4),
                Biome::AlpineMeadow => (0.25, 0.12, BlockId::TALL_GRASS, 0.65),
                Biome::Crags => (0.05, 0.0, BlockId::TALL_GRASS, 0.35),
                Biome::Desert | Biome::Badlands => (0.02, 0.0, BlockId::DEAD_BUSH, 0.0),
                _ => continue,
            };
            let x = column.origin.x + (index % CHUNK_SIZE) as i32;
            let z = column.origin.z + (index / CHUNK_SIZE) as i32;
            // На травяном полублоке растение стоит клеткой выше (меш опускает его на полублок).
            let mut ground = surface(column, x, info.height, z);
            let soil = if herb == BlockId::DEAD_BUSH {
                matches!(column.get(ground), Some(BlockId::SAND | BlockId::RED_SAND))
            } else if column.get(ground + IVec3::Y) == Some(BlockId::GRASS_SLAB) {
                ground += IVec3::Y;
                true
            } else {
                matches!(
                    column.get(ground),
                    Some(BlockId::GRASS | BlockId::DRY_GRASS | BlockId::PODZOL | BlockId::MOSS_BLOCK)
                )
            };
            if !soil || column.get(ground + IVec3::Y) != Some(BlockId::AIR) {
                continue;
            }

            let hash = hash2(salt, x, z);
            let roll = (hash & 0xffff) as f32 / 65535.0;
            let plant = if roll < flowers {
                self.flower(info.biome, x, z)
            } else if roll < flowers + grass {
                // В джунглях и тёмном лесу папоротник вперемешку с травой.
                if herb == BlockId::FERN && hash & 0x20000 == 0 {
                    BlockId::TALL_GRASS
                } else {
                    herb
                }
            } else if ((hash >> 20) & 0xffff) as f32 / 65535.0 < short
                && matches!(column.get(ground), Some(BlockId::GRASS | BlockId::GRASS_SLAB))
            {
                BlockId::SHORT_GRASS
            } else {
                continue;
            };
            column.set(ground + IVec3::Y, plant);
        }
    }

    /// Снежный покров в морозных биомах — после деревьев: слой 2–4/16 на верхнем блоке
    /// (земле, камне, кроне), у стволов и стен — сугроб повыше; растения под снегом
    /// заменяются слоем.
    pub(super) fn place_snow(&self, column: &mut ColumnBuilder, infos: &[ColumnInfo]) {
        let salt = derive_seed(self.seed, 79);
        for (index, info) in infos.iter().enumerate() {
            if !info.biome.freezes() {
                continue;
            }
            let x = column.origin.x + (index % CHUNK_SIZE) as i32;
            let z = column.origin.z + (index / CHUNK_SIZE) as i32;
            // Верхний непустой блок — до высоты самых высоких крон над рельефом.
            let Some(top) = (info.height - 3..=info.height + SNOW_SCAN_ABOVE)
                .rev()
                .map(|y| IVec3::new(x, y, z))
                .find(|&pos| !matches!(column.get(pos), Some(BlockId::AIR) | None))
            else {
                continue;
            };
            let Some(block) = column.get(top) else {
                continue;
            };
            let def = block.def();
            let cell = if def.shape.is_ground_cover() {
                top
            } else if def.shape == BlockShape::Cube && (def.opaque || def.waves) {
                top + IVec3::Y
            } else {
                continue;
            };
            if cell != top && column.get(cell) != Some(BlockId::AIR) {
                continue;
            }
            let below = column.get(cell - IVec3::Y);
            if !below.is_some_and(|below| below.is_solid() || below.def().waves) {
                continue;
            }
            let hash = hash2(salt, x, z);
            let mut eighths = 1 + (hash & 1) as u8;
            // Сугроб у ствола или стены.
            let sheltered = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z]
                .into_iter()
                .any(|side| {
                    column
                        .get(cell + side)
                        .is_some_and(|block| block.is_opaque())
                });
            if sheltered {
                eighths += 2;
            }
            column.set(cell, BlockId::snow_layer(eighths));
        }
    }

    /// Мелочь на земле — после растений, в оставшиеся свободные клетки: веточки и грибы в
    /// лесах, клевер на лугах, камешки на камне, гравии и берегах (и изредка везде на траве).
    pub(super) fn place_clutter(&self, column: &mut ColumnBuilder, infos: &[ColumnInfo]) {
        let salt = derive_seed(self.seed, 78);
        for (index, info) in infos.iter().enumerate() {
            let x = column.origin.x + (index % CHUNK_SIZE) as i32;
            let z = column.origin.z + (index / CHUNK_SIZE) as i32;
            let ground = surface(column, x, info.height, z);
            if column.get(ground + IVec3::Y) != Some(BlockId::AIR) {
                continue;
            }
            let Some(soil) = column.get(ground) else {
                continue;
            };
            let grassy = matches!(
                soil,
                BlockId::GRASS | BlockId::PODZOL | BlockId::DIRT | BlockId::MOSS_BLOCK
            );
            let stony = matches!(soil, BlockId::STONE | BlockId::GRAVEL | BlockId::ANDESITE);
            let sandy = matches!(soil, BlockId::SAND);
            // Черничные кусты в тайге — до остальной мелочи, на траве и подзоле.
            if matches!(
                info.biome,
                Biome::Taiga | Biome::OldGrowthTaiga | Biome::SnowyTaiga
            ) && grassy
            {
                let hash = hash2(derive_seed(self.seed, 812), x, z);
                if (hash & 0xffff) as f32 / 65535.0 < BERRY_BUSHES {
                    let bush = if hash & 0x10000 == 0 {
                        BlockId::BERRY_BUSH
                    } else {
                        BlockId::BERRY_BUSH_RIPE
                    };
                    column.set(ground + IVec3::Y, bush);
                    continue;
                }
            }
            // Доли: веточки, грибы, клевер, камешки.
            let (twigs, mushrooms, clover, pebbles) = match info.biome {
                Biome::Forest | Biome::BirchForest => (0.015, 0.004, 0.01, 0.003),
                Biome::DarkForest | Biome::Taiga => (0.02, 0.012, 0.0, 0.003),
                Biome::OldGrowthTaiga => (0.03, 0.025, 0.0, 0.002),
                Biome::AutumnForest => (0.03, 0.012, 0.0, 0.003),
                Biome::Jungle => (0.02, 0.004, 0.0, 0.0),
                Biome::Swamp => (0.005, 0.015, 0.0, 0.0),
                Biome::Plains | Biome::FlowerMeadow | Biome::AlpineMeadow => {
                    (0.0, 0.0, 0.025, 0.003)
                }
                Biome::Savanna => (0.004, 0.0, 0.0, 0.006),
                Biome::StonyShore | Biome::Beach | Biome::Crags | Biome::StonyPeaks => {
                    (0.0, 0.0, 0.0, 0.04)
                }
                _ => (0.0, 0.0, 0.0, 0.0),
            };
            let hash = hash2(salt, x, z);
            let roll = (hash & 0xffff) as f32 / 65535.0;
            let block = if roll < twigs {
                grassy.then_some(BlockId::TWIGS)
            } else if roll < twigs + mushrooms {
                grassy.then_some(if hash & 0x10000 == 0 {
                    BlockId::BROWN_MUSHROOM
                } else {
                    BlockId::RED_MUSHROOM
                })
            } else if roll < twigs + mushrooms + clover {
                (soil == BlockId::GRASS).then_some(BlockId::CLOVER)
            } else if roll < twigs + mushrooms + clover + pebbles {
                (grassy || stony || sandy).then_some(BlockId::PEBBLES)
            } else {
                None
            };
            if let Some(block) = block {
                column.set(ground + IVec3::Y, block);
            }
        }
    }

    /// Деревья с соседних столбцов тоже проверяются: их крона может заходить в этот столбец.
    pub(super) fn plant_trees(&self, column: &mut ColumnBuilder) {
        let min = column.origin - IVec3::splat(MAX_REACH);
        let max = column.origin + IVec3::splat(CHUNK_SIZE as i32 - 1 + MAX_REACH);

        // Сначала мелкий декор (кусты, валуны, поваленные стволы), потом деревья: древесина
        // деревьев ставится последней и перекрывает декор.
        let mut blueprints = Vec::new();
        let mut vines = Vec::new();
        for cell_z in min.z.div_euclid(DECOR_CELL)..=max.z.div_euclid(DECOR_CELL) {
            for cell_x in min.x.div_euclid(DECOR_CELL)..=max.x.div_euclid(DECOR_CELL) {
                if let Some(decor) = self.decor_in_cell(cell_x, cell_z) {
                    blueprints.push(decor);
                }
            }
        }
        for cell_z in min.z.div_euclid(TREE_CELL)..=max.z.div_euclid(TREE_CELL) {
            for cell_x in min.x.div_euclid(TREE_CELL)..=max.x.div_euclid(TREE_CELL) {
                if let Some(tree) = self.tree_in_cell(cell_x, cell_z) {
                    if tree.vines {
                        vines.push((tree, blueprints.len()));
                    }
                    blueprints.push(tree.grow());
                }
            }
        }

        // Сначала вся листва и лианы (только в воздух), потом древесина: результат не
        // зависит от порядка деревьев.
        for blueprint in &blueprints {
            for &(pos, leaves) in &blueprint.leaves {
                if column.get(pos) == Some(BlockId::AIR) {
                    column.set(pos, leaves);
                }
            }
        }
        for blueprint in &blueprints {
            for &(pos, vine) in &blueprint.vines {
                if column.get(pos) == Some(BlockId::AIR) {
                    column.set(pos, vine);
                }
            }
        }
        for blueprint in &blueprints {
            for &(pos, wood) in &blueprint.wood {
                column.set(pos, wood);
            }
        }
        for (tree, index) in vines {
            hang_vines(column, &tree, &blueprints[index]);
        }
    }

    /// Цветок в `(x, z)`: у каждого биома свой набор, вид меняется пятнами — куртинами.
    fn flower(&self, biome: Biome, x: i32, z: i32) -> BlockId {
        use BlockId as B;
        let palette: &[BlockId] = match biome {
            Biome::Plains => &[B::YELLOW_FLOWER, B::RED_FLOWER, B::DAISY, B::CORNFLOWER],
            Biome::FlowerMeadow => &[
                B::YELLOW_FLOWER,
                B::RED_FLOWER,
                B::DAISY,
                B::CORNFLOWER,
                B::BELLFLOWER,
                B::TULIP,
            ],
            Biome::Forest | Biome::BirchForest => {
                &[B::YELLOW_FLOWER, B::RED_FLOWER, B::BELLFLOWER, B::DAISY]
            }
            Biome::AlpineMeadow => &[B::CORNFLOWER, B::BELLFLOWER, B::DAISY, B::YELLOW_FLOWER],
            Biome::Savanna => &[B::TULIP, B::YELLOW_FLOWER],
            Biome::Swamp => &[B::BELLFLOWER, B::CORNFLOWER],
            _ => &[B::YELLOW_FLOWER, B::RED_FLOWER],
        };
        let patch = self
            .details
            .noise2(x as f32 / 11.0 + 500.0, z as f32 / 11.0 - 200.0);
        let index = ((patch + 1.0) * palette.len() as f32) as usize % palette.len();
        palette[index]
    }

    /// Декор в клетке своей сетки: куст, валун или поваленный ствол — по биому.
    fn decor_in_cell(&self, cell_x: i32, cell_z: i32) -> Option<Blueprint> {
        let hash = hash2(derive_seed(self.seed, 404), cell_x, cell_z);
        let x = cell_x * DECOR_CELL + (hash % DECOR_CELL as u64) as i32;
        let z = cell_z * DECOR_CELL + ((hash >> 8) % DECOR_CELL as u64) as i32;
        let roll = ((hash >> 16) & 0xffff) as f32 / 65535.0;
        let relief = self.relief(x, z);
        if relief.overhang > 0.0 || self.near_surface_structure(x, z) {
            return None;
        }
        // Доли куста, валуна и ствола; листва куста и древесина ствола — по биому.
        let biome = self.info_from(x, z, relief, 0.0).biome;
        if biome == Biome::Volcanic {
            return self.volcanic_decor(IVec3::new(x, 0, z), relief, hash, roll);
        }
        let (bush, boulder, log, leaves, wood) = match biome {
            Biome::Forest => (0.15, 0.04, 0.08, BlockId::OAK_LEAVES, BlockId::OAK_TRUNK),
            Biome::BirchForest => (
                0.12,
                0.04,
                0.08,
                BlockId::BIRCH_LEAVES,
                BlockId::BIRCH_TRUNK,
            ),
            Biome::DarkForest => (
                0.2,
                0.04,
                0.12,
                BlockId::DARK_OAK_LEAVES,
                BlockId::DARK_OAK_TRUNK,
            ),
            Biome::AutumnForest => (0.15, 0.04, 0.1, BlockId::ORANGE_LEAVES, BlockId::OAK_TRUNK),
            Biome::Jungle => (
                0.5,
                0.0,
                0.06,
                BlockId::JUNGLE_LEAVES,
                BlockId::JUNGLE_TRUNK,
            ),
            Biome::Taiga | Biome::SnowyTaiga => (
                0.05,
                0.1,
                0.1,
                BlockId::SPRUCE_LEAVES,
                BlockId::SPRUCE_TRUNK,
            ),
            // Старая тайга: замшелые валуны и много поваленных стволов.
            Biome::OldGrowthTaiga => (
                0.06,
                0.14,
                0.2,
                BlockId::SPRUCE_LEAVES,
                BlockId::SPRUCE_TRUNK,
            ),
            Biome::Plains | Biome::FlowerMeadow => {
                (0.06, 0.03, 0.0, BlockId::OAK_LEAVES, BlockId::OAK_TRUNK)
            }
            Biome::Savanna => (
                0.08,
                0.03,
                0.0,
                BlockId::ACACIA_LEAVES,
                BlockId::ACACIA_TRUNK,
            ),
            Biome::Swamp => (0.05, 0.0, 0.1, BlockId::OAK_LEAVES, BlockId::OAK_TRUNK),
            Biome::AlpineMeadow | Biome::Crags | Biome::StonyShore => {
                (0.0, 0.15, 0.0, BlockId::OAK_LEAVES, BlockId::OAK_TRUNK)
            }
            Biome::StonyPeaks | Biome::SnowySlopes | Biome::FrozenPeaks => {
                (0.0, 0.1, 0.0, BlockId::OAK_LEAVES, BlockId::OAK_TRUNK)
            }
            Biome::SnowyPlains => (0.0, 0.05, 0.0, BlockId::OAK_LEAVES, BlockId::OAK_TRUNK),
            // Плавник на пляже, валуны на дне океана, в пустыне и бесплодных землях.
            Biome::Beach => (0.0, 0.03, 0.12, BlockId::OAK_LEAVES, BlockId::OAK_TRUNK),
            Biome::Ocean | Biome::DeepOcean => {
                (0.0, 0.08, 0.0, BlockId::OAK_LEAVES, BlockId::OAK_TRUNK)
            }
            Biome::Desert | Biome::Badlands => {
                (0.0, 0.06, 0.04, BlockId::OAK_LEAVES, BlockId::ACACIA_TRUNK)
            }
            _ => return None,
        };
        if roll >= bush + boulder + log {
            return None;
        }
        let info = self.column_info_with(x, z, relief);
        let rocky = matches!(
            info.surface,
            Surface::Rock
                | Surface::Gravel
                | Surface::Snow
                | Surface::Sand
                | Surface::Desert
                | Surface::RedSand
        );
        let seabed = matches!(biome, Biome::Ocean | Biome::DeepOcean);
        if !(info.surface.is_soil() || rocky || seabed)
            || (info.height < info.water && !seabed)
        {
            return None;
        }
        let ground = IVec3::new(x, info.height, z);
        let mut rng = SplitMix64(hash);
        let mut blueprint = Blueprint::default();
        if roll < bush {
            // Куст: брус-основание и ком листвы.
            if !info.surface.is_soil() {
                return None;
            }
            blueprint.wood.push((ground + IVec3::Y, wood));
            let radius = 1.2 + (rng.next() % 100) as f32 / 150.0;
            push_blob(
                &mut blueprint.leaves,
                ground + IVec3::Y,
                radius,
                1.0,
                leaves,
                hash,
            );
        } else if roll < bush + boulder {
            // Валун наполовину в земле; в сырых лесах — замшелый.
            let mossy = matches!(
                biome,
                Biome::Taiga
                    | Biome::OldGrowthTaiga
                    | Biome::SnowyTaiga
                    | Biome::DarkForest
                    | Biome::Forest
                    | Biome::AutumnForest
            );
            let pick = rng.next() % 3;
            let block = match pick {
                // На ледяных пиках — глыбы плотного льда, в пустыне — песчаник, в
                // бесплодных землях — терракота.
                _ if biome == Biome::FrozenPeaks => BlockId::PACKED_ICE,
                _ if biome == Biome::Desert => BlockId::SANDSTONE,
                0 if biome == Biome::Badlands => BlockId::RED_TERRACOTTA,
                _ if biome == Biome::Badlands => BlockId::TERRACOTTA,
                0 if mossy => BlockId::MOSSY_COBBLESTONE,
                0 => BlockId::COBBLESTONE,
                1 => BlockId::ANDESITE,
                _ => BlockId::STONE,
            };
            let radius = 1.2 + (rng.next() % 100) as f32 / 80.0;
            push_blob(
                &mut blueprint.wood,
                ground,
                radius,
                radius * 0.8,
                block,
                hash,
            );
        } else if matches!(biome, Biome::Desert | Biome::Badlands) {
            // Сухое дерево: голый ствол акации и пара сучьев.
            const SIDES: [IVec3; 4] = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];
            let tall = 3 + (rng.next() % 3) as i32;
            for dy in 1..=tall {
                blueprint.wood.push((ground + IVec3::Y * dy, wood));
            }
            let top = ground + IVec3::Y * tall;
            let (low, high) = (
                SIDES[(rng.next() % 4) as usize],
                SIDES[(rng.next() % 4) as usize],
            );
            for pos in [top - IVec3::Y + low, top + high, top + high + IVec3::Y] {
                blueprint.wood.push((pos, BlockId::ACACIA_BRANCH));
            }
        } else {
            // Поваленный ствол вдоль X или Z — пока земля под ним на одной высоте; на пляже —
            // плавник на песке.
            let driftwood = biome == Biome::Beach && info.surface == Surface::Sand;
            if !info.surface.is_soil() && !driftwood {
                return None;
            }
            let step = if hash & (1 << 40) == 0 {
                IVec3::X
            } else {
                IVec3::Z
            };
            let length = 3 + (rng.next() % 4) as i32;
            for i in 0..length {
                let cell = ground + step * i;
                if self.terrain(cell.x, cell.z).0 != info.height {
                    break;
                }
                blueprint.wood.push((cell + IVec3::Y, wood));
            }
            if blueprint.wood.len() < 3 {
                return None;
            }
        }
        Some(blueprint)
    }

    /// Декор вулканического нагорья: пучок базальтовых столбов или глыба обсидиана с
    /// базальтом. Не на лаве и не под водой.
    fn volcanic_decor(
        &self,
        at: IVec3,
        relief: super::terrain::Relief,
        hash: u64,
        roll: f32,
    ) -> Option<Blueprint> {
        if roll >= 0.45 {
            return None;
        }
        let info = self.column_info_with(at.x, at.z, relief);
        if info.height < info.water {
            return None;
        }
        let ground = IVec3::new(at.x, info.height, at.z);
        let mut rng = SplitMix64(hash);
        let mut blueprint = Blueprint::default();
        if roll < 0.35 {
            // Столбы разной высоты вплотную друг к другу, каждый — от своей земли.
            let count = 3 + rng.next() % 5;
            for _ in 0..count {
                let dx = (rng.next() % 5) as i32 - 2;
                let dz = (rng.next() % 5) as i32 - 2;
                let (height, _, water) = self.terrain(at.x + dx, at.z + dz);
                if height < water {
                    continue;
                }
                let tall = 2 + (rng.next() % 6) as i32;
                for dy in 1..=tall {
                    blueprint
                        .wood
                        .push((IVec3::new(at.x + dx, height + dy, at.z + dz), BlockId::BASALT));
                }
            }
        } else {
            let radius = 1.0 + (rng.next() % 100) as f32 / 160.0;
            push_blob(
                &mut blueprint.wood,
                ground,
                radius,
                radius,
                BlockId::OBSIDIAN,
                hash,
            );
            for (_, block) in blueprint.wood.iter_mut() {
                if rng.next().is_multiple_of(3) {
                    *block = BlockId::BASALT;
                }
            }
        }
        (!blueprint.wood.is_empty()).then_some(blueprint)
    }

    /// Деревья с основанием в прямоугольнике `[min, max)` (блоки x, z) — упрощённо, для
    /// дальнего рельефа: ствол и крона коробками по габаритам настоящего чертежа.
    pub fn tree_boxes(&self, min: glam::IVec2, max: glam::IVec2) -> Vec<TreeBox> {
        let mut boxes = Vec::new();
        if self.options.flat {
            return boxes;
        }
        for cell_z in min.y.div_euclid(TREE_CELL)..=(max.y - 1).div_euclid(TREE_CELL) {
            for cell_x in min.x.div_euclid(TREE_CELL)..=(max.x - 1).div_euclid(TREE_CELL) {
                let Some(tree) = self.tree_in_cell(cell_x, cell_z) else {
                    continue;
                };
                let base = tree.base;
                if base.x < min.x || base.x >= max.x || base.z < min.y || base.z >= max.y {
                    continue;
                }
                let blueprint = tree.grow();
                let Some(&(_, wood)) = blueprint.wood.first() else {
                    continue;
                };
                // Ствол — от основания до верхней древесины над ним; у стволов 2×2 шире.
                let top = blueprint
                    .wood
                    .iter()
                    .filter(|(pos, _)| pos.x == base.x && pos.z == base.z)
                    .map(|(pos, _)| pos.y)
                    .max()
                    .unwrap_or(base.y);
                let thick = blueprint
                    .wood
                    .iter()
                    .any(|(pos, _)| *pos == base + IVec3::new(1, 1, 1));
                let width = if thick { 2 } else { 1 };
                let crown = blueprint.leaves.first().map(|&(first, leaves)| {
                    let (low, high) = blueprint
                        .leaves
                        .iter()
                        .fold((first, first), |(low, high), (pos, _)| {
                            (low.min(*pos), high.max(*pos))
                        });
                    (low, high + IVec3::ONE, leaves)
                });
                boxes.push(TreeBox {
                    trunk: (base, IVec3::new(base.x + width, top + 1, base.z + width)),
                    wood,
                    crown,
                });
            }
        }
        boxes
    }

    /// Дерево в клетке сетки: место, порода и высота зависят от биома и seed.
    fn tree_in_cell(&self, cell_x: i32, cell_z: i32) -> Option<Tree> {
        let hash = hash2(self.seed, cell_x, cell_z);
        let x = cell_x * TREE_CELL + (hash % TREE_CELL as u64) as i32;
        let z = cell_z * TREE_CELL + ((hash >> 8) % TREE_CELL as u64) as i32;
        let relief = self.relief(x, z);
        // У навесов верх столбца не на `height` — дерево повисло бы или ушло в камень.
        if relief.overhang > 0.0 {
            return None;
        }
        // Леса растут массивами: плотность меняется плавно по шуму.
        let forest = self.forests.fbm2(x as f32 / 250.0, z as f32 / 250.0, 2);
        let massing = 0.4 + 0.9 * smoothstep(-0.2, 0.35, forest);
        let roll = ((hash >> 16) & 0xffff) as f32 / 65535.0;
        // Сначала — биом без уклона: уклон только отнимает деревья (каменные пики,
        // скалы), поэтому это верхняя граница густоты, а уклон стоит четырёх рельефов.
        let (density, _) = Self::tree_choice(&self.info_from(x, z, relief, 0.0), hash)?;
        if roll >= density * massing || self.near_surface_structure(x, z) {
            return None;
        }
        let info = self.column_info_with(x, z, relief);
        let (density, kind) = Self::tree_choice(&info, hash)?;
        // Деревья — на почве, кактусы — на песке.
        let ground = match kind {
            TreeKind::Cactus => matches!(info.surface, Surface::Desert | Surface::RedSand),
            TreeKind::Palm => info.surface == Surface::Sand,
            _ => info.surface.is_soil(),
        };
        if roll >= density * massing || !ground {
            return None;
        }
        // Под деревом должна быть земля, а не вход в пещеру.
        if self.is_cave(x, info.height, z, info) {
            return None;
        }

        Some(Tree {
            base: IVec3::new(x, info.height + 1, z),
            kind,
            seed: hash,
            vines: matches!(kind, TreeKind::Jungle | TreeKind::GiantJungle)
                || info.biome == Biome::Swamp,
        })
    }

    /// Густота деревьев в биоме и порода дерева клетки (`hash` — её случайность).
    fn tree_choice(info: &ColumnInfo, hash: u64) -> Option<(f32, TreeKind)> {
        let birch = (hash >> 40) & 1 == 1;
        // Из 32 дубов два — старые, с полным стволом, и один — гигант.
        let oak = match (hash >> 44) % 32 {
            0 => TreeKind::GiantOak,
            1 | 2 => TreeKind::OldOak,
            _ => TreeKind::Oak,
        };
        // Равнина и лес различаются влажностью: густота деревьев растёт с ней плавно,
        // без скачка на границе биомов.
        let leafy = 0.06 + 0.64 * smoothstep(-0.02, 0.2, info.humidity);
        Some(match info.biome {
            // На открытой равнине одинокие деревья — чаще старые и гиганты.
            Biome::Plains => (
                leafy,
                match (hash >> 44) % 10 {
                    0 => TreeKind::GiantOak,
                    1 | 2 => TreeKind::OldOak,
                    _ => TreeKind::Oak,
                },
            ),
            Biome::FlowerMeadow => (0.03, if birch { TreeKind::Birch } else { oak }),
            Biome::Forest => (leafy, if birch { TreeKind::Birch } else { oak }),
            Biome::BirchForest => (0.65, TreeKind::Birch),
            // Осенний лес: красные и оранжевые дубы, четверть — жёлтые берёзы, редкие ели.
            Biome::AutumnForest => (
                0.65,
                match (hash >> 40) % 8 {
                    0 => TreeKind::Spruce,
                    1 | 2 => TreeKind::AutumnBirch,
                    _ => TreeKind::AutumnOak,
                },
            ),
            // Тёмный лес — густой: тёмные дубы, среди них старые и гигантские дубы.
            Biome::DarkForest => (
                0.85,
                match (hash >> 44) % 12 {
                    0 => TreeKind::GiantOak,
                    1..=3 => TreeKind::OldOak,
                    _ => TreeKind::DarkOak,
                },
            ),
            // Джунгли: самые густые, каждое пятое дерево — гигант.
            Biome::Jungle => (
                0.95,
                if (hash >> 44).is_multiple_of(5) {
                    TreeKind::GiantJungle
                } else {
                    TreeKind::Jungle
                },
            ),
            Biome::Swamp => (0.14, oak),
            Biome::Savanna => (0.05, TreeKind::Acacia),
            Biome::Beach if info.temperature > 0.15 => (0.06, TreeKind::Palm),
            Biome::Taiga | Biome::SnowyTaiga => (0.7, TreeKind::Spruce),
            // Старая тайга: каждая третья ель — гигант.
            Biome::OldGrowthTaiga => (
                0.75,
                if (hash >> 44).is_multiple_of(3) {
                    TreeKind::GiantSpruce
                } else {
                    TreeKind::Spruce
                },
            ),
            Biome::SnowyPlains => (0.02, TreeKind::Spruce),
            Biome::AlpineMeadow if info.height < STONE_LEVEL => (0.06, TreeKind::Spruce),
            Biome::Desert => (0.07, TreeKind::Cactus),
            Biome::Badlands => (0.02, TreeKind::Cactus),
            _ => return None,
        })
    }
}

/// Верхний блок столба: высота рельефа `height`, а на сглаженных уступах склона верх на
/// клетку-две ниже (над ним воздух).
fn surface(column: &ColumnBuilder, x: i32, height: i32, z: i32) -> IVec3 {
    let mut ground = IVec3::new(x, height, z);
    while column.get(ground) == Some(BlockId::AIR) && ground.y > height - 3 {
        ground.y -= 1;
    }
    ground
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::chunk::ChunkPos;

    /// Точечный `is_cave` (деревья соседних столбцов) совпадает с решёткой столбца.
    #[test]
    fn point_cave_query_matches_column_field() {
        let generator = TerrainGenerator::new(9);
        let origin = IVec3::new(-48, WORLD_MIN_Y, 32);
        let max = origin + IVec3::new(15, 200, 15);
        let field = CaveField::new(&generator, origin, max, false);
        let lakes = generator.cave_lakes_near(origin, max);
        let mut caves = 0;
        for (x, z) in [(-48, 32), (-41, 39), (-33, 47), (-40, 33)] {
            let info = generator.column_info(x, z);
            let site = generator.cave_site(&field, x, z, info, &lakes);
            for y in WORLD_MIN_Y..=info.height {
                let cave = generator.carve(&site, y, info).is_some();
                assert_eq!(cave, generator.is_cave(x, y, z, info), "{x} {y} {z}");
                caves += cave as u32;
            }
        }
        assert!(caves > 0);
    }

    /// Вода подземных озёр окружена породой или водой — кроме поверхности сверху.
    #[test]
    fn cave_lake_water_is_enclosed() {
        let generator = TerrainGenerator::new(42);
        let lake = (-8..8)
            .flat_map(|z| (-8..8).map(move |x| (x, z)))
            .find_map(|(x, z)| generator.cave_lake_in_cell(x, z))
            .expect("подземное озеро около начала мира");
        let (cx, cz) = (lake.center.0 as i32 >> 4, lake.center.2 as i32 >> 4);
        let chunks: std::collections::HashMap<ChunkPos, crate::world::chunk::Chunk> = (-2..=2)
            .flat_map(|dz| (-2..=2).map(move |dx| (cx + dx, cz + dz)))
            .flat_map(|(x, z)| generator.generate_column(x, z))
            .collect();
        let block = |pos: IVec3| {
            let (chunk, local) = ChunkPos::split(pos);
            chunks
                .get(&chunk)
                .map_or(BlockId::AIR, |chunk| chunk.get_local(local))
        };
        let mut water = 0;
        let radius = lake.rx as i32 + 2;
        for z in -radius..=radius {
            for x in -radius..=radius {
                for y in lake.level - lake.ry as i32 - 2..=lake.level {
                    let pos = IVec3::new(lake.center.0 as i32 + x, y, lake.center.2 as i32 + z);
                    if block(pos) != BlockId::WATER {
                        continue;
                    }
                    water += 1;
                    for side in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z, IVec3::NEG_Y] {
                        assert_ne!(block(pos + side), BlockId::AIR, "вода висит у {pos}");
                    }
                }
            }
        }
        assert!(water > 100, "в озере {water} блоков воды");
    }

    #[test]
    fn trees_crossing_column_border_match_on_both_sides() {
        // Дерево у самой границы столбцов: его блоки в соседнем столбце должны быть и там.
        let generator = TerrainGenerator::new(99);
        let tree = (-60..60)
            .flat_map(|cz| (-60..60).map(move |cx| (cx, cz)))
            .filter_map(|(cx, cz)| generator.tree_in_cell(cx, cz))
            .find(|tree| {
                matches!(tree.kind, TreeKind::Oak | TreeKind::Birch)
                    && tree.base.x.rem_euclid(CHUNK_SIZE as i32) == CHUNK_SIZE as i32 - 1
            })
            .expect("в области нет лиственного дерева у границы столбца");

        let blueprint = tree.grow();
        let (pos, leaves) = *blueprint
            .leaves
            .iter()
            .find(|(pos, _)| pos.x > tree.base.x && !blueprint.wood.iter().any(|(w, _)| w == pos))
            .expect("крона выходит в соседний столбец");
        let (chunk_pos, local) = ChunkPos::split(pos);
        let column = generator.generate_column(chunk_pos.0.x, chunk_pos.0.z);
        let (_, chunk) = column
            .iter()
            .find(|(candidate, _)| *candidate == chunk_pos)
            .expect("чанк с кроной должен существовать");
        let block = chunk.get_local(local);
        // Там листва этого дерева — или древесина соседнего, она ставится поверх.
        assert!(block == leaves || block.def().wood, "{block:?}");
    }

    /// Декор берегов, океана и пустынь: плавник на пляже, валуны на дне, сухие деревья и
    /// песчаниковые валуны в пустыне, терракотовые — в бесплодных землях (если месы включены,
    /// `MESA_ENABLED`).
    #[test]
    fn shores_seas_and_deserts_get_decor() {
        let generator = TerrainGenerator::new(42);
        let mut found: Vec<(Biome, BlockId)> = Vec::new();
        for cell_z in -300..300 {
            for cell_x in -300..300 {
                let hash = hash2(derive_seed(generator.seed, 404), cell_x, cell_z);
                let x = cell_x * DECOR_CELL + (hash % DECOR_CELL as u64) as i32;
                let z = cell_z * DECOR_CELL + ((hash >> 8) % DECOR_CELL as u64) as i32;
                let biome = generator.biome_at(x, z);
                if !matches!(
                    biome,
                    Biome::Beach | Biome::Ocean | Biome::Desert | Biome::Badlands
                ) {
                    continue;
                }
                if let Some(decor) = generator.decor_in_cell(cell_x, cell_z) {
                    for (_, block) in decor.wood {
                        if !found.contains(&(biome, block)) {
                            found.push((biome, block));
                        }
                    }
                }
            }
        }
        for wanted in [
            (Biome::Beach, BlockId::OAK_TRUNK),
            (Biome::Ocean, BlockId::STONE),
            (Biome::Desert, BlockId::SANDSTONE),
            (Biome::Desert, BlockId::ACACIA_TRUNK),
            (Biome::Badlands, BlockId::TERRACOTTA),
        ] {
            if wanted.0 == Biome::Badlands && !super::super::terrain::MESA_ENABLED {
                continue;
            }
            assert!(found.contains(&wanted), "{wanted:?}");
        }
    }

    #[test]
    fn deserts_hide_fossils_of_bone_blocks() {
        let generator = TerrainGenerator::new(5);
        let salt = derive_seed(generator.seed, 811);
        let (cx, cz) = (-120..120)
            .flat_map(|cz| (-120..120).map(move |cx| (cx, cz)))
            .find(|&(cx, cz)| {
                let size = CHUNK_SIZE as i32;
                hash2(salt, cx * size, cz * size).is_multiple_of(FOSSIL_ONE_IN)
                    && matches!(
                        generator.biome_at(cx * size + size / 2, cz * size + size / 2),
                        Biome::Desert | Biome::Badlands
                    )
            })
            .expect("в области нет пустыни с окаменелостью");
        let bones: usize = generator
            .generate_column(cx, cz)
            .iter()
            .map(|(_, chunk)| chunk.iter().filter(|&block| block == BlockId::BONE_BLOCK).count())
            .sum();
        assert!(bones >= 8, "костей {bones}");
    }
}
