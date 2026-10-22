//! Удар молнии меняет мир в точке: валит дерево (верх ствола с ветвями ложится рядом
//! бревном, остаётся пень, листва без древесины опадает сама), спекает песок в стекло
//! (фульгурит), выжигает траву до земли. Сервер зовёт `strike` для верхнего блока столба;
//! блоки меняются через `World::set_block`.

use glam::IVec3;

use crate::world::{
    World,
    block::{BlockId, Persistent},
    noise::SplitMix64,
};

/// Мобы ближе этого к точке удара получают урон и загораются.
pub const MOB_RADIUS: f32 = 3.0;
pub const MOB_DAMAGE: f32 = 8.0;
/// Ствол ищется под кроной не дальше стольких блоков по горизонтали и вниз.
const TRUNK_SEARCH_SIDE: i32 = 2;
const TRUNK_SEARCH_DEPTH: i32 = 24;
/// Пень — столько нижних блоков ствола.
const STUMP: i32 = 2;
/// Древесина дерева собирается не дальше стольких блоков от ствола и не больше стольких
/// клеток (чужие постройки из брёвен рядом с деревом не задеваются целиком).
const TREE_REACH: i32 = 8;
const MAX_TREE_WOOD: usize = 400;
/// Поваленный ствол не длиннее.
const MAX_FALLEN: i32 = 7;

/// Что сделала молния.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrikeEffect {
    /// Дерево повалено: пень в `stump`.
    Felled { stump: IVec3 },
    /// Песок спёкся в стекло.
    Fulgurite,
    /// Трава выжжена до земли.
    Scorched,
    /// Ничего не изменилось (камень, вода, постройка).
    None,
}

/// Молния бьёт в верхний блок столба `hit`.
pub fn strike(world: &mut World, hit: IVec3, rng: &mut SplitMix64) -> StrikeEffect {
    let block = world.block(hit);
    let natural_leaves = block.get::<Persistent>() == Some(Persistent(false));
    if (natural_leaves || block.def().wood)
        && let Some(stump) = fell_tree(world, hit, rng)
    {
        return StrikeEffect::Felled { stump };
    }
    match block {
        BlockId::SAND | BlockId::RED_SAND => {
            fulgurite(world, hit, rng);
            StrikeEffect::Fulgurite
        }
        BlockId::GRASS | BlockId::PODZOL | BlockId::DRY_GRASS => {
            scorch(world, hit, rng);
            StrikeEffect::Scorched
        }
        _ => StrikeEffect::None,
    }
}

/// Ствол под точкой удара: ближайшая древесина в колонне под кроной.
pub(crate) fn find_trunk(world: &World, hit: IVec3) -> Option<IVec3> {
    let side = TRUNK_SEARCH_SIDE;
    let mut offsets: Vec<IVec3> = (-side..=side)
        .flat_map(|dx| (-side..=side).map(move |dz| IVec3::new(dx, 0, dz)))
        .collect();
    offsets.sort_by_key(|offset| (offset.x.abs() + offset.z.abs(), offset.x, offset.z));
    (0..TRUNK_SEARCH_DEPTH).find_map(|down| {
        offsets
            .iter()
            .map(|offset| hit + *offset - IVec3::Y * down)
            .find(|cell| world.block(*cell).def().wood)
    })
}

/// Валит дерево, в которое попала молния; `None` — дерева нет (или это не дерево на земле).
fn fell_tree(world: &mut World, hit: IVec3, rng: &mut SplitMix64) -> Option<IVec3> {
    let mut base = find_trunk(world, hit)?;
    while world.block(base - IVec3::Y).def().wood {
        base -= IVec3::Y;
    }
    // Дерево стоит на земле, а не на чужой постройке.
    let ground = world.block(base - IVec3::Y);
    if !ground.def().solid || ground.def().wood {
        return None;
    }
    let cut = base + IVec3::Y * STUMP;
    let piece = world.block(cut);
    if !piece.def().wood {
        return None;
    }
    // Вся древесина выше пня, связанная со стволом (ветви касаются углами).
    let mut wood = vec![cut];
    let mut seen = std::collections::HashSet::from([cut]);
    let mut index = 0;
    while index < wood.len() && wood.len() < MAX_TREE_WOOD {
        let cell = wood[index];
        index += 1;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let next = cell + IVec3::new(dx, dy, dz);
                    let near = (next.x - base.x).abs() <= TREE_REACH
                        && (next.z - base.z).abs() <= TREE_REACH;
                    if next.y >= cut.y && near && seen.insert(next) && world.block(next).def().wood
                    {
                        wood.push(next);
                    }
                }
            }
        }
    }
    let height = wood
        .iter()
        .filter(|cell| cell.x == base.x && cell.z == base.z)
        .count() as i32;
    for cell in &wood {
        world.set_block(*cell, BlockId::AIR);
    }
    // Верх ложится бревном в случайную сторону, пока земля ровная.
    const SIDES: [IVec3; 4] = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];
    let side = SIDES[(rng.next() % 4) as usize];
    let mut floor = base.y;
    for step in 1..=height.clamp(2, MAX_FALLEN) {
        let column = base + side * step;
        let Some(top) = (floor - 2..=floor + 1)
            .rev()
            .find(|&y| is_ground(world.block(column.with_y(y))))
        else {
            break;
        };
        if (top + 1 - floor).abs() > 1 {
            break;
        }
        let cell = column.with_y(top + 1);
        let free = world.block(cell);
        if free != BlockId::AIR && !free.def().shape.is_ground_cover() {
            break;
        }
        world.set_block(cell, piece);
        floor = top + 1;
    }
    Some(base)
}

/// Твёрдая опора под поваленным стволом (не листва и не древесина).
fn is_ground(block: BlockId) -> bool {
    let def = block.def();
    def.solid && !def.wood && block.get::<Persistent>().is_none()
}

/// Песок вокруг точки удара и под ней спекается в стекло.
fn fulgurite(world: &mut World, hit: IVec3, rng: &mut SplitMix64) {
    for dy in -2..=0 {
        for dx in -1..=1 {
            for dz in -1..=1 {
                let cross = dx == 0 || dz == 0;
                let deep = dy == -2;
                if (deep && (dx != 0 || dz != 0)) || (!cross && rng.next().is_multiple_of(2)) {
                    continue;
                }
                let cell = hit + IVec3::new(dx, dy, dz);
                if matches!(world.block(cell), BlockId::SAND | BlockId::RED_SAND) {
                    world.set_block(cell, BlockId::GLASS);
                }
            }
        }
    }
}

/// Трава вокруг точки удара выгорает до земли вместе с растениями на ней.
fn scorch(world: &mut World, hit: IVec3, rng: &mut SplitMix64) {
    for dx in -1..=1 {
        for dz in -1..=1 {
            if dx != 0 && dz != 0 && rng.next().is_multiple_of(2) {
                continue;
            }
            for dy in -1..=1 {
                let cell = hit + IVec3::new(dx, dy, dz);
                if matches!(
                    world.block(cell),
                    BlockId::GRASS | BlockId::PODZOL | BlockId::DRY_GRASS
                ) {
                    let above = cell + IVec3::Y;
                    if world.block(above).def().shape.is_ground_cover() {
                        world.set_block(above, BlockId::AIR);
                    }
                    world.set_block(cell, BlockId::DIRT);
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::chunk::{Chunk, ChunkPos};

    /// Мир из одного чанка (−16…31 по Y — два) с землёй на высоте 3.
    fn flat(ground: BlockId) -> World {
        let mut world = World::default();
        for cy in 0..2 {
            for cx in -1..=1 {
                for cz in -1..=1 {
                    world.insert_chunk(ChunkPos(IVec3::new(cx, cy, cz)), Chunk::default());
                }
            }
        }
        for x in -16..32 {
            for z in -16..32 {
                for y in 0..=3 {
                    world.set_block(IVec3::new(x, y, z), BlockId::STONE);
                }
                world.set_block(IVec3::new(x, 3, z), ground);
            }
        }
        world
    }

    #[test]
    fn struck_tree_falls_and_leaves_a_stump() {
        let mut world = flat(BlockId::GRASS);
        let base = IVec3::new(4, 4, 4);
        for y in 0..7 {
            world.set_block(base + IVec3::Y * y, BlockId::OAK_LOG);
        }
        // Ветвь углом и крона.
        world.set_block(base + IVec3::new(1, 5, 1), BlockId::OAK_BRANCH);
        let leaves = BlockId::OAK_LEAVES;
        for dx in -2..=2 {
            for dz in -2..=2 {
                world.set_block(base + IVec3::new(dx, 7, dz), leaves);
            }
        }
        // Бревенчатая стена игрока на земле в стороне — не дерево.
        world.set_block(IVec3::new(12, 4, 4), BlockId::OAK_LOG);
        let mut rng = SplitMix64(3);
        let hit = base + IVec3::new(1, 7, -1);
        let effect = strike(&mut world, hit, &mut rng);
        assert_eq!(effect, StrikeEffect::Felled { stump: base });
        assert_eq!(world.block(base), BlockId::OAK_LOG);
        assert_eq!(world.block(base + IVec3::Y), BlockId::OAK_LOG);
        assert_eq!(world.block(base + IVec3::Y * 2), BlockId::AIR);
        assert_eq!(world.block(base + IVec3::new(1, 5, 1)), BlockId::AIR);
        assert_eq!(world.block(IVec3::new(12, 4, 4)), BlockId::OAK_LOG);
        // Рядом лежит ствол на земле.
        let fallen = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z]
            .iter()
            .filter(|side| world.block(base + **side) == BlockId::OAK_LOG)
            .count();
        assert_eq!(fallen, 1, "ствол лёг в одну сторону");
    }

    #[test]
    fn sand_turns_to_glass_and_grass_burns() {
        let mut rng = SplitMix64(9);
        let mut desert = flat(BlockId::SAND);
        let hit = IVec3::new(5, 3, 5);
        assert_eq!(strike(&mut desert, hit, &mut rng), StrikeEffect::Fulgurite);
        assert_eq!(desert.block(hit), BlockId::GLASS);
        assert_eq!(desert.block(hit + IVec3::X), BlockId::GLASS);

        let mut meadow = flat(BlockId::GRASS);
        meadow.set_block(hit + IVec3::Y, BlockId::SHORT_GRASS);
        assert_eq!(strike(&mut meadow, hit, &mut rng), StrikeEffect::Scorched);
        assert_eq!(meadow.block(hit), BlockId::DIRT);
        assert_eq!(meadow.block(hit + IVec3::Y), BlockId::AIR);
        assert_eq!(meadow.block(hit + IVec3::Z), BlockId::DIRT);

        let mut rock = flat(BlockId::STONE);
        assert_eq!(strike(&mut rock, hit, &mut rng), StrikeEffect::None);
    }
}
