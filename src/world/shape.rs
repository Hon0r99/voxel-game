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

/// Отростки бруса по сторонам (`Face::index`): полутолщина в 1/16, 0 — нет отростка.
pub type Arms = [u8; 6];

/// Части формы блока: у бруса — центр, затем отростки в порядке `Face::ALL`.
/// `arms` для других форм не важны.
pub fn cuboids(shape: BlockShape, arms: Arms) -> Cuboids {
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
                let thickness = arms[face.index()];
                if thickness == 0 {
                    continue;
                }
                let axis = face.axis();
                // Отросток тоньше центра, если сосед тоньше: ствол сужается в ветвь у своей
                // поверхности, без ступеньки на границе клеток.
                let mut arm = Cuboid {
                    min: [SUB / 2 - thickness; 3],
                    max: [SUB / 2 + thickness; 3],
                };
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
        BlockShape::Bed { head, facing } => {
            parts.push(Cuboid {
                min: [0, BED_LEG, 0],
                max: [SUB, BED_HEIGHT, SUB],
            });
            // Ножки — по углам у внешнего торца половины.
            let outer = if head { facing } else { facing.opposite() }.face();
            let along = outer.axis();
            let across = 2 - along;
            let end = if outer.normal()[along] > 0 {
                SUB - BED_LEG..SUB
            } else {
                0..BED_LEG
            };
            for side in [0..BED_LEG, SUB - BED_LEG..SUB] {
                let mut leg = Cuboid {
                    min: [0; 3],
                    max: [BED_LEG; 3],
                };
                (leg.min[along], leg.max[along]) = (end.start, end.end);
                (leg.min[across], leg.max[across]) = (side.start, side.end);
                parts.push(leg);
            }
        }
    }
    parts
}

/// Высота кровати и её ножек в 1/16.
pub const BED_HEIGHT: u8 = 9;
const BED_LEG: u8 = 3;

/// Толщина отростка к соседу: к брусу — по более тонкому из двух, к бревну и к твёрдой
/// опоре снизу (корень в землю) — своя; к остальному отростка нет.
fn arm_toward(radius: u8, neighbor: BlockId, face: Face) -> u8 {
    let def = neighbor.def();
    match def.shape {
        BlockShape::Post { radius: other } => radius.min(other),
        _ if def.wood => radius,
        _ if face == Face::NegY && neighbor.is_opaque() => radius,
        _ => 0,
    }
}

/// Отростки бруса в `cell` по соседям (для других форм — нет).
pub fn connections(block: BlockId, cell: IVec3, get: impl Fn(IVec3) -> BlockId) -> Arms {
    let BlockShape::Post { radius } = block.def().shape else {
        return [0; 6];
    };
    Face::ALL.map(|face| arm_toward(radius, get(cell + IVec3::from(face.normal())), face))
}

/// Полностью ли блок закрывает свою сторону `face` (сосед за ней её грань не рисует).
pub fn covers(block: BlockId, face: Face) -> bool {
    let def = block.def();
    match def.shape {
        BlockShape::Cube => def.opaque,
        BlockShape::Slab => face == Face::NegY,
        BlockShape::Cross | BlockShape::Post { .. } | BlockShape::Bed { .. } => false,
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
        let mut arms = [0; 6];
        arms[Face::PosY.index()] = 4;
        arms[Face::PosX.index()] = 2;
        let parts: Vec<_> = cuboids(BlockShape::Post { radius: 4 }, arms)
            .iter()
            .collect();
        assert_eq!(parts.len(), 3);
        // К тонкой ветви — тонкий отросток.
        assert!(parts.contains(&Cuboid {
            min: [12, 6, 6],
            max: [16, 10, 10]
        }));
        assert!(parts.contains(&Cuboid {
            min: [4, 12, 4],
            max: [12, 16, 12]
        }));
    }
}
