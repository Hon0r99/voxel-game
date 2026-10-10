//! Временная тестовая генерация: холмы из суммы синусоид и деревья.
//! Будет заменена генерацией по seed на этапе 4.

use glam::IVec3;

use super::{
    World,
    block::BlockId,
    chunk::{CHUNK_SIZE, Chunk, ChunkPos},
};

/// Радиус демо-мира в чанках по X и Z: мир занимает `2R × 2R` столбцов.
const DEMO_RADIUS_CHUNKS: i32 = 8;
const DEMO_HEIGHT_CHUNKS: i32 = 4;
/// Столбцы не выше этого уровня покрыты песком.
const BEACH_LEVEL: i32 = 15;

pub fn demo_world() -> World {
    let mut world = World::default();

    for cz in -DEMO_RADIUS_CHUNKS..DEMO_RADIUS_CHUNKS {
        for cy in 0..DEMO_HEIGHT_CHUNKS {
            for cx in -DEMO_RADIUS_CHUNKS..DEMO_RADIUS_CHUNKS {
                let pos = ChunkPos(IVec3::new(cx, cy, cz));
                if let Some(chunk) = generate_chunk(pos) {
                    world.insert_chunk(pos, chunk);
                }
            }
        }
    }

    plant_trees(&mut world);
    world
}

fn terrain_height(x: i32, z: i32) -> i32 {
    let (fx, fz) = (x as f32, z as f32);
    let height = 22.0
        + 7.0 * (fx * 0.045).sin()
        + 6.0 * (fz * 0.06 + fx * 0.02).cos()
        + 3.0 * ((fx + fz) * 0.13).sin();
    height.round() as i32
}

/// Ландшафт одного чанка; `None`, если чанк целиком из воздуха.
fn generate_chunk(pos: ChunkPos) -> Option<Chunk> {
    let origin = pos.origin();
    let mut chunk = Chunk::default();
    let mut empty = true;

    for z in 0..CHUNK_SIZE {
        for x in 0..CHUNK_SIZE {
            let height = terrain_height(origin.x + x as i32, origin.z + z as i32);
            let beach = height <= BEACH_LEVEL;

            for y in 0..CHUNK_SIZE {
                let world_y = origin.y + y as i32;
                if world_y < 0 || world_y > height {
                    continue;
                }

                let block = match (height - world_y, beach) {
                    (0, false) => BlockId::GRASS,
                    (1..=3, false) => BlockId::DIRT,
                    (0..=3, true) => BlockId::SAND,
                    _ => BlockId::STONE,
                };
                chunk.set(x, y, z, block);
                empty = false;
            }
        }
    }

    (!empty).then_some(chunk)
}

fn plant_trees(world: &mut World) {
    // Отступ от края мира, чтобы крона не выходила за сгенерированную область.
    let min = -DEMO_RADIUS_CHUNKS * CHUNK_SIZE as i32 + 2;
    let max = DEMO_RADIUS_CHUNKS * CHUNK_SIZE as i32 - 3;

    for z in min..=max {
        for x in min..=max {
            let h = hash(x, z);
            if !h.is_multiple_of(97) {
                continue;
            }

            let ground = terrain_height(x, z);
            if ground > BEACH_LEVEL {
                let trunk_height = 4 + (h >> 8) as i32 % 2;
                place_tree(world, IVec3::new(x, ground + 1, z), trunk_height);
            }
        }
    }
}

fn place_tree(world: &mut World, base: IVec3, trunk_height: i32) {
    let top = base.y + trunk_height - 1;

    // Крона: два широких слоя у вершины ствола и два узких над ними.
    for dy in -2..=1 {
        let radius: i32 = if dy < 0 { 2 } else { 1 };
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let corner = dx.abs() == radius && dz.abs() == radius;
                if corner && (radius == 2 || dy == 1) {
                    continue;
                }
                let pos = IVec3::new(base.x + dx, top + dy, base.z + dz);
                if world.block(pos) == BlockId::AIR {
                    world.set_block(pos, BlockId::OAK_LEAVES);
                }
            }
        }
    }

    for y in 0..trunk_height {
        world.set_block(base + IVec3::Y * y, BlockId::OAK_LOG);
    }
}

fn hash(x: i32, z: i32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (z as u32).wrapping_mul(0xd816_3841);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^ (h >> 15)
}
