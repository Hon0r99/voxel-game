//! Геометрия блоков неполной формы: полублоки и тонкие брусья (стволы, ветви).
//! Форма — набор параллелепипедов в 1/16 блока; по ним строятся меш, коллизии и попадание
//! прицела. Брус соединяется отростками с соседней древесиной, как забор.

use glam::{IVec3, Vec3};

use super::{
    World,
    block::{BlockId, BlockShape, Face},
};

/// Доли блока в координатах форм.
pub const SUB: u8 = 16;

/// Параллелепипед внутри блока, `[min, max)` в 1/16.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cuboid {
    pub min: [u8; 3],
    pub max: [u8; 3],
}

impl Cuboid {
    pub const FULL: Cuboid = Cuboid {
        min: [0; 3],
        max: [SUB; 3],
    };

    /// В мировых координатах для блока `cell`.
    pub fn world(self, cell: IVec3) -> (Vec3, Vec3) {
        let scale = 1.0 / SUB as f32;
        let base = cell.as_vec3();
        (
            base + Vec3::from_array(self.min.map(|c| c as f32)) * scale,
            base + Vec3::from_array(self.max.map(|c| c as f32)) * scale,
        )
    }
}

/// До семи параллелепипедов (центр бруса и шесть отростков) без выделения памяти.
#[derive(Clone, Copy, Debug)]
pub struct Cuboids {
    items: [Cuboid; 7],
    len: usize,
}

impl Cuboids {
    fn new() -> Self {
        Self {
            items: [Cuboid::FULL; 7],
            len: 0,
        }
    }

    fn push(&mut self, cuboid: Cuboid) {
        self.items[self.len] = cuboid;
        self.len += 1;
    }

    pub fn iter(&self) -> impl Iterator<Item = Cuboid> + '_ {
        self.items[..self.len].iter().copied()
    }
}

/// Части формы блока. `connections` — битовая маска сторон (`Face::index`), к которым
/// брус тянет отростки; для других форм не важна.
pub fn cuboids(shape: BlockShape, connections: u8) -> Cuboids {
    let mut parts = Cuboids::new();
    match shape {
        BlockShape::Cube => parts.push(Cuboid::FULL),
        BlockShape::Cross => {}
        BlockShape::Slab => parts.push(Cuboid {
            min: [0; 3],
            max: [SUB, SUB / 2, SUB],
        }),
        BlockShape::Post { radius } => {
            let (low, high) = (SUB / 2 - radius, SUB / 2 + radius);
            let center = Cuboid {
                min: [low; 3],
                max: [high; 3],
            };
            parts.push(center);
            for face in Face::ALL {
                if connections & (1 << face.index()) == 0 {
                    continue;
                }
                let axis = face.axis();
                let mut arm = center;
                if face.normal()[axis] > 0 {
                    arm.min[axis] = high;
                    arm.max[axis] = SUB;
                } else {
                    arm.min[axis] = 0;
                    arm.max[axis] = low;
                }
                parts.push(arm);
            }
        }
    }
    parts
}

/// Соединяется ли брус с соседом: древесина — всегда, твёрдая опора снизу — корнем в неё.
fn connects_to(neighbor: BlockId, face: Face) -> bool {
    let def = neighbor.def();
    def.wood || (face == Face::NegY && neighbor.is_opaque())
}

/// Маска отростков бруса в `cell` по соседям (для других форм — 0).
pub fn connections(block: BlockId, cell: IVec3, get: impl Fn(IVec3) -> BlockId) -> u8 {
    if !matches!(block.def().shape, BlockShape::Post { .. }) {
        return 0;
    }
    Face::ALL
        .into_iter()
        .filter(|face| connects_to(get(cell + IVec3::from(face.normal())), *face))
        .fold(0, |mask, face| mask | 1 << face.index())
}

/// Полностью ли блок закрывает свою сторону `face` (сосед за ней её грань не рисует).
pub fn covers(block: BlockId, face: Face) -> bool {
    let def = block.def();
    match def.shape {
        BlockShape::Cube => def.opaque,
        BlockShape::Slab => face == Face::NegY,
        BlockShape::Cross | BlockShape::Post { .. } => false,
    }
}

/// Твёрдые параллелепипеды блока в мире — для коллизий.
pub fn solid_boxes(world: &World, cell: IVec3) -> impl Iterator<Item = (Vec3, Vec3)> {
    let block = world.block(cell);
    let def = block.def();
    let parts = if def.solid {
        cuboids(def.shape, connections(block, cell, |p| world.block(p)))
    } else {
        Cuboids::new()
    };
    parts
        .items
        .into_iter()
        .take(parts.len)
        .map(move |cuboid| cuboid.world(cell))
}

/// Части блока, в которые может попасть прицел (растение — коробка вокруг стеблей).
pub fn target_boxes(world: &World, cell: IVec3) -> Cuboids {
    let block = world.block(cell);
    let def = block.def();
    match def.shape {
        BlockShape::Cross => {
            // На полублоке растение стоит ниже на его половину (как в меше).
            let on_slab = world.block(cell - IVec3::Y).def().shape == BlockShape::Slab;
            let mut parts = Cuboids::new();
            parts.push(if on_slab {
                Cuboid {
                    min: [2, 0, 2],
                    max: [14, 5, 14],
                }
            } else {
                Cuboid {
                    min: [2, 0, 2],
                    max: [14, 13, 14],
                }
            });
            parts
        }
        shape => cuboids(shape, connections(block, cell, |p| world.block(p))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_grows_arms_toward_connections() {
        let up_and_east = 1 << Face::PosY.index() | 1 << Face::PosX.index();
        let parts: Vec<_> = cuboids(BlockShape::Post { radius: 4 }, up_and_east)
            .iter()
            .collect();
        assert_eq!(parts.len(), 3);
        assert!(parts.contains(&Cuboid {
            min: [12, 4, 4],
            max: [16, 12, 12]
        }));
        assert!(parts.contains(&Cuboid {
            min: [4, 12, 4],
            max: [12, 16, 12]
        }));
    }
}
