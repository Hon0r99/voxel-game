//! Следы прошлого в клетках без построек: остывшее кострище с бочкой, обломок стены с
//! проломом, заросшая тропа к постройке соседней клетки. Мелочи, по которым видно, что
//! здесь кто-то был, и которые подсказывают, куда идти. Чистые функции seed и клетки;
//! раскладка — по хешу (`trace_layout`), рельеф и соседи — в `trace_in_cell`.
//! Устройство — docs/structures.md.

use glam::{IVec2, IVec3};

use super::{
    TerrainGenerator,
    structures::{BlockAccess, CLEARANCE, STRUCTURE_CELL},
};
use crate::world::{
    block::BlockId,
    noise::{derive_seed, hash2},
};

/// Доля клеток без построек, где остался след.
const TRACE_CHANCE: f32 = 0.5;
/// Вокруг кострища и вдоль стены не растут деревья.
const CAMP_CLEAR: i32 = 3;
const WALL_CLEAR: i32 = 1;
/// Длина обломка стены.
const WALL_LENGTH: (i32, i32) = (5, 9);
/// Заросшая тропа — не длиннее, ведёт к постройке не дальше соседних клеток.
const PATH_LENGTH: i32 = 48;
/// Доля клеток тропы с камнем и с гравием — остальное заросло.
const PATH_STONES: u64 = 35;
const PATH_GRAVEL: u64 = 10;
/// Земля следа ищется от стольких блоков над высотой рельефа до стольких под ней.
const GROUND_ABOVE: i32 = 24;
const GROUND_BELOW: i32 = 6;

/// Вид следа по хешу клетки: где и как лежит, без рельефа.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TraceLayout {
    Camp {
        center: IVec2,
    },
    Wall {
        start: IVec2,
        step: IVec2,
        length: i32,
    },
    Path {
        from: IVec2,
    },
}

/// След с учётом рельефа и соседей.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Trace {
    /// Остывший костёр, два пня-сиденья и бочка.
    Camp { center: IVec2 },
    /// Обломок стены; клетка `gap` выбита.
    Wall {
        start: IVec2,
        step: IVec2,
        length: i32,
        gap: i32,
    },
    /// Заросшая тропа от `from` к постройке соседней клетки (до `to`).
    Path { from: IVec2, to: IVec2 },
}

impl TraceLayout {
    /// Прямоугольник `[min, max)` (x, z), который может задеть след.
    fn bounds(&self, cell: IVec2) -> (IVec2, IVec2) {
        match *self {
            TraceLayout::Camp { center } => (
                center - IVec2::splat(CAMP_CLEAR),
                center + IVec2::splat(CAMP_CLEAR + 1),
            ),
            TraceLayout::Wall {
                start,
                step,
                length,
            } => {
                let end = start + step * (length - 1);
                (
                    start.min(end) - IVec2::splat(WALL_CLEAR),
                    start.max(end) + IVec2::splat(WALL_CLEAR + 1),
                )
            }
            TraceLayout::Path { from } => {
                let cell_min = cell * STRUCTURE_CELL;
                (
                    (from - IVec2::splat(PATH_LENGTH)).max(cell_min),
                    (from + IVec2::splat(PATH_LENGTH + 1)).min(cell_min + STRUCTURE_CELL),
                )
            }
        }
    }

    /// Деревья и декор здесь не растут (тропа заросла — её не бережём).
    fn near_surface(&self, x: i32, z: i32) -> bool {
        match *self {
            TraceLayout::Camp { center } => {
                (x - center.x).abs() <= CAMP_CLEAR && (z - center.y).abs() <= CAMP_CLEAR
            }
            TraceLayout::Wall {
                start,
                step,
                length,
            } => (0..length).any(|i| {
                let cell = start + step * i;
                (x - cell.x).abs() <= WALL_CLEAR && (z - cell.y).abs() <= WALL_CLEAR
            }),
            TraceLayout::Path { .. } => false,
        }
    }
}

/// Бочка у кострища.
fn camp_barrel(center: IVec2) -> IVec2 {
    center + IVec2::new(1, -2)
}

/// Что стоит у кострища: остывший костёр, два пня-сиденья и бочка.
fn camp_spots(center: IVec2) -> [(IVec2, BlockId); 4] {
    [
        (center, BlockId::CAMPFIRE_OFF),
        (center + IVec2::new(2, 0), BlockId::OAK_LOG),
        (center + IVec2::new(-1, 2), BlockId::OAK_LOG),
        (camp_barrel(center), BlockId::BARREL),
    ]
}

impl TerrainGenerator {
    /// След клетки по хешу — только в клетках, где не выпала постройка (это проверяет
    /// `trace_in_cell`).
    pub(super) fn trace_layout(&self, cell: IVec2) -> Option<TraceLayout> {
        if self.options.flat {
            return None;
        }
        let hash = hash2(derive_seed(self.seed, 620), cell.x, cell.y);
        if (hash & 0xffff) as f32 / 65535.0 >= TRACE_CHANCE {
            return None;
        }
        let span = (STRUCTURE_CELL - 2 * CLEARANCE) as u64;
        let point = cell * STRUCTURE_CELL
            + IVec2::splat(CLEARANCE)
            + IVec2::new(((hash >> 16) % span) as i32, ((hash >> 28) % span) as i32);
        Some(match (hash >> 40) % 3 {
            0 => TraceLayout::Camp { center: point },
            1 => {
                let step =
                    [IVec2::X, IVec2::Y, IVec2::NEG_X, IVec2::NEG_Y][((hash >> 44) % 4) as usize];
                let (short, long) = WALL_LENGTH;
                let length = short + ((hash >> 48) % (long - short + 1) as u64) as i32;
                TraceLayout::Wall {
                    start: point,
                    step,
                    length,
                }
            }
            _ => TraceLayout::Path { from: point },
        })
    }

    /// След клетки, если в ней нет постройки и место подходит: суша; тропе — постройка в
    /// соседней клетке.
    pub(super) fn trace_in_cell(&self, cell: IVec2) -> Option<Trace> {
        let layout = self.trace_layout(cell)?;
        if self.structure_in_cell(cell.x, cell.y).is_some() {
            return None;
        }
        let dry = |point: IVec2| {
            let (height, _, water) = self.terrain(point.x, point.y);
            height >= water && self.relief(point.x, point.y).overhang <= 0.0
        };
        match layout {
            TraceLayout::Camp { center } => camp_spots(center)
                .iter()
                .all(|(point, _)| dry(*point))
                .then_some(Trace::Camp { center }),
            TraceLayout::Wall {
                start,
                step,
                length,
            } => {
                let hash = hash2(derive_seed(self.seed, 621), cell.x, cell.y);
                let gap = 1 + (hash % (length - 2) as u64) as i32;
                (dry(start) && dry(start + step * (length - 1))).then_some(Trace::Wall {
                    start,
                    step,
                    length,
                    gap,
                })
            }
            TraceLayout::Path { from } => {
                if !dry(from) {
                    return None;
                }
                let base = cell * STRUCTURE_CELL;
                let reach = IVec2::splat(STRUCTURE_CELL);
                let target = self
                    .structure_marks(base - reach, base + STRUCTURE_CELL + reach)
                    .into_iter()
                    .map(|(_, center)| center)
                    .min_by_key(|center| {
                        let offset = (*center - from).as_i64vec2();
                        (
                            offset.x * offset.x + offset.y * offset.y,
                            center.x,
                            center.y,
                        )
                    })?;
                // Тропа идёт к постройке, но кончается в своей клетке.
                let offset = (target - from).as_vec2();
                let length = offset.length().min(PATH_LENGTH as f32);
                if length < 8.0 {
                    return None;
                }
                let end = from.as_vec2() + offset.normalize() * length;
                let low = base.as_vec2();
                let high = (base + IVec2::splat(STRUCTURE_CELL - 1)).as_vec2();
                let to = end.clamp(low, high).round().as_ivec2();
                Some(Trace::Path { from, to })
            }
        }
    }

    /// Точка у следа: деревья и декор здесь не растут.
    pub(super) fn near_trace(&self, x: i32, z: i32) -> bool {
        let cell = IVec2::new(x, z).div_euclid(IVec2::splat(STRUCTURE_CELL));
        self.trace_layout(cell)
            .is_some_and(|layout| layout.near_surface(x, z))
            && self.trace_in_cell(cell).is_some()
    }

    /// В `pos` — бочка следа (у кострища).
    pub(super) fn trace_storage(&self, pos: IVec3) -> bool {
        let cell = IVec2::new(pos.x, pos.z).div_euclid(IVec2::splat(STRUCTURE_CELL));
        matches!(
            self.trace_in_cell(cell),
            Some(Trace::Camp { center }) if camp_barrel(center) == IVec2::new(pos.x, pos.z)
        )
    }

    /// Следы, задевающие столбцы `[min, max)` (после построек, до травы и деревьев).
    pub(super) fn place_traces(&self, (min, max): (IVec2, IVec2), access: &mut impl BlockAccess) {
        let cells = |low: i32, high: i32| {
            low.div_euclid(STRUCTURE_CELL)..=(high - 1).div_euclid(STRUCTURE_CELL)
        };
        for cell_z in cells(min.y, max.y) {
            for cell_x in cells(min.x, max.x) {
                let cell = IVec2::new(cell_x, cell_z);
                let Some(layout) = self.trace_layout(cell) else {
                    continue;
                };
                let (low, high) = layout.bounds(cell);
                if !(low.cmplt(max).all() && high.cmpgt(min).all()) {
                    continue;
                }
                if let Some(trace) = self.trace_in_cell(cell) {
                    self.build_trace(trace, (min, max), access);
                }
            }
        }
    }

    /// Верхний блок земли в столбце (x, z) рядом с высотой рельефа; `None` — вне столбцов
    /// или вода.
    fn trace_ground(&self, x: i32, z: i32, access: &impl BlockAccess) -> Option<IVec3> {
        let (height, _, water) = self.terrain(x, z);
        if height < water {
            return None;
        }
        // Сверху вниз от запаса над рельефом: столовые горы бадлендов выше его высоты.
        for y in (height - GROUND_BELOW..=height + GROUND_ABOVE).rev() {
            let pos = IVec3::new(x, y, z);
            match access.get(pos)? {
                BlockId::AIR => continue,
                block if block.def().solid && block.def().liquid.is_none() => return Some(pos),
                _ => return None,
            }
        }
        None
    }

    fn build_trace(&self, trace: Trace, (min, max): (IVec2, IVec2), access: &mut impl BlockAccess) {
        let inside = |x: i32, z: i32| (min.x..max.x).contains(&x) && (min.y..max.y).contains(&z);
        let seed = derive_seed(self.seed, 622);
        let stone = |pos: IVec3| {
            if hash2(seed ^ pos.y as u64, pos.x, pos.z).is_multiple_of(2) {
                BlockId::MOSSY_COBBLESTONE
            } else {
                BlockId::COBBLESTONE
            }
        };
        match trace {
            Trace::Camp { center } => {
                for (point, block) in camp_spots(center) {
                    if !inside(point.x, point.y) {
                        continue;
                    }
                    if let Some(ground) = self.trace_ground(point.x, point.y, access) {
                        access.set(ground + IVec3::Y, block);
                    }
                }
            }
            Trace::Wall {
                start,
                step,
                length,
                gap,
            } => {
                for i in 0..length {
                    let point = start + step * i;
                    if i == gap || !inside(point.x, point.y) {
                        continue;
                    }
                    let Some(ground) = self.trace_ground(point.x, point.y, access) else {
                        continue;
                    };
                    // У пролома и по краям ниже: стена осыпалась.
                    let worn = (i - gap).abs() == 1 || i == 0 || i == length - 1;
                    let height = if worn {
                        1
                    } else {
                        2 + (hash2(seed, point.x, point.y) % 2) as i32
                    };
                    for dy in 0..height {
                        let pos = ground + IVec3::Y * (dy + 1);
                        access.set(pos, stone(pos));
                    }
                }
            }
            Trace::Path { from, to } => {
                let steps = (to - from).abs().max_element().max(1);
                for i in 0..=steps {
                    let t = i as f32 / steps as f32;
                    let point = (from.as_vec2() + (to - from).as_vec2() * t)
                        .round()
                        .as_ivec2();
                    if !inside(point.x, point.y) {
                        continue;
                    }
                    let roll = hash2(seed ^ 0x7061_7468, point.x, point.y) % 100;
                    let block = if roll < PATH_STONES {
                        BlockId::MOSSY_COBBLESTONE
                    } else if roll < PATH_STONES + PATH_GRAVEL {
                        BlockId::GRAVEL
                    } else {
                        continue;
                    };
                    let Some(ground) = self.trace_ground(point.x, point.y, access) else {
                        continue;
                    };
                    if matches!(
                        access.get(ground),
                        Some(
                            BlockId::GRASS
                                | BlockId::DIRT
                                | BlockId::PODZOL
                                | BlockId::DRY_GRASS
                                | BlockId::SAND
                                | BlockId::RED_SAND
                                | BlockId::MUD
                        )
                    ) {
                        access.set(ground, block);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::world::{
        chunk::{CHUNK_SIZE, Chunk, ChunkPos},
        generation::WorldOptions,
    };

    fn generator() -> TerrainGenerator {
        TerrainGenerator::with_options(7, WorldOptions::default())
    }

    /// Блок сгенерированного мира.
    fn block_at(
        chunks: &mut HashMap<ChunkPos, Chunk>,
        generator: &TerrainGenerator,
        pos: IVec3,
    ) -> BlockId {
        let (chunk, local) = ChunkPos::split(pos);
        if !chunks.contains_key(&chunk) {
            let side = CHUNK_SIZE as i32;
            chunks
                .extend(generator.generate_column(pos.x.div_euclid(side), pos.z.div_euclid(side)));
        }
        chunks
            .get(&chunk)
            .map_or(BlockId::AIR, |chunk| chunk.get_local(local))
    }

    #[test]
    fn traces_of_the_past_stand_in_empty_cells() {
        let generator = generator();
        let mut chunks = HashMap::new();
        let (mut camps, mut walls, mut paths) = (0, 0, 0);
        for cell_z in -12..12 {
            for cell_x in -12..12 {
                let cell = IVec2::new(cell_x, cell_z);
                let Some(trace) = generator.trace_in_cell(cell) else {
                    continue;
                };
                assert!(generator.structure_in_cell(cell_x, cell_z).is_none());
                match trace {
                    Trace::Camp { center } if camps < 3 => {
                        camps += 1;
                        let (height, _, _) = generator.terrain(center.x, center.y);
                        let fire = (height - GROUND_BELOW..=height + GROUND_ABOVE).any(|y| {
                            block_at(&mut chunks, &generator, IVec3::new(center.x, y, center.y))
                                == BlockId::CAMPFIRE_OFF
                        });
                        assert!(fire, "кострище в {center}");
                        let barrel = camp_barrel(center);
                        let pos = (height - GROUND_BELOW..=height + GROUND_ABOVE)
                            .map(|y| IVec3::new(barrel.x, y, barrel.y))
                            .find(|pos| block_at(&mut chunks, &generator, *pos) == BlockId::BARREL)
                            .expect("бочка у кострища");
                        assert!(
                            generator
                                .structure_loot(pos)
                                .is_some_and(|loot| !loot.is_empty())
                        );
                    }
                    Trace::Wall {
                        start, step, gap, ..
                    } if walls < 3 => {
                        walls += 1;
                        let mut column = |point: IVec2| {
                            let (height, _, _) = generator.terrain(point.x, point.y);
                            (height - GROUND_BELOW..=height + GROUND_ABOVE)
                                .filter(|y| {
                                    matches!(
                                        block_at(
                                            &mut chunks,
                                            &generator,
                                            IVec3::new(point.x, *y, point.y)
                                        ),
                                        BlockId::COBBLESTONE | BlockId::MOSSY_COBBLESTONE
                                    )
                                })
                                .count()
                        };
                        let other = if gap == 1 { 2 } else { gap - 1 };
                        let stones = column(start + step * other);
                        assert!(stones >= 1, "стена у {start}");
                    }
                    Trace::Path { from, to } => {
                        paths += 1;
                        assert!((to - from).as_vec2().length() <= PATH_LENGTH as f32 + 1.0);
                        assert_eq!(
                            to.div_euclid(IVec2::splat(STRUCTURE_CELL)),
                            cell,
                            "тропа в своей клетке"
                        );
                    }
                    _ => {}
                }
            }
        }
        assert!(
            camps > 0 && walls > 0 && paths > 0,
            "{camps} {walls} {paths}"
        );
    }
}
