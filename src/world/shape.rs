//! Геометрия блоков неполной формы: полублоки, ступеньки, брусья (стволы, ветви), кровати,
//! заборы, лестницы и двери. Форма — набор параллелепипедов в 1/16 блока; по ним строятся
//! меш, коллизии и попадание прицела. Брус соединяется отростками с соседней древесиной,
//! забор — перекладинами с соседними заборами и стенами.

use glam::{IVec3, Vec3};

use super::{
    World,
    block::{BlockId, BlockShape, Face, Facing},
};

/// Доли блока в координатах форм.
pub const SUB: u8 = 16;

/// Брёвна костра колодцем: два вдоль X снизу, два вдоль Z на них, зола в середине.
const CAMPFIRE_LOGS: [Cuboid; 5] = [
    Cuboid {
        min: [1, 0, 2],
        max: [15, 4, 6],
    },
    Cuboid {
        min: [1, 0, 10],
        max: [15, 4, 14],
    },
    Cuboid {
        min: [2, 3, 1],
        max: [6, 7, 15],
    },
    Cuboid {
        min: [10, 3, 1],
        max: [14, 7, 15],
    },
    Cuboid {
        min: [6, 0, 6],
        max: [10, 1, 10],
    },
];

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

/// До девяти параллелепипедов (столб забора и по две перекладины на четыре стороны)
/// без выделения памяти.
#[derive(Clone, Copy, Debug)]
pub struct Cuboids {
    items: [Cuboid; 9],
    len: usize,
}

impl Cuboids {
    fn new() -> Self {
        Self {
            items: [Cuboid::FULL; 9],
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
/// У забора — не 0 у сторон с перекладинами.
pub type Arms = [u8; 6];

/// Части формы блока: у бруса — центр, затем отростки в порядке `Face::ALL`; у забора —
/// столб, затем по две перекладины (нижняя, верхняя) на сторону в том же порядке.
/// `arms` для других форм не важны.
pub fn cuboids(shape: BlockShape, arms: Arms) -> Cuboids {
    let mut parts = Cuboids::new();
    match shape {
        BlockShape::Cube => parts.push(Cuboid::FULL),
        BlockShape::Cross | BlockShape::Tufts => {}
        BlockShape::Parts(list) | BlockShape::Fixture(list) => {
            for &cuboid in list {
                parts.push(cuboid);
            }
        }
        BlockShape::Trapdoor { facing, open } => parts.push(if open {
            plate(facing.opposite(), TRAPDOOR_THICKNESS)
        } else {
            Cuboid {
                min: [0; 3],
                max: [SUB, TRAPDOOR_THICKNESS, SUB],
            }
        }),
        BlockShape::Campfire { .. } => {
            for cuboid in CAMPFIRE_LOGS {
                parts.push(cuboid);
            }
        }
        BlockShape::Layer { height } => parts.push(Cuboid {
            min: [0; 3],
            max: [SUB, height, SUB],
        }),
        BlockShape::Slab => parts.push(Cuboid {
            min: [0; 3],
            max: [SUB, SUB / 2, SUB],
        }),
        BlockShape::Stairs { facing } => {
            // Нижняя половина, на ней ступень у стороны `facing`.
            parts.push(Cuboid {
                min: [0; 3],
                max: [SUB, SUB / 2, SUB],
            });
            let mut step = plate(facing, SUB / 2);
            step.min[1] = SUB / 2;
            parts.push(step);
        }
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
        BlockShape::Fence => {
            let (low, high) = (SUB / 2 - FENCE_POST, SUB / 2 + FENCE_POST);
            parts.push(Cuboid {
                min: [low, 0, low],
                max: [high, SUB, high],
            });
            for face in Face::ALL {
                if arms[face.index()] == 0 {
                    continue;
                }
                let axis = face.axis();
                let across = 2 - axis;
                let (start, end) = if face.normal()[axis] > 0 {
                    (high, SUB)
                } else {
                    (0, low)
                };
                for (bottom, top) in FENCE_RAILS {
                    let mut rail = Cuboid {
                        min: [0, bottom, 0],
                        max: [0, top, 0],
                    };
                    (rail.min[axis], rail.max[axis]) = (start, end);
                    (rail.min[across], rail.max[across]) = (SUB / 2 - 1, SUB / 2 + 1);
                    parts.push(rail);
                }
            }
        }
        BlockShape::Ladder { facing } => {
            // Пластина вплотную к стене за лестницей.
            parts.push(plate(facing.opposite(), LADDER_THICKNESS));
        }
        BlockShape::Door { facing, open, .. } => {
            // Закрытая — у края клетки со стороны игрока, открытая — у петель слева.
            let edge = if open {
                facing.left()
            } else {
                facing.opposite()
            };
            parts.push(plate(edge, DOOR_THICKNESS));
        }
    }
    parts
}

/// Пластина во всю клетку толщиной `thickness` у её стороны `edge`.
fn plate(edge: Facing, thickness: u8) -> Cuboid {
    let face = edge.face();
    let axis = face.axis();
    let mut cuboid = Cuboid::FULL;
    if face.normal()[axis] > 0 {
        cuboid.min[axis] = SUB - thickness;
    } else {
        cuboid.max[axis] = thickness;
    }
    cuboid
}

/// Толщина люка в 1/16.
const TRAPDOOR_THICKNESS: u8 = 3;

/// Полутолщина столба забора и высоты его перекладин в 1/16.
const FENCE_POST: u8 = 2;
const FENCE_RAILS: [(u8, u8); 2] = [(6, 9), (12, 15)];
/// Высота коллизии забора в 1/16: полтора блока — не перепрыгнуть.
pub const FENCE_COLLISION_HEIGHT: u8 = 24;
const LADDER_THICKNESS: u8 = 1;
/// Толщина лестницы для прицела — потолще, чтобы легко попадать.
const LADDER_TARGET_THICKNESS: u8 = 3;
const DOOR_THICKNESS: u8 = 3;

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

/// Забор тянет перекладину к забору и к непрозрачному кубу (стене).
fn fence_connects(neighbor: BlockId) -> bool {
    let def = neighbor.def();
    def.shape == BlockShape::Fence || (def.shape == BlockShape::Cube && def.opaque)
}

/// Отростки бруса или перекладины забора в `cell` по соседям (для других форм — нет).
pub fn connections(block: BlockId, cell: IVec3, get: impl Fn(IVec3) -> BlockId) -> Arms {
    match block.def().shape {
        BlockShape::Post { radius } => {
            Face::ALL.map(|face| arm_toward(radius, get(cell + IVec3::from(face.normal())), face))
        }
        BlockShape::Fence => Face::ALL.map(|face| {
            let horizontal = face.axis() != 1;
            (horizontal && fence_connects(get(cell + IVec3::from(face.normal())))) as u8
        }),
        _ => [0; 6],
    }
}

/// Полностью ли блок закрывает свою сторону `face` (сосед за ней её грань не рисует).
pub fn covers(block: BlockId, face: Face) -> bool {
    let def = block.def();
    match def.shape {
        BlockShape::Cube => def.opaque,
        BlockShape::Slab | BlockShape::Layer { .. } => face == Face::NegY,
        BlockShape::Stairs { facing } => face == Face::NegY || face == facing.face(),
        BlockShape::Cross
        | BlockShape::Tufts
        | BlockShape::Parts(_)
        | BlockShape::Fixture(_)
        | BlockShape::Trapdoor { .. }
        | BlockShape::Campfire { .. }
        | BlockShape::Post { .. }
        | BlockShape::Bed { .. }
        | BlockShape::Fence
        | BlockShape::Ladder { .. }
        | BlockShape::Door { .. } => false,
    }
}

/// Твёрдые параллелепипеды блока в мире — для коллизий. Забор выше своей клетки
/// (`FENCE_COLLISION_HEIGHT`): коллизии смотрят и клетку под телом.
pub fn solid_boxes(world: &World, cell: IVec3) -> impl Iterator<Item = (Vec3, Vec3)> {
    let block = world.block(cell);
    let def = block.def();
    let mut parts = if def.solid {
        cuboids(def.shape, connections(block, cell, |p| world.block(p)))
    } else {
        Cuboids::new()
    };
    if def.shape == BlockShape::Fence {
        for part in &mut parts.items[..parts.len] {
            (part.min[1], part.max[1]) = (0, FENCE_COLLISION_HEIGHT);
        }
    }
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
        BlockShape::Ladder { facing } => {
            let mut parts = Cuboids::new();
            parts.push(plate(facing.opposite(), LADDER_TARGET_THICKNESS));
            parts
        }
        // Пучки низкой травы — коробка пониже (на полублоке — ещё ниже, как в меше).
        BlockShape::Tufts => {
            let on_slab = world.block(cell - IVec3::Y).def().shape == BlockShape::Slab;
            let mut parts = Cuboids::new();
            parts.push(Cuboid {
                min: [1, 0, 1],
                max: [15, if on_slab { 5 } else { 9 }, 15],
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

    #[test]
    fn fence_rails_reach_fences_and_walls_and_block_jumping() {
        let mut world = World::default();
        let cell = IVec3::new(0, 70, 0);
        world.set_block(cell, BlockId::FENCE);
        world.set_block(cell + IVec3::X, BlockId::FENCE);
        world.set_block(cell - IVec3::Z, BlockId::STONE);
        world.set_block(cell + IVec3::Z, BlockId::GLASS);
        let arms = connections(BlockId::FENCE, cell, |p| world.block(p));
        assert_eq!(arms[Face::PosX.index()], 1);
        assert_eq!(arms[Face::NegZ.index()], 1);
        assert_eq!(arms[Face::PosZ.index()], 0, "к стеклу перекладины нет");
        assert_eq!(arms[Face::NegX.index()], 0);
        assert_eq!(arms[Face::PosY.index()], 0);
        // Столб и по две перекладины на сторону.
        assert_eq!(cuboids(BlockShape::Fence, arms).iter().count(), 5);
        let top = solid_boxes(&world, cell)
            .map(|(_, max)| max.y)
            .fold(f32::MIN, f32::max);
        assert_eq!(top, cell.y as f32 + 1.5);
    }

    #[test]
    fn stairs_step_sits_on_facing_side_and_covers_back_and_bottom() {
        let shape = BlockShape::Stairs {
            facing: Facing::East,
        };
        let parts: Vec<_> = cuboids(shape, [0; 6]).iter().collect();
        assert_eq!(
            parts,
            [
                Cuboid {
                    min: [0, 0, 0],
                    max: [SUB, SUB / 2, SUB]
                },
                Cuboid {
                    min: [SUB / 2, SUB / 2, 0],
                    max: [SUB, SUB, SUB]
                },
            ]
        );
        let stairs = BlockId::COBBLESTONE
            .building_forms()
            .unwrap()
            .stairs
            .with(Facing::East);
        assert_eq!(stairs.def().shape, shape);
        for face in Face::ALL {
            assert_eq!(
                covers(stairs, face),
                matches!(face, Face::NegY | Face::PosX),
                "{face:?}"
            );
        }
    }

    #[test]
    fn ladder_and_door_plates_sit_at_their_edges() {
        let ladder = cuboids(
            BlockShape::Ladder {
                facing: Facing::North,
            },
            [0; 6],
        )
        .iter()
        .next()
        .unwrap();
        // Лицом на север — стена с юга (+Z).
        assert_eq!(
            (ladder.min[2], ladder.max[2]),
            (SUB - LADDER_THICKNESS, SUB)
        );
        let door = |open| {
            cuboids(
                BlockShape::Door {
                    upper: false,
                    facing: Facing::North,
                    open,
                },
                [0; 6],
            )
            .iter()
            .next()
            .unwrap()
        };
        // Игрок смотрел на север: закрытая — у южного края, открытая — у западного.
        assert_eq!(
            (door(false).min[2], door(false).max[2]),
            (SUB - DOOR_THICKNESS, SUB)
        );
        assert_eq!((door(true).min[0], door(true).max[0]), (0, DOOR_THICKNESS));
        assert_eq!(door(true).max[2], SUB);
    }
}
