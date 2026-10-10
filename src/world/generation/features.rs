//! Детали рельефа: пещеры, рудные жилы, трава и цветы, деревья.

use glam::IVec3;

use super::{
    Biome, ColumnBuilder, ColumnInfo, SEA_LEVEL, STONE_LEVEL, Surface, TerrainGenerator, smoothstep,
};
use crate::world::{
    block::BlockId,
    chunk::CHUNK_SIZE,
    noise::{SplitMix64, derive_seed, hash2},
};

/// Пещеры ниже этого уровня залиты лавой.
pub(super) const LAVA_LEVEL: i32 = 10;

/// Деревья ставятся не чаще одного на клетку `TREE_CELL × TREE_CELL`.
const TREE_CELL: i32 = 6;
/// Насколько крона выступает от ствола — столько столбцов вокруг чанка проверяется на деревья.
const TREE_RADIUS: i32 = 2;

struct OreKind {
    block: BlockId,
    /// Попыток заложить жилу на столбец чанков.
    attempts: u32,
    min_y: i32,
    max_y: i32,
    /// Шагов случайного блуждания, из которых складывается жила.
    vein_size: u32,
}

const ORES: [OreKind; 4] = [
    OreKind {
        block: BlockId::COAL_ORE,
        attempts: 18,
        min_y: 5,
        max_y: 110,
        vein_size: 12,
    },
    OreKind {
        block: BlockId::IRON_ORE,
        attempts: 12,
        min_y: 5,
        max_y: 64,
        vein_size: 8,
    },
    OreKind {
        block: BlockId::GOLD_ORE,
        attempts: 3,
        min_y: 5,
        max_y: 32,
        vein_size: 7,
    },
    OreKind {
        block: BlockId::DIAMOND_ORE,
        attempts: 1,
        min_y: 5,
        max_y: 16,
        vein_size: 6,
    },
];

const DIRECTIONS: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TreeKind {
    Oak,
    Birch,
    Spruce,
    Cactus,
}

#[derive(Clone, Copy, Debug)]
struct Tree {
    base: IVec3,
    kind: TreeKind,
    trunk_height: i32,
}

impl TerrainGenerator {
    /// Вырезана ли в этой клетке пещера. Чистая функция координат: деревья соседних столбцов
    /// по ней проверяют, есть ли под ними земля.
    pub(super) fn is_cave(&self, x: i32, y: i32, z: i32, info: ColumnInfo) -> bool {
        if y <= 4 {
            return false;
        }
        // Не вскрывать дно океанов и пляжи: вода не течёт и повисла бы стеной.
        if info.height <= SEA_LEVEL + 2 && y > info.height - 6 {
            return false;
        }
        let (fx, fy, fz) = (x as f32, y as f32, z as f32);

        // Полости: крупный 3D-шум, к глубине чаще; у поверхности их нет.
        let depth = info.height - y;
        if depth > 6 {
            let deep = smoothstep(6.0, 40.0, depth as f32);
            let cheese = self.cave_cheese.noise3(fx / 48.0, fy / 28.0, fz / 48.0)
                + 0.25 * self.cave_cheese.noise3(fx / 16.0, fy / 12.0, fz / 16.0);
            if cheese > 0.62 - 0.14 * deep {
                return true;
            }
        }

        // Туннели — пересечение двух нулевых поверхностей шума; могут выходить на поверхность.
        let a = self.cave_tunnel_a.noise3(fx / 64.0, fy / 40.0, fz / 64.0);
        let b = self.cave_tunnel_b.noise3(fx / 64.0, fy / 40.0, fz / 64.0);
        a.abs() < 0.035 && b.abs() < 0.035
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
                for (kind, ore) in ORES.iter().enumerate() {
                    for attempt in 0..ore.attempts {
                        let salt = 1000 + kind as u64 * 100 + attempt as u64;
                        let mut rng = SplitMix64(hash2(derive_seed(self.seed, salt), cx, cz));
                        let mut pos = IVec3::new(
                            cx * CHUNK_SIZE as i32 + (rng.next() % CHUNK_SIZE as u64) as i32,
                            ore.min_y + (rng.next() % (ore.max_y - ore.min_y + 1) as u64) as i32,
                            cz * CHUNK_SIZE as i32 + (rng.next() % CHUNK_SIZE as u64) as i32,
                        );
                        for _ in 0..ore.vein_size {
                            if column.get(pos) == Some(BlockId::STONE) {
                                column.set(pos, ore.block);
                            }
                            pos += DIRECTIONS[(rng.next() % 6) as usize];
                        }
                    }
                }
            }
        }
    }

    /// Высокая трава и цветы на травяной поверхности.
    pub(super) fn place_ground_cover(&self, column: &mut ColumnBuilder, infos: &[ColumnInfo]) {
        let salt = derive_seed(self.seed, 77);
        for (index, info) in infos.iter().enumerate() {
            let (grass, flowers) = match info.biome {
                Biome::Plains => (0.25, 0.04),
                Biome::Forest => (0.12, 0.02),
                Biome::Mountains => (0.05, 0.0),
                _ => continue,
            };
            let x = column.origin.x + (index % CHUNK_SIZE) as i32;
            let z = column.origin.z + (index / CHUNK_SIZE) as i32;
            // На травяном полублоке растение стоит клеткой выше (меш опускает его на полублок).
            let mut ground = IVec3::new(x, info.height, z);
            if column.get(ground + IVec3::Y) == Some(BlockId::GRASS_SLAB) {
                ground += IVec3::Y;
            } else if column.get(ground) != Some(BlockId::GRASS) {
                continue;
            }
            if column.get(ground + IVec3::Y) != Some(BlockId::AIR) {
                continue;
            }

            let hash = hash2(salt, x, z);
            let roll = (hash & 0xffff) as f32 / 65535.0;
            let plant = if roll < flowers {
                if hash & 0x10000 == 0 {
                    BlockId::YELLOW_FLOWER
                } else {
                    BlockId::RED_FLOWER
                }
            } else if roll < flowers + grass {
                BlockId::TALL_GRASS
            } else {
                continue;
            };
            column.set(ground + IVec3::Y, plant);
        }
    }

    /// Деревья с соседних столбцов тоже проверяются: их крона может заходить в этот столбец.
    pub(super) fn plant_trees(&self, column: &mut ColumnBuilder) {
        let min = column.origin - IVec3::splat(TREE_RADIUS);
        let max = column.origin + IVec3::splat(CHUNK_SIZE as i32 - 1 + TREE_RADIUS);

        let mut trees = Vec::new();
        for cell_z in min.z.div_euclid(TREE_CELL)..=max.z.div_euclid(TREE_CELL) {
            for cell_x in min.x.div_euclid(TREE_CELL)..=max.x.div_euclid(TREE_CELL) {
                if let Some(tree) = self.tree_in_cell(cell_x, cell_z) {
                    trees.push(tree);
                }
            }
        }

        // Сначала вся листва, потом стволы: результат не зависит от порядка деревьев.
        for tree in &trees {
            place_leaves(column, tree);
        }
        for tree in &trees {
            let trunk = match tree.kind {
                TreeKind::Oak => BlockId::OAK_LOG,
                TreeKind::Birch => BlockId::BIRCH_LOG,
                TreeKind::Spruce => BlockId::SPRUCE_LOG,
                TreeKind::Cactus => BlockId::CACTUS,
            };
            for y in 0..tree.trunk_height {
                column.set(tree.base + IVec3::Y * y, trunk);
            }
        }
    }

    /// Дерево в клетке сетки: место, порода и высота зависят от биома и seed.
    fn tree_in_cell(&self, cell_x: i32, cell_z: i32) -> Option<Tree> {
        let hash = hash2(self.seed, cell_x, cell_z);
        let x = cell_x * TREE_CELL + (hash % TREE_CELL as u64) as i32;
        let z = cell_z * TREE_CELL + ((hash >> 8) % TREE_CELL as u64) as i32;
        let info = self.column_info(x, z);

        let birch = (hash >> 40) & 1 == 1;
        let (density, kind, ground) = match info.biome {
            Biome::Plains => (0.05, TreeKind::Oak, Surface::Grass),
            Biome::Forest => (
                0.8,
                if birch {
                    TreeKind::Birch
                } else {
                    TreeKind::Oak
                },
                Surface::Grass,
            ),
            Biome::Taiga => (0.55, TreeKind::Spruce, Surface::SnowyGround),
            Biome::Mountains if info.height < STONE_LEVEL => {
                (0.15, TreeKind::Spruce, Surface::Grass)
            }
            Biome::Desert => (0.07, TreeKind::Cactus, Surface::Desert),
            _ => return None,
        };
        // Леса растут массивами: плотность меняется плавно по шуму.
        let forest = self.forests.fbm2(x as f32 / 250.0, z as f32 / 250.0, 2);
        let density = density * (0.4 + 0.9 * smoothstep(-0.2, 0.35, forest));
        let roll = ((hash >> 16) & 0xffff) as f32 / 65535.0;
        if roll >= density || info.surface != ground {
            return None;
        }
        // Под деревом должна быть земля, а не вход в пещеру.
        if self.is_cave(x, info.height, z, info) {
            return None;
        }

        let variation = ((hash >> 32) % 3) as i32;
        let trunk_height = match kind {
            TreeKind::Oak => 4 + variation,
            TreeKind::Birch => 5 + variation,
            TreeKind::Spruce => 6 + variation,
            TreeKind::Cactus => 1 + variation,
        };
        Some(Tree {
            base: IVec3::new(x, info.height + 1, z),
            kind,
            trunk_height,
        })
    }
}

fn place_leaves(column: &mut ColumnBuilder, tree: &Tree) {
    let top = tree.base.y + tree.trunk_height - 1;
    let mut put = |dx: i32, y: i32, dz: i32, leaves: BlockId| {
        let pos = IVec3::new(tree.base.x + dx, y, tree.base.z + dz);
        if column.get(pos) == Some(BlockId::AIR) {
            column.set(pos, leaves);
        }
    };

    match tree.kind {
        TreeKind::Cactus => {}
        TreeKind::Oak | TreeKind::Birch => {
            let leaves = if tree.kind == TreeKind::Oak {
                BlockId::OAK_LEAVES
            } else {
                BlockId::BIRCH_LEAVES
            };
            // Крона: два широких слоя у вершины ствола и два узких над ними.
            for dy in -2..=1 {
                let radius: i32 = if dy < 0 { TREE_RADIUS } else { 1 };
                for dz in -radius..=radius {
                    for dx in -radius..=radius {
                        let corner = dx.abs() == radius && dz.abs() == radius;
                        if corner && (radius == TREE_RADIUS || dy == 1) {
                            continue;
                        }
                        put(dx, top + dy, dz, leaves);
                    }
                }
            }
        }
        TreeKind::Spruce => {
            // Конус: макушка, затем ярусы радиусом 1 и 2 через один, до третьего блока ствола.
            for layer in 0..tree.trunk_height - 1 {
                let y = top + 1 - layer;
                let radius = match layer {
                    0 => 0,
                    1 | 2 => 1,
                    _ if layer % 2 == 1 => TREE_RADIUS,
                    _ => 1,
                };
                for dz in -radius..=radius {
                    for dx in -radius..=radius {
                        if radius == TREE_RADIUS && dx.abs() == radius && dz.abs() == radius {
                            continue;
                        }
                        put(dx, y, dz, BlockId::SPRUCE_LEAVES);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::chunk::ChunkPos;

    #[test]
    fn trees_crossing_column_border_match_on_both_sides() {
        // Ищем лиственное дерево у самой границы столбцов: его крона должна быть и у соседа.
        let generator = TerrainGenerator::new(99);
        let tree = (-60..60)
            .flat_map(|cz| (-60..60).map(move |cx| (cx, cz)))
            .filter_map(|(cx, cz)| generator.tree_in_cell(cx, cz))
            .find(|tree| {
                matches!(tree.kind, TreeKind::Oak | TreeKind::Birch)
                    && tree.base.x.rem_euclid(CHUNK_SIZE as i32) == CHUNK_SIZE as i32 - 1
            })
            .expect("в области нет лиственного дерева у границы столбца");

        // Блок кроны в соседнем столбце справа от ствола, на уровне широкой части кроны.
        let leaf = tree.base + IVec3::new(1, tree.trunk_height - 2, 0);
        let (chunk_pos, local) = ChunkPos::split(leaf);
        let column = generator.generate_column(chunk_pos.0.x, chunk_pos.0.z);
        let (_, chunk) = column
            .iter()
            .find(|(pos, _)| *pos == chunk_pos)
            .expect("чанк с кроной должен существовать");
        assert!(matches!(
            chunk.get_local(local),
            BlockId::OAK_LEAVES | BlockId::BIRCH_LEAVES
        ));
    }
}
