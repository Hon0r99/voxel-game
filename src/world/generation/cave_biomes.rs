//! Подземные биомы: живые пещеры (мох, трава, пещерные лианы со светящимися ягодами),
//! натёчные пещеры (натёчный камень, сталактиты и сталагмиты) и жеоды — шары из базальта,
//! кальцита и аметиста с друзами внутри.
//!
//! Вид пещер вертикали — по своему шуму клетками 4×4 блока. Полы и потолки пещер
//! запоминает `fill_terrain` (`CaveSurface`) — второго прохода по всей высоте столбца нет;
//! украшения ставятся по ним внутри столбца, соседи не нужны.

use glam::IVec3;

use super::{ColumnBuilder, TerrainGenerator, features::LAVA_LEVEL};
use crate::world::{
    block::BlockId,
    chunk::CHUNK_SIZE,
    noise::{SplitMix64, derive_seed, hash2},
};

/// Вид пещер.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaveBiome {
    Plain,
    /// Живые пещеры: мох, трава, пещерные лианы с ягодами — выше `LUSH_MIN_Y`.
    Lush,
    /// Натёчные пещеры: натёчный камень, сталактиты и сталагмиты.
    Dripstone,
}

impl CaveBiome {
    /// Название для отладочной панели.
    pub fn name(self) -> &'static str {
        match self {
            CaveBiome::Plain => "обычные",
            CaveBiome::Lush => "живые",
            CaveBiome::Dripstone => "натёчные",
        }
    }
}

/// Вид пещер одинаков в клетке `CAVE_BIOME_STEP × CAVE_BIOME_STEP` по горизонтали.
pub(super) const CAVE_BIOME_STEP: i32 = 4;
/// Порог шума вида пещер: выше — живые, ниже минус порога — натёчные.
const CAVE_BIOME_THRESHOLD: f32 = 0.22;
/// Масштаб шума вида пещер в блоках.
const CAVE_BIOME_SCALE: f32 = 220.0;
/// Живые пещеры — не глубже этого (ниже — обычные).
const LUSH_MIN_Y: i32 = -16;
/// Пещеры ближе к поверхности (входы) не украшаются.
pub(super) const CAVE_DECOR_DEPTH: i32 = 8;

/// Жеоды — не больше одной на клетку `GEODE_CELL × GEODE_CELL`.
const GEODE_CELL: i32 = 96;
/// В скольких процентах клеток есть жеода.
const GEODE_CHANCE: u64 = 35;
/// Наибольший радиус жеоды (с запасом на неровный край).
const GEODE_MAX_RADIUS: f32 = 6.0;

/// Пол или потолок пещеры: `pos` — камень под воздухом пещеры или над ним.
#[derive(Clone, Copy, Debug)]
pub(super) struct CaveSurface {
    pub pos: IVec3,
    pub ceiling: bool,
    pub biome: CaveBiome,
}

/// Жеода: центр, радиус и случайность формы.
#[derive(Clone, Copy, Debug)]
pub(super) struct Geode {
    center: (f32, f32, f32),
    radius: f32,
    seed: u64,
}

/// Порода, которую украшения пещер заменяют (руды и почву не трогают).
fn plain_rock(block: Option<BlockId>) -> bool {
    matches!(
        block,
        Some(
            BlockId::STONE
                | BlockId::DEEPSLATE
                | BlockId::GRANITE
                | BlockId::DIORITE
                | BlockId::ANDESITE
        )
    )
}

/// Доля 0..1 из 16 бит хеша, начиная с `shift`.
fn roll(hash: u64, shift: u32) -> f32 {
    ((hash >> shift) & 0xffff) as f32 / 65535.0
}

impl TerrainGenerator {
    /// Вид пещер под точкой `(x, z)` (по клетке `CAVE_BIOME_STEP`).
    pub fn cave_biome(&self, x: i32, z: i32) -> CaveBiome {
        let (cell_x, cell_z) = (x.div_euclid(CAVE_BIOME_STEP), z.div_euclid(CAVE_BIOME_STEP));
        let center = |cell: i32| (cell * CAVE_BIOME_STEP) as f32 + CAVE_BIOME_STEP as f32 / 2.0;
        let noise = self.cave_biomes.fbm2(
            center(cell_x) / CAVE_BIOME_SCALE,
            center(cell_z) / CAVE_BIOME_SCALE,
            2,
        );
        if noise > CAVE_BIOME_THRESHOLD {
            CaveBiome::Lush
        } else if noise < -CAVE_BIOME_THRESHOLD {
            CaveBiome::Dripstone
        } else {
            CaveBiome::Plain
        }
    }

    /// Виды пещер столбца чанков по вертикалям (порядок `z, x`): шум — раз на клетку.
    pub(super) fn cave_biomes_of(&self, origin: IVec3) -> Vec<CaveBiome> {
        let cells = CHUNK_SIZE as i32 / CAVE_BIOME_STEP;
        let per_cell: Vec<CaveBiome> = (0..cells * cells)
            .map(|i| {
                let (cx, cz) = (i % cells, i / cells);
                self.cave_biome(
                    origin.x + cx * CAVE_BIOME_STEP,
                    origin.z + cz * CAVE_BIOME_STEP,
                )
            })
            .collect();
        (0..(CHUNK_SIZE * CHUNK_SIZE) as i32)
            .map(|i| {
                let (lx, lz) = (i % CHUNK_SIZE as i32, i / CHUNK_SIZE as i32);
                per_cell[((lz / CAVE_BIOME_STEP) * cells + lx / CAVE_BIOME_STEP) as usize]
            })
            .collect()
    }

    /// Украшения полов и потолков пещер по их виду.
    pub(super) fn decorate_caves(&self, column: &mut ColumnBuilder, surfaces: &[CaveSurface]) {
        let salt = derive_seed(self.seed, 808);
        for surface in surfaces {
            let pos = surface.pos;
            if surface.biome == CaveBiome::Lush && pos.y < LUSH_MIN_Y {
                continue;
            }
            let hash = hash2(salt ^ (pos.y as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15), pos.x, pos.z);
            let rock = plain_rock(column.get(pos));
            match (surface.biome, surface.ceiling) {
                (CaveBiome::Plain, _) => {}
                (CaveBiome::Lush, false) => {
                    if rock && roll(hash, 0) < 0.85 {
                        column.set(pos, BlockId::MOSS_BLOCK);
                    }
                    let above = pos + IVec3::Y;
                    if column.get(pos) == Some(BlockId::MOSS_BLOCK)
                        && column.get(above) == Some(BlockId::AIR)
                    {
                        let plant = roll(hash, 16);
                        if plant < 0.2 {
                            column.set(above, BlockId::TALL_GRASS);
                        } else if plant < 0.3 {
                            column.set(above, BlockId::FERN);
                        }
                    }
                }
                (CaveBiome::Lush, true) => {
                    if rock && roll(hash, 0) < 0.6 {
                        column.set(pos, BlockId::MOSS_BLOCK);
                    }
                    if roll(hash, 16) < 0.14 {
                        // Лиана в 1–5 блоков; каждый четвёртый — с ягодами.
                        let length = 1 + (hash >> 32) % 5;
                        for step in 1..=length as i32 {
                            let cell = pos - IVec3::Y * step;
                            if column.get(cell) != Some(BlockId::AIR) {
                                break;
                            }
                            let berries = (hash >> (40 + step * 2)) & 3 == 0;
                            column.set(
                                cell,
                                if berries {
                                    BlockId::CAVE_VINE_BERRIES
                                } else {
                                    BlockId::CAVE_VINE
                                },
                            );
                        }
                    }
                }
                (CaveBiome::Dripstone, ceiling) => {
                    if rock && roll(hash, 0) < 0.7 {
                        column.set(pos, BlockId::DRIPSTONE_BLOCK);
                    }
                    // Сталактиты чаще сталагмитов; иногда в два блока.
                    let (chance, step, spike) = if ceiling {
                        (0.14, -IVec3::Y, BlockId::STALACTITE)
                    } else {
                        (0.09, IVec3::Y, BlockId::STALAGMITE)
                    };
                    if roll(hash, 16) < chance {
                        let length = if roll(hash, 32) < 0.3 { 2 } else { 1 };
                        for k in 1..=length {
                            let cell = pos + step * k;
                            if column.get(cell) != Some(BlockId::AIR) {
                                break;
                            }
                            column.set(cell, spike);
                        }
                    }
                }
            }
        }
    }

    /// Жеода клетки своей сетки: глубоко в сланце, целиком над лавой.
    pub(super) fn geode_in_cell(&self, cell_x: i32, cell_z: i32) -> Option<Geode> {
        let mut rng = SplitMix64(hash2(derive_seed(self.seed, 909), cell_x, cell_z));
        if rng.next() % 100 >= GEODE_CHANCE {
            return None;
        }
        let unit = |rng: &mut SplitMix64| (rng.next() % 10_000) as f32 / 10_000.0;
        let radius = 4.0 + 2.0 * unit(&mut rng);
        let margin = GEODE_MAX_RADIUS + 1.0;
        let span = GEODE_CELL as f32 - 2.0 * margin;
        let x = (cell_x * GEODE_CELL) as f32 + margin + span * unit(&mut rng);
        let z = (cell_z * GEODE_CELL) as f32 + margin + span * unit(&mut rng);
        let low = (LAVA_LEVEL + 4) as f32 + GEODE_MAX_RADIUS;
        let y = low + (-6.0 - low) * unit(&mut rng);
        Some(Geode {
            center: (x, y, z),
            radius,
            seed: rng.next(),
        })
    }

    /// Жеоды, которые могут задеть блоки от `min` до `max` (по горизонтали).
    fn geodes_near(&self, min: IVec3, max: IVec3) -> Vec<Geode> {
        let reach = GEODE_MAX_RADIUS.ceil() as i32 + 1;
        let mut geodes = Vec::new();
        for cell_z in (min.z - reach).div_euclid(GEODE_CELL)..=(max.z + reach).div_euclid(GEODE_CELL) {
            for cell_x in
                (min.x - reach).div_euclid(GEODE_CELL)..=(max.x + reach).div_euclid(GEODE_CELL)
            {
                geodes.extend(self.geode_in_cell(cell_x, cell_z));
            }
        }
        geodes
    }

    /// Жеоды, задевающие столбец: снаружи базальт, кальцит, аметист, внутри пусто, на полу —
    /// друзы. Оболочка ставится только в твёрдую породу — пещера вскрывает жеоду; полость
    /// не режет жидкости.
    pub(super) fn place_geodes(&self, column: &mut ColumnBuilder) {
        let origin = column.origin;
        let max = origin + IVec3::splat(CHUNK_SIZE as i32 - 1);
        for geode in self.geodes_near(origin, max) {
            let (cx, cy, cz) = geode.center;
            let reach = geode.radius.ceil() as i32 + 1;
            let center = IVec3::new(cx.floor() as i32, cy.floor() as i32, cz.floor() as i32);
            let low = (center - IVec3::splat(reach)).max(IVec3::new(origin.x, i32::MIN, origin.z));
            let high = (center + IVec3::splat(reach)).min(IVec3::new(max.x, i32::MAX, max.z));
            if low.x > high.x || low.z > high.z {
                continue;
            }
            let mut hollow = Vec::new();
            for y in low.y..=high.y {
                for z in low.z..=high.z {
                    for x in low.x..=high.x {
                        let pos = IVec3::new(x, y, z);
                        let (dx, dy, dz) = (
                            x as f32 + 0.5 - cx,
                            y as f32 + 0.5 - cy,
                            z as f32 + 0.5 - cz,
                        );
                        let jitter = (hash2(geode.seed ^ y as u64, x, z) % 1000) as f32 / 1000.0;
                        let distance =
                            (dx * dx + dy * dy + dz * dz).sqrt() / geode.radius + 0.08 * jitter;
                        let Some(block) = column.get(pos) else {
                            continue;
                        };
                        let solid = block.is_solid() && block != BlockId::BEDROCK;
                        let layer = if distance < 0.55 {
                            if solid {
                                hollow.push(pos);
                                BlockId::AIR
                            } else {
                                continue;
                            }
                        } else if distance < 0.72 {
                            BlockId::AMETHYST_BLOCK
                        } else if distance < 0.86 {
                            BlockId::CALCITE
                        } else if distance < 1.0 {
                            BlockId::BASALT
                        } else {
                            continue;
                        };
                        if solid {
                            column.set(pos, layer);
                        }
                    }
                }
            }
            // Друзы — на аметисте пола полости.
            for pos in hollow {
                let chance = hash2(geode.seed ^ 0xd5, pos.x ^ pos.y.wrapping_mul(31), pos.z) % 100;
                if chance < 30 && column.get(pos - IVec3::Y) == Some(BlockId::AMETHYST_BLOCK) {
                    column.set(pos, BlockId::AMETHYST_CLUSTER);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{chunk::ChunkPos, generation::SEA_LEVEL};

    /// Блоки столбца чанков по мировым координатам.
    fn blocks(generator: &TerrainGenerator, cx: i32, cz: i32) -> Vec<(IVec3, BlockId)> {
        let mut blocks = Vec::new();
        for (ChunkPos(pos), chunk) in generator.generate_column(cx, cz) {
            let origin = pos * CHUNK_SIZE as i32;
            for y in 0..CHUNK_SIZE {
                for z in 0..CHUNK_SIZE {
                    for x in 0..CHUNK_SIZE {
                        let block = chunk.get(x, y, z);
                        if block != BlockId::AIR {
                            blocks.push((origin + IVec3::new(x as i32, y as i32, z as i32), block));
                        }
                    }
                }
            }
        }
        blocks
    }

    /// Есть все три вида пещер, в живых — мох и лианы под землёй, в натёчных — шипы.
    #[test]
    fn cave_biomes_are_decorated() {
        let generator = TerrainGenerator::new(42);
        let mut kinds = [0; 3];
        for i in 0..400 {
            let biome = generator.cave_biome(i % 20 * 64, i / 20 * 64);
            kinds[biome as usize] += 1;
        }
        assert!(kinds.iter().all(|&count| count > 20), "виды пещер: {kinds:?}");

        let (mut moss, mut vines, mut spikes) = (0, 0, 0);
        for cz in -6..6 {
            for cx in -6..6 {
                for (pos, block) in blocks(&generator, cx, cz) {
                    if pos.y >= SEA_LEVEL - 10 {
                        continue;
                    }
                    match block {
                        BlockId::MOSS_BLOCK => moss += 1,
                        BlockId::CAVE_VINE | BlockId::CAVE_VINE_BERRIES => vines += 1,
                        BlockId::STALACTITE | BlockId::STALAGMITE => spikes += 1,
                        _ => {}
                    }
                }
            }
        }
        assert!(moss > 100 && vines > 10 && spikes > 10, "мох {moss}, лианы {vines}, шипы {spikes}");
    }

    /// Жеода — полость с аметистом и друзами внутри, оболочка из кальцита и базальта.
    #[test]
    fn geodes_have_amethyst_inside() {
        let generator = TerrainGenerator::new(42);
        let geode = (0..20)
            .flat_map(|z| (0..20).map(move |x| (x, z)))
            .find_map(|(x, z)| generator.geode_in_cell(x, z))
            .expect("жеода в 400 клетках");
        let (cx, _, cz) = geode.center;
        let column = (cx as i32).div_euclid(CHUNK_SIZE as i32);
        let row = (cz as i32).div_euclid(CHUNK_SIZE as i32);
        let found: Vec<BlockId> = blocks(&generator, column, row).into_iter().map(|(_, b)| b).collect();
        for block in [BlockId::AMETHYST_BLOCK, BlockId::CALCITE] {
            assert!(found.contains(&block), "в жеоде нет {block:?}");
        }
    }
}
