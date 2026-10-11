//! Кровать и сон: две половины кровати в мире, место для установки, где встать после сна,
//! и засыпание с затемнением экрана.

use glam::{IVec3, Vec3};

use crate::world::{
    World,
    block::{BlockId, Facing},
    shape::{BED_HEIGHT, SUB},
};

/// Секунд до сна: экран темнеет, потом часы переводятся на утро.
pub const FALL_ASLEEP: f32 = 2.5;
/// После полного затемнения — короткая пауза в темноте.
const DARK_HOLD: f32 = 0.6;
/// Скорость, с которой экран светлеет после пробуждения (долей в секунду).
const WAKE_FADE_SPEED: f32 = 1.2;
/// Монстры ближе этого (по горизонтали и вертикали) не дают уснуть.
const MONSTER_REACH: Vec3 = Vec3::new(8.0, 5.0, 8.0);

/// Смещение на соседнюю клетку в сторону `facing`.
pub fn step(facing: Facing) -> IVec3 {
    IVec3::from(facing.face().normal())
}

/// Обе половины кровати по любой из них: (изголовье, изножье, направление).
/// `None` — в клетке не кровать или вторая половина потеряна.
pub fn bed_at(world: &World, cell: IVec3) -> Option<(IVec3, IVec3, Facing)> {
    let (head, facing) = world.block(cell).bed_part()?;
    let (head_cell, foot_cell) = if head {
        (cell, cell - step(facing))
    } else {
        (cell + step(facing), cell)
    };
    let other = if head { foot_cell } else { head_cell };
    (world.block(other) == BlockId::bed(!head, facing)).then_some((head_cell, foot_cell, facing))
}

/// Клетку под кроватью занимает воздух или трава — их кровать вытесняет.
fn replaceable(block: BlockId) -> bool {
    matches!(
        block,
        BlockId::AIR | BlockId::TALL_GRASS | BlockId::FERN | BlockId::DEAD_BUSH
    )
}

/// Можно ли поставить кровать изножьем в `foot` и изголовьем в сторону `facing`:
/// обе клетки свободны и стоят на твёрдом.
pub fn can_place_bed(world: &World, foot: IVec3, facing: Facing) -> bool {
    [foot, foot + step(facing)]
        .into_iter()
        .all(|cell| replaceable(world.block(cell)) && world.block(cell - IVec3::Y).is_solid())
}

/// Ставит обе половины.
pub fn place_bed(world: &mut World, foot: IVec3, facing: Facing) {
    world.set_block(foot, BlockId::bed(false, facing));
    world.set_block(foot + step(facing), BlockId::bed(true, facing));
}

/// Игрок (0.6 × 1.8) помещается, стоя ногами в `cell`.
fn standable(world: &World, cell: IVec3) -> bool {
    !world.block(cell).is_solid()
        && !world.block(cell + IVec3::Y).is_solid()
        && world.block(cell - IVec3::Y).is_solid()
}

/// Где встать после сна или возродиться: свободная клетка рядом с кроватью — сначала по
/// бокам, потом у торцов, на ярус выше или ниже; если места нет — на самой кровати.
pub fn bed_exit(world: &World, head: IVec3, facing: Facing) -> Vec3 {
    let foot = head - step(facing);
    let along = step(facing);
    let across = IVec3::new(along.z, 0, along.x);
    let mut candidates = Vec::with_capacity(30);
    for dy in [0, 1, -1] {
        let lift = IVec3::Y * dy;
        for base in [head, foot] {
            candidates.push(base + across + lift);
            candidates.push(base - across + lift);
        }
        for cell in [head + along, foot - along] {
            candidates.push(cell + lift);
            candidates.push(cell + across + lift);
            candidates.push(cell - across + lift);
        }
    }
    candidates
        .into_iter()
        .find(|&cell| standable(world, cell))
        .map(|cell| cell.as_vec3() + Vec3::new(0.5, 0.0, 0.5))
        .unwrap_or_else(|| bed_top(head))
}

/// Середина верха половины кровати.
pub fn bed_top(cell: IVec3) -> Vec3 {
    cell.as_vec3() + Vec3::new(0.5, BED_HEIGHT as f32 / SUB as f32, 0.5)
}

/// Есть ли монстр рядом с кроватью.
pub fn monsters_near(bed: IVec3, monsters: impl IntoIterator<Item = Vec3>) -> bool {
    let center = bed.as_vec3() + Vec3::splat(0.5);
    monsters
        .into_iter()
        .any(|position| ((position - center).abs() - MONSTER_REACH).max_element() <= 0.0)
}

/// Игрок лежит в кровати.
#[derive(Clone, Copy, Debug)]
pub struct Sleep {
    /// Изголовье.
    pub head: IVec3,
    pub facing: Facing,
    elapsed: f32,
}

impl Sleep {
    pub fn new(head: IVec3, facing: Facing) -> Self {
        Self {
            head,
            facing,
            elapsed: 0.0,
        }
    }

    /// Шаг на `dt`; `true` — игрок уснул (пора переводить часы и вставать).
    pub fn update(&mut self, dt: f32) -> bool {
        self.elapsed += dt;
        self.elapsed >= FALL_ASLEEP + DARK_HOLD
    }

    /// Затемнение экрана (0–1).
    pub fn fade(&self) -> f32 {
        (self.elapsed / FALL_ASLEEP).clamp(0.0, 1.0)
    }

    /// Глаза лежащего: над подушкой, взгляд вдоль кровати.
    pub fn eye(&self) -> Vec3 {
        bed_top(self.head) + Vec3::Y * 0.25 - step(self.facing).as_vec3() * 0.2
    }
}

/// Экран светлеет после пробуждения: затемнение `fade` уменьшается за `dt`.
pub fn wake_fade(fade: f32, dt: f32) -> f32 {
    (fade - dt * WAKE_FADE_SPEED).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floor_world() -> World {
        let mut world = World::default();
        for x in -6..6 {
            for z in -6..6 {
                world.set_block(IVec3::new(x, 0, z), BlockId::STONE);
            }
        }
        world
    }

    #[test]
    fn bed_is_placed_as_two_halves_found_from_either() {
        let mut world = floor_world();
        let foot = IVec3::new(0, 1, 0);
        assert!(can_place_bed(&world, foot, Facing::East));
        place_bed(&mut world, foot, Facing::East);
        let head = IVec3::new(1, 1, 0);
        assert_eq!(world.block(head), BlockId::bed(true, Facing::East));
        assert_eq!(bed_at(&world, foot), Some((head, foot, Facing::East)));
        assert_eq!(bed_at(&world, head), Some((head, foot, Facing::East)));
        // Без второй половины кровать не считается целой.
        world.set_block(head, BlockId::AIR);
        assert_eq!(bed_at(&world, foot), None);
    }

    #[test]
    fn every_half_has_its_own_block() {
        let mut seen = Vec::new();
        for head in [false, true] {
            for facing in [Facing::North, Facing::South, Facing::West, Facing::East] {
                let block = BlockId::bed(head, facing);
                assert_eq!(block.bed_part(), Some((head, facing)));
                assert!(!seen.contains(&block));
                seen.push(block);
            }
        }
    }

    #[test]
    fn bed_needs_room_and_floor() {
        let mut world = floor_world();
        // Над пустотой — нельзя.
        assert!(!can_place_bed(&world, IVec3::new(5, 1, 0), Facing::East));
        world.set_block(IVec3::new(0, 1, -1), BlockId::STONE);
        assert!(!can_place_bed(&world, IVec3::new(0, 1, 0), Facing::North));
        world.set_block(IVec3::new(0, 1, 1), BlockId::TALL_GRASS);
        assert!(can_place_bed(&world, IVec3::new(0, 1, 0), Facing::South));
    }

    #[test]
    fn exit_is_beside_bed_or_on_top_when_walled_in() {
        let mut world = floor_world();
        place_bed(&mut world, IVec3::new(0, 1, 0), Facing::North);
        let head = IVec3::new(0, 1, -1);
        let exit = bed_exit(&world, head, Facing::North);
        assert_eq!(exit.y, 1.0);
        assert!((exit - bed_top(head)).length() < 2.5);

        for x in -2..=2 {
            for z in -3..=2 {
                for y in [0, 1, 2, 3] {
                    if bed_at(&world, IVec3::new(x, 1, z)).is_none() || y != 1 {
                        world.set_block(IVec3::new(x, y, z), BlockId::STONE);
                    }
                }
            }
        }
        assert_eq!(bed_exit(&world, head, Facing::North), bed_top(head));
    }

    #[test]
    fn monsters_close_by_prevent_sleep() {
        let bed = IVec3::new(0, 64, 0);
        assert!(monsters_near(bed, [Vec3::new(6.0, 64.0, -5.0)]));
        assert!(!monsters_near(bed, [Vec3::new(12.0, 64.0, 0.0)]));
        assert!(!monsters_near(bed, [Vec3::new(0.0, 74.0, 0.0)]));
    }

    #[test]
    fn falls_asleep_after_fade() {
        let mut sleep = Sleep::new(IVec3::ZERO, Facing::South);
        assert!(!sleep.update(1.0));
        assert!(sleep.fade() > 0.3 && sleep.fade() < 0.5);
        assert!(!sleep.update(1.6));
        assert_eq!(sleep.fade(), 1.0);
        assert!(sleep.update(0.6));
    }
}
