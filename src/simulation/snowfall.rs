//! Снег копится в снегопад: в случайных столбцах вокруг игроков на открытый верхний блок
//! ложится слой снега 2/16, на слой — следующий, до `MAX_EIGHTHS`. Растения под снегом
//! пропадают. Изменения — обычные `World::set_block`: уходят клиентам и сохраняются.

use glam::IVec3;

use super::weather::SNOW_HEIGHT;
use crate::world::{World, block::BlockId, generation::TerrainGenerator, noise::SplitMix64};

/// Сколько столбцов на игрока проверяется в секунду при полном снегопаде.
const SAMPLES_PER_SECOND: f32 = 30.0;
/// Радиус вокруг игрока, в котором копится снег, блоков.
const RADIUS: i32 = 48;
/// Выше снег сам не копится (половина блока).
pub const MAX_EIGHTHS: u8 = 4;
/// Слабее этого снегопад не оставляет следа.
const MIN_STRENGTH: f32 = 0.1;

pub struct Snowfall {
    debt: f32,
    rng: SplitMix64,
}

impl Snowfall {
    pub fn new(seed: u64) -> Self {
        Self {
            debt: 0.0,
            rng: SplitMix64(seed ^ 0x736e_6f77),
        }
    }

    /// `strength` — сила осадков (`Weather::rain`); снег идёт в морозных биомах и выше
    /// `SNOW_HEIGHT`, в остальных местах тот же дождь снега не оставляет.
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
            let Some(top) = world.precipitation_height(x, z) else {
                continue;
            };
            if top < SNOW_HEIGHT && !generator.biome_at(x, z).freezes() {
                continue;
            }
            if let Some(snow) = settle(world, IVec3::new(x, top, z)) {
                world.set_block(snow.0, snow.1);
            }
        }
    }
}

/// Куда лечь снегу над верхним блоком столба (`top` — первая клетка над ним): нарастить
/// слой или положить новый на твёрдый куб или крону. `None` — некуда.
fn settle(world: &World, top: IVec3) -> Option<(IVec3, BlockId)> {
    let surface = top - IVec3::Y;
    let below = world.block(surface);
    if let Some(eighths) = below.snow_layer_eighths() {
        return (eighths < MAX_EIGHTHS).then(|| (surface, BlockId::snow_layer(eighths + 1)));
    }
    let def = below.def();
    let supports = def.shape == crate::world::block::BlockShape::Cube && (def.opaque || def.waves);
    let free = world.block(top);
    (supports && (free == BlockId::AIR || free.def().shape.is_ground_cover()))
        .then_some((top, BlockId::SNOW_LAYER))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snow_settles_on_ground_and_grows_to_half_block() {
        let mut world = World::default();
        let ground = IVec3::new(2, 60, 3);
        world.set_block(ground, BlockId::GRASS);
        world.set_block(ground + IVec3::Y, BlockId::SHORT_GRASS);
        let top = ground + IVec3::Y;
        assert_eq!(settle(&world, top), Some((top, BlockId::SNOW_LAYER)));
        world.set_block(top, BlockId::SNOW_LAYER);
        for _ in 0..10 {
            if let Some((pos, block)) = settle(&world, top + IVec3::Y) {
                world.set_block(pos, block);
            }
        }
        assert_eq!(world.block(top), BlockId::snow_layer(MAX_EIGHTHS));
        // На воду и на факел снег не ложится.
        world.set_block(ground + IVec3::X, BlockId::WATER);
        assert_eq!(settle(&world, ground + IVec3::X + IVec3::Y), None);
    }
}
