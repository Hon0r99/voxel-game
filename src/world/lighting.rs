//! Освещение: два канала по 0–15, как в Minecraft.
//!
//! Небесный свет падает сверху вниз без ослабления в воздухе, затем растекается во все
//! стороны, теряя 1 за шаг (и ещё `light_filter` блока, через который проходит). Свет
//! от блоков (факелы, лава) растекается по тем же правилам от светящихся блоков.
//! Раз свет уходит не дальше 15 блоков, свет столбца зависит только от блоков его самого
//! и соседних столбцов — расчёт по региону 3×3 столбца точен и выполняется в рабочем потоке.
//! Насколько небесный свет ярок сейчас (день или ночь), решает шейдер.

use std::{collections::VecDeque, sync::Arc};

use glam::{IVec2, IVec3};

use super::{
    WORLD_HEIGHT, WORLD_HEIGHT_CHUNKS, World,
    block::BlockId,
    chunk::{CHUNK_SIZE, Chunk, ChunkPos},
};

pub const MAX_LIGHT: u8 = 15;

/// Столбец с рамкой в один блок по X и Z: этого достаточно для мешей его секций.
const PADDED: usize = CHUNK_SIZE + 2;
const HEIGHT: usize = WORLD_HEIGHT as usize;

/// Свет одного столбца вместе с рамкой в один блок из соседних столбцов.
/// Каждый байт — оба канала: младшие 4 бита — небо, старшие — свет от блоков.
pub struct ColumnLight {
    values: Box<[u8]>,
}

/// Упаковка двух каналов в байт.
pub fn pack(sky: u8, block: u8) -> u8 {
    sky | block << 4
}

pub fn sky_of(packed: u8) -> u8 {
    packed & 15
}

pub fn block_of(packed: u8) -> u8 {
    packed >> 4
}

impl ColumnLight {
    /// Оба канала по координатам внутри столбца: `x`, `z` от `-1` до `CHUNK_SIZE` включительно,
    /// `y` — любой (выше мира — полный свет неба, ниже — темнота).
    pub fn packed(&self, x: i32, y: i32, z: i32) -> u8 {
        if y >= WORLD_HEIGHT {
            return pack(MAX_LIGHT, 0);
        }
        if y < 0 {
            return 0;
        }
        self.values[(y as usize * PADDED + (z + 1) as usize) * PADDED + (x + 1) as usize]
    }

    #[cfg(test)]
    pub fn sky(&self, x: i32, y: i32, z: i32) -> u8 {
        sky_of(self.packed(x, y, z))
    }

    #[cfg(test)]
    pub fn block(&self, x: i32, y: i32, z: i32) -> u8 {
        block_of(self.packed(x, y, z))
    }

    /// Совпадает ли свет, который видит меш секции `cy`: её слои и по слою сверху и снизу.
    pub fn section_equals(&self, other: &ColumnLight, cy: i32) -> bool {
        let first = (cy * CHUNK_SIZE as i32 - 1).max(0) as usize;
        let last = ((cy + 1) * CHUNK_SIZE as i32 + 1).min(WORLD_HEIGHT) as usize;
        let range = first * PADDED * PADDED..last * PADDED * PADDED;
        self.values[range.clone()] == other.values[range]
    }
}

/// Блоки столбца и соседних столбцов в радиусе `radius` — всё, от чего зависит его свет.
/// Держит ссылки на чанки, а не копии: сбор на главном потоке почти бесплатный.
pub struct LightRegion {
    radius: i32,
    /// `(2r + 1)² × WORLD_HEIGHT_CHUNKS` секций; отсутствующая секция — воздух.
    chunks: Vec<Option<Arc<Chunk>>>,
}

impl LightRegion {
    pub fn gather(world: &World, column: IVec2) -> Self {
        Self::gather_with_radius(world, column, 1)
    }

    fn gather_with_radius(world: &World, column: IVec2, radius: i32) -> Self {
        let mut chunks = Vec::new();
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                for cy in 0..WORLD_HEIGHT_CHUNKS {
                    let pos = ChunkPos(IVec3::new(column.x + dx, cy, column.y + dz));
                    chunks.push(world.chunk_arc(pos));
                }
            }
        }
        Self { radius, chunks }
    }

    fn side(&self) -> usize {
        (2 * self.radius + 1) as usize
    }

    fn width(&self) -> usize {
        self.side() * CHUNK_SIZE
    }

    /// Блок по координатам региона (от его минимального угла).
    fn block(&self, x: usize, y: usize, z: usize) -> BlockId {
        let section = ((z / CHUNK_SIZE) * self.side() + x / CHUNK_SIZE)
            * WORLD_HEIGHT_CHUNKS as usize
            + y / CHUNK_SIZE;
        self.chunks[section].as_ref().map_or(BlockId::AIR, |chunk| {
            chunk.get(x % CHUNK_SIZE, y % CHUNK_SIZE, z % CHUNK_SIZE)
        })
    }
}

/// Считает небесный свет центрального столбца региона.
pub fn compute_column_light(region: &LightRegion) -> ColumnLight {
    let width = region.width();
    let index = |x: usize, y: usize, z: usize| (y * width + z) * width + x;
    let volume = width * width * HEIGHT;

    let mut filter = vec![0u8; volume];
    let mut glow = vec![0u8; volume];
    let mut emitters = VecDeque::new();
    for y in 0..HEIGHT {
        for z in 0..width {
            for x in 0..width {
                let def = region.block(x, y, z).def();
                let i = index(x, y, z);
                filter[i] = def.light_filter;
                if def.light_emission > 0 {
                    glow[i] = def.light_emission;
                    emitters.push_back((x, y, z));
                }
            }
        }
    }

    // Прямой свет неба: сверху вниз, в воздухе без потерь.
    let mut light = vec![0u8; volume];
    for z in 0..width {
        for x in 0..width {
            let mut level = MAX_LIGHT;
            for y in (0..HEIGHT).rev() {
                let i = index(x, y, z);
                level = level.saturating_sub(filter[i]);
                light[i] = level;
            }
        }
    }

    // Источники растекания — освещённые клетки с более тёмным проницаемым соседом сбоку
    // или снизу (сверху свет прямого неба никогда не темнее).
    let mut queue = VecDeque::new();
    for y in 0..HEIGHT {
        for z in 0..width {
            for x in 0..width {
                let level = light[index(x, y, z)];
                if level <= 1 {
                    continue;
                }
                let darker_neighbor = neighbors(x, y, z, width)
                    .filter(|&(nx, ny, _)| ny <= y || nx != x)
                    .any(|(nx, ny, nz)| {
                        let n = index(nx, ny, nz);
                        filter[n] < MAX_LIGHT && light[n] + 1 < level
                    });
                if darker_neighbor {
                    queue.push_back((x, y, z));
                }
            }
        }
    }

    propagate(&mut light, &filter, queue, width);
    // Свет от блоков растекается от светящихся блоков по тем же правилам.
    propagate(&mut glow, &filter, emitters, width);

    // Центральный столбец с рамкой в один блок.
    let offset = region.radius as usize * CHUNK_SIZE - 1;
    let mut values = vec![0u8; PADDED * PADDED * HEIGHT];
    for y in 0..HEIGHT {
        for z in 0..PADDED {
            for x in 0..PADDED {
                let i = index(offset + x, y, offset + z);
                values[(y * PADDED + z) * PADDED + x] = pack(light[i], glow[i]);
            }
        }
    }

    ColumnLight {
        values: values.into_boxed_slice(),
    }
}

/// Заливка в ширину: каждый шаг теряет 1 и `light_filter` клетки, куда приходит свет;
/// непрозрачные клетки свет не пропускают (но светящийся непрозрачный блок сам светит).
fn propagate(
    light: &mut [u8],
    filter: &[u8],
    mut queue: VecDeque<(usize, usize, usize)>,
    width: usize,
) {
    let index = |x: usize, y: usize, z: usize| (y * width + z) * width + x;
    while let Some((x, y, z)) = queue.pop_front() {
        let level = light[index(x, y, z)];
        for (nx, ny, nz) in neighbors(x, y, z, width) {
            let n = index(nx, ny, nz);
            if filter[n] >= MAX_LIGHT {
                continue;
            }
            let spread = level.saturating_sub(1 + filter[n]);
            if spread > light[n] {
                light[n] = spread;
                queue.push_back((nx, ny, nz));
            }
        }
    }
}

/// Шесть соседей клетки в пределах региона.
fn neighbors(
    x: usize,
    y: usize,
    z: usize,
    width: usize,
) -> impl Iterator<Item = (usize, usize, usize)> {
    let candidates = [
        (x.wrapping_sub(1), y, z),
        (x + 1, y, z),
        (x, y.wrapping_sub(1), z),
        (x, y + 1, z),
        (x, y, z.wrapping_sub(1)),
        (x, y, z + 1),
    ];
    candidates
        .into_iter()
        .filter(move |&(nx, ny, nz)| nx < width && ny < HEIGHT && nz < width)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light_of(world: &World, column: IVec2) -> ColumnLight {
        compute_column_light(&LightRegion::gather(world, column))
    }

    fn fill(world: &mut World, min: IVec3, max: IVec3, block: BlockId) {
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                for x in min.x..=max.x {
                    world.set_block(IVec3::new(x, y, z), block);
                }
            }
        }
    }

    #[test]
    fn open_sky_is_fully_lit() {
        let light = light_of(&World::default(), IVec2::ZERO);
        assert_eq!(light.sky(0, 0, 0), MAX_LIGHT);
        assert_eq!(light.sky(15, 100, -1), MAX_LIGHT);
    }

    #[test]
    fn light_spreads_under_roof_losing_one_per_block() {
        let mut world = World::default();
        // Крыша 5×5 на высоте 20; под центром до открытого неба 3 шага.
        fill(
            &mut world,
            IVec3::new(0, 20, 0),
            IVec3::new(4, 20, 4),
            BlockId::STONE,
        );
        let light = light_of(&world, IVec2::ZERO);

        assert_eq!(light.sky(2, 21, 2), MAX_LIGHT);
        assert_eq!(light.sky(0, 19, 2), MAX_LIGHT - 1);
        assert_eq!(light.sky(2, 19, 2), MAX_LIGHT - 3);
    }

    #[test]
    fn closed_cave_is_dark() {
        let mut world = World::default();
        fill(
            &mut world,
            IVec3::new(0, 0, 0),
            IVec3::new(15, 40, 15),
            BlockId::STONE,
        );
        fill(
            &mut world,
            IVec3::new(5, 10, 5),
            IVec3::new(8, 12, 8),
            BlockId::AIR,
        );
        let light = light_of(&world, IVec2::ZERO);
        assert_eq!(light.sky(6, 11, 6), 0);
    }

    #[test]
    fn leaves_and_water_dim_light() {
        let mut world = World::default();
        fill(
            &mut world,
            IVec3::new(-8, 30, -8),
            IVec3::new(24, 30, 24),
            BlockId::OAK_LEAVES,
        );
        fill(
            &mut world,
            IVec3::new(-8, 10, -8),
            IVec3::new(24, 12, 24),
            BlockId::WATER,
        );
        let light = light_of(&world, IVec2::ZERO);

        assert_eq!(light.sky(8, 29, 8), MAX_LIGHT - 1);
        // Под тремя слоями воды и одним листвы.
        assert_eq!(light.sky(8, 9, 8), MAX_LIGHT - 4);
    }

    #[test]
    fn torch_lights_closed_cave() {
        let mut world = World::default();
        fill(
            &mut world,
            IVec3::new(0, 0, 0),
            IVec3::new(15, 40, 15),
            BlockId::STONE,
        );
        fill(
            &mut world,
            IVec3::new(2, 10, 2),
            IVec3::new(12, 12, 12),
            BlockId::AIR,
        );
        world.set_block(IVec3::new(7, 10, 7), BlockId::TORCH);
        let light = light_of(&world, IVec2::ZERO);

        assert_eq!(light.sky(7, 11, 7), 0);
        assert_eq!(light.block(7, 10, 7), 14);
        assert_eq!(light.block(10, 10, 7), 11);
        // За стеной пещеры света нет.
        assert_eq!(light.block(7, 10, 14), 0);
    }

    #[test]
    fn region_of_three_columns_is_exact() {
        // Неровный рельеф с навесами через границы столбцов; результат по региону 3×3
        // должен совпасть с расчётом по региону 5×5, где влияние дальних столбцов учтено.
        let mut world = World::default();
        let mut state = 0x1234_5678_u32;
        for z in -40..56 {
            for x in -40..56 {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                let height = 20 + (state % 12) as i32;
                fill(
                    &mut world,
                    IVec3::new(x, 0, z),
                    IVec3::new(x, height, z),
                    BlockId::STONE,
                );
                if state.is_multiple_of(9) {
                    // Навес на высоте 40 с пустотой под ним.
                    fill(
                        &mut world,
                        IVec3::new(x, 40, z),
                        IVec3::new(x + 6, 40, z + 6),
                        BlockId::STONE,
                    );
                }
            }
        }

        let column = IVec2::ZERO;
        let exact = compute_column_light(&LightRegion::gather_with_radius(&world, column, 2));
        let local = light_of(&world, column);
        assert!(local.values == exact.values);
    }

    /// Замер на настоящем рельефе: `cargo test --release bench_generated -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_generated_column_light() {
        use crate::world::generation::TerrainGenerator;

        let generator = TerrainGenerator::new(42);
        let mut world = World::default();
        for cz in -1..=1 {
            for cx in -1..=1 {
                for (pos, chunk) in generator.generate_column(cx, cz) {
                    world.insert_chunk(pos, chunk);
                }
            }
        }

        let region = LightRegion::gather(&world, IVec2::ZERO);
        let runs = 20;
        let started = std::time::Instant::now();
        for _ in 0..runs {
            std::hint::black_box(compute_column_light(&region));
        }
        println!("свет столбца: {:?} в среднем", started.elapsed() / runs);
    }

    #[test]
    fn section_comparison_sees_only_nearby_layers() {
        let mut world = World::default();
        let before = light_of(&world, IVec2::ZERO);
        world.set_block(IVec3::new(3, 100, 3), BlockId::STONE);
        let after = light_of(&world, IVec2::ZERO);

        // Тень от блока на y = 100 тянется вниз через все секции ниже.
        assert!(!before.section_equals(&after, 0));
        assert!(!before.section_equals(&after, 6));
        assert!(before.section_equals(&after, 7));
    }
}
