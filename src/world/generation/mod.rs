//! Процедурная генерация мира по seed.
//!
//! Мир генерируется столбцами чанков. Столбец зависит только от seed и своих координат,
//! поэтому порядок генерации не влияет на результат — это нужно для streaming.
//! Объекты, выступающие за столбец (кроны, рудные жилы), считаются и для соседних столбцов,
//! а всё, от чего они зависят (высота, биом, пещеры), — чистые функции координат.

mod features;
mod terrain;
mod trees;

use terrain::Climate;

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
/// Толщина слоя земли или песка под поверхностью.
const SOIL_DEPTH: i32 = 3;
/// В пустыне под песком — песчаник такой толщины.
const SANDSTONE_DEPTH: i32 = 4;
/// На сколько блоков вверх и вниз от высоты рельефа трёхмерная плотность может сдвинуть
/// поверхность при полной силе навесов.
const OVERHANG_BAND: i32 = 28;

pub struct TerrainGenerator {
    seed: u64,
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
    overhangs: Perlin,
    details: Perlin,
    forests: Perlin,
    temperature: Perlin,
    humidity: Perlin,
    cave_cheese: Perlin,
    cave_tunnel_a: Perlin,
    cave_tunnel_b: Perlin,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Biome {
    Ocean,
    Beach,
    Plains,
    Forest,
    Desert,
    Taiga,
    Mountains,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Surface {
    Grass,
    Sand,
    Desert,
    /// Крутой склон в пустыне: песчаник до самого верха.
    DesertRock,
    Seabed,
    Rock,
    Snow,
    /// Земля, присыпанная снегом (тайга).
    SnowyGround,
}

/// Поверхность столбца, см. `TerrainGenerator::surface_sample`.
#[derive(Clone, Copy, Debug)]
pub struct SurfaceSample {
    /// Высота верхнего твёрдого блока.
    pub height: i32,
    /// Поверх него — полублок.
    pub slab: bool,
    pub top: BlockId,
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
}

impl TerrainGenerator {
    pub fn new(seed: u64) -> Self {
        let layer = |salt| Perlin::new(derive_seed(seed, salt));
        Self {
            seed,
            continents: layer(1),
            hills: layer(2),
            mountains: layer(3),
            massifs: layer(4),
            chains: layer(18),
            plateaus: layer(19),
            spires: layer(20),
            canyons: layer(21),
            drama: layer(22),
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
        }
    }

    /// Высота верхнего твёрдого блока столбца (без учёта пещер).
    #[cfg(test)]
    pub fn height(&self, x: i32, z: i32) -> i32 {
        self.terrain(x, z).0
    }

    /// Верх рельефа или воды над ним — куда ставить игрока при телепорте.
    pub fn surface_level(&self, x: i32, z: i32) -> i32 {
        let (height, _, water) = self.terrain(x, z);
        height.max(water)
    }

    /// Точка появления в новом мире: ближайшая к началу координат суша не в горах
    /// (поиск по расширяющимся квадратам с шагом 16 блоков).
    pub fn spawn_point(&self) -> IVec3 {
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

    /// Биом по высоте, уровню воды, температуре и влажности.
    fn biome(&self, x: i32, z: i32, height: i32, water: i32, climate: &Climate) -> Biome {
        let detail = self.details.noise2(x as f32 / 24.0, z as f32 / 24.0);
        if height < water - 1 && water == SEA_LEVEL {
            return Biome::Ocean;
        }
        if height <= water + 1 + (detail * 1.5).round() as i32 {
            return Biome::Beach;
        }
        // Граница биомов — не линия, а полоса в несколько блоков: климат для выбора биома
        // чуть дрожит мелким шумом, и соседние биомы на кромке перемежаются.
        let (fx, fz) = (x as f32, z as f32);
        let climate = &Climate {
            temperature: climate.temperature + 0.04 * self.details.noise2(fx / 6.0, fz / 6.0),
            humidity: climate.humidity
                + 0.04 * self.details.noise2(fx / 6.0 + 57.0, fz / 6.0 - 31.0),
            ..*climate
        };
        let (temperature, humidity) = (climate.temperature, climate.humidity);
        // Сухие плато и горы остаются пустыней — без снега.
        if climate.aridity() > 0.5 {
            return Biome::Desert;
        }
        if height >= MOUNTAIN_LEVEL + (detail * 6.0).round() as i32 {
            return Biome::Mountains;
        }

        if temperature > 0.18 && humidity < 0.0 {
            Biome::Desert
        } else if temperature < -0.2 {
            Biome::Taiga
        } else if humidity > 0.08 {
            Biome::Forest
        } else {
            Biome::Plains
        }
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
        let (fx, fz) = (x as f32, z as f32);
        let info = self.column_info(x, z);
        let climate = self.climate(x, z);
        format!(
            "биом {:?}  высота {}  вода {}  конт. {:.2}  эроз. {:.2}  хребты {:.2}  река {:.3}  темп. {:.2}  влаж. {:.2}",
            info.biome,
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
        let info = self.column_info(x, z);
        let top = match info.surface {
            Surface::Grass => BlockId::GRASS,
            Surface::Sand | Surface::Desert | Surface::Seabed => BlockId::SAND,
            Surface::DesertRock => BlockId::SANDSTONE,
            Surface::Rock => BlockId::STONE,
            Surface::Snow | Surface::SnowyGround => BlockId::SNOW,
        };
        let canopy = match info.biome {
            Biome::Forest => Some(BlockId::OAK_LEAVES),
            Biome::Taiga => Some(BlockId::SPRUCE_LEAVES),
            _ => None,
        };
        SurfaceSample {
            height: info.height,
            slab: info.slab,
            top,
            canopy,
            water: info.water,
        }
    }

    fn column_info(&self, x: i32, z: i32) -> ColumnInfo {
        let level = |dx: i32, dz: i32| self.relief(x + dx, z + dz).height;
        let slope = gradient(level(2, 0) - level(-2, 0), level(0, 2) - level(0, -2));
        self.info_from(x, z, self.relief(x, z), slope)
    }

    /// Сведения о столбце по уже посчитанному рельефу и уклону.
    fn info_from(&self, x: i32, z: i32, relief: terrain::Relief, slope: f32) -> ColumnInfo {
        let (height, slab, water) = Self::round_relief(relief);
        let biome = self.biome(x, z, height, water, &relief.climate);
        ColumnInfo {
            height,
            // У навесов верх столбца не там, где `height`, — без полублоков.
            slab: slab && relief.overhang <= 0.0,
            water,
            overhang: relief.overhang,
            biome,
            surface: self.surface(x, z, height, water, biome, slope),
        }
    }

    fn surface(
        &self,
        x: i32,
        z: i32,
        height: i32,
        water: i32,
        biome: Biome,
        slope: f32,
    ) -> Surface {
        if height < water {
            return Surface::Seabed;
        }
        match biome {
            Biome::Ocean => return Surface::Seabed,
            Biome::Beach => return Surface::Sand,
            Biome::Desert if slope >= CLIFF_GRADIENT => return Surface::DesertRock,
            Biome::Desert => return Surface::Desert,
            _ => {}
        }

        let jitter = (self.details.noise2(x as f32 / 24.0, z as f32 / 24.0) * 4.0
            + self.details.noise2(x as f32 / 90.0, z as f32 / 90.0) * 10.0)
            .round() as i32;
        // Порог уклона слегка плавает, чтобы граница скалы не шла по изолинии.
        let wobble = 0.25 * self.details.noise2(x as f32 / 11.0, z as f32 / 11.0);
        if slope >= ALPINE_CLIFF_GRADIENT + wobble && height >= STONE_LEVEL - 20 + jitter {
            return Surface::Rock;
        }
        if height >= SNOW_LEVEL + jitter {
            return Surface::Snow;
        }
        if slope >= CLIFF_GRADIENT + wobble || height >= STONE_LEVEL + jitter {
            return Surface::Rock;
        }

        if biome == Biome::Taiga {
            Surface::SnowyGround
        } else {
            Surface::Grass
        }
    }

    /// Материал твёрдого блока на глубине `depth` от ближайшего воздуха или воды над ним
    /// (0 — верхний блок): почва поверх камня по типу поверхности. В пустыне выше уровня
    /// моря вся толща — песчаник: обрывы плато не вскрывают серый камень.
    fn ground_block(&self, pos: IVec3, depth: i32, surface: Surface) -> BlockId {
        let (x, z) = (pos.x, pos.z);
        match surface {
            Surface::Desert if depth <= SOIL_DEPTH => BlockId::SAND,
            Surface::Desert | Surface::DesertRock
                if depth <= SOIL_DEPTH + SANDSTONE_DEPTH || pos.y > SEA_LEVEL =>
            {
                BlockId::SANDSTONE
            }
            _ if depth > SOIL_DEPTH => BlockId::STONE,
            Surface::Grass if depth == 0 => BlockId::GRASS,
            Surface::SnowyGround | Surface::Snow if depth == 0 => BlockId::SNOW,
            Surface::Grass | Surface::SnowyGround => BlockId::DIRT,
            Surface::Sand | Surface::Desert => BlockId::SAND,
            Surface::DesertRock => BlockId::SANDSTONE,
            Surface::Seabed => {
                if self.details.noise2(x as f32 / 9.0, z as f32 / 9.0) > 0.15 {
                    BlockId::GRAVEL
                } else {
                    BlockId::SAND
                }
            }
            Surface::Snow | Surface::Rock => BlockId::STONE,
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

    /// Все непустые чанки столбца `(cx, cz)`.
    pub fn generate_column(&self, cx: i32, cz: i32) -> Vec<(ChunkPos, Chunk)> {
        let mut column = ColumnBuilder::new(cx, cz);
        let infos = self.column_infos(&column);
        self.fill_terrain(&mut column, &infos);
        self.place_ores(&mut column);
        self.place_ground_cover(&mut column, &infos);
        self.plant_trees(&mut column);
        column.finish()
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
    /// поэтому у полок и арок тоже есть верх из травы или песка.
    fn fill_terrain(&self, column: &mut ColumnBuilder, infos: &[ColumnInfo]) {
        let origin = column.origin;
        let band = |info: &ColumnInfo| (OVERHANG_BAND as f32 * info.overhang).ceil() as i32;
        let top = infos
            .iter()
            .map(|info| info.height + band(info))
            .max()
            .unwrap_or(WORLD_MIN_Y);
        let overhangs = infos.iter().any(|info| info.overhang > 0.0);
        let field = features::CaveField::new(
            self,
            origin,
            IVec3::new(origin.x + 15, top, origin.z + 15),
            overhangs,
        );

        for (i, &info) in infos.iter().enumerate() {
            let (x, z) = (origin.x + i as i32 % 16, origin.z + i as i32 / 16);
            let noise = field.column(x, z);
            let band = band(&info);
            // Сколько твёрдых блоков подряд над текущим (−1 — над ним воздух или вода).
            let mut depth = -1;
            for y in (WORLD_MIN_Y..=(info.height + band).max(info.water)).rev() {
                let pos = IVec3::new(x, y, z);
                if y <= self.bedrock_top(x, z, y) {
                    column.set(pos, BlockId::BEDROCK);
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
                    if y <= info.water {
                        column.set(pos, BlockId::WATER);
                    }
                    continue;
                }
                depth += 1;
                let block = if self.is_cave_in(&noise, y, info) {
                    if y <= features::LAVA_LEVEL {
                        BlockId::LAVA
                    } else {
                        BlockId::AIR
                    }
                } else {
                    self.ground_block(pos, depth, info.surface)
                };
                column.set(pos, block);
            }
            self.place_surface_slab(column, IVec3::new(x, info.height, z), info);
        }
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
        let Some((section, index)) = self.locate(pos) else {
            return;
        };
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
    fn same_seed_generates_identical_columns() {
        let a = TerrainGenerator::new(12345);
        let b = TerrainGenerator::new(12345);
        for (cx, cz) in [(0, 0), (-3, 7), (40, -25)] {
            assert_eq!(column_blocks(&a, cx, cz), column_blocks(&b, cx, cz));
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
        let columns: Vec<(i32, i32)> = (0..64).map(|i| (i % 8 * 5, i / 8 * 5)).collect();
        let mut phases = [Duration::ZERO; 5];
        let started = Instant::now();
        for &(cx, cz) in &columns {
            let mut column = ColumnBuilder::new(cx, cz);
            let mut lap = Instant::now();
            let infos = generator.column_infos(&column);
            phases[0] += lap.elapsed();
            lap = Instant::now();
            generator.fill_terrain(&mut column, &infos);
            phases[1] += lap.elapsed();
            lap = Instant::now();
            generator.place_ores(&mut column);
            phases[2] += lap.elapsed();
            lap = Instant::now();
            generator.place_ground_cover(&mut column, &infos);
            generator.plant_trees(&mut column);
            phases[3] += lap.elapsed();
            lap = Instant::now();
            std::hint::black_box(column.finish());
            phases[4] += lap.elapsed();
        }
        let n = columns.len() as u32;
        crate::bench::report_time(
            "генерация столбца",
            started.elapsed() / n,
            Duration::from_micros(600),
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
