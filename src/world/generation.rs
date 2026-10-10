//! Процедурная генерация мира по seed.
//!
//! Мир генерируется столбцами чанков. Столбец зависит только от seed и своих координат,
//! поэтому порядок генерации не влияет на результат — это нужно для streaming.

use glam::IVec3;

use super::{
    World,
    block::BlockId,
    chunk::{CHUNK_SIZE, Chunk, ChunkPos},
    noise::{Perlin, derive_seed, hash2},
};

/// Высота мира в чанках.
pub const WORLD_HEIGHT_CHUNKS: i32 = 8;
const WORLD_HEIGHT: i32 = WORLD_HEIGHT_CHUNKS * CHUNK_SIZE as i32;

pub const SEA_LEVEL: i32 = 48;
/// Выше этого уровня поверхность — камень, ещё выше — снег (с небольшим разбросом).
const STONE_LEVEL: i32 = 86;
const SNOW_LEVEL: i32 = 98;
/// Перепад высот к соседям, начиная с которого склон считается скалой.
const CLIFF_SLOPE: i32 = 4;
/// Толщина слоя земли или песка под поверхностью.
const SOIL_DEPTH: i32 = 3;

/// Деревья ставятся не чаще одного на клетку `TREE_CELL × TREE_CELL`.
const TREE_CELL: i32 = 6;
/// Насколько крона выступает от ствола — столько столбцов вокруг чанка проверяется на деревья.
const TREE_RADIUS: i32 = 2;

pub struct TerrainGenerator {
    seed: u64,
    continents: Perlin,
    hills: Perlin,
    mountains: Perlin,
    mountain_mask: Perlin,
    details: Perlin,
    forests: Perlin,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Surface {
    Grass,
    Beach,
    Seabed,
    Rock,
    Snow,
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
        }
    }

    /// Высота верхнего твёрдого блока столбца.
    pub fn height(&self, x: i32, z: i32) -> i32 {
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

        let height = (base + hills + mountains).round() as i32;
        height.clamp(1, WORLD_HEIGHT - 10)
    }

    fn surface(&self, x: i32, z: i32, height: i32) -> Surface {
        let detail = self.details.noise2(x as f32 / 24.0, z as f32 / 24.0);
        let jitter = (detail * 4.0).round() as i32;

        if height < SEA_LEVEL - 1 {
            return Surface::Seabed;
        }
        if height <= SEA_LEVEL + 1 + (detail * 1.5).round() as i32 {
            return Surface::Beach;
        }
        if height >= SNOW_LEVEL + jitter {
            return Surface::Snow;
        }

        let slope = (self.height(x + 1, z) - self.height(x - 1, z))
            .abs()
            .max((self.height(x, z + 1) - self.height(x, z - 1)).abs());
        if slope >= CLIFF_SLOPE || height >= STONE_LEVEL + jitter {
            return Surface::Rock;
        }

        Surface::Grass
    }

    /// Блок столбца на высоте `y`, если поверхность находится на `height`.
    fn column_block(&self, x: i32, z: i32, y: i32, height: i32, surface: Surface) -> BlockId {
        if y > height {
            return if y <= SEA_LEVEL {
                BlockId::WATER
            } else {
                BlockId::AIR
            };
        }

        let depth = height - y;
        match surface {
            _ if depth > SOIL_DEPTH => BlockId::STONE,
            Surface::Grass if depth == 0 => BlockId::GRASS,
            Surface::Grass => BlockId::DIRT,
            Surface::Beach => BlockId::SAND,
            Surface::Seabed => {
                if self.details.noise2(x as f32 / 9.0, z as f32 / 9.0) > 0.15 {
                    BlockId::GRAVEL
                } else {
                    BlockId::SAND
                }
            }
            Surface::Snow if depth == 0 => BlockId::SNOW,
            Surface::Snow | Surface::Rock => BlockId::STONE,
        }
    }

    /// Все непустые чанки столбца `(cx, cz)`.
    pub fn generate_column(&self, cx: i32, cz: i32) -> Vec<(ChunkPos, Chunk)> {
        let mut column = ColumnBuilder::new(cx, cz);
        let origin = column.origin;

        for lz in 0..CHUNK_SIZE as i32 {
            for lx in 0..CHUNK_SIZE as i32 {
                let (x, z) = (origin.x + lx, origin.z + lz);
                let height = self.height(x, z);
                let surface = self.surface(x, z, height);

                for y in 0..=height.max(SEA_LEVEL) {
                    let block = self.column_block(x, z, y, height, surface);
                    column.set(IVec3::new(x, y, z), block);
                }
            }
        }

        self.plant_trees(&mut column);
        column.finish()
    }

    /// Деревья с соседних столбцов тоже проверяются: их крона может заходить в этот столбец.
    fn plant_trees(&self, column: &mut ColumnBuilder) {
        let min = column.origin - IVec3::splat(TREE_RADIUS);
        let max = column.origin + IVec3::splat(CHUNK_SIZE as i32 - 1 + TREE_RADIUS);

        let mut trunks = Vec::new();
        for cell_z in min.z.div_euclid(TREE_CELL)..=max.z.div_euclid(TREE_CELL) {
            for cell_x in min.x.div_euclid(TREE_CELL)..=max.x.div_euclid(TREE_CELL) {
                if let Some(trunk) = self.tree_in_cell(cell_x, cell_z) {
                    trunks.push(trunk);
                }
            }
        }

        // Сначала вся листва, потом стволы: результат не зависит от порядка деревьев.
        for &(base, trunk_height) in &trunks {
            place_leaves(column, base, trunk_height);
        }
        for &(base, trunk_height) in &trunks {
            for y in 0..trunk_height {
                column.set(base + IVec3::Y * y, BlockId::OAK_LOG);
            }
        }
    }

    /// Основание ствола и его высота, если в клетке растёт дерево.
    fn tree_in_cell(&self, cell_x: i32, cell_z: i32) -> Option<(IVec3, i32)> {
        let hash = hash2(self.seed, cell_x, cell_z);
        let x = cell_x * TREE_CELL + (hash % TREE_CELL as u64) as i32;
        let z = cell_z * TREE_CELL + ((hash >> 8) % TREE_CELL as u64) as i32;

        let forest = self.forests.fbm2(x as f32 / 250.0, z as f32 / 250.0, 2);
        let density = 0.04 + 0.8 * smoothstep(-0.1, 0.35, forest);
        let roll = ((hash >> 16) & 0xffff) as f32 / 65535.0;
        if roll >= density {
            return None;
        }

        let height = self.height(x, z);
        if self.surface(x, z, height) != Surface::Grass {
            return None;
        }

        let trunk_height = 4 + ((hash >> 32) % 3) as i32;
        Some((IVec3::new(x, height + 1, z), trunk_height))
    }
}

fn place_leaves(column: &mut ColumnBuilder, base: IVec3, trunk_height: i32) {
    let top = base.y + trunk_height - 1;

    // Крона: два широких слоя у вершины ствола и два узких над ними.
    for dy in -2..=1 {
        let radius: i32 = if dy < 0 { TREE_RADIUS } else { 1 };
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let corner = dx.abs() == radius && dz.abs() == radius;
                if corner && (radius == TREE_RADIUS || dy == 1) {
                    continue;
                }
                let pos = IVec3::new(base.x + dx, top + dy, base.z + dz);
                if column.get(pos) == Some(BlockId::AIR) {
                    column.set(pos, BlockId::OAK_LEAVES);
                }
            }
        }
    }
}

/// Чанки одного столбца во время генерации. Запись за пределы столбца игнорируется.
struct ColumnBuilder {
    origin: IVec3,
    chunks: Vec<Chunk>,
}

impl ColumnBuilder {
    fn new(cx: i32, cz: i32) -> Self {
        Self {
            origin: ChunkPos(IVec3::new(cx, 0, cz)).origin(),
            chunks: (0..WORLD_HEIGHT_CHUNKS).map(|_| Chunk::default()).collect(),
        }
    }

    fn locate(&self, pos: IVec3) -> Option<(usize, IVec3)> {
        let local = pos - self.origin;
        let size = CHUNK_SIZE as i32;
        let inside = (0..size).contains(&local.x)
            && (0..size).contains(&local.z)
            && (0..WORLD_HEIGHT).contains(&local.y);
        inside.then(|| {
            let section = local.y / size;
            (
                section as usize,
                IVec3::new(local.x, local.y - section * size, local.z),
            )
        })
    }

    fn get(&self, pos: IVec3) -> Option<BlockId> {
        self.locate(pos)
            .map(|(section, local)| self.chunks[section].get_local(local))
    }

    fn set(&mut self, pos: IVec3, block: BlockId) {
        if let Some((section, local)) = self.locate(pos) {
            self.chunks[section].set_local(local, block);
        }
    }

    fn finish(self) -> Vec<(ChunkPos, Chunk)> {
        let ColumnBuilder { origin, chunks } = self;
        chunks
            .into_iter()
            .enumerate()
            .filter(|(_, chunk)| !chunk.is_empty())
            .map(|(section, chunk)| {
                let pos =
                    ChunkPos::split(origin + IVec3::Y * (section as i32 * CHUNK_SIZE as i32)).0;
                (pos, chunk)
            })
            .collect()
    }
}

/// Мир фиксированного размера вокруг начала координат. Заменится streaming на этапе 5.
pub fn generate_world(generator: &TerrainGenerator, radius_chunks: i32) -> World {
    let mut world = World::default();
    for cz in -radius_chunks..radius_chunks {
        for cx in -radius_chunks..radius_chunks {
            for (pos, chunk) in generator.generate_column(cx, cz) {
                world.insert_chunk(pos, chunk);
            }
        }
    }
    world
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
    use super::*;

    fn column_blocks(
        generator: &TerrainGenerator,
        cx: i32,
        cz: i32,
    ) -> Vec<(ChunkPos, Vec<BlockId>)> {
        generator
            .generate_column(cx, cz)
            .into_iter()
            .map(|(pos, chunk)| {
                let mut blocks = Vec::new();
                for y in 0..CHUNK_SIZE {
                    for z in 0..CHUNK_SIZE {
                        for x in 0..CHUNK_SIZE {
                            blocks.push(chunk.get(x, y, z));
                        }
                    }
                }
                (pos, blocks)
            })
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
            assert!((1..WORLD_HEIGHT - 9).contains(&height), "{height}");
        }
    }

    #[test]
    fn trees_crossing_column_border_match_on_both_sides() {
        // Ищем дерево у самой границы столбцов и проверяем, что его крона есть в соседнем столбце.
        let generator = TerrainGenerator::new(99);
        let found = (-40..40)
            .flat_map(|cz| (-40..40).map(move |cx| (cx, cz)))
            .find_map(|(cx, cz)| {
                let (base, trunk_height) = generator.tree_in_cell(cx, cz)?;
                (base.x.rem_euclid(CHUNK_SIZE as i32) == CHUNK_SIZE as i32 - 1)
                    .then_some((base, trunk_height))
            });
        let (base, trunk_height) = found.expect("в области нет дерева у границы столбца");

        // Лист на соседнем столбце справа от ствола, на уровне широкой части кроны.
        let leaf = base + IVec3::new(1, trunk_height - 2, 0);
        let (chunk_pos, local) = ChunkPos::split(leaf);
        let column = generator.generate_column(chunk_pos.0.x, chunk_pos.0.z);
        let (_, chunk) = column
            .iter()
            .find(|(pos, _)| *pos == chunk_pos)
            .expect("чанк с кроной должен существовать");
        assert_eq!(chunk.get_local(local), BlockId::OAK_LEAVES);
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
