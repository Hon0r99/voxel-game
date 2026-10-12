//! Опадание листвы: сгенерированная листва, до которой по листьям не дотянуться от
//! древесины (`BlockDef::wood` — брёвна, стволы, ветви) за `DECAY_DISTANCE` шагов, через
//! несколько секунд опадает с добычей. Шаг — к любому из 26 соседей: листья вай пальмы
//! касаются друг друга углами. Листва от игрока (`Persistent`) не опадает.
//!
//! Проверка запускается изменением рядом с листвой или древесиной (срубили ствол, сломали
//! лист): листва в радиусе `SCAN_RADIUS` получает срок со случайной задержкой — дерево
//! осыпается постепенно, а не разом. Опавший лист — тоже изменение, так крона редеет к краям.

use std::collections::{HashSet, VecDeque};

use glam::IVec3;

use super::schedule::Schedule;
use crate::world::{
    World,
    block::{BlockId, Persistent},
    noise::SplitMix64,
};

/// Дальше этого по листьям от древесины листва не держится.
const DECAY_DISTANCE: i32 = 6;
/// Радиус куба, в котором листва проверяется после изменения рядом.
const SCAN_RADIUS: i32 = 4;
/// Задержка опадания, тиков сервера: 1–8 с.
const MIN_DELAY: u64 = 20;
const DELAY_SPREAD: u64 = 140;
/// Не больше проверок за тик.
const MAX_CHECKS_PER_TICK: usize = 256;

const NEIGHBORS: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

/// Все 26 соседей клетки.
fn around() -> impl Iterator<Item = IVec3> {
    (-1..=1).flat_map(|dy| {
        (-1..=1).flat_map(move |dz| (-1..=1).map(move |dx| IVec3::new(dx, dy, dz)))
    })
    .filter(|offset| *offset != IVec3::ZERO)
}

fn is_leaves(block: BlockId) -> bool {
    block.get::<Persistent>().is_some()
}

/// Листва, которая может опасть.
fn decays(block: BlockId) -> bool {
    block.get::<Persistent>() == Some(Persistent(false))
}

pub struct LeafDecay {
    schedule: Schedule,
    rng: SplitMix64,
}

impl LeafDecay {
    pub fn new(seed: u64) -> Self {
        Self {
            schedule: Schedule::default(),
            rng: SplitMix64(seed ^ 0x6c65_6166),
        }
    }

    /// Клетки изменились: если рядом листва или древесина, листва вокруг проверится позже.
    pub fn notify(&mut self, world: &World, changed: &[IVec3], tick: u64) {
        for &cell in changed {
            let block = world.block(cell);
            if block.def().wood {
                continue;
            }
            let near_tree = NEIGHBORS.iter().any(|&side| {
                let neighbor = world.block(cell + side);
                is_leaves(neighbor) || neighbor.def().wood
            });
            if !near_tree {
                continue;
            }
            let r = SCAN_RADIUS;
            for dy in -r..=r {
                for dz in -r..=r {
                    for dx in -r..=r {
                        let pos = cell + IVec3::new(dx, dy, dz);
                        if decays(world.block(pos)) {
                            let delay = MIN_DELAY + self.rng.next() % DELAY_SPREAD;
                            self.schedule.insert(pos, tick + delay);
                        }
                    }
                }
            }
        }
    }

    /// Проверки, чей срок наступил: оторванная от древесины листва убирается. Возвращает
    /// опавшее (клетка и блок) — сервер роняет добычу. `loaded` — загружен ли столбец.
    pub fn update(
        &mut self,
        world: &mut World,
        tick: u64,
        loaded: impl Fn(IVec3) -> bool,
    ) -> Vec<(IVec3, BlockId)> {
        let mut fallen = Vec::new();
        for _ in 0..MAX_CHECKS_PER_TICK {
            let Some(pos) = self.schedule.pop_due(tick) else {
                break;
            };
            let block = world.block(pos);
            if decays(block) && !attached(world, pos, &loaded) {
                world.set_block(pos, BlockId::AIR);
                fallen.push((pos, block));
            }
        }
        fallen
    }
}

/// Есть ли по листьям путь не длиннее `DECAY_DISTANCE` до древесины. Незагруженное считается
/// опорой: на краю мира листва не осыпается.
fn attached(world: &World, start: IVec3, loaded: &impl Fn(IVec3) -> bool) -> bool {
    let mut seen = HashSet::from([start]);
    let mut queue = VecDeque::from([(start, 0)]);
    while let Some((pos, distance)) = queue.pop_front() {
        for side in around() {
            let next = pos + side;
            if !loaded(next) {
                return true;
            }
            let block = world.block(next);
            if block.def().wood {
                return true;
            }
            if distance + 1 < DECAY_DISTANCE && is_leaves(block) && seen.insert(next) {
                queue.push_back((next, distance + 1));
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ствол высотой 4 с кроной 5×5 на двух верхних ярусах.
    fn tree() -> World {
        let mut world = World::default();
        for y in 0..4 {
            world.set_block(IVec3::new(0, y, 0), BlockId::OAK_LOG);
        }
        for y in 2..4 {
            for x in -2..=2 {
                for z in -2..=2 {
                    if (x, z) != (0, 0) {
                        world.set_block(IVec3::new(x, y, z), BlockId::OAK_LEAVES);
                    }
                }
            }
        }
        world
    }

    fn run(world: &mut World, decay: &mut LeafDecay, ticks: u64) -> usize {
        world.record_changes();
        let mut fallen = 0;
        for tick in 0..ticks {
            let changed = world.take_changes();
            decay.notify(world, &changed, tick);
            fallen += decay.update(world, tick, |_| true).len();
        }
        fallen
    }

    #[test]
    fn leaves_fall_after_the_trunk_is_cut_but_placed_leaves_stay() {
        let mut world = tree();
        let mut decay = LeafDecay::new(1);
        // Лист сломан — дерево цело, ничего не опадает.
        world.record_changes();
        world.set_block(IVec3::new(2, 3, 2), BlockId::AIR);
        assert_eq!(run(&mut world, &mut decay, 300), 0);

        // Игрок поставил лист — он не опадёт и после рубки.
        let placed = IVec3::new(2, 3, 2);
        world.set_block(placed, BlockId::OAK_LEAVES.placed_variant(IVec3::Y, glam::Vec3::X));
        world.record_changes();
        for y in 0..4 {
            world.set_block(IVec3::new(0, y, 0), BlockId::AIR);
        }
        let fallen = run(&mut world, &mut decay, 600);
        assert_eq!(fallen, 47);
        assert!(world.block(placed).get::<Persistent>() == Some(Persistent(true)));
        assert_eq!(world.block(IVec3::new(1, 2, 1)), BlockId::AIR);
    }

    #[test]
    fn far_leaves_need_a_path_through_leaves() {
        let mut world = World::default();
        world.set_block(IVec3::ZERO, BlockId::OAK_LOG);
        for x in 1..=8 {
            world.set_block(IVec3::new(x, 0, 0), BlockId::OAK_LEAVES);
        }
        let loaded = |_: IVec3| true;
        assert!(attached(&world, IVec3::new(6, 0, 0), &loaded));
        assert!(!attached(&world, IVec3::new(7, 0, 0), &loaded));
    }
}

#[cfg(test)]
mod generated {
    use super::*;
    use crate::world::generation::TerrainGenerator;

    /// Сгенерированные деревья держатся: каждый лист дотягивается до древесины, иначе
    /// сломанный рядом лист осыпал бы целую крону.
    #[test]
    fn generated_leaves_are_attached_to_wood() {
        let mut total = 0;
        for seed in [7, 42, 99, 1234] {
            let generator = TerrainGenerator::new(seed);
            let mut world = World::default();
            let radius = 6;
            for cx in -radius..=radius {
                for cz in -radius..=radius {
                    for (pos, chunk) in generator.generate_column(cx, cz) {
                        world.insert_chunk(pos, chunk);
                    }
                }
            }
            // Края области — без соседей: деревья у края пропускаются.
            let inner = (radius - 1) * 16;
            let loaded = |pos: IVec3| pos.x.abs() < radius * 16 && pos.z.abs() < radius * 16;
            let mut leaves = 0;
            let mut loose = Vec::new();
            for x in -inner..inner {
                for z in -inner..inner {
                    for y in crate::world::WORLD_MIN_Y..crate::world::WORLD_MAX_Y {
                        let pos = IVec3::new(x, y, z);
                        if decays(world.block(pos)) {
                            leaves += 1;
                            if !attached(&world, pos, &loaded) {
                                loose.push((pos, world.block(pos).def().name));
                            }
                        }
                    }
                }
            }
            total += leaves;
            assert!(
                loose.is_empty(),
                "seed {seed}: {} из {leaves}: {:?}",
                loose.len(),
                &loose[..loose.len().min(10)]
            );
        }
        assert!(total > 1000, "мало листвы: {total}");
    }
}
