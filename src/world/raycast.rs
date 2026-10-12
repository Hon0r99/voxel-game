use glam::{IVec3, Vec3};

use super::{World, block::BlockShape, shape};

pub struct RayHit {
    /// Блок, в который попал луч.
    pub block: IVec3,
    /// Нормаль грани, через которую луч вошёл в блок. Нулевая, если луч начался внутри блока.
    pub normal: IVec3,
}

/// Первый блок, на который можно навести прицел, вдоль луча (обход сетки по Amanatides–Woo).
/// `direction` должен быть нормализован, тогда `max_distance` измеряется в блоках.
pub fn raycast(world: &World, origin: Vec3, direction: Vec3, max_distance: f32) -> Option<RayHit> {
    raycast_through(world, origin, direction, max_distance, false)
}

/// Как `raycast`, но с `sources` луч останавливается и на источнике жидкости (пустое ведро).
pub fn raycast_through(
    world: &World,
    origin: Vec3,
    direction: Vec3,
    max_distance: f32,
    sources: bool,
) -> Option<RayHit> {
    let mut cell = origin.floor().as_ivec3();
    let mut normal = IVec3::ZERO;

    let step = IVec3::new(
        direction.x.signum() as i32 * (direction.x != 0.0) as i32,
        direction.y.signum() as i32 * (direction.y != 0.0) as i32,
        direction.z.signum() as i32 * (direction.z != 0.0) as i32,
    );
    // Расстояние вдоль луча между соседними границами блоков по каждой оси.
    let t_delta = direction.abs().recip();
    // Расстояние до первой границы по каждой оси.
    let mut t_max = Vec3::ZERO;
    for axis in 0..3 {
        t_max[axis] = match step[axis] {
            1 => (cell[axis] as f32 + 1.0 - origin[axis]) * t_delta[axis],
            -1 => (origin[axis] - cell[axis] as f32) * t_delta[axis],
            _ => f32::INFINITY,
        };
    }

    loop {
        let block = world.block(cell);
        if sources && block.is_liquid_source() {
            return Some(RayHit {
                block: cell,
                normal,
            });
        }
        let def = block.def();
        if def.targetable {
            if def.shape == BlockShape::Cube {
                return Some(RayHit {
                    block: cell,
                    normal,
                });
            }
            // Блок неполной формы: попадание — только в его части (иначе луч идёт дальше).
            let hit = shape::target_boxes(world, cell)
                .iter()
                .filter_map(|cuboid| {
                    let (min, max) = cuboid.world(cell);
                    ray_box_face(origin, direction, min, max)
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((distance, face_normal)) = hit
                && distance <= max_distance
            {
                return Some(RayHit {
                    block: cell,
                    normal: face_normal,
                });
            }
        }

        let axis = t_max.min_position();
        if t_max[axis] > max_distance {
            return None;
        }

        cell[axis] += step[axis];
        t_max[axis] += t_delta[axis];
        normal = IVec3::ZERO;
        normal[axis] = -step[axis];
    }
}

/// Пересечение луча с AABB: расстояние до входа и нормаль грани входа
/// (нулевая, если луч начинается внутри).
fn ray_box_face(origin: Vec3, direction: Vec3, min: Vec3, max: Vec3) -> Option<(f32, IVec3)> {
    let inverse = direction.recip();
    let t1 = (min - origin) * inverse;
    let t2 = (max - origin) * inverse;
    let entry = t1.min(t2);
    let near = entry.max_element();
    let far = t1.max(t2).min_element();
    if far < near.max(0.0) {
        return None;
    }
    if near < 0.0 {
        return Some((0.0, IVec3::ZERO));
    }
    let axis = entry.max_position();
    let mut normal = IVec3::ZERO;
    normal[axis] = if direction[axis] > 0.0 { -1 } else { 1 };
    Some((near, normal))
}

/// Пересечение луча с AABB (метод плит): расстояние до входа.
pub fn ray_box(origin: Vec3, direction: Vec3, min: Vec3, max: Vec3) -> Option<f32> {
    let inverse = direction.recip();
    let t1 = (min - origin) * inverse;
    let t2 = (max - origin) * inverse;
    let near = t1.min(t2).max_element();
    let far = t1.max(t2).min_element();
    (far >= near.max(0.0)).then_some(near.max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::block::BlockId;

    #[test]
    fn hits_block_and_reports_entry_face() {
        let mut world = World::default();
        world.set_block(IVec3::new(5, 0, 0), BlockId::STONE);

        let hit = raycast(&world, Vec3::new(0.5, 0.5, 0.5), Vec3::X, 10.0).unwrap();
        assert_eq!(hit.block, IVec3::new(5, 0, 0));
        assert_eq!(hit.normal, IVec3::NEG_X);
    }

    #[test]
    fn hits_block_in_negative_coordinates_from_above() {
        let mut world = World::default();
        world.set_block(IVec3::new(-3, 2, -7), BlockId::DIRT);

        let hit = raycast(&world, Vec3::new(-2.5, 7.0, -6.5), Vec3::NEG_Y, 10.0).unwrap();
        assert_eq!(hit.block, IVec3::new(-3, 2, -7));
        assert_eq!(hit.normal, IVec3::Y);
    }

    #[test]
    fn diagonal_ray_finds_block() {
        let mut world = World::default();
        world.set_block(IVec3::new(3, 3, 0), BlockId::STONE);

        let direction = Vec3::new(1.0, 1.0, 0.0).normalize();
        let hit = raycast(&world, Vec3::new(0.5, 0.4, 0.5), direction, 10.0).unwrap();
        assert_eq!(hit.block, IVec3::new(3, 3, 0));
    }

    #[test]
    fn passes_through_water() {
        let mut world = World::default();
        world.set_block(IVec3::new(2, 0, 0), BlockId::WATER);
        world.set_block(IVec3::new(4, 0, 0), BlockId::SAND);

        let hit = raycast(&world, Vec3::new(0.5, 0.5, 0.5), Vec3::X, 10.0).unwrap();
        assert_eq!(hit.block, IVec3::new(4, 0, 0));
    }

    #[test]
    fn respects_max_distance() {
        let mut world = World::default();
        world.set_block(IVec3::new(8, 0, 0), BlockId::STONE);
        assert!(raycast(&world, Vec3::new(0.5, 0.5, 0.5), Vec3::X, 5.0).is_none());
    }
}
