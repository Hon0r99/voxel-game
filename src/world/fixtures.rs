//! Двери и лестницы: установка, открывание двери и опора — что ломается вместе со
//! сломанным блоком (лестница без стены, дверь без пола).

use glam::IVec3;

use super::{
    World,
    block::{BlockId, BlockShape, Facing},
};

/// Дверь из двух половин: нижняя клетка, направление и открыта ли.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Door {
    pub lower: IVec3,
    pub facing: Facing,
    pub open: bool,
}

impl Door {
    pub fn upper(self) -> IVec3 {
        self.lower + IVec3::Y
    }
}

/// Дверь по любой половине; `None` — не дверь или вторая половина потеряна.
pub fn door_at(world: &World, cell: IVec3) -> Option<Door> {
    let (upper, facing, open) = world.block(cell).door_part()?;
    let lower = if upper { cell - IVec3::Y } else { cell };
    let other = if upper { lower } else { lower + IVec3::Y };
    (world.block(other) == BlockId::door(!upper, facing, open)).then_some(Door {
        lower,
        facing,
        open,
    })
}

/// Можно ли поставить дверь нижней половиной в `lower`: обе клетки свободны, внизу твёрдое.
pub fn can_place_door(world: &World, lower: IVec3) -> bool {
    world.block(lower).is_replaceable()
        && world.block(lower + IVec3::Y).is_replaceable()
        && world.block(lower - IVec3::Y).is_solid()
}

/// Ставит закрытую дверь; `facing` — куда смотрит игрок.
pub fn place_door(world: &mut World, lower: IVec3, facing: Facing) {
    world.set_block(lower, BlockId::door(false, facing, false));
    world.set_block(lower + IVec3::Y, BlockId::door(true, facing, false));
}

/// Открывает или закрывает дверь целиком; возвращает новое состояние.
pub fn toggle_door(world: &mut World, door: Door) -> bool {
    let open = !door.open;
    world.set_block(door.lower, BlockId::door(false, door.facing, open));
    world.set_block(door.upper(), BlockId::door(true, door.facing, open));
    open
}

/// Лестница или лиана (`block` — любое её состояние) в `cell` на стене `wall` (клетка, к
/// которой прицелились) и лицом от неё: стена — непрозрачный куб (лиане хватит и листвы),
/// сбоку от него свободно. `None` — поставить нельзя.
pub fn ladder_for(world: &World, block: BlockId, wall: IVec3, cell: IVec3) -> Option<BlockId> {
    let offset = cell - wall;
    let facing = Facing::from_face(
        super::block::Face::ALL
            .into_iter()
            .find(|face| IVec3::from(face.normal()) == offset)?,
    )?;
    let support = world.block(wall);
    let block = block.base();
    let wall_ok = support.def().shape == BlockShape::Cube
        && (support.is_opaque() || (block == BlockId::VINE && support.is_solid()));
    (wall_ok && world.block(cell).is_replaceable()).then_some(block.with(facing))
}

/// Клетки, которые держатся на `pos` и ломаются вместе с ним: лестницы и лианы на его
/// боках, дверь, фонарь и сталагмит, стоящие на нём, подвесной фонарь, цепь, сталактит,
/// сосулька, лиана и пещерная лиана под ним.
pub fn supported_by(world: &World, pos: IVec3) -> Vec<IVec3> {
    let mut cells = Vec::new();
    for facing in [Facing::North, Facing::South, Facing::West, Facing::East] {
        let cell = pos + IVec3::from(facing.face().normal());
        if world.block(cell).def().shape == (BlockShape::Ladder { facing }) {
            cells.push(cell);
        }
    }
    let above = pos + IVec3::Y;
    if let Some((false, _, _)) = world.block(above).door_part() {
        cells.push(above);
    }
    // Фонарь стоит на блоке; подвесной фонарь и цепь висят под ним.
    if matches!(world.block(above), BlockId::LANTERN | BlockId::STALAGMITE) {
        cells.push(above);
    }
    let below = pos - IVec3::Y;
    if matches!(
        world.block(below),
        BlockId::LANTERN_HANGING
            | BlockId::CHAIN
            | BlockId::STALACTITE
            | BlockId::CAVE_VINE
            | BlockId::CAVE_VINE_BERRIES
            | BlockId::ICICLE
    ) || world.block(below).base() == BlockId::VINE
    {
        cells.push(below);
    }
    cells
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Цепь висит под камнем, фонарь — под цепью; фонарь на полу стоит на камне.
    #[test]
    fn chains_and_lanterns_hang_from_their_support() {
        let mut world = World::default();
        let ceiling = IVec3::new(0, 80, 0);
        world.set_block(ceiling, BlockId::STONE);
        world.set_block(ceiling - IVec3::Y, BlockId::CHAIN);
        world.set_block(ceiling - IVec3::Y * 2, BlockId::LANTERN_HANGING);
        world.set_block(ceiling + IVec3::Y, BlockId::LANTERN);
        let held = supported_by(&world, ceiling);
        assert!(held.contains(&(ceiling - IVec3::Y)));
        assert!(held.contains(&(ceiling + IVec3::Y)));
        assert_eq!(
            supported_by(&world, ceiling - IVec3::Y),
            vec![ceiling - IVec3::Y * 2]
        );
        assert_eq!(
            BlockId::LANTERN.placed_variant(IVec3::NEG_Y, glam::Vec3::X),
            BlockId::LANTERN_HANGING
        );
        assert_eq!(
            BlockId::TRAPDOOR.placed_variant(IVec3::Y, glam::Vec3::X),
            BlockId::trapdoor(Facing::East, false)
        );
    }

    #[test]
    fn door_opens_and_closes_as_a_whole() {
        let mut world = World::default();
        let lower = IVec3::new(0, 70, 0);
        world.set_block(lower - IVec3::Y, BlockId::STONE);
        assert!(can_place_door(&world, lower));
        place_door(&mut world, lower, Facing::East);
        assert!(!can_place_door(&world, lower));
        let door = door_at(&world, lower + IVec3::Y).unwrap();
        assert_eq!(door, door_at(&world, lower).unwrap());
        assert_eq!(
            (door.lower, door.facing, door.open),
            (lower, Facing::East, false)
        );
        assert!(toggle_door(&mut world, door));
        assert!(door_at(&world, lower).unwrap().open);
        assert_eq!(
            world.block(lower + IVec3::Y),
            BlockId::door(true, Facing::East, true)
        );
        // Одна половина без пары — не дверь.
        world.set_block(lower + IVec3::Y, BlockId::AIR);
        assert_eq!(door_at(&world, lower), None);
    }

    #[test]
    fn ladders_and_doors_fall_with_their_support() {
        let mut world = World::default();
        let wall = IVec3::new(0, 70, 0);
        world.set_block(wall, BlockId::STONE);
        assert_eq!(
            ladder_for(&world, BlockId::LADDER, wall, wall + IVec3::X),
            Some(BlockId::ladder(Facing::East))
        );
        // На верх стены и на стекло лестницу не ставят.
        assert_eq!(ladder_for(&world, BlockId::LADDER, wall, wall + IVec3::Y), None);
        world.set_block(wall + IVec3::Z, BlockId::GLASS);
        assert_eq!(
            ladder_for(&world, BlockId::LADDER, wall + IVec3::Z, wall + IVec3::new(1, 0, 1)),
            None
        );

        world.set_block(wall + IVec3::X, BlockId::ladder(Facing::East));
        world.set_block(wall - IVec3::X, BlockId::ladder(Facing::East));
        place_door(&mut world, wall + IVec3::Y, Facing::North);
        let mut cells = supported_by(&world, wall);
        cells.sort_by_key(|cell| (cell.x, cell.y));
        // Лестница с запада смотрит на восток — к стене спиной не прислонена.
        assert_eq!(cells, vec![wall + IVec3::Y, wall + IVec3::X]);
    }
}
