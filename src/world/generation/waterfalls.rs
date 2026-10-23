//! Водопады и источники: вода выходит из крутого склона и падает в чашу у подножия; в
//! пещерах из потолка бьёт вода (глубоко — иногда лава) и падает в лужу на полу.
//!
//! Симуляция жидкостей трогает только клетки рядом с изменениями, поэтому водопад
//! генерируется сразу целиком — так, как его оставило бы течение: источник, клетка течения
//! уровня 1, столб стекающей воды, источники чаши.

use glam::IVec3;

use super::{ColumnBuilder, ColumnInfo, TerrainGenerator, features::LAVA_LEVEL};
use crate::world::{
    block::{BlockId, Falling, Level},
    chunk::CHUNK_SIZE,
    noise::{SplitMix64, derive_seed, hash2},
};

/// Водопады на поверхности — не больше одного на клетку `FALL_CELL × FALL_CELL`.
const FALL_CELL: i32 = 40;
/// Грубая сетка поиска обрыва в клетке: столько точек по стороне через `COARSE_STEP`.
const COARSE_POINTS: i32 = 5;
const COARSE_STEP: i32 = 8;
/// Клетка с меньшим разбросом высот по углам и центру считается пологой.
const STEEP_CELL: i32 = 8;
/// Поиск обрыва идёт вдоль отрезка и двух параллельных на таком расстоянии.
const FINE_SPREAD: i32 = 3;
/// Сколько самых больших перепадов пробуется под источник.
const FINE_TRIES: usize = 4;
/// Наименьший перепад высот между соседними столбцами на обрыве.
const MIN_DROP: i32 = 4;
/// Наименьшая высота столба падающей воды.
const MIN_FALL: i32 = 2;
/// Дальше этого от источника (по горизонтали) водопад не выступает: чаша у подножия.
const FALL_REACH: i32 = 2;
/// В скольких процентах клеток с обрывом есть водопад.
const FALL_CHANCE: u64 = 70;
/// Источник — на столько ниже верха склона.
const SPRING_DEPTH: i32 = 2;
/// Пещерный водопад пробуется в одном столбце чанков из стольких.
const CAVE_FALL_ONE_IN: u64 = 3;
/// Сколько мест столбца пробуется для пещерного водопада.
const CAVE_FALL_TRIES: u32 = 4;
/// Наименьшая высота пещеры под источником.
const CAVE_FALL_MIN_DROP: i32 = 5;
/// Ниже этой высоты из потолка пещеры в половине случаев течёт лава.
const LAVA_FALL_LEVEL: i32 = -20;

const SIDES: [IVec3; 4] = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];

/// Сколько клеток водопадов помнит поток.
const FALL_CACHE: usize = 32;

/// Клетка сетки водопадов: seed мира и координаты.
type FallKey = (u64, i32, i32);

thread_local! {
    /// Посчитанные клетки водопадов (по кругу): клетку задевают около девяти столбцов
    /// чанков подряд. Только ускоряет — результат от кэша не зависит.
    static FALLS: std::cell::RefCell<Vec<(FallKey, Vec<FallCell>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Клетка водопада. Жидкость ставится поверх всего, кроме бедрока; `Clear` убирает
/// растение или снег над чашей.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FallCell {
    Liquid(IVec3, BlockId),
    Clear(IVec3),
}

fn source(liquid: BlockId) -> BlockId {
    liquid
}

fn flowing(liquid: BlockId) -> BlockId {
    liquid.with(Level(1))
}

fn falling(liquid: BlockId) -> BlockId {
    liquid.with(Falling(true))
}

impl TerrainGenerator {
    /// Водопад клетки своей сетки — на самом высоком обрыве клетки: грубая сетка точек
    /// находит самый крутой участок, проход вдоль него — самый большой перепад между
    /// соседними столбцами. Чистая функция seed и клетки — соседние столбцы строят его так же.
    pub(super) fn waterfall_in_cell(&self, cell_x: i32, cell_z: i32) -> Vec<FallCell> {
        let key = (self.seed, cell_x, cell_z);
        if let Some(cells) = FALLS.with_borrow(|cache| {
            cache
                .iter()
                .find(|(cached, _)| *cached == key)
                .map(|(_, cells)| cells.clone())
        }) {
            return cells;
        }
        let cells = self.find_waterfall(cell_x, cell_z).unwrap_or_default();
        FALLS.with_borrow_mut(|cache| {
            if cache.len() == FALL_CACHE {
                cache.remove(0);
            }
            cache.push((key, cells.clone()));
        });
        cells
    }

    fn find_waterfall(&self, cell_x: i32, cell_z: i32) -> Option<Vec<FallCell>> {
        let mut rng = SplitMix64(hash2(derive_seed(self.seed, 606), cell_x, cell_z));
        if rng.next() % 100 >= FALL_CHANCE {
            return None;
        }
        let corner = IVec3::new(
            cell_x * FALL_CELL + FALL_REACH + (rng.next() % 3) as i32,
            0,
            cell_z * FALL_CELL + FALL_REACH + (rng.next() % 3) as i32,
        );
        let point = |i: i32, j: i32| corner + IVec3::new(i * COARSE_STEP, 0, j * COARSE_STEP);
        // Пологая клетка (углы и центр почти на одной высоте) обрыва не держит — без сетки.
        let mut heights = [[None; COARSE_POINTS as usize]; COARSE_POINTS as usize];
        let mut height_at = |i: i32, j: i32| {
            *heights[j as usize][i as usize].get_or_insert_with(|| {
                let p = point(i, j);
                self.terrain(p.x, p.z).0
            })
        };
        let last = COARSE_POINTS - 1;
        let probes = [(0, 0), (last, 0), (0, last), (last, last), (last / 2, last / 2)]
            .map(|(i, j)| height_at(i, j));
        let (lowest, highest) = (probes.iter().min()?, probes.iter().max()?);
        if highest - lowest < STEEP_CELL {
            return None;
        }
        let heights: [[i32; COARSE_POINTS as usize]; COARSE_POINTS as usize] =
            std::array::from_fn(|j| std::array::from_fn(|i| height_at(i as i32, j as i32)));
        // Самый крутой отрезок грубой сетки: от высокой точки к низкой.
        let mut steepest: Option<(i32, IVec3, IVec3)> = None;
        for j in 0..COARSE_POINTS {
            for i in 0..COARSE_POINTS {
                for (di, dj) in [(1, 0), (0, 1)] {
                    let (ni, nj) = (i + di, j + dj);
                    if ni >= COARSE_POINTS || nj >= COARSE_POINTS {
                        continue;
                    }
                    let (a, b) = (heights[j as usize][i as usize], heights[nj as usize][ni as usize]);
                    let side = IVec3::new(di, 0, dj);
                    let (high, toward) = if a >= b {
                        (point(i, j), side)
                    } else {
                        (point(ni, nj), -side)
                    };
                    let diff = (a - b).abs();
                    if steepest.is_none_or(|(most, ..)| diff > most) {
                        steepest = Some((diff, high, toward));
                    }
                }
            }
        }
        let (_, high, side) = steepest.filter(|&(diff, ..)| diff >= MIN_DROP)?;
        // Вдоль отрезка и двух параллельных ему — перепады между соседними столбцами;
        // пробуются от самого большого, пока источник не окажется замкнут в склоне.
        let across = IVec3::new(side.z, 0, side.x);
        let mut cliffs: Vec<(i32, IVec3, i32)> = Vec::new();
        for offset in [-FINE_SPREAD, 0, FINE_SPREAD] {
            let start = high + across * offset;
            let mut previous = self.terrain(start.x, start.z);
            for step in 1..=COARSE_STEP {
                let cell = start + side * step;
                let next = self.terrain(cell.x, cell.z);
                let drop = previous.0 - next.0;
                if previous.0 > previous.2 + MIN_DROP && drop >= MIN_DROP {
                    cliffs.push((drop, cell - side, next.0));
                }
                previous = next;
            }
        }
        cliffs.sort_by_key(|&(drop, ..)| std::cmp::Reverse(drop));
        cliffs.into_iter().take(FINE_TRIES).find_map(|(_, top, low)| {
            let (height, _, _) = self.terrain(top.x, top.z);
            self.waterfall_from(top.with_y(height - SPRING_DEPTH), side, low)
        })
    }

    /// Водопад из источника `spring` в склоне в сторону `side`; `low` — высота рельефа у
    /// подножия. `None` — источник не замкнут в склоне, навесы, пещера или мороз.
    fn waterfall_from(&self, spring: IVec3, side: IVec3, low: i32) -> Option<Vec<FallCell>> {
        let (x, y, z) = (spring.x, spring.y, spring.z);
        let foot = spring + side;
        // Источник замкнут в склоне: сзади и по бокам — земля; на неровном краю обрыва он
        // опускается до самой низкой стенки.
        let across = IVec3::new(side.z, 0, side.x);
        let walls = [spring - side, spring + across, spring - across]
            .map(|wall| self.terrain(wall.x, wall.z).0)
            .into_iter()
            .min()
            .unwrap_or(y);
        let y = y.min(walls);
        let spring = spring.with_y(y);
        if y - low < MIN_FALL + 1 {
            return None;
        }
        let relief = self.relief(x, z);
        if relief.overhang > 0.0 || self.relief(foot.x, foot.z).overhang > 0.0 {
            return None;
        }
        let info = self.column_info_with(x, z, relief);
        if info.biome.freezes() || self.is_cave(x, y, z, info) {
            return None;
        }

        let liquid = BlockId::WATER;
        let mut cells = vec![
            FallCell::Liquid(spring, source(liquid)),
            FallCell::Liquid(foot.with_y(y), flowing(liquid)),
        ];
        let (_, _, water) = self.terrain(foot.x, foot.z);
        // Подножие в воде (река, озеро) — водопад падает прямо в неё.
        let bottom = if water > low {
            if water >= y - 1 {
                return None;
            }
            water + 1
        } else {
            let foot_info = self.column_info(foot.x, foot.z);
            if self.is_cave(foot.x, low, foot.z, foot_info) {
                return None;
            }
            cells.extend(self.plunge_pool(foot.with_y(low), liquid));
            low + 1
        };
        for fall in bottom..y {
            cells.push(FallCell::Liquid(foot.with_y(fall), falling(liquid)));
        }
        Some(cells)
    }

    /// Чаша под водопадом с центром `center` (верх рельефа у подножия): в центре глубиной
    /// два блока, соседи на той же высоте — на блок, если вода в них замкнута землёй. Без
    /// стенки вокруг центра чаши нет — поток просто бьёт в землю.
    fn plunge_pool(&self, center: IVec3, liquid: BlockId) -> Vec<FallCell> {
        let ground = |cell: IVec3| self.terrain(cell.x, cell.z).0;
        if SIDES.iter().any(|&side| ground(center + side) < center.y) {
            return Vec::new();
        }
        let mut cells = vec![
            FallCell::Liquid(center, source(liquid)),
            FallCell::Liquid(center - IVec3::Y, source(liquid)),
        ];
        for side in SIDES {
            let cell = center + side;
            let enclosed = ground(cell) == center.y
                && SIDES
                    .iter()
                    .filter(|&&next| next != -side)
                    .all(|&next| ground(cell + next) >= center.y);
            if enclosed {
                cells.push(FallCell::Liquid(cell, source(liquid)));
                cells.push(FallCell::Clear(cell + IVec3::Y));
            }
        }
        cells
    }

    /// Водопады на поверхности, задевающие столбец: из клеток сетки вокруг него.
    pub(super) fn place_waterfalls(&self, column: &mut ColumnBuilder) {
        let min = column.origin - IVec3::splat(FALL_REACH);
        let max = column.origin + IVec3::splat(CHUNK_SIZE as i32 - 1 + FALL_REACH);
        for cell_z in min.z.div_euclid(FALL_CELL)..=max.z.div_euclid(FALL_CELL) {
            for cell_x in min.x.div_euclid(FALL_CELL)..=max.x.div_euclid(FALL_CELL) {
                for cell in self.waterfall_in_cell(cell_x, cell_z) {
                    put_fall_cell(column, cell);
                }
            }
        }
    }

    /// Пещерный водопад: в одном столбце чанков из `CAVE_FALL_ONE_IN` из потолка первой
    /// пещеры под поверхностью бьёт вода (глубоко — иногда лава) и падает в лужу на полу или в
    /// подземное озеро. Целиком внутри столбца: источник и лужа замкнуты камнем этого же
    /// столбца, поэтому соседи не нужны.
    pub(super) fn place_cave_falls(&self, column: &mut ColumnBuilder, infos: &[ColumnInfo]) {
        let (cx, cz) = (
            column.origin.x.div_euclid(CHUNK_SIZE as i32),
            column.origin.z.div_euclid(CHUNK_SIZE as i32),
        );
        let mut rng = SplitMix64(hash2(derive_seed(self.seed, 607), cx, cz));
        if !rng.next().is_multiple_of(CAVE_FALL_ONE_IN) {
            return;
        }
        for _ in 0..CAVE_FALL_TRIES {
            // Не у края столбца: стенки источника и лужи — в нём же.
            let lx = 1 + (rng.next() % (CHUNK_SIZE as u64 - 2)) as i32;
            let lz = 1 + (rng.next() % (CHUNK_SIZE as u64 - 2)) as i32;
            let info = infos[(lz * CHUNK_SIZE as i32 + lx) as usize];
            let lava = rng.next().is_multiple_of(2);
            let top = column.origin + IVec3::new(lx, info.height - 8, lz);
            if let Some(cells) = cave_fall(column, top, lava) {
                for cell in cells {
                    put_fall_cell(column, cell);
                }
                return;
            }
        }
    }
}

/// Сплошной камень (не жидкость, не воздух, не растение).
fn rock(block: Option<BlockId>) -> bool {
    block.is_some_and(|block| block.is_opaque() && block.liquid().is_none())
}

/// Водопад из потолка первой пещеры ниже `top`: источник в потолке замкнут камнем с боков,
/// снизу пещера не ниже `CAVE_FALL_MIN_DROP`, на полу — лужа из источника в камне (или
/// подземное озеро). `lava` — течёт лава, если пещера глубже `LAVA_FALL_LEVEL`.
fn cave_fall(column: &ColumnBuilder, top: IVec3, lava: bool) -> Option<Vec<FallCell>> {
    let mut ceiling = top;
    while ceiling.y > LAVA_LEVEL + 2 {
        if rock(column.get(ceiling)) && column.get(ceiling - IVec3::Y) == Some(BlockId::AIR) {
            break;
        }
        ceiling.y -= 1;
    }
    if ceiling.y <= LAVA_LEVEL + 2 {
        return None;
    }
    let mut floor = ceiling - IVec3::Y;
    while column.get(floor) == Some(BlockId::AIR) {
        floor.y -= 1;
    }
    if ceiling.y - floor.y - 1 < CAVE_FALL_MIN_DROP {
        return None;
    }
    let walled = |cell: IVec3| SIDES.iter().all(|&side| rock(column.get(cell + side)));
    if !walled(ceiling) {
        return None;
    }
    let liquid = if lava && floor.y < LAVA_FALL_LEVEL {
        BlockId::LAVA
    } else {
        BlockId::WATER
    };
    let below = column.get(floor);
    let mut cells = vec![FallCell::Liquid(ceiling, source(liquid))];
    let bottom = if below.is_some_and(|block| block.liquid() == liquid.liquid()) {
        // Подземное озеро своей жидкости — поток падает прямо в него.
        floor.y + 1
    } else if rock(below) && walled(floor) && rock(column.get(floor - IVec3::Y)) {
        cells.push(FallCell::Liquid(floor, source(liquid)));
        floor.y + 1
    } else {
        return None;
    };
    for y in bottom..ceiling.y {
        cells.push(FallCell::Liquid(ceiling.with_y(y), falling(liquid)));
    }
    Some(cells)
}

/// Ставит клетку водопада в столбец (вне столбца — пропускает).
fn put_fall_cell(column: &mut ColumnBuilder, cell: FallCell) {
    match cell {
        FallCell::Liquid(pos, liquid) => {
            if column.get(pos).is_some_and(|block| block != BlockId::BEDROCK) {
                column.set(pos, liquid);
            }
        }
        FallCell::Clear(pos) => {
            if column.get(pos).is_some_and(|block| !block.is_solid() && block.liquid().is_none()) {
                column.set(pos, BlockId::AIR);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Водопады есть, и каждый собран как оставило бы течение: источник, рядом течение
    /// уровня 1, под ним сплошной столб стекающей воды до чаши или воды.
    #[test]
    fn waterfalls_flow_from_a_spring_into_a_pool() {
        let generator = TerrainGenerator::new(42);
        let mut falls = 0;
        for cell_z in -12..12 {
            for cell_x in -12..12 {
                let cells = generator.waterfall_in_cell(cell_x, cell_z);
                let Some(&FallCell::Liquid(spring, BlockId::WATER)) = cells.first() else {
                    assert!(cells.is_empty());
                    continue;
                };
                falls += 1;
                let FallCell::Liquid(flow, block) = cells[1] else {
                    panic!("за источником — течение");
                };
                assert_eq!(block, BlockId::WATER.with(Level(1)));
                assert_eq!((flow - spring).abs().element_sum(), 1);
                let column: Vec<i32> = cells
                    .iter()
                    .filter_map(|cell| match cell {
                        FallCell::Liquid(pos, block) if block.get() == Some(Falling(true)) => {
                            assert_eq!((pos.x, pos.z), (flow.x, flow.z));
                            Some(pos.y)
                        }
                        _ => None,
                    })
                    .collect();
                assert!(column.len() >= 2, "водопад в {spring} слишком низкий");
                assert_eq!(*column.last().unwrap(), flow.y - 1, "столб от течения");
                assert!(column.windows(2).all(|pair| pair[1] == pair[0] + 1), "столб сплошной");
            }
        }
        assert!(falls >= 5, "водопадов на 1 км²: {falls}");
    }

    /// Пещерные водопады есть, их источник и лужа — внутри столбца и замкнуты.
    #[test]
    fn cave_falls_stay_inside_the_column() {
        let generator = TerrainGenerator::new(7);
        let mut found = 0;
        for cz in 0..12 {
            for cx in 0..12 {
                let chunks = generator.generate_column(cx, cz);
                let liquid_sources = chunks.iter().any(|(pos, chunk)| {
                    pos.0.y < 3
                        && (0..CHUNK_SIZE).any(|y| {
                            (0..CHUNK_SIZE).any(|z| {
                                (0..CHUNK_SIZE)
                                    .any(|x| chunk.get(x, y, z).get() == Some(Falling(true)))
                            })
                        })
                });
                found += usize::from(liquid_sources);
            }
        }
        assert!(found >= 3, "пещерных водопадов в 144 столбцах: {found}");
    }
}


