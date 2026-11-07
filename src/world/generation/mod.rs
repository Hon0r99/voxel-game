//! Процедурная генерация мира по seed.
//!
//! Мир генерируется столбцами чанков. Столбец зависит только от seed и своих координат,
//! поэтому порядок генерации не влияет на результат — это нужно для streaming.
//! Объекты, выступающие за столбец (кроны, рудные жилы), считаются и для соседних столбцов,
//! а всё, от чего они зависят (высота, биом, пещеры), — чистые функции координат.

mod biomes;
mod cave_biomes;
mod cave_decor;
mod features;
mod scenarios;
mod structures;
mod traces;
mod terrain;
mod trees;
mod waterfalls;

#[cfg(test)]
pub use trees::gallery as tree_gallery;

pub use biomes::{
    Biome, Precipitation, Soundscape, TINT_LAYERS, TINT_MAP_SIZE, TINT_SCALE, TINT_TEXEL,
};
pub use structures::{BlockAccess, STRUCTURE_KINDS, Siting, build_structure};
pub(crate) use biomes::SOIL_DEPTH;
use biomes::{BiomeInput, Surface};

use glam::IVec3;

use super::{
    MIN_CHUNK_Y, WORLD_HEIGHT, WORLD_HEIGHT_CHUNKS, WORLD_MAX_Y, WORLD_MIN_Y,
    block::BlockId,
    chunk::{CHUNK_SIZE, CHUNK_VOLUME, Chunk, ChunkPos},
    noise::{Perlin, derive_seed, hash2},
};

pub const SEA_LEVEL: i32 = 63;
/// Выше этого уровня поверхность — камень, ещё выше — снег (с небольшим разбросом).
const STONE_LEVEL: i32 = 150;
const SNOW_LEVEL: i32 = 175;
/// С этой высоты — горный биом.
const MOUNTAIN_LEVEL: i32 = 125;
/// Уклон (блоков высоты на блок), начиная с которого склон — голая скала.
const CLIFF_GRADIENT: f32 = 1.6;
/// Выше границы камня скала начинается с меньшего уклона: снег держится на пологих склонах.
const ALPINE_CLIFF_GRADIENT: f32 = 1.3;
/// На сколько блоков вверх и вниз от высоты рельефа трёхмерная плотность может сдвинуть
/// поверхность при полной силе навесов.
const OVERHANG_BAND: i32 = 28;
/// Верх травы плоского мира.
const FLAT_HEIGHT: i32 = 64;

/// Вид мира.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldOptions {
    /// Плоский мир (мастерская дев-режима): бедрок, камень, три слоя земли и трава.
    pub flat: bool,
    /// Шаблоны построек — с диска, если там есть (дев-режим), а не вшитые.
    pub dev: bool,
}

pub struct TerrainGenerator {
    seed: u64,
    options: WorldOptions,
    structures: structures::Structures,
    continents: Perlin,
    erosion: Perlin,
    ridges: Perlin,
    rivers: Perlin,
    warp_x: Perlin,
    warp_z: Perlin,
    lake_shape: Perlin,
    hills: Perlin,
    mountains: Perlin,
    massifs: Perlin,
    chains: Perlin,
    plateaus: Perlin,
    spires: Perlin,
    canyons: Perlin,
    drama: Perlin,
    ravines: Perlin,
    overhangs: Perlin,
    details: Perlin,
    forests: Perlin,
    temperature: Perlin,
    humidity: Perlin,
    cave_cheese: Perlin,
    cave_tunnel_a: Perlin,
    cave_tunnel_b: Perlin,
    cave_biomes: Perlin,
    cave_zones: Perlin,
}

/// Поверхность столбца, см. `TerrainGenerator::surface_sample`.
#[derive(Clone, Copy, Debug)]
pub struct SurfaceSample {
    /// Высота верхнего твёрдого блока.
    pub height: i32,
    /// Поверх него — полублок.
    pub slab: bool,
    pub top: BlockId,
    /// Блоки под верхним (глубина 1) и под слоем почвы — ими окрашены обрывы вдали.
    pub below: BlockId,
    pub deep: BlockId,
    /// Листва крон, если это лес.
    pub canopy: Option<BlockId>,
    /// Уровень воды (море или озеро); вода есть, если он выше `height`.
    pub water: i32,
}

/// Всё, что нужно знать о вертикальном столбце блоков.
#[derive(Clone, Copy, Debug)]
struct ColumnInfo {
    height: i32,
    /// Поверх верхнего блока лежит полублок.
    slab: bool,
    /// Уровень воды (море или озеро); вода есть, если он выше `height`.
    water: i32,
    /// Сила трёхмерной плотности у поверхности (навесы, арки); 0 — столбец до `height`.
    overhang: f32,
    biome: Biome,
    surface: Surface,
    /// Вода сверху замёрзла (лёд на уровне `water`).
    frozen: bool,
    /// Вместо воды — лава (лавовое озеро).
    lava: bool,
    /// Влажность климата — густота леса.
    humidity: f32,
    /// Температура — пальмы на тёплых пляжах.
    temperature: f32,
}

impl TerrainGenerator {
    #[cfg(test)]
    pub fn new(seed: u64) -> Self {
        Self::with_options(seed, WorldOptions::default())
    }

    pub fn with_options(seed: u64, options: WorldOptions) -> Self {
        let layer = |salt| Perlin::new(derive_seed(seed, salt));
        Self {
            seed,
            options,
            structures: structures::Structures::load(options.dev),
            continents: layer(1),
            hills: layer(2),
            mountains: layer(3),
            massifs: layer(4),
            chains: layer(18),
            plateaus: layer(19),
            spires: layer(20),
            canyons: layer(21),
            drama: layer(22),
            ravines: layer(24),
            overhangs: layer(23),
            details: layer(5),
            erosion: layer(12),
            ridges: layer(13),
            rivers: layer(14),
            warp_x: layer(15),
            warp_z: layer(16),
            lake_shape: layer(17),
            forests: layer(6),
            temperature: layer(7),
            humidity: layer(8),
            cave_cheese: layer(9),
            cave_tunnel_a: layer(10),
            cave_tunnel_b: layer(11),
            cave_biomes: layer(25),
            cave_zones: layer(26),
        }
    }

    /// Высота верхнего твёрдого блока столбца (без учёта пещер).
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "нужна сжатию правок LOD, его подключит этап Д2")
    )]
    pub fn height(&self, x: i32, z: i32) -> i32 {
        if self.options.flat {
            return FLAT_HEIGHT;
        }
        self.terrain(x, z).0
    }

    /// Биом в точке.
    pub fn biome_at(&self, x: i32, z: i32) -> Biome {
        if self.options.flat {
            return Biome::Plains;
        }
        self.column_info(x, z).biome
    }

    /// Верх рельефа или воды над ним — куда ставить игрока при телепорте.
    pub fn surface_level(&self, x: i32, z: i32) -> i32 {
        if self.options.flat {
            return FLAT_HEIGHT;
        }
        let (height, _, water) = self.terrain(x, z);
        height.max(water)
    }

    /// Точка появления в новом мире: ближайшая к началу координат суша не в горах
    /// (поиск по расширяющимся квадратам с шагом 16 блоков).
    pub fn spawn_point(&self) -> IVec3 {
        if self.options.flat {
            return IVec3::new(8, FLAT_HEIGHT + 1, 8);
        }
        for ring in 0..256 {
            for i in -ring..=ring {
                for (x, z) in [(i, -ring), (i, ring), (-ring, i), (ring, i)] {
                    let (x, z) = (x * 16 + 8, z * 16 + 8);
                    let (height, _, water) = self.terrain(x, z);
                    if height > water + 1 && height < MOUNTAIN_LEVEL - 20 {
                        return IVec3::new(x, height + 1, z);
                    }
                }
            }
        }
        IVec3::new(8, self.surface_level(8, 8) + 1, 8)
    }

    /// Высота, полублок поверх неё и уровень воды: рельеф непрерывен, и если до следующего
    /// целого блока осталось меньше половины, сверху лежит полублок — ступени вдвое ниже.
    fn terrain(&self, x: i32, z: i32) -> (i32, bool, i32) {
        Self::round_relief(self.relief(x, z))
    }

    fn round_relief(relief: terrain::Relief) -> (i32, bool, i32) {
        let level = relief.height;
        let height = level.floor() as i32;
        let clamped = height.clamp(WORLD_MIN_Y + 1, WORLD_MAX_Y - 10);
        let slab = clamped == height && level - level.floor() >= 0.5;
        (clamped, slab, relief.water)
    }

    /// Полублок поверх столбца из того же материала, что его верх (трава под ним — земля).
    /// Не под водой и не над вскрытой пещерой.
    fn place_surface_slab(&self, column: &mut ColumnBuilder, top: IVec3, info: ColumnInfo) {
        if !info.slab || top.y < info.water {
            return;
        }
        let Some(ground) = column.get(top) else {
            return;
        };
        let slab = match ground {
            BlockId::GRASS => BlockId::GRASS_SLAB,
            BlockId::DIRT => BlockId::DIRT_SLAB,
            BlockId::SAND => BlockId::SAND_SLAB,
            BlockId::GRAVEL => BlockId::GRAVEL_SLAB,
            BlockId::SNOW => BlockId::SNOW_SLAB,
            BlockId::STONE => BlockId::STONE_SLAB,
            BlockId::SANDSTONE => BlockId::SANDSTONE_SLAB,
            _ => return,
        };
        if ground == BlockId::GRASS {
            column.set(top, BlockId::DIRT);
        }
        column.set(top + IVec3::Y, slab);
    }

    /// Климат и рельеф под точкой — строка для отладочной панели (F3).
    pub fn describe(&self, x: i32, z: i32) -> String {
        if self.options.flat {
            return format!("плоский мир, трава на {FLAT_HEIGHT}");
        }
        let (fx, fz) = (x as f32, z as f32);
        let info = self.column_info(x, z);
        let climate = self.climate(x, z);
        format!(
            "биом: {}  пещеры: {}  высота {}  вода {}  конт. {:.2}  эроз. {:.2}  хребты {:.2}  река {:.3}  темп. {:.2}  влаж. {:.2}",
            info.biome.name(),
            self.cave_biome(x, z).name(),
            info.height as f32 + if info.slab { 0.5 } else { 0.0 },
            info.water,
            climate.continentalness,
            climate.erosion,
            climate.ridges,
            climate.river,
            self.temperature.fbm2(fx / 800.0, fz / 800.0, 3),
            self.humidity.fbm2(fx / 600.0, fz / 600.0, 3),
        )
    }

    /// Поверхность столбца для дальнего рельефа: высота, верхний блок и лес поверх него.
    /// Чистая функция, как и вся генерация, — без пещер, руд и отдельных деревьев.
    pub fn surface_sample(&self, x: i32, z: i32) -> SurfaceSample {
        if self.options.flat {
            return SurfaceSample {
                height: FLAT_HEIGHT,
                slab: false,
                top: BlockId::GRASS,
                below: BlockId::DIRT,
                deep: BlockId::STONE,
                canopy: None,
                water: WORLD_MIN_Y,
            };
        }
        let info = self.column_info(x, z);
        // Лавовое озеро вдали — лава вместо воды: верх на её уровне.
        if info.lava && info.height < info.water {
            return SurfaceSample {
                height: info.water,
                slab: false,
                top: BlockId::LAVA,
                below: BlockId::BASALT,
                deep: BlockId::BASALT,
                canopy: None,
                water: WORLD_MIN_Y,
            };
        }
        let layer = |depth: i32| {
            self.ground_block(IVec3::new(x, info.height - depth, z), depth, info.surface)
        };
        let top = if info.frozen && info.height < info.water {
            BlockId::ICE
        } else {
            layer(0)
        };
        let canopy = match info.biome {
            Biome::Forest => Some(BlockId::OAK_LEAVES),
            Biome::DarkForest => Some(BlockId::DARK_OAK_LEAVES),
            Biome::AutumnForest => Some(BlockId::ORANGE_LEAVES),
            Biome::Jungle => Some(BlockId::JUNGLE_LEAVES),
            Biome::BirchForest => Some(BlockId::BIRCH_LEAVES),
            Biome::Taiga | Biome::OldGrowthTaiga | Biome::SnowyTaiga => {
                Some(BlockId::SPRUCE_LEAVES)
            }
            _ => None,
        };
        SurfaceSample {
            height: info.height,
            slab: info.slab,
            top,
            below: layer(1),
            deep: layer(biomes::SOIL_DEPTH + 1),
            canopy,
            water: info.water,
        }
    }

    fn column_info(&self, x: i32, z: i32) -> ColumnInfo {
        self.column_info_with(x, z, self.relief(x, z))
    }

    /// `column_info` по уже посчитанному рельефу самой точки.
    fn column_info_with(&self, x: i32, z: i32, relief: terrain::Relief) -> ColumnInfo {
        let level = |dx: i32, dz: i32| self.relief(x + dx, z + dz).height;
        let slope = gradient(level(2, 0) - level(-2, 0), level(0, 2) - level(0, -2));
        self.info_from(x, z, relief, slope)
    }

    /// Сведения о столбце по уже посчитанному рельефу и уклону.
    fn info_from(&self, x: i32, z: i32, relief: terrain::Relief, slope: f32) -> ColumnInfo {
        let (height, slab, water) = Self::round_relief(relief);
        let input = BiomeInput {
            height,
            water,
            slope,
            overhang: relief.overhang,
            lava: relief.lava,
            climate: relief.climate,
        };
        let biome = self.biome(x, z, &input);
        // Лёд — сплошной на озёрах и реках, на замёрзшем океане с полыньями.
        let frozen = biome.freezes()
            && (biome != Biome::FrozenOcean
                || self.details.noise2(x as f32 / 13.0, z as f32 / 13.0) > -0.25);
        ColumnInfo {
            height,
            // У навесов верх столбца не там, где `height`, — без полублоков.
            slab: slab && relief.overhang <= 0.0,
            water,
            overhang: relief.overhang,
            biome,
            surface: self.surface(x, z, biome, &input),
            frozen,
            lava: relief.lava,
            humidity: relief.climate.humidity,
            temperature: relief.climate.temperature,
        }
    }

    /// Дно мира: сплошной бедрок на `WORLD_MIN_Y` и редеющие выступы на 3 блока выше.
    /// Возвращает `y`, если блок на этой высоте — бедрок, иначе меньшее значение.
    fn bedrock_top(&self, x: i32, z: i32, y: i32) -> i32 {
        let above = y - WORLD_MIN_Y;
        if above == 0 {
            return y;
        }
        if above > 3 {
            return y - 1;
        }
        let roll = hash2(derive_seed(self.seed, 50 + above as u64), x, z);
        if roll.is_multiple_of(above as u64 + 1) {
            y
        } else {
            y - 1
        }
    }

    /// Отпечаток генератора: хеш блоков нескольких контрольных столбцов. Клиент генерирует
    /// мир сам и при подключении сверяет отпечаток с сервером — так ловится и другая версия
    /// игры, и платформа, где генерация разошлась бы (см. docs/multiplayer.md).
    pub fn fingerprint(&self) -> u64 {
        const COLUMNS: [(i32, i32); 3] = [(0, 0), (7, -5), (-23, 41)];
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut mix = |value: u64| {
            hash ^= value;
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        };
        self.structures.digest(&mut mix);
        for (cx, cz) in COLUMNS {
            for (pos, chunk) in self.generate_column(cx, cz) {
                mix(pos.0.y as u64);
                for y in 0..CHUNK_SIZE {
                    for z in 0..CHUNK_SIZE {
                        for x in 0..CHUNK_SIZE {
                            mix(u64::from(chunk.get(x, y, z).0));
                        }
                    }
                }
            }
        }
        hash
    }

    /// Все непустые чанки столбца `(cx, cz)`.
    pub fn generate_column(&self, cx: i32, cz: i32) -> Vec<(ChunkPos, Chunk)> {
        let mut column = ColumnBuilder::new(cx, cz);
        if self.options.flat {
            self.fill_flat(&mut column);
            return column.finish();
        }
        let infos = self.column_infos(&column);
        let caves = self.fill_terrain(&mut column, &infos);
        self.place_ores(&mut column);
        self.place_geodes(&mut column);
        self.decorate_caves(&mut column, &caves);
        self.place_fossils(&mut column, &infos);
        self.place_structures(&mut column);
        self.place_ground_cover(&mut column, &infos);
        self.place_clutter(&mut column, &infos);
        self.plant_trees(&mut column);
        self.place_cave_falls(&mut column, &infos);
        self.place_waterfalls(&mut column);
        self.place_snow(&mut column, &infos);
        column.finish()
    }

    /// Плоский мир: бедрок, камень, три слоя земли и трава на `FLAT_HEIGHT`.
    fn fill_flat(&self, column: &mut ColumnBuilder) {
        for lz in 0..CHUNK_SIZE as i32 {
            for lx in 0..CHUNK_SIZE as i32 {
                for y in WORLD_MIN_Y..=FLAT_HEIGHT {
                    let block = match FLAT_HEIGHT - y {
                        _ if y == WORLD_MIN_Y => BlockId::BEDROCK,
                        0 => BlockId::GRASS,
                        1..=3 => BlockId::DIRT,
                        _ => BlockId::STONE,
                    };
                    column.set_local(lx, y, lz, block);
                }
            }
        }
    }

    /// Рельеф и биомы всех 16×16 вертикалей столбца (порядок `z, x`).
    /// Рельеф считается один раз сеткой 20×20 (с рамкой в 2 блока — для уклона).
    fn column_infos(&self, column: &ColumnBuilder) -> Vec<ColumnInfo> {
        const SIDE: i32 = CHUNK_SIZE as i32 + 4;
        let origin = column.origin;
        let relief: Vec<terrain::Relief> = (0..SIDE * SIDE)
            .map(|i| self.relief(origin.x + i % SIDE - 2, origin.z + i / SIDE - 2))
            .collect();
        let at = |lx: i32, lz: i32| relief[((lz + 2) * SIDE + lx + 2) as usize];
        (0..(CHUNK_SIZE * CHUNK_SIZE) as i32)
            .map(|i| {
                let (lx, lz) = (i % 16, i / 16);
                let level = |dx: i32, dz: i32| at(lx + dx, lz + dz).height;
                let slope = gradient(level(2, 0) - level(-2, 0), level(0, 2) - level(0, -2));
                self.info_from(origin.x + lx, origin.z + lz, at(lx, lz), slope)
            })
            .collect()
    }

    /// Камень, почва, вода и бедрок с вырезанными пещерами; полублоки поверх рельефа.
    /// Столбец идёт сверху вниз: твёрдость — по высоте рельефа, а в зонах навесов — по
    /// трёхмерной плотности около неё; почва кладётся от каждого воздуха над камнем,
    /// поэтому у полок и арок тоже есть верх из травы или песка. Возвращает полы и потолки
    /// пещер необычного вида (их украшает `decorate_caves`).
    fn fill_terrain(
        &self,
        column: &mut ColumnBuilder,
        infos: &[ColumnInfo],
    ) -> Vec<cave_biomes::CaveSurface> {
        let origin = column.origin;
        let band = |info: &ColumnInfo| (OVERHANG_BAND as f32 * info.overhang).ceil() as i32;
        let top = infos
            .iter()
            .map(|info| info.height + band(info))
            .max()
            .unwrap_or(WORLD_MIN_Y);
        let overhangs = infos.iter().any(|info| info.overhang > 0.0);
        let max = IVec3::new(origin.x + 15, top, origin.z + 15);
        let field = features::CaveField::new(self, origin, max, overhangs);
        let lakes = self.cave_lakes_near(origin, max);
        let cave_kinds = self.cave_biomes_of(origin);
        let mut surfaces = Vec::new();
        // Вырезанные пещерой высоты вертикали (сверху вниз) — по ним украшают обычные пещеры.
        let mut carved_heights = Vec::new();
        let zones = self.cave_zone_noise(origin.x, origin.z);

        for (i, &info) in infos.iter().enumerate() {
            let (lx, lz) = (i as i32 % 16, i as i32 / 16);
            let (x, z) = (origin.x + lx, origin.z + lz);
            let site = self.cave_site(&field, x, z, info, &lakes);
            let noise = &site.noise;
            let band = band(&info);
            // Сколько твёрдых блоков подряд над текущим (−1 — над ним воздух или вода).
            let mut depth = -1;
            let cave_kind = cave_kinds[i];
            let decorated = cave_kind != cave_biomes::CaveBiome::Plain;
            let deep = info.height - cave_biomes::CAVE_DECOR_DEPTH;
            // Что над текущей клеткой: вырезанный воздух пещеры или нетронутая порода.
            let (mut above_cave, mut above_rock) = (false, false);
            carved_heights.clear();
            for y in (WORLD_MIN_Y..=(info.height + band).max(info.water)).rev() {
                let pos = IVec3::new(x, y, z);
                if y <= self.bedrock_top(x, z, y) {
                    column.set_local(lx, y, lz, BlockId::BEDROCK);
                    continue;
                }
                let solid = if band > 0 && (y - info.height).abs() <= band {
                    let shape = noise.sample(y)[3];
                    (info.height - y) as f32 + OVERHANG_BAND as f32 * info.overhang * shape > 0.0
                } else {
                    y <= info.height
                };
                if !solid {
                    depth = -1;
                    (above_cave, above_rock) = (false, false);
                    if y == info.water && info.frozen {
                        column.set_local(lx, y, lz, BlockId::ICE);
                    } else if y <= info.water {
                        let liquid = if info.lava {
                            BlockId::LAVA
                        } else {
                            BlockId::WATER
                        };
                        column.set_local(lx, y, lz, liquid);
                    }
                    continue;
                }
                depth += 1;
                let carved = self.carve(&site, y, info);
                if carved.is_some() {
                    carved_heights.push(y);
                }
                let block = carved.unwrap_or_else(|| self.ground_block(pos, depth, info.surface));
                column.set_local(lx, y, lz, block);
                let cave = carved == Some(BlockId::AIR);
                if decorated && y < deep {
                    if cave && above_rock {
                        surfaces.push(cave_biomes::CaveSurface {
                            pos: pos + IVec3::Y,
                            ceiling: true,
                            biome: cave_kind,
                        });
                    } else if carved.is_none() && above_cave {
                        surfaces.push(cave_biomes::CaveSurface {
                            pos,
                            ceiling: false,
                            biome: cave_kind,
                        });
                    }
                }
                (above_cave, above_rock) = (cave, carved.is_none());
            }
            if !decorated {
                self.decorate_plain_caves(column, (x, z), info, &carved_heights, &zones);
            }
            self.place_surface_slab(column, IVec3::new(x, info.height, z), info);
        }
        surfaces
    }
}

/// Чанки одного столбца во время генерации: плоские массивы (запись в них дешевле, чем
/// в палитру), сжатые в `Chunk` в конце. Секция заводится при первой записи не воздуха.
/// Запись за пределы столбца игнорируется.
struct ColumnBuilder {
    origin: IVec3,
    sections: Vec<Option<Box<[BlockId]>>>,
}

impl ColumnBuilder {
    fn new(cx: i32, cz: i32) -> Self {
        Self {
            origin: ChunkPos(IVec3::new(cx, MIN_CHUNK_Y, cz)).origin(),
            sections: (0..WORLD_HEIGHT_CHUNKS).map(|_| None).collect(),
        }
    }

    /// Номер секции (от низа мира) и индекс блока в ней (порядок `Chunk::iter`).
    fn locate(&self, pos: IVec3) -> Option<(usize, usize)> {
        let local = pos - self.origin;
        let size = CHUNK_SIZE as i32;
        let inside = (0..size).contains(&local.x)
            && (0..size).contains(&local.z)
            && (0..WORLD_HEIGHT).contains(&local.y);
        inside.then(|| {
            let section = local.y / size;
            let y = local.y - section * size;
            (
                section as usize,
                ((y * size + local.z) * size + local.x) as usize,
            )
        })
    }

    fn get(&self, pos: IVec3) -> Option<BlockId> {
        self.locate(pos).map(|(section, index)| {
            self.sections[section]
                .as_ref()
                .map_or(BlockId::AIR, |blocks| blocks[index])
        })
    }

    fn set(&mut self, pos: IVec3, block: BlockId) {
        if let Some((section, index)) = self.locate(pos) {
            self.put(section, index, block);
        }
    }

    /// Запись по локальным координатам столбца без проверок границ — для заполнения
    /// вертикалей рельефа, где их знают заранее (`lx`, `lz` — 0..16, `y` — в мире).
    #[inline]
    fn set_local(&mut self, lx: i32, y: i32, lz: i32, block: BlockId) {
        let level = (y - WORLD_MIN_Y) as usize;
        let index = ((level % CHUNK_SIZE) * CHUNK_SIZE + lz as usize) * CHUNK_SIZE + lx as usize;
        self.put(level / CHUNK_SIZE, index, block);
    }

    #[inline]
    fn put(&mut self, section: usize, index: usize, block: BlockId) {
        match &mut self.sections[section] {
            Some(blocks) => blocks[index] = block,
            None if block == BlockId::AIR => {}
            empty => {
                let mut blocks = vec![BlockId::AIR; CHUNK_VOLUME].into_boxed_slice();
                blocks[index] = block;
                *empty = Some(blocks);
            }
        }
    }

    fn finish(self) -> Vec<(ChunkPos, Chunk)> {
        let ColumnBuilder { origin, sections } = self;
        sections
            .into_iter()
            .enumerate()
            .filter_map(|(section, blocks)| {
                let chunk = Chunk::from_blocks(&blocks?);
                if chunk.is_empty() {
                    return None;
                }
                let pos =
                    ChunkPos::split(origin + IVec3::Y * (section as i32 * CHUNK_SIZE as i32)).0;
                Some((pos, chunk))
            })
            .collect()
    }
}

/// Уклон по перепадам высоты на базе в 4 блока по X и Z.
fn gradient(dx: f32, dz: f32) -> f32 {
    (dx * dx + dz * dz).sqrt() / 4.0
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Кусочно-линейная интерполяция по точкам `(x, y)`, отсортированным по `x`.
fn piecewise_linear(x: f32, points: &[(f32, f32)]) -> f32 {
    let (first, last) = (points[0], points[points.len() - 1]);
    if x <= first.0 {
        return first.1;
    }
    for pair in points.windows(2) {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        if x <= x1 {
            return y0 + (y1 - y0) * (x - x0) / (x1 - x0);
        }
    }
    last.1
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn fingerprint_depends_only_on_seed() {
        let a = TerrainGenerator::new(77).fingerprint();
        assert_eq!(a, TerrainGenerator::new(77).fingerprint());
        assert_ne!(a, TerrainGenerator::new(78).fingerprint());
    }

    /// Вода в болоте мутно-зелёная, листва темнее травы; карты — три слоя подряд.
    #[test]
    fn swamp_water_is_murky_green() {
        let generator = TerrainGenerator::new(1);
        let swamp = (-4000..4000)
            .step_by(64)
            .flat_map(|x| (-4000..4000).step_by(64).map(move |z| (x, z)))
            .find(|&(x, z)| generator.biome_at(x, z) == Biome::Swamp)
            .expect("болото в квадрате 8000 блоков");
        let [grass, foliage, water] = generator.climate_tints(swamp.0, swamp.1);
        assert!(water[2] < 0.85 && water[1] > water[2], "{water:?}");
        assert!(foliage.iter().zip(grass).all(|(leaf, blade)| *leaf <= blade), "{foliage:?}");

        let maps = generator.climate_tint_maps(glam::IVec2::ZERO, 4, 4, 2.0);
        assert_eq!(maps.len(), 3 * 4 * 4 * 4);
    }

    fn column_blocks(
        generator: &TerrainGenerator,
        cx: i32,
        cz: i32,
    ) -> Vec<(ChunkPos, Vec<BlockId>)> {
        generator
            .generate_column(cx, cz)
            .into_iter()
            .map(|(pos, chunk)| (pos, chunk.iter().collect()))
            .collect()
    }

    #[test]
    fn flat_world_is_grass_over_dirt_and_stone() {
        let flat = TerrainGenerator::with_options(
            5,
            WorldOptions {
                flat: true,
                dev: false,
            },
        );
        let blocks: HashMap<ChunkPos, Chunk> = flat.generate_column(-3, 2).into_iter().collect();
        let at = |y: i32| {
            let (pos, local) = ChunkPos::split(IVec3::new(-40, y, 37));
            blocks
                .get(&pos)
                .map_or(BlockId::AIR, |chunk| chunk.get_local(local))
        };
        assert_eq!(at(FLAT_HEIGHT), BlockId::GRASS);
        assert_eq!(at(FLAT_HEIGHT - 1), BlockId::DIRT);
        assert_eq!(at(0), BlockId::STONE);
        assert_eq!(at(WORLD_MIN_Y), BlockId::BEDROCK);
        assert_eq!(at(FLAT_HEIGHT + 1), BlockId::AIR);
        assert_eq!(flat.spawn_point().y, FLAT_HEIGHT + 1);
        assert_ne!(flat.fingerprint(), TerrainGenerator::new(5).fingerprint());
    }

    #[test]
    fn same_seed_generates_identical_columns() {
        let a = TerrainGenerator::new(12345);
        let b = TerrainGenerator::new(12345);
        for (cx, cz) in [(0, 0), (-3, 7), (40, -25)] {
            assert_eq!(column_blocks(&a, cx, cz), column_blocks(&b, cx, cz));
        }
    }

    /// Низкая трава покрывает большую часть открытой травы, мелочь встречается, но редко;
    /// всё это стоит на опоре.
    #[test]
    fn surface_has_short_grass_and_clutter() {
        let generator = TerrainGenerator::new(42);
        let mut counts: HashMap<BlockId, usize> = HashMap::new();
        for cz in -6..6 {
            for cx in -6..6 {
                let chunks: HashMap<ChunkPos, Chunk> =
                    generator.generate_column(cx, cz).into_iter().collect();
                let block_at = |pos: IVec3| {
                    let (chunk, local) = ChunkPos::split(pos);
                    chunks
                        .get(&chunk)
                        .map_or(BlockId::AIR, |chunk| chunk.get_local(local))
                };
                for lz in 0..16 {
                    for lx in 0..16 {
                        let (x, z) = (cx * 16 + lx, cz * 16 + lz);
                        // Растение над верхом рельефа: на уступе склона — на клетку ниже, на
                        // полублоке — выше.
                        let top = IVec3::new(x, generator.height(x, z), z);
                        for pos in [top, top + IVec3::Y, top + IVec3::Y * 2] {
                            let block = block_at(pos);
                            if block.def().shape.is_ground_cover() {
                                *counts.entry(block).or_default() += 1;
                                assert!(block_at(pos - IVec3::Y).is_solid(), "{block:?} {pos}");
                            }
                        }
                    }
                }
            }
        }
        let count = |block| counts.get(&block).copied().unwrap_or(0);
        let columns = 144 * 256;
        assert!(count(BlockId::SHORT_GRASS) > columns / 10, "{counts:?}");
        let clutter = count(BlockId::PEBBLES)
            + count(BlockId::TWIGS)
            + count(BlockId::CLOVER)
            + count(BlockId::BROWN_MUSHROOM)
            + count(BlockId::RED_MUSHROOM);
        assert!((10..columns / 20).contains(&clutter), "{counts:?}");
    }

    /// На голой скале гор — слои пород, на крутых горных склонах — осыпи гравия.
    #[test]
    fn mountains_have_rock_strata_and_scree() {
        let generator = TerrainGenerator::new(42);
        let mut tops: HashMap<BlockId, usize> = HashMap::new();
        for z in (-6000..6000).step_by(41) {
            for x in (-6000..6000).step_by(41) {
                let sample = generator.surface_sample(x, z);
                if sample.height >= MOUNTAIN_LEVEL {
                    *tops.entry(sample.top).or_default() += 1;
                }
            }
        }
        for block in [
            BlockId::STONE,
            BlockId::ANDESITE,
            BlockId::GRANITE,
            BlockId::DIORITE,
            BlockId::GRAVEL,
        ] {
            assert!(tops.get(&block).copied().unwrap_or(0) > 10, "{block:?}: {tops:?}");
        }
    }

    /// В джунглях с крон свисают лианы; каждая держится за опору сзади или за лиану над ней.
    #[test]
    fn jungle_vines_hang_from_leaves() {
        let generator = TerrainGenerator::new(1);
        let (x, z) = (-6000..6000)
            .step_by(64)
            .flat_map(|x| (-6000..6000).step_by(64).map(move |z| (x, z)))
            .find(|&(x, z)| {
                [(0, 0), (40, 0), (0, 40), (-40, 0), (0, -40)]
                    .iter()
                    .all(|&(dx, dz)| generator.biome_at(x + dx, z + dz) == Biome::Jungle)
            })
            .expect("джунгли в квадрате 12 км");
        let (cx, cz) = (x.div_euclid(16), z.div_euclid(16));
        let chunks: HashMap<ChunkPos, Chunk> = (-1..=1)
            .flat_map(|dz| (-1..=1).map(move |dx| (cx + dx, cz + dz)))
            .flat_map(|(x, z)| generator.generate_column(x, z))
            .collect();
        let block_at = |pos: IVec3| {
            let (chunk, local) = ChunkPos::split(pos);
            chunks
                .get(&chunk)
                .map_or(BlockId::AIR, |chunk| chunk.get_local(local))
        };
        let mut vines = 0;
        for (&pos, chunk) in &chunks {
            if (pos.0.x - cx).abs() + (pos.0.z - cz).abs() > 0 {
                continue;
            }
            for (index, block) in chunk.iter().enumerate() {
                if block.base() != BlockId::VINE {
                    continue;
                }
                vines += 1;
                let local = IVec3::new(
                    (index % 16) as i32,
                    (index / 256) as i32,
                    (index / 16 % 16) as i32,
                );
                let at = pos.origin() + local;
                let facing = block.get::<crate::world::block::Facing>().unwrap();
                let behind = block_at(at + IVec3::from(facing.opposite().face().normal()));
                let above = block_at(at + IVec3::Y);
                assert!(
                    behind.is_solid() || above == block,
                    "лиана в {at} без опоры: сзади {behind:?}, сверху {above:?}"
                );
            }
        }
        assert!(vines > 10, "{vines}");
    }

    /// Болото — кочки и мелкие заводи вперемешку: на воде кувшинки, на суше пятна ила.
    #[test]
    fn swamp_has_pools_lily_pads_and_mud() {
        let generator = TerrainGenerator::new(1);
        let (x, z) = (-8000..8000)
            .step_by(48)
            .flat_map(|x| (-8000..8000).step_by(48).map(move |z| (x, z)))
            .find(|&(x, z)| {
                [(0, 0), (24, 0), (0, 24), (-24, 0), (0, -24)]
                    .iter()
                    .all(|&(dx, dz)| generator.biome_at(x + dx, z + dz) == Biome::Swamp)
            })
            .expect("болото в квадрате 16 км");
        let (cx, cz) = (x.div_euclid(16), z.div_euclid(16));
        let chunks: HashMap<ChunkPos, Chunk> = (-1..=1)
            .flat_map(|dz| (-1..=1).map(move |dx| (cx + dx, cz + dz)))
            .flat_map(|(x, z)| generator.generate_column(x, z))
            .collect();
        let block_at = |pos: IVec3| {
            let (chunk, local) = ChunkPos::split(pos);
            chunks
                .get(&chunk)
                .map_or(BlockId::AIR, |chunk| chunk.get_local(local))
        };
        let (mut pools, mut land, mut lilies, mut mud) = (0, 0, 0, 0);
        for z in (cz - 1) * 16..(cz + 2) * 16 {
            for x in (cx - 1) * 16..(cx + 2) * 16 {
                let sample = generator.surface_sample(x, z);
                if sample.height < sample.water {
                    pools += 1;
                } else {
                    land += 1;
                    mud += (sample.top == BlockId::MUD) as u32;
                }
                let above = IVec3::new(x, SEA_LEVEL + 1, z);
                if block_at(above) == BlockId::LILY_PAD {
                    lilies += 1;
                    assert!(block_at(above - IVec3::Y).is_water(), "кувшинка не на воде в {above}");
                }
            }
        }
        assert!(pools > 100 && land > 100, "заводей {pools}, суши {land}");
        assert!(lilies > 5 && mud > 10, "кувшинок {lilies}, ила {mud}");
    }

    /// На цветочном лугу растут все виды цветов, и одного вида — куртинами.
    #[test]
    fn flower_meadow_has_every_flower() {
        let generator = TerrainGenerator::new(1);
        let (x, z) = (-8000..8000)
            .step_by(48)
            .flat_map(|x| (-8000..8000).step_by(48).map(move |z| (x, z)))
            .find(|&(x, z)| {
                [(0, 0), (24, 0), (0, 24), (-24, 0), (0, -24)]
                    .iter()
                    .all(|&(dx, dz)| generator.biome_at(x + dx, z + dz) == Biome::FlowerMeadow)
            })
            .expect("цветочный луг в квадрате 16 км");
        let (cx, cz) = (x.div_euclid(16), z.div_euclid(16));
        let mut counts: HashMap<BlockId, usize> = HashMap::new();
        for (cx, cz) in (-2..=2).flat_map(|dz| (-2..=2).map(move |dx| (cx + dx, cz + dz))) {
            for (_, chunk) in generator.generate_column(cx, cz) {
                for block in chunk.iter() {
                    *counts.entry(block).or_default() += 1;
                }
            }
        }
        for flower in [
            BlockId::YELLOW_FLOWER,
            BlockId::RED_FLOWER,
            BlockId::CORNFLOWER,
            BlockId::DAISY,
            BlockId::BELLFLOWER,
            BlockId::TULIP,
        ] {
            assert!(counts.get(&flower).copied().unwrap_or(0) > 5, "{flower:?}: {counts:?}");
        }
    }

    #[test]
    fn different_seeds_generate_different_terrain() {
        let a = TerrainGenerator::new(1);
        let b = TerrainGenerator::new(2);
        let differs = (0..64).any(|i| a.height(i * 37, i * 11) != b.height(i * 37, i * 11));
        assert!(differs);
    }

    #[test]
    fn heights_stay_inside_world() {
        let generator = TerrainGenerator::new(7);
        for i in -100..100 {
            let height = generator.height(i * 53, i * -29);
            assert!(
                (WORLD_MIN_Y + 1..WORLD_MAX_Y - 9).contains(&height),
                "{height}"
            );
        }
    }

    /// Подсчёт блоков в квадрате столбцов: пещеры, руды и биомы должны встречаться
    /// в разумных пропорциях, а дно — быть сплошным бедроком.
    #[test]
    fn underground_has_caves_ores_and_bedrock_floor() {
        let generator = TerrainGenerator::new(42);
        let mut counts: HashMap<BlockId, usize> = HashMap::new();
        let mut underground = 0;
        let mut carved = 0;

        for cz in -2..2 {
            for cx in -2..2 {
                let chunks: HashMap<ChunkPos, Chunk> =
                    generator.generate_column(cx, cz).into_iter().collect();
                let block_at = |x: i32, y: i32, z: i32| {
                    let (pos, local) = ChunkPos::split(IVec3::new(x, y, z));
                    chunks
                        .get(&pos)
                        .map_or(BlockId::AIR, |chunk| chunk.get_local(local))
                };
                for lz in 0..16 {
                    for lx in 0..16 {
                        let (x, z) = (cx * 16 + lx, cz * 16 + lz);
                        assert_eq!(block_at(x, WORLD_MIN_Y, z), BlockId::BEDROCK);
                        let height = generator.height(x, z);
                        for y in WORLD_MIN_Y + 5..height - 6 {
                            let block = block_at(x, y, z);
                            *counts.entry(block).or_default() += 1;
                            underground += 1;
                            if matches!(block, BlockId::AIR | BlockId::LAVA) {
                                carved += 1;
                            }
                        }
                    }
                }
            }
        }

        let share = carved as f32 / underground as f32;
        assert!((0.01..0.2).contains(&share), "доля пещер {share}");
        assert!(counts.get(&BlockId::COAL_ORE).copied().unwrap_or(0) > 50);
        assert!(counts.get(&BlockId::IRON_ORE).copied().unwrap_or(0) > 20);
    }

    #[test]
    fn piecewise_linear_interpolates_and_clamps() {
        let points = [(0.0, 10.0), (1.0, 20.0), (2.0, 0.0)];
        assert_eq!(piecewise_linear(-5.0, &points), 10.0);
        assert_eq!(piecewise_linear(0.5, &points), 15.0);
        assert_eq!(piecewise_linear(1.5, &points), 10.0);
        assert_eq!(piecewise_linear(9.0, &points), 0.0);
    }
}

#[cfg(test)]
mod bench {
    use std::time::{Duration, Instant};

    use super::*;

    /// Время генерации столбца по фазам: `cargo test --release bench_generation -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_generation() {
        let generator = TerrainGenerator::new(42);
        // Прогрев: первые столбцы идут с холодными кэшами и частотой ядра — без него
        // 64 столбца давали вдвое больше устоявшегося времени.
        for i in 0..32 {
            std::hint::black_box(generator.generate_column(-100 - i, 100));
        }
        // Сетка 32×32 с шагом 5 столбцов (~2.5 км²): разные биомы и рельеф.
        let columns: Vec<(i32, i32)> = (0..1024).map(|i| (i % 32 * 5, i / 32 * 5)).collect();
        let mut phases = [Duration::ZERO; 5];
        let started = Instant::now();
        for &(cx, cz) in &columns {
            let mut column = ColumnBuilder::new(cx, cz);
            let mut lap = Instant::now();
            let infos = generator.column_infos(&column);
            phases[0] += lap.elapsed();
            lap = Instant::now();
            let caves = generator.fill_terrain(&mut column, &infos);
            phases[1] += lap.elapsed();
            lap = Instant::now();
            generator.place_ores(&mut column);
            generator.place_geodes(&mut column);
            generator.decorate_caves(&mut column, &caves);
            generator.place_fossils(&mut column, &infos);
            generator.place_structures(&mut column);
            phases[2] += lap.elapsed();
            lap = Instant::now();
            generator.place_ground_cover(&mut column, &infos);
            generator.place_clutter(&mut column, &infos);
            generator.plant_trees(&mut column);
            generator.place_cave_falls(&mut column, &infos);
            generator.place_waterfalls(&mut column);
            generator.place_snow(&mut column, &infos);
            phases[3] += lap.elapsed();
            lap = Instant::now();
            std::hint::black_box(column.finish());
            phases[4] += lap.elapsed();
        }
        let n = columns.len() as u32;
        crate::bench::report_time(
            "генерация столбца",
            started.elapsed() / n,
            // Фаза B ставила 0.6 мс для мира без биомов, декора и подземных озёр.
            Duration::from_micros(700),
        );
        for (name, phase) in [
            "рельеф и биомы",
            "блоки и пещеры",
            "руды",
            "трава и деревья",
            "сборка",
        ]
        .iter()
        .zip(phases)
        {
            eprintln!("  {name}: {:?}", phase / n);
        }
    }
}
