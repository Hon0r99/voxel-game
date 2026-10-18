//! Поиск пути A* по блокам для мобов ростом до двух блоков.

use std::{cmp::Ordering, collections::BinaryHeap};

use glam::IVec3;

use crate::world::{CoordMap, World, block::BlockShape};

/// Насколько глубоко моб готов спрыгнуть.
const MAX_DROP: i32 = 3;
const DIRECTIONS: [IVec3; 4] = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];

/// Клетка занята по всей высоте (полублок и кровать — это пол, а не стена). Над забором
/// тоже занято: он в полтора блока, на него не встать.
fn solid(world: &World, cell: IVec3) -> bool {
    let block = world.block(cell);
    (block.is_solid() && !slab(world, cell))
        || world.block(cell - IVec3::Y).def().shape == BlockShape::Fence
}

/// Низкий блок, на который встают, как на полублок.
fn slab(world: &World, cell: IVec3) -> bool {
    matches!(
        world.block(cell).def().shape,
        BlockShape::Slab | BlockShape::Bed { .. }
    )
}

/// В клетке можно стоять: два блока свободны, под ногами опора или сама клетка — полублок.
fn standable(world: &World, cell: IVec3) -> bool {
    !solid(world, cell)
        && !solid(world, cell + IVec3::Y)
        && (world.block(cell - IVec3::Y).is_solid() || slab(world, cell))
}

/// Куда можно шагнуть из клетки и сколько это стоит.
fn moves(world: &World, from: IVec3) -> impl Iterator<Item = (IVec3, u32)> + '_ {
    DIRECTIONS.into_iter().filter_map(move |direction| {
        let next = from + direction;
        if standable(world, next) {
            return Some((next, 10));
        }
        // Прыжок на ступеньку: нужна свобода над головой.
        let up = next + IVec3::Y;
        if standable(world, up) && !solid(world, from + IVec3::Y * 2) {
            return Some((up, 20));
        }
        // Спуск: проход над краем свободен, ниже — опора.
        if solid(world, next) || solid(world, next + IVec3::Y) {
            return None;
        }
        (1..=MAX_DROP)
            .map(|depth| next - IVec3::Y * depth)
            .take_while(|cell| !solid(world, *cell))
            .find(|cell| standable(world, *cell))
            .map(|cell| (cell, 10 + 5 * (from.y - cell.y) as u32))
    })
}

#[derive(PartialEq, Eq)]
struct Node {
    estimate: u32,
    cell: IVec3,
}

impl Ord for Node {
    // Наименьшая оценка — наверху max-heap.
    fn cmp(&self, other: &Self) -> Ordering {
        other.estimate.cmp(&self.estimate)
    }
}

impl PartialOrd for Node {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn heuristic(a: IVec3, b: IVec3) -> u32 {
    let d = (a - b).abs();
    ((d.x + d.y + d.z) * 10) as u32
}

/// Путь из `start` к `goal` (клетки ног, без стартовой). Если цель недостижима за `max_nodes`
/// раскрытых клеток — путь к самой близкой к ней достигнутой клетке; `None` — двигаться некуда.
pub fn find_path(world: &World, start: IVec3, goal: IVec3, max_nodes: usize) -> Option<Vec<IVec3>> {
    let mut open = BinaryHeap::new();
    let mut came_from: CoordMap<IVec3, IVec3> = CoordMap::default();
    let mut cost: CoordMap<IVec3, u32> = CoordMap::default();
    cost.insert(start, 0);
    open.push(Node {
        estimate: heuristic(start, goal),
        cell: start,
    });

    let mut best = (heuristic(start, goal), start);
    let mut expanded = 0;
    while let Some(Node { estimate, cell }) = open.pop() {
        let distance = heuristic(cell, goal);
        let here = cost[&cell];
        // Устаревшая запись: клетку уже достали дешевле — раскрывать её снова незачем.
        if estimate > here + distance {
            continue;
        }
        if distance < best.0 {
            best = (distance, cell);
        }
        if cell == goal {
            break;
        }
        expanded += 1;
        if expanded > max_nodes {
            break;
        }
        for (next, step) in moves(world, cell) {
            let candidate = here + step;
            if cost.get(&next).is_none_or(|&known| candidate < known) {
                cost.insert(next, candidate);
                came_from.insert(next, cell);
                open.push(Node {
                    estimate: candidate + heuristic(next, goal),
                    cell: next,
                });
            }
        }
    }

    let mut path = vec![best.1];
    while let Some(&previous) = came_from.get(path.last()?) {
        if previous == start {
            break;
        }
        path.push(previous);
    }
    path.reverse();
    (best.1 != start).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::block::BlockId;

    fn flat_world() -> World {
        let mut world = World::default();
        for z in -8..8 {
            for x in -8..8 {
                world.set_block(IVec3::new(x, 10, z), BlockId::STONE);
            }
        }
        world
    }

    #[test]
    fn walks_around_a_wall() {
        let mut world = flat_world();
        for z in -3..4 {
            for y in 11..14 {
                world.set_block(IVec3::new(0, y, z), BlockId::STONE);
            }
        }
        let start = IVec3::new(-3, 11, 0);
        let goal = IVec3::new(3, 11, 0);
        let path = find_path(&world, start, goal, 500).unwrap();
        assert_eq!(path.last(), Some(&goal));
        assert!(path.iter().all(|cell| cell.x != 0 || cell.z.abs() > 3));
    }

    #[test]
    fn climbs_one_block_step_and_drops_down() {
        let mut world = flat_world();
        world.set_block(IVec3::new(1, 11, 0), BlockId::STONE);
        let path = find_path(&world, IVec3::new(0, 11, 0), IVec3::new(2, 11, 0), 100).unwrap();
        assert_eq!(path, vec![IVec3::new(1, 12, 0), IVec3::new(2, 11, 0)]);
    }

    #[test]
    fn fence_is_not_a_step() {
        let mut world = flat_world();
        for z in -8..8 {
            world.set_block(IVec3::new(0, 11, z), BlockId::FENCE);
        }
        let path = find_path(&world, IVec3::new(-2, 11, 0), IVec3::new(2, 11, 0), 500).unwrap();
        assert!(path.iter().all(|cell| cell.x < 0), "{path:?}");
    }

    #[test]
    fn unreachable_goal_leads_to_closest_cell() {
        let world = flat_world();
        // Цель в воздухе высоко над полом: идём под неё.
        let path = find_path(&world, IVec3::new(-5, 11, 0), IVec3::new(4, 30, 0), 400).unwrap();
        assert_eq!(path.last().map(|cell| cell.x), Some(4));
    }
}
