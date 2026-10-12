//! Выпавшие предметы: лежат в мире, падают, притягиваются к игроку и подбираются.

use glam::{IVec3, Vec3};

use super::liquids::{CURRENT_SPEED, current};
use crate::{items::ItemStack, world::World};

const GRAVITY: f32 = 20.0;
const HALF_SIZE: f32 = 0.125;
/// Сколько секунд предмет нельзя подобрать после появления (иначе выброшенный тут же вернётся).
const PICKUP_DELAY: f32 = 1.0;
/// Радиус, в котором предмет тянется к игроку, и радиус подбора.
const MAGNET_RADIUS: f32 = 2.0;
const PICKUP_RADIUS: f32 = 0.9;
/// Предмет исчезает, если его долго не подбирают.
const LIFETIME: f32 = 300.0;

#[derive(Clone, Debug)]
pub struct ItemEntity {
    /// Номер для клиентов сервера.
    pub id: u32,
    pub position: Vec3,
    pub velocity: Vec3,
    pub stack: ItemStack,
    pub age: f32,
}

#[derive(Default)]
pub struct Entities {
    pub items: Vec<ItemEntity>,
    last_id: u32,
}

impl Entities {
    pub fn spawn_item(&mut self, position: Vec3, stack: ItemStack, velocity: Vec3) {
        self.last_id = self.last_id.wrapping_add(1).max(1);
        self.items.push(ItemEntity {
            id: self.last_id,
            position,
            velocity,
            stack,
            age: 0.0,
        });
    }

    /// Физика предметов. `collectors` — точки, к которым они тянутся (середина тела каждого
    /// игрока); `None` — подбор отключён (смерть, творческий режим не мешает).
    /// Возвращает пары «индекс предмета, индекс игрока», которые можно подобрать в этом кадре.
    pub fn update(
        &mut self,
        world: &World,
        dt: f32,
        collectors: &[Option<Vec3>],
    ) -> Vec<(usize, usize)> {
        let mut reachable = Vec::new();
        for (index, item) in self.items.iter_mut().enumerate() {
            item.age += dt;

            let attracted = collectors
                .iter()
                .enumerate()
                .filter_map(|(player, target)| Some((player, (*target)?)))
                .filter(|(_, target)| {
                    item.age >= PICKUP_DELAY && item.position.distance(*target) < MAGNET_RADIUS
                })
                .min_by(|a, b| {
                    a.1.distance(item.position)
                        .total_cmp(&b.1.distance(item.position))
                });
            if let Some((player, target)) = attracted {
                let pull = (target - item.position).normalize_or_zero() * 8.0;
                item.velocity = item.velocity.lerp(pull, (dt * 10.0).min(1.0));
                if item.position.distance(target) < PICKUP_RADIUS {
                    reachable.push((index, player));
                }
            } else {
                item.velocity.y -= GRAVITY * dt;
                // Течение уносит предмет.
                let flow = current(world, item.position.floor().as_ivec3());
                if flow != Vec3::ZERO {
                    let pull = (dt * 4.0).min(1.0);
                    item.velocity.x += (flow.x * CURRENT_SPEED - item.velocity.x) * pull;
                    item.velocity.z += (flow.z * CURRENT_SPEED - item.velocity.z) * pull;
                }
                // Трение о землю гасит скольжение.
                if is_solid_at(world, item.position - Vec3::Y * (HALF_SIZE + 0.01)) {
                    item.velocity.x *= (1.0 - dt * 6.0).max(0.0);
                    item.velocity.z *= (1.0 - dt * 6.0).max(0.0);
                }
            }
            move_with_collisions(world, item, dt);
        }
        self.items.retain(|item| item.age < LIFETIME);
        reachable
    }
}

fn is_solid_at(world: &World, point: Vec3) -> bool {
    world.block(point.floor().as_ivec3()).is_solid()
}

/// Предмет — маленький куб: по каждой оси шаг отменяется, если упирается в твёрдый блок.
fn move_with_collisions(world: &World, item: &mut ItemEntity, dt: f32) {
    for axis in [1, 0, 2] {
        let delta = item.velocity[axis] * dt;
        if delta == 0.0 {
            continue;
        }
        let mut next = item.position;
        next[axis] += delta;
        let mut probe = next;
        probe[axis] += HALF_SIZE * delta.signum();
        if is_solid_at(world, probe) {
            // Прижаться к грани блока.
            let cell: IVec3 = probe.floor().as_ivec3();
            item.position[axis] = if delta > 0.0 {
                cell[axis] as f32 - HALF_SIZE - 0.001
            } else {
                cell[axis] as f32 + 1.0 + HALF_SIZE + 0.001
            };
            item.velocity[axis] = 0.0;
        } else {
            item.position = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{items::ItemId, world::block::BlockId};

    fn floor_world() -> World {
        let mut world = World::default();
        for z in -4..4 {
            for x in -4..4 {
                world.set_block(IVec3::new(x, 10, z), BlockId::STONE);
            }
        }
        world
    }

    fn simulate(
        entities: &mut Entities,
        world: &World,
        seconds: f32,
        collector: Option<Vec3>,
    ) -> Vec<(usize, usize)> {
        let mut reachable = Vec::new();
        for _ in 0..(seconds * 60.0) as usize {
            reachable = entities.update(world, 1.0 / 60.0, &[None, collector]);
        }
        reachable
    }

    #[test]
    fn items_fall_and_rest_on_ground() {
        let world = floor_world();
        let mut entities = Entities::default();
        entities.spawn_item(
            Vec3::new(0.5, 15.0, 0.5),
            ItemStack::new(ItemId::DIRT, 1),
            Vec3::ZERO,
        );
        simulate(&mut entities, &world, 3.0, None);
        let y = entities.items[0].position.y;
        assert!((y - (11.0 + HALF_SIZE)).abs() < 0.01, "{y}");
    }

    #[test]
    fn items_fly_to_nearby_player_after_delay() {
        let world = floor_world();
        let mut entities = Entities::default();
        entities.spawn_item(
            Vec3::new(0.5, 11.2, 0.5),
            ItemStack::new(ItemId::DIRT, 1),
            Vec3::ZERO,
        );
        let player = Vec3::new(1.8, 11.9, 0.5);

        assert!(simulate(&mut entities, &world, 0.5, Some(player)).is_empty());
        assert_eq!(
            simulate(&mut entities, &world, 1.5, Some(player)),
            vec![(0, 1)]
        );
    }
}
