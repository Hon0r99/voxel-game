//! Дождь оживляет лес: в случайных столбцах вокруг игроков под пологом листвы на траве и
//! подзоле вырастают грибы (не гуще `MAX_NEARBY` в квадрате `CROWD_RADIUS`). Изменения —
//! обычные `World::set_block`: уходят клиентам и сохраняются.

use glam::IVec3;

use crate::world::{
    World,
    block::{BlockId, Persistent},
    generation::{Biome, TerrainGenerator},
    noise::SplitMix64,
};

/// Сколько столбцов на игрока проверяется в секунду при полном дожде.
const SAMPLES_PER_SECOND: f32 = 0.5;
/// Радиус вокруг игрока, блоков.
const RADIUS: i32 = 48;
/// Слабее этого дождь грибов не растит.
const MIN_STRENGTH: f32 = 0.3;
/// Под пологом ищется земля не глубже стольких блоков.
const CANOPY_DEPTH: i32 = 24;
/// Грибов в квадрате `2·CROWD_RADIUS + 1` (по высоте ±2) не больше `MAX_NEARBY`.
const CROWD_RADIUS: i32 = 4;
const MAX_NEARBY: usize = 1;

pub struct Rainfall {
    debt: f32,
    rng: SplitMix64,
}

impl Rainfall {
    pub fn new(seed: u64) -> Self {
        Self {
            debt: 0.0,
            rng: SplitMix64(seed ^ 0x7261_696e),
        }
    }

    /// `strength` — сила осадков (`Weather::rain`); грибы растут в лесах и болотах, где
    /// дождь не снег.
    pub fn update(
        &mut self,
        world: &mut World,
        generator: &TerrainGenerator,
        strength: f32,
        centers: &[IVec3],
        dt: f32,
    ) {
        if strength < MIN_STRENGTH || centers.is_empty() {
            self.debt = 0.0;
            return;
        }
        self.debt += dt * SAMPLES_PER_SECOND * strength * centers.len() as f32;
        while self.debt >= 1.0 {
            self.debt -= 1.0;
            let center = centers[(self.rng.next() % centers.len() as u64) as usize];
            let side = (2 * RADIUS + 1) as u64;
            let x = center.x - RADIUS + (self.rng.next() % side) as i32;
            let z = center.z - RADIUS + (self.rng.next() % side) as i32;
            let biome = generator.biome_at(x, z);
            let woods = matches!(
                biome,
                Biome::Forest
                    | Biome::BirchForest
                    | Biome::DarkForest
                    | Biome::Taiga
                    | Biome::Jungle
                    | Biome::Swamp
            );
            if !woods {
                continue;
            }
            let Some(top) = world.precipitation_height(x, z) else {
                continue;
            };
            let red = self.rng.next().is_multiple_of(3);
            if let Some(cell) = mushroom_spot(world, IVec3::new(x, top, z)) {
                let block = if red {
                    BlockId::RED_MUSHROOM
                } else {
                    BlockId::BROWN_MUSHROOM
                };
                world.set_block(cell, block);
            }
        }
    }
}

/// Место для гриба в столбце над `top` (первая клетка над верхним блоком): спуск сквозь
/// сгенерированную листву до травы или подзола со свободной клеткой сверху; под открытым
/// небом и в толпе грибов — `None`.
fn mushroom_spot(world: &World, top: IVec3) -> Option<IVec3> {
    let mut under_canopy = false;
    for depth in 1..=CANOPY_DEPTH {
        let cell = top - IVec3::Y * depth;
        let block = world.block(cell);
        if block == BlockId::AIR || block.def().shape.is_ground_cover() {
            continue;
        }
        if block.get::<Persistent>() == Some(Persistent(false)) {
            under_canopy = true;
            continue;
        }
        let soil = matches!(block, BlockId::GRASS | BlockId::PODZOL);
        let spot = cell + IVec3::Y;
        if !soil || !under_canopy || world.block(spot) != BlockId::AIR {
            return None;
        }
        let nearby = (-CROWD_RADIUS..=CROWD_RADIUS)
            .flat_map(|dx| (-CROWD_RADIUS..=CROWD_RADIUS).map(move |dz| (dx, dz)))
            .flat_map(|(dx, dz)| (-2..=2).map(move |dy| spot + IVec3::new(dx, dy, dz)))
            .filter(|cell| {
                matches!(
                    world.block(*cell),
                    BlockId::BROWN_MUSHROOM | BlockId::RED_MUSHROOM
                )
            })
            .count();
        return (nearby < MAX_NEARBY).then_some(spot);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::chunk::{Chunk, ChunkPos};

    #[test]
    fn mushrooms_grow_under_canopy_and_not_in_crowds() {
        let mut world = World::default();
        for cx in -1..=1 {
            for cz in -1..=1 {
                world.insert_chunk(ChunkPos(IVec3::new(cx, 0, cz)), Chunk::default());
            }
        }
        for x in -8..24 {
            for z in -8..24 {
                world.set_block(IVec3::new(x, 3, z), BlockId::GRASS);
            }
        }
        // Полог листвы над частью поляны.
        for x in 0..8 {
            for z in 0..8 {
                world.set_block(IVec3::new(x, 9, z), BlockId::OAK_LEAVES);
            }
        }
        let under = IVec3::new(2, 10, 2);
        assert_eq!(mushroom_spot(&world, under), Some(IVec3::new(2, 4, 2)));
        // Под открытым небом — нет.
        assert_eq!(mushroom_spot(&world, IVec3::new(16, 4, 16)), None);
        // Рядом уже есть гриб — нет.
        world.set_block(IVec3::new(4, 4, 3), BlockId::RED_MUSHROOM);
        assert_eq!(mushroom_spot(&world, under), None);
        // Поставленная игроком листва — не лес.
        world.set_block(IVec3::new(4, 4, 3), BlockId::AIR);
        world.set_block(
            IVec3::new(2, 9, 2),
            BlockId::OAK_LEAVES.with(Persistent(true)),
        );
        assert_eq!(mushroom_spot(&world, under), None);
    }
}
