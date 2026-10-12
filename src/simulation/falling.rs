//! Сыпучие блоки (`BlockDef::falls`: песок, гравий): без опоры снизу блок становится
//! падающей сущностью и приземляется блоком или, если место занято неполным блоком (факел,
//! цветок), рассыпается предметом. Опора — любой незаменяемый блок (`BlockDef::replaceable`):
//! сквозь воздух, жидкость и траву блок падает, на факеле держится.

use glam::{IVec3, Vec3};

use crate::{
    items::{ItemId, ItemStack},
    world::{World, WORLD_MIN_Y, block::BlockId},
};

const GRAVITY: f32 = 20.0;
const MAX_SPEED: f32 = 40.0;
/// Дольше падать нельзя (бездонная пещера под незагруженным столбцом) — рассыпается.
const MAX_AGE: f32 = 30.0;

#[derive(Clone, Debug, PartialEq)]
pub struct FallingBlock {
    /// Номер для клиентов сервера.
    pub id: u32,
    pub block: BlockId,
    /// Центр нижней грани блока.
    pub position: Vec3,
    /// Скорость по вертикали (вниз — отрицательная).
    pub velocity: f32,
    age: f32,
}

/// Чем закончилось падение блока.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Landing {
    /// Встал блоком в клетку.
    Placed(IVec3, BlockId),
    /// Место занято — рассыпался предметом в этой точке.
    Dropped(Vec3, ItemStack),
}

#[derive(Default)]
pub struct Falling {
    pub list: Vec<FallingBlock>,
    last_id: u32,
}

/// Блок под `pos` не держит сыпучий блок.
fn unsupported(world: &World, pos: IVec3) -> bool {
    world.block(pos - IVec3::Y).is_replaceable()
}

impl Falling {
    /// Клетки, рядом с которыми изменились блоки: сыпучий блок в такой клетке или над ней
    /// без опоры начинает падать. `loaded` — загружен ли столбец клетки (под незагруженным
    /// блок не трогается).
    pub fn check(
        &mut self,
        world: &mut World,
        changed: impl IntoIterator<Item = IVec3>,
        loaded: impl Fn(IVec3) -> bool,
    ) {
        for cell in changed {
            for pos in [cell, cell + IVec3::Y] {
                let block = world.block(pos);
                if block.def().falls && loaded(pos) && unsupported(world, pos) {
                    world.set_block(pos, BlockId::AIR);
                    self.last_id = self.last_id.wrapping_add(1).max(1);
                    self.list.push(FallingBlock {
                        id: self.last_id,
                        block,
                        position: pos.as_vec3() + Vec3::new(0.5, 0.0, 0.5),
                        velocity: 0.0,
                        age: 0.0,
                    });
                }
            }
        }
    }

    /// Падение за `dt`: возвращает приземлившиеся блоки (уже поставленные в мир) и
    /// рассыпавшиеся предметы (их выбрасывает сервер).
    pub fn update(
        &mut self,
        world: &mut World,
        dt: f32,
        loaded: impl Fn(IVec3) -> bool,
    ) -> Vec<Landing> {
        let mut landings = Vec::new();
        self.list.retain_mut(|falling| {
            let cell = falling.position.floor().as_ivec3();
            // Столбец выгрузился — висит, пока не загрузится снова.
            if !loaded(cell) {
                return true;
            }
            falling.age += dt;
            falling.velocity = (falling.velocity - GRAVITY * dt).max(-MAX_SPEED);
            let next = falling.position.y + falling.velocity * dt;
            // Клетки, через нижние грани которых проходит блок: первая твёрдая под ним —
            // земля, блок встаёт над ней.
            let mut y = cell.y;
            while (y as f32) > next {
                let below = IVec3::new(cell.x, y - 1, cell.z);
                if world.block(below).is_solid() {
                    landings.extend(land(world, falling.block, below + IVec3::Y));
                    return false;
                }
                y -= 1;
            }
            falling.position.y = next;
            if falling.age > MAX_AGE || next < (WORLD_MIN_Y - 16) as f32 {
                if let Some(item) = ItemId::for_block(falling.block.base()) {
                    landings.push(Landing::Dropped(falling.position, ItemStack::new(item, 1)));
                }
                return false;
            }
            true
        });
        landings
    }
}

/// Блок встаёт в клетку `cell`, если её можно занять; иначе рассыпается своим предметом.
fn land(world: &mut World, block: BlockId, cell: IVec3) -> Option<Landing> {
    if world.block(cell).is_replaceable() {
        world.set_block(cell, block);
        return Some(Landing::Placed(cell, block));
    }
    let center = cell.as_vec3() + Vec3::splat(0.5);
    ItemId::for_block(block.base()).map(|item| Landing::Dropped(center, ItemStack::new(item, 1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fall_all(falling: &mut Falling, world: &mut World) -> Vec<Landing> {
        let mut landings = Vec::new();
        for _ in 0..200 {
            landings.extend(falling.update(world, 0.05, |_| true));
        }
        landings
    }

    #[test]
    fn sand_without_support_falls_and_lands_on_ground() {
        let mut world = World::default();
        world.set_block(IVec3::new(0, 0, 0), BlockId::STONE);
        world.set_block(IVec3::new(0, 10, 0), BlockId::SAND);
        world.set_block(IVec3::new(0, 3, 0), BlockId::WATER);
        world.set_block(IVec3::new(0, 1, 0), BlockId::TALL_GRASS);
        let mut falling = Falling::default();
        falling.check(&mut world, [IVec3::new(0, 9, 0)], |_| true);
        assert_eq!(world.block(IVec3::new(0, 10, 0)), BlockId::AIR);
        assert_eq!(falling.list.len(), 1);
        let landings = fall_all(&mut falling, &mut world);
        // Сквозь воду и траву — на камень.
        assert_eq!(
            landings,
            [Landing::Placed(IVec3::new(0, 1, 0), BlockId::SAND)]
        );
        assert_eq!(world.block(IVec3::new(0, 1, 0)), BlockId::SAND);
        assert!(falling.list.is_empty());
    }

    #[test]
    fn supported_sand_stays_and_torch_breaks_falling_sand() {
        let mut world = World::default();
        world.set_block(IVec3::new(0, 0, 0), BlockId::STONE);
        world.set_block(IVec3::new(0, 1, 0), BlockId::TORCH);
        // На факеле песок держится.
        world.set_block(IVec3::new(0, 2, 0), BlockId::SAND);
        let mut falling = Falling::default();
        falling.check(&mut world, [IVec3::new(0, 2, 0)], |_| true);
        assert!(falling.list.is_empty());
        // Упавший сверху на факел — рассыпается предметом.
        world.set_block(IVec3::new(0, 2, 0), BlockId::AIR);
        world.set_block(IVec3::new(0, 6, 0), BlockId::GRAVEL);
        falling.check(&mut world, [IVec3::new(0, 6, 0)], |_| true);
        let landings = fall_all(&mut falling, &mut world);
        assert!(matches!(
            landings[..],
            [Landing::Dropped(_, ItemStack { item: ItemId::GRAVEL, count: 1, .. })]
        ));
        assert_eq!(world.block(IVec3::new(0, 1, 0)), BlockId::TORCH);
    }

    #[test]
    fn unloaded_column_holds_blocks() {
        let mut world = World::default();
        world.set_block(IVec3::new(0, 5, 0), BlockId::SAND);
        let mut falling = Falling::default();
        falling.check(&mut world, [IVec3::new(0, 5, 0)], |_| false);
        assert!(falling.list.is_empty());
        assert_eq!(world.block(IVec3::new(0, 5, 0)), BlockId::SAND);
    }
}
