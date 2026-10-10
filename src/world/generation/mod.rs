//! Процедурная генерация мира по seed.
//!
//! Мир генерируется столбцами чанков. Столбец зависит только от seed и своих координат,
//! поэтому порядок генерации не влияет на результат — это нужно для streaming.
//! Объекты, выступающие за столбец (кроны, рудные жилы), считаются и для соседних столбцов,
//! а всё, от чего они зависят (высота, биом, пещеры), — чистые функции координат.

mod features;
mod trees;

use glam::IVec3;

use super::{
    MIN_CHUNK_Y, WORLD_HEIGHT, WORLD_HEIGHT_CHUNKS, WORLD_MAX_Y, WORLD_MIN_Y,
    block::BlockId,
    chunk::{CHUNK_SIZE, CHUNK_VOLUME, Chunk, ChunkPos},
    noise::{Perlin, derive_seed, hash2},
};

pub const SEA_LEVEL: i32 = 48;
/// Выше этого уровня поверхность — камень, ещё выше — снег (с небольшим разбросом).
const STONE_LEVEL: i32 = 86;
const SNOW_LEVEL: i32 = 98;
/// Перепад высот к соседям, начиная с которого склон считается скалой.
const CLIFF_SLOPE: i32 = 4;
/// Толщина слоя земли или песка под поверхностью.
const SOIL_DEPTH: i32 = 3;
/// В пустыне под песком — песчаник такой толщины.
const SANDSTONE_DEPTH: i32 = 4;

pub struct TerrainGenerator {
    seed: u64,
    continents: Perlin,
    hills: Perlin,
    mountains: Perlin,
    mountain_mask: Perlin,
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
}

/// Всё, что нужно знать о вертикальном столбце блоков.
#[derive(Clone, Copy, Debug)]
struct ColumnInfo {
    height: i32,
    /// Поверх верхнего блока лежит полублок.
    slab: bool,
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
            mountain_mask: layer(4),
            details: layer(5),
            forests: layer(6),
            temperature: layer(7),
            humidity: layer(8),
            cave_cheese: layer(9),
            cave_tunnel_a: layer(10),
            cave_tunnel_b: layer(11),
        }
    }

    /// Высота верхнего твёрдого блока столбца (без учёта пещер).
    pub fn height(&self, x: i32, z: i32) -> i32 {
        self.terrain(x, z).0
    }

    /// Высота и полублок поверх неё: рельеф непрерывен, и если до следующего целого
    /// блока осталось меньше половины, сверху лежит полублок — ступени вдвое ниже.
    fn terrain(&self, x: i32, z: i32) -> (i32, bool) {
        let level = self.continuous_height(x, z);
        let height = level.floor() as i32;
        let clamped = height.clamp(WORLD_MIN_Y + 1, WORLD_MAX_Y - 10);
        (clamped, clamped == height && level - level.floor() >= 0.5)
    }

    /// Высота рельефа без округления до блоков.
    fn continuous_height(&self, x: i32, z: i32) -> f32 {
        let (fx, fz) = (x as f32, z as f32);

        // Континентальность: океаны, побережья, равнины.
        let continent = self.continents.fbm2(fx / 700.0, fz / 700.0, 4);
        let base = piecewise_linear(
            continent,
            &[
                (-0.6, 26.0),
                (-0.2, 38.0),
                (-0.02, 46.0),
                (0.08, 50.0),
                (0.4, 60.0),
                (0.7, 66.0),
            ],
        );
        let inland = smoothstep(-0.05, 0.25, continent);

        let hills = self.hills.fbm2(fx / 140.0, fz / 140.0, 4) * 10.0 * (0.3 + 0.7 * inland);

        // Горы: «хребтовый» шум под маской, которая отводит им отдельные районы.
        let mask_noise = self.mountain_mask.fbm2(fx / 500.0, fz / 500.0, 2);
        let mask = smoothstep(0.05, 0.4, mask_noise + 0.3 * continent) * inland;
        let ridge = 1.0 - self.mountains.fbm2(fx / 220.0, fz / 220.0, 5).abs();
        let mountains = ridge.powi(3) * 70.0 * mask;

        base + hills + mountains
    }

    /// Биом по высоте, температуре и влажности.
    pub fn biome(&self, x: i32, z: i32, height: i32) -> Biome {
        let detail = self.details.noise2(x as f32 / 24.0, z as f32 / 24.0);
        if height < SEA_LEVEL - 1 {
            return Biome::Ocean;
        }
        if height <= SEA_LEVEL + 1 + (detail * 1.5).round() as i32 {
            return Biome::Beach;
        }
        if height >= STONE_LEVEL - 8 + (detail * 4.0).round() as i32 {
            return Biome::Mountains;
        }

        let temperature = self.temperature.fbm2(x as f32 / 800.0, z as f32 / 800.0, 3);
        let humidity = self.humidity.fbm2(x as f32 / 600.0, z as f32 / 600.0, 3);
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
        if !info.slab || top.y < SEA_LEVEL {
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
        format!(
            "биом {:?}  высота {}  конт. {:.2}  темп. {:.2}  влаж. {:.2}",
            info.biome,
            info.height as f32 + if info.slab { 0.5 } else { 0.0 },
            self.continents.fbm2(fx / 700.0, fz / 700.0, 4),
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
        }
    }

    fn column_info(&self, x: i32, z: i32) -> ColumnInfo {
        let (height, slab) = self.terrain(x, z);
        let biome = self.biome(x, z, height);
        ColumnInfo {
            height,
            slab,
            biome,
            surface: self.surface(x, z, height, biome),
        }
    }

    fn surface(&self, x: i32, z: i32, height: i32, biome: Biome) -> Surface {
        match biome {
            Biome::Ocean => return Surface::Seabed,
            Biome::Beach => return Surface::Sand,
            Biome::Desert => return Surface::Desert,
            _ => {}
        }

        let jitter = (self.details.noise2(x as f32 / 24.0, z as f32 / 24.0) * 4.0).round() as i32;
        if height >= SNOW_LEVEL + jitter {
            return Surface::Snow;
        }

        let slope = (self.height(x + 1, z) - self.height(x - 1, z))
            .abs()
            .max((self.height(x, z + 1) - self.height(x, z - 1)).abs());
        if slope >= CLIFF_SLOPE || height >= STONE_LEVEL + jitter {
            return Surface::Rock;
        }

        if biome == Biome::Taiga {
            Surface::SnowyGround
        } else {
            Surface::Grass
        }
    }

    /// Блок нетронутого столбца (до пещер, руд и растительности) на высоте `y`.
    fn column_block(&self, x: i32, y: i32, z: i32, info: ColumnInfo) -> BlockId {
        if y <= self.bedrock_top(x, z, y) {
            return BlockId::BEDROCK;
        }
        if y > info.height {
            return if y <= SEA_LEVEL {
                BlockId::WATER
            } else {
                BlockId::AIR
            };
        }

        let depth = info.height - y;
        match info.surface {
            Surface::Desert if depth <= SOIL_DEPTH => BlockId::SAND,
            Surface::Desert if depth <= SOIL_DEPTH + SANDSTONE_DEPTH => BlockId::SANDSTONE,
            _ if depth > SOIL_DEPTH => BlockId::STONE,
            Surface::Grass if depth == 0 => BlockId::GRASS,
            Surface::SnowyGround | Surface::Snow if depth == 0 => BlockId::SNOW,
            Surface::Grass | Surface::SnowyGround => BlockId::DIRT,
            Surface::Sand | Surface::Desert => BlockId::SAND,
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
        let origin = column.origin;
        let mut infos = Vec::with_capacity(CHUNK_SIZE * CHUNK_SIZE);

        for lz in 0..CHUNK_SIZE as i32 {
            for lx in 0..CHUNK_SIZE as i32 {
                let (x, z) = (origin.x + lx, origin.z + lz);
                let info = self.column_info(x, z);

                for y in WORLD_MIN_Y..=info.height.max(SEA_LEVEL) {
                    let mut block = self.column_block(x, y, z, info);
                    if y <= info.height && block != BlockId::BEDROCK && self.is_cave(x, y, z, info)
                    {
                        block = if y <= features::LAVA_LEVEL {
                            BlockId::LAVA
                        } else {
                            BlockId::AIR
                        };
                    }
                    column.set(IVec3::new(x, y, z), block);
                }
                self.place_surface_slab(&mut column, IVec3::new(x, info.height, z), info);
                infos.push(info);
            }
        }

        self.place_ores(&mut column);
        self.place_ground_cover(&mut column, &infos);
        self.plant_trees(&mut column);
        column.finish()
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
            assert!((WORLD_MIN_Y + 1..WORLD_MAX_Y - 9).contains(&height), "{height}");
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
            let origin = column.origin;
            let mut lap = Instant::now();
            let infos: Vec<_> = (0..CHUNK_SIZE as i32 * CHUNK_SIZE as i32)
                .map(|i| generator.column_info(origin.x + i % 16, origin.z + i / 16))
                .collect();
            phases[0] += lap.elapsed();
            lap = Instant::now();
            for (i, info) in infos.iter().enumerate() {
                let (x, z) = (origin.x + i as i32 % 16, origin.z + i as i32 / 16);
                for y in WORLD_MIN_Y..=info.height.max(SEA_LEVEL) {
                    let mut block = generator.column_block(x, y, z, *info);
                    if y <= info.height
                        && block != BlockId::BEDROCK
                        && generator.is_cave(x, y, z, *info)
                    {
                        block = BlockId::AIR;
                    }
                    column.set(IVec3::new(x, y, z), block);
                }
            }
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
        eprintln!("столбец в среднем {:?}", started.elapsed() / n);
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
