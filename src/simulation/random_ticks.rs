//! Случайные тики (как в Minecraft): несколько раз в секунду в каждой секции вокруг игроков
//! выбираются случайные клетки, и блок в клетке делает свой медленный шаг. Секции, в палитре
//! которых нет таких блоков, пропускаются. Так живёт трава (`BlockDef::spread`): разрастается
//! на землю при свете и гибнет под непрозрачным блоком или водой; цветы изредка
//! рассеиваются на траву рядом.

use std::collections::HashSet;

use glam::{IVec2, IVec3};

use crate::world::{
    MAX_CHUNK_Y, MIN_CHUNK_Y, World,
    block::BlockId,
    chunk::{CHUNK_SIZE, ChunkPos},
    lighting,
    noise::SplitMix64,
};

/// Период тиков, с.
const TICK: f32 = 0.25;
/// Случайных клеток на секцию за тик: каждая клетка — в среднем раз в ~85 с.
const PICKS_PER_SECTION: usize = 12;
/// Радиус вокруг игрока, столбцов чанков.
const RADIUS_CHUNKS: i32 = 4;
/// Трава разрастается при свете над ней не слабее этого, а новая трава приживается при
/// свете не слабее `SPREAD_SURVIVE_LIGHT`.
const SPREAD_LIGHT: u8 = 9;
const SPREAD_SURVIVE_LIGHT: u8 = 4;
/// Попыток разрастись за тик травы.
const SPREAD_ATTEMPTS: usize = 4;
/// Цветок при тике рассеивается с такой вероятностью (1 из N) — не дальше
/// `FLOWER_REACH`, и только если в кубе с ребром `2·FLOWER_REACH + 1` (по высоте ±1) цветов
/// меньше `FLOWER_CROWD`.
const FLOWER_CHANCE: u64 = 4;
const FLOWER_REACH: i32 = 3;
const FLOWER_CROWD: usize = 3;

/// Цветы, которые рассеиваются.
fn is_flower(block: BlockId) -> bool {
    matches!(block, BlockId::YELLOW_FLOWER | BlockId::RED_FLOWER)
}

pub struct RandomTicks {
    timer: f32,
    rng: SplitMix64,
}

impl RandomTicks {
    pub fn new(seed: u64) -> Self {
        Self {
            timer: 0.0,
            rng: SplitMix64(seed ^ 0x7261_6e64),
        }
    }

    /// Раз в `TICK`: случайные клетки секций вокруг игроков `centers` (каждый столбец —
    /// один раз).
    pub fn update(&mut self, world: &mut World, centers: &[IVec3], dt: f32) {
        self.timer += dt;
        if self.timer < TICK {
            return;
        }
        self.timer = 0.0;
        let mut columns = HashSet::new();
        for center in centers {
            let column = ChunkPos::split(*center).0.column();
            for dx in -RADIUS_CHUNKS..=RADIUS_CHUNKS {
                for dz in -RADIUS_CHUNKS..=RADIUS_CHUNKS {
                    columns.insert(column + IVec2::new(dx, dz));
                }
            }
        }
        let mut columns: Vec<IVec2> = columns.into_iter().collect();
        columns.sort_unstable_by_key(|column| (column.x, column.y));
        let mut changes = Vec::new();
        for column in columns {
            for cy in MIN_CHUNK_Y..MAX_CHUNK_Y {
                self.tick_section(world, ChunkPos(IVec3::new(column.x, cy, column.y)), &mut changes);
            }
        }
        for (pos, block) in changes {
            world.set_block(pos, block);
        }
    }

    fn tick_section(&mut self, world: &World, pos: ChunkPos, changes: &mut Vec<(IVec3, BlockId)>) {
        let Some(chunk) = world.chunk(pos) else {
            return;
        };
        if !chunk
            .palette()
            .iter()
            .any(|block| block.def().spread.is_some() || is_flower(*block))
        {
            return;
        }
        let origin = pos.origin();
        let size = CHUNK_SIZE as u64;
        for _ in 0..PICKS_PER_SECTION {
            let roll = self.rng.next();
            let local = IVec3::new(
                (roll % size) as i32,
                (roll / size % size) as i32,
                (roll / (size * size) % size) as i32,
            );
            let cell = origin + local;
            let block = chunk.get(local.x as usize, local.y as usize, local.z as usize);
            if block.def().spread.is_some() {
                self.grass_tick(world, cell, block, changes);
            } else if is_flower(block) {
                self.flower_tick(world, cell, block, changes);
            }
        }
    }

    /// Трава: под непрозрачным блоком или водой гибнет; при свете — разрастается на основу
    /// рядом (на блок вверх, на три вниз), если над той светло и не закрыто.
    fn grass_tick(
        &mut self,
        world: &World,
        cell: IVec3,
        block: BlockId,
        changes: &mut Vec<(IVec3, BlockId)>,
    ) {
        let Some(spread) = block.def().spread else {
            return;
        };
        if smothered(world, cell) {
            changes.push((cell, spread.decays_to));
            return;
        }
        if light_above(world, cell) < SPREAD_LIGHT {
            return;
        }
        for _ in 0..SPREAD_ATTEMPTS {
            let roll = self.rng.next();
            let target = cell
                + IVec3::new(
                    (roll % 3) as i32 - 1,
                    (roll / 3 % 5) as i32 - 3,
                    (roll / 15 % 3) as i32 - 1,
                );
            if world.block(target) == spread.onto
                && !smothered(world, target)
                && light_above(world, target) >= SPREAD_SURVIVE_LIGHT
            {
                changes.push((target, block));
            }
        }
    }
}

impl RandomTicks {
    /// Цветок: изредка — такой же на свободную освещённую траву рядом, пока вокруг их мало.
    fn flower_tick(
        &mut self,
        world: &World,
        cell: IVec3,
        block: BlockId,
        changes: &mut Vec<(IVec3, BlockId)>,
    ) {
        let roll = self.rng.next();
        if !roll.is_multiple_of(FLOWER_CHANCE) {
            return;
        }
        let side = (2 * FLOWER_REACH + 1) as u64;
        let roll = roll / FLOWER_CHANCE;
        let target = cell
            + IVec3::new(
                (roll % side) as i32 - FLOWER_REACH,
                (roll / side % 3) as i32 - 1,
                (roll / (side * 3) % side) as i32 - FLOWER_REACH,
            );
        if world.block(target) != BlockId::AIR
            || world.block(target - IVec3::Y) != BlockId::GRASS
            || light_above(world, target - IVec3::Y) < SPREAD_LIGHT
        {
            return;
        }
        let crowd = (-FLOWER_REACH..=FLOWER_REACH)
            .flat_map(|dx| (-FLOWER_REACH..=FLOWER_REACH).map(move |dz| (dx, dz)))
            .flat_map(|(dx, dz)| (-1..=1).map(move |dy| target + IVec3::new(dx, dy, dz)))
            .filter(|near| is_flower(world.block(*near)))
            .count();
        if crowd < FLOWER_CROWD {
            changes.push((target, block));
        }
    }
}

/// Покров задавлен: над ним непрозрачный блок или жидкость.
fn smothered(world: &World, cell: IVec3) -> bool {
    let above = world.block(cell + IVec3::Y);
    above.is_opaque() || above.liquid().is_some()
}

/// Свет над клеткой: сильнейший из неба и блоков.
fn light_above(world: &World, cell: IVec3) -> u8 {
    let packed = world.light_at(cell + IVec3::Y);
    lighting::sky_of(packed).max(lighting::block_of(packed))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Земля 8×8 с травой в середине; свет не посчитан — `light_at` считает полный день.
    fn meadow() -> World {
        let mut world = World::default();
        for x in -4..4 {
            for z in -4..4 {
                world.set_block(IVec3::new(x, 0, z), BlockId::DIRT);
            }
        }
        world.set_block(IVec3::ZERO, BlockId::GRASS);
        world
    }

    fn run(world: &mut World, seconds: f32) {
        let mut ticks = RandomTicks::new(1);
        let steps = (seconds / TICK) as usize;
        for _ in 0..steps {
            ticks.update(world, &[IVec3::ZERO], TICK);
        }
    }

    #[test]
    fn grass_spreads_over_lit_dirt_and_dies_under_stone() {
        let mut world = meadow();
        // Камень над одной клеткой земли — трава на неё не придёт.
        world.set_block(IVec3::new(1, 1, 0), BlockId::STONE);
        run(&mut world, 3600.0);
        let grass = (-4..4)
            .flat_map(|x| (-4..4).map(move |z| IVec3::new(x, 0, z)))
            .filter(|pos| world.block(*pos) == BlockId::GRASS)
            .count();
        assert!(grass > 50, "{grass}");
        assert_eq!(world.block(IVec3::new(1, 0, 0)), BlockId::DIRT);

        // Трава под поставленным блоком гибнет.
        world.set_block(IVec3::new(-1, 1, 0), BlockId::PLANKS);
        run(&mut world, 1200.0);
        assert_eq!(world.block(IVec3::new(-1, 0, 0)), BlockId::DIRT);
    }

    #[test]
    fn flowers_spread_over_grass_but_not_into_crowds() {
        let mut world = World::default();
        for x in -12..12 {
            for z in -12..12 {
                world.set_block(IVec3::new(x, 0, z), BlockId::GRASS);
            }
        }
        world.set_block(IVec3::Y, BlockId::RED_FLOWER);
        run(&mut world, 3.0 * 3600.0);
        let flowers: Vec<IVec3> = (-12..12)
            .flat_map(|x| (-12..12).map(move |z| IVec3::new(x, 1, z)))
            .filter(|pos| world.block(*pos) == BlockId::RED_FLOWER)
            .collect();
        assert!(flowers.len() > 1, "цветы рассеялись: {}", flowers.len());
        // Густота ограничена: поляна не зарастает цветами сплошь.
        assert!(flowers.len() < 24 * 24 / 8, "слишком густо: {}", flowers.len());
    }
}
