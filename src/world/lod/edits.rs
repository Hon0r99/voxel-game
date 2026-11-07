//! Правки игрока для дальнего рельефа. Изменённый столбец чанков сжимается в «землю» — карту
//! высот в виде клетки генератора (`Cell`) — и коробки того, что висит над ней (крыша над
//! полом, навес, крона, мост). Плитка берёт клетки правки вместо выборки генератора и
//! добавляет коробки (`build_tile`).
//!
//! Земля у столбца блоков — верх сплошного участка, на котором стоит поверхность генератора:
//! стены дома, ствол, башня продолжают его вверх, карьер опускает; пустоты под ним (пещеры)
//! не видны. Всё сплошное выше земли — коробки, соседние одинаковые сливаются.

use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
};

use glam::{IVec2, IVec3};

use super::{Cell, TREE_LEVELS};
use crate::world::{
    MAX_CHUNK_Y, MIN_CHUNK_Y, WORLD_MAX_Y, WORLD_MIN_Y,
    block::{BlockId, BlockShape},
    chunk::{CHUNK_SIZE, Chunk, ChunkPos},
    generation::{SOIL_DEPTH, TerrainGenerator},
};

/// Сжатые изменённые столбцы по номеру столбца.
pub type LodEdits = HashMap<IVec2, Arc<EditedColumn>>;

const SIDE: usize = CHUNK_SIZE;
/// Уровни со свёрткой по клетке (клетка 2–8 блоков внутри одного столбца чанков).
const REDUCED_LEVELS: usize = TREE_LEVELS as usize - 1;

/// Коробка правки в блоках; `max` не включая.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LodBox {
    pub min: IVec3,
    pub max: IVec3,
    pub block: BlockId,
}

/// Изменённый столбец, сжатый для дальнего рельефа.
pub struct EditedColumn {
    column: IVec2,
    /// Земля каждого столбца блоков (индекс `z * 16 + x`).
    ground: Box<[Cell; SIDE * SIDE]>,
    /// Коробки над землёй — на уровнях `< TREE_LEVELS`.
    boxes: Vec<LodBox>,
    /// Свёртки уровней 1..`TREE_LEVELS`, по первому запросу плитки уровня.
    levels: [OnceLock<Reduced>; REDUCED_LEVELS],
}

/// Столбец, свёрнутый до клеток уровня: медиана земли клетки и коробки столбцов блоков,
/// которые поднимаются над ней больше чем на клетку (стены, башни).
struct Reduced {
    cells: Vec<Cell>,
    boxes: Vec<LodBox>,
}

/// Вертикальный отрезок одного блока у столбца блоков (x, z).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Segment {
    y0: i32,
    y1: i32,
    block: u16,
    z: u8,
    x: u8,
}

/// Блок, который дальний рельеф рисует сплошным: кубы (и листва, и стекло), полублоки,
/// ступеньки и тонкие стволы. Растения, двери, заборы, жидкости — нет.
fn lod_solid(block: BlockId) -> bool {
    let def = block.def();
    def.textures.is_some()
        && def.liquid.is_none()
        && matches!(
            def.shape,
            BlockShape::Cube | BlockShape::Slab | BlockShape::Stairs { .. } | BlockShape::Post { .. }
        )
}

impl EditedColumn {
    /// Сжимает столбец `column` из всех его чанков (изменённых и сгенерированных; чанка нет —
    /// воздух). Генератор нужен только для высоты поверхности: по ней выбирается земля.
    pub fn from_chunks<'a>(
        generator: &TerrainGenerator,
        column: IVec2,
        chunks: impl IntoIterator<Item = (ChunkPos, &'a Chunk)>,
    ) -> Self {
        let mut by_y: Vec<Option<&Chunk>> = vec![None; (MAX_CHUNK_Y - MIN_CHUNK_Y) as usize];
        for (pos, chunk) in chunks {
            if pos.column() == column && (MIN_CHUNK_Y..MAX_CHUNK_Y).contains(&pos.0.y) {
                by_y[(pos.0.y - MIN_CHUNK_Y) as usize] = Some(chunk);
            }
        }
        let size = CHUNK_SIZE as i32;
        let block = |x: usize, y: i32, z: usize| -> BlockId {
            if !(WORLD_MIN_Y..WORLD_MAX_Y).contains(&y) {
                return BlockId::AIR;
            }
            let cy = y.div_euclid(size);
            by_y[(cy - MIN_CHUNK_Y) as usize].map_or(BlockId::AIR, |chunk| {
                chunk.get(x, (y - cy * size) as usize, z)
            })
        };

        let origin = column * size;
        let mut ground = Box::new([EMPTY; SIDE * SIDE]);
        let mut segments = Vec::new();
        let mut runs: Vec<(i32, i32)> = Vec::new();
        for z in 0..SIDE {
            for x in 0..SIDE {
                // Сплошные участки снизу вверх, [начало, конец).
                runs.clear();
                let mut start = None;
                for y in WORLD_MIN_Y..WORLD_MAX_Y {
                    match (lod_solid(block(x, y, z)), start) {
                        (true, None) => start = Some(y),
                        (false, Some(from)) => {
                            runs.push((from, y));
                            start = None;
                        }
                        _ => {}
                    }
                }
                if let Some(from) = start {
                    runs.push((from, WORLD_MAX_Y));
                }
                let surface = generator.height(origin.x + x as i32, origin.y + z as i32);
                let Some(index) = runs
                    .iter()
                    .rposition(|&(from, _)| from <= surface + 1)
                    .or((!runs.is_empty()).then_some(0))
                else {
                    continue;
                };
                ground[z * SIDE + x] = ground_cell(runs[index].1 - 1, |y| block(x, y, z));
                for &(from, to) in &runs[index + 1..] {
                    let mut y0 = from;
                    for y in from + 1..=to {
                        let current = block(x, y0, z);
                        if y == to || block(x, y, z) != current {
                            segments.push(Segment {
                                y0,
                                y1: y,
                                block: current.0,
                                z: z as u8,
                                x: x as u8,
                            });
                            y0 = y;
                        }
                    }
                }
            }
        }
        Self {
            column,
            ground,
            boxes: merge(segments, origin, 1),
            levels: Default::default(),
        }
    }

    /// Клетка уровня `level`, в которой лежит столбец блоков `local` (внутри столбца чанков).
    /// На уровне 0 и на уровнях от `TREE_LEVELS` (выборка в центре клетки, как у генератора) —
    /// земля этого столбца блоков, между ними — свёртка клетки.
    pub(super) fn cell(&self, level: u8, local: IVec2) -> Cell {
        let (x, z) = (local.x as usize, local.y as usize);
        match self.reduced(level) {
            Some(reduced) => {
                let step = 1 << level;
                reduced.cells[(z / step) * (SIDE / step) + x / step]
            }
            None => self.ground[z * SIDE + x],
        }
    }

    /// Коробки на уровне `level`: на уровне 0 — поблочные правки над землёй, на свёрнутых —
    /// они же по сетке клетки и столбцы выше клетки. От `TREE_LEVELS` коробок нет — они мельче
    /// клетки, как деревья.
    pub(super) fn boxes(&self, level: u8) -> &[LodBox] {
        match (level, self.reduced(level)) {
            (0, _) => &self.boxes,
            (_, Some(reduced)) => &reduced.boxes,
            _ => &[],
        }
    }

    fn reduced(&self, level: u8) -> Option<&Reduced> {
        let slot = self.levels.get(usize::from(level).checked_sub(1)?)?;
        Some(slot.get_or_init(|| self.reduce(level)))
    }

    fn reduce(&self, level: u8) -> Reduced {
        let step = 1usize << level;
        let count = SIDE / step;
        let mut cells = Vec::with_capacity(count * count);
        let mut segments = Vec::new();
        let mut footprint: Vec<(usize, usize, Cell)> = Vec::with_capacity(step * step);
        for cz in 0..count {
            for cx in 0..count {
                footprint.clear();
                for z in cz * step..(cz + 1) * step {
                    for x in cx * step..(cx + 1) * step {
                        footprint.push((x, z, self.ground[z * SIDE + x]));
                    }
                }
                footprint.sort_by(|a, b| a.2.top.total_cmp(&b.2.top));
                let median = footprint[footprint.len() / 2].2;
                // Самый частый верхний блок; почва и камень — у столбца с ним, ближайшего к
                // медиане по высоте.
                let mut votes: Vec<(BlockId, usize)> = Vec::new();
                for (_, _, cell) in &footprint {
                    match votes.iter_mut().find(|(block, _)| *block == cell.block) {
                        Some((_, count)) => *count += 1,
                        None => votes.push((cell.block, 1)),
                    }
                }
                let block = votes.iter().max_by_key(|(_, count)| *count).unwrap().0;
                let like = footprint
                    .iter()
                    .filter(|(_, _, cell)| cell.block == block)
                    .min_by(|a, b| {
                        (a.2.top - median.top)
                            .abs()
                            .total_cmp(&(b.2.top - median.top).abs())
                    })
                    .unwrap()
                    .2;
                cells.push(Cell {
                    top: median.top,
                    ..like
                });
                for &(x, z, cell) in &footprint {
                    if cell.block != BlockId::WATER && cell.top > median.top + step as f32 {
                        segments.push(Segment {
                            y0: median.top.floor() as i32,
                            y1: cell.top.ceil() as i32,
                            block: cell.block.0,
                            z: z as u8,
                            x: x as u8,
                        });
                    }
                }
            }
        }
        let origin = self.column * CHUNK_SIZE as i32;
        let mut boxes = merge(segments, origin, 1);
        boxes.extend(merge(self.coarse_boxes(step), origin, step as i32));
        Reduced { cells, boxes }
    }

    /// Коробки над землёй по сетке клетки `step`: высоты — кратные клетке, клетка занята,
    /// если отрезок есть хотя бы у четверти её столбцов блоков. Поблочные кроны леса на
    /// дальних уровнях дают в десятки раз больше граней, чем вся плитка генератора.
    fn coarse_boxes(&self, step: usize) -> Vec<Segment> {
        let origin = self.column * CHUNK_SIZE as i32;
        let quantum = step as i32;
        let mut counts: HashMap<Segment, usize> = HashMap::new();
        for part in &self.boxes {
            let y0 = part.min.y.div_euclid(quantum) * quantum;
            let y1 = (part.max.y + quantum - 1).div_euclid(quantum) * quantum;
            for z in part.min.z..part.max.z {
                for x in part.min.x..part.max.x {
                    let key = Segment {
                        y0,
                        y1,
                        block: part.block.0,
                        z: ((z - origin.y) as usize / step) as u8,
                        x: ((x - origin.x) as usize / step) as u8,
                    };
                    *counts.entry(key).or_default() += 1;
                }
            }
        }
        let threshold = (step * step / 4).max(1);
        counts
            .into_iter()
            .filter(|&(_, count)| count >= threshold)
            .map(|(segment, _)| segment)
            .collect()
    }
}

const EMPTY: Cell = Cell {
    top: WORLD_MIN_Y as f32,
    block: BlockId::AIR,
    below: BlockId::AIR,
    deep: BlockId::AIR,
};

/// Клетка земли с верхним сплошным блоком на высоте `y`: как `sample` у генератора — вода
/// поверх (верх воды, все блоки — вода), полублок даёт половинный верх, стенки окрашены
/// блоком под верхним и блоком под слоем почвы.
fn ground_cell(y: i32, block: impl Fn(i32) -> BlockId) -> Cell {
    if block(y + 1).is_water() {
        let mut water = y + 1;
        while water + 1 < WORLD_MAX_Y && block(water + 1).is_water() {
            water += 1;
        }
        return Cell {
            top: (water + 1) as f32,
            block: BlockId::WATER,
            below: BlockId::WATER,
            deep: BlockId::WATER,
        };
    }
    let top = block(y);
    let slab = matches!(top.def().shape, BlockShape::Slab);
    Cell {
        top: y as f32 + if slab { 0.5 } else { 1.0 },
        block: top,
        below: block(y - 1),
        deep: block(y - SOIL_DEPTH - 1),
    }
}

/// Сливает отрезки с одинаковыми высотами и блоком в прямоугольные коробки (жадно: сначала
/// по x, потом по z — как верхние грани плитки). `scale` — сторона клетки сетки отрезков в
/// блоках.
fn merge(mut segments: Vec<Segment>, origin: IVec2, scale: i32) -> Vec<LodBox> {
    segments.sort_unstable();
    let mut boxes = Vec::new();
    for group in segments.chunk_by(|a, b| (a.y0, a.y1, a.block) == (b.y0, b.y1, b.block)) {
        let mut grid = [[false; SIDE]; SIDE];
        for segment in group {
            grid[segment.z as usize][segment.x as usize] = true;
        }
        let first = group[0];
        for z in 0..SIDE {
            for x in 0..SIDE {
                if !grid[z][x] {
                    continue;
                }
                let mut width = 1;
                while x + width < SIDE && grid[z][x + width] {
                    width += 1;
                }
                let mut depth = 1;
                while z + depth < SIDE && grid[z + depth][x..x + width].iter().all(|&cell| cell) {
                    depth += 1;
                }
                for row in &mut grid[z..z + depth] {
                    row[x..x + width].fill(false);
                }
                let corner = origin + IVec2::new(x as i32, z as i32) * scale;
                let size = IVec2::new(width as i32, depth as i32) * scale;
                boxes.push(LodBox {
                    min: IVec3::new(corner.x, first.y0, corner.y),
                    max: IVec3::new(corner.x + size.x, first.y1, corner.y + size.y),
                    block: BlockId(first.block),
                });
            }
        }
    }
    boxes
}

/// Ставит блок в чанки столбца (недостающий чанк — из воздуха): правки для тестов и превью.
#[cfg(test)]
pub fn set_block_in(chunks: &mut Vec<(ChunkPos, Chunk)>, pos: IVec3, block: BlockId) {
    let (chunk_pos, local) = ChunkPos::split(pos);
    let index = match chunks.iter().position(|(at, _)| *at == chunk_pos) {
        Some(index) => index,
        None => {
            chunks.push((chunk_pos, Chunk::uniform(BlockId::AIR)));
            chunks.len() - 1
        }
    };
    chunks[index].1.set_local(local, block);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::lod::{LodTile, build_tile};

    fn column_with(
        generator: &TerrainGenerator,
        column: IVec2,
        edit: impl FnOnce(&mut Vec<(ChunkPos, Chunk)>, IVec2),
    ) -> EditedColumn {
        let mut chunks = generator.generate_column(column.x, column.y);
        edit(&mut chunks, column * CHUNK_SIZE as i32);
        EditedColumn::from_chunks(generator, column, chunks.iter().map(|(pos, chunk)| (*pos, chunk)))
    }

    /// Ровный участок: столбец, где высота поверхности по всей площади одинакова.
    fn flat_column(generator: &TerrainGenerator) -> (IVec2, i32) {
        for i in 0..4096 {
            let column = IVec2::new(i % 64 - 32, i / 64 - 32);
            let origin = column * CHUNK_SIZE as i32;
            let height = generator.height(origin.x, origin.y);
            let water = generator.surface_sample(origin.x, origin.y).water;
            let flat = (0..16).all(|z| {
                (0..16).all(|x| generator.height(origin.x + x, origin.y + z) == height)
            });
            if flat && height > water {
                return (column, height);
            }
        }
        panic!("нет ровного столбца");
    }

    #[test]
    fn untouched_column_keeps_the_generator_ground() {
        let generator = TerrainGenerator::new(42);
        // Столбцы без русел: в (5, −40) сухое русло на 6–9 блоков ниже выборки генератора —
        // там прав чанк.
        let columns = [(0, 0), (14, 64), (-30, 7), (40, 40), (-12, -60)];
        for column in columns.map(IVec2::from) {
            let (mut same, mut total) = (0, 0);
            let edited = column_with(&generator, column, |_, _| {});
            let origin = column * CHUNK_SIZE as i32;
            for z in 0..16 {
                for x in 0..16 {
                    let cell = edited.cell(0, IVec2::new(x, z));
                    let sampled = super::super::sample(&generator, origin.x + x, origin.y + z);
                    total += 1;
                    same += usize::from((cell.top - sampled.top).abs() <= 1.5);
                }
            }
            // Выборка не знает троп и стволов под кронами (в чанках ствол — земля до кроны),
            // и «полублок» у неё бывает там, где в чанке трава.
            assert!(same * 10 >= total * 9, "{column}: {same} из {total}");
        }
    }

    #[test]
    fn tower_roof_and_quarry_keep_their_shape() {
        let generator = TerrainGenerator::new(42);
        let (column, height) = flat_column(&generator);
        let untouched = column_with(&generator, column, |_, _| {});
        let edited = column_with(&generator, column, |chunks, origin| {
            // Башня 2×2 высотой 20 в столбцах (5..7, 5..7).
            for z in 5..7 {
                for x in 5..7 {
                    for y in height + 1..=height + 20 {
                        set_block_in(chunks, IVec3::new(origin.x + x, y, origin.y + z), BlockId::COBBLESTONE);
                    }
                }
            }
            // Крыша 4×4 из досок на высоте +6 над (10..14, 10..14).
            for z in 10..14 {
                for x in 10..14 {
                    set_block_in(chunks, IVec3::new(origin.x + x, height + 6, origin.y + z), BlockId::PLANKS);
                }
            }
        });
        let top = (height + 21) as f32;
        assert_eq!(edited.cell(0, IVec2::new(5, 6)).top, top);
        assert_eq!(edited.cell(0, IVec2::new(5, 6)).block, BlockId::COBBLESTONE);
        assert_eq!(
            edited.cell(0, IVec2::new(12, 12)).top,
            untouched.cell(0, IVec2::new(12, 12)).top
        );
        let roof = edited
            .boxes(0)
            .iter()
            .find(|part| part.block == BlockId::PLANKS)
            .expect("крыша — коробка");
        let origin = column * CHUNK_SIZE as i32;
        assert_eq!(roof.min, IVec3::new(origin.x + 10, height + 6, origin.y + 10));
        assert_eq!(roof.max, IVec3::new(origin.x + 14, height + 7, origin.y + 14));

        // Клетка 4×4 уровня 2: башня — четверть клетки, медиана — земля, башня — коробкой.
        assert_eq!(
            edited.cell(2, IVec2::new(5, 5)).top,
            untouched.cell(2, IVec2::new(5, 5)).top
        );
        let tower = edited
            .boxes(2)
            .iter()
            .find(|part| part.block == BlockId::COBBLESTONE)
            .expect("башня — коробка над клеткой");
        assert_eq!(tower.max.y, height + 21);
        assert_eq!((tower.max - tower.min).x, 2);
        assert_eq!((tower.max - tower.min).z, 2);
        assert!(edited.boxes(TREE_LEVELS).is_empty());

        // Карьер на весь столбец глубиной 20 виден и на уровне выборки в центре клетки.
        let quarry = column_with(&generator, column, |chunks, origin| {
            for z in 0..16 {
                for x in 0..16 {
                    for y in height - 19..=height + 30 {
                        set_block_in(chunks, IVec3::new(origin.x + x, y, origin.y + z), BlockId::AIR);
                    }
                }
            }
        });
        for level in [0, 1, 3, TREE_LEVELS, 6] {
            assert_eq!(quarry.cell(level, IVec2::new(8, 8)).top, (height - 19) as f32, "{level}");
        }
    }

    #[test]
    fn edited_columns_drop_generator_trees_and_fit_u16() {
        let generator = TerrainGenerator::new(42);
        // Плитка уровня 0 с деревом генератора.
        let tile = (0..4096)
            .map(|i| LodTile {
                level: 0,
                pos: IVec2::new(i % 64 - 32, i / 64 - 32),
            })
            .find(|tile| {
                let origin = tile.origin();
                generator
                    .tree_boxes(origin, origin + IVec2::splat(16))
                    .iter()
                    .any(|tree| tree.crown.is_some())
            })
            .expect("нет плитки с деревом");
        let fractional = |mesh: &crate::world::lod::LodMesh| {
            mesh.vertices
                .iter()
                .any(|vertex| vertex.position.iter().any(|c| c.fract() != 0.0 && c.fract() != 0.5 && c.fract() != -0.5))
        };
        // Кроны генератора — коробки с дробными краями (`CROWN_SHRINK`).
        assert!(fractional(&build_tile(&generator, tile, &LodEdits::new())));
        let column = tile.pos;
        let mut edits = LodEdits::new();
        edits.insert(column, Arc::new(column_with(&generator, column, |_, _| {})));
        let mesh = build_tile(&generator, tile, &edits);
        assert!(!fractional(&mesh), "дерево генератора в изменённом столбце");

        // Лес правок по всей плитке уровня 3 не выходит за индексы u16.
        let tile = LodTile {
            level: 3,
            pos: (tile.pos * CHUNK_SIZE as i32).div_euclid(IVec2::splat(LodTile::blocks_at(3))),
        };
        let first = tile.origin() / CHUNK_SIZE as i32;
        let side = LodTile::blocks_at(3) / CHUNK_SIZE as i32;
        let mut edits = LodEdits::new();
        for z in -1..=side {
            for x in -1..=side {
                let column = first + IVec2::new(x, z);
                edits.insert(column, Arc::new(column_with(&generator, column, |_, _| {})));
            }
        }
        for level in 0..=3 {
            let tile = LodTile {
                level,
                pos: tile.origin().div_euclid(IVec2::splat(LodTile::blocks_at(level))),
            };
            let mesh = build_tile(&generator, tile, &edits);
            assert!(mesh.vertices.len() <= u16::MAX as usize + 1, "{level}");
            assert!(!mesh.vertices.is_empty());
        }
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    use crate::world::lod::{LodTile, build_tile};

    /// Сжатие столбца и плитки, где изменены все столбцы:
    /// `cargo test --release bench_lod_edits -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_lod_edits() {
        let generator = TerrainGenerator::new(42);
        // Плитка уровня 3 (8×8 столбцов) с рамкой.
        let columns: Vec<IVec2> = (-1..9)
            .flat_map(|z| (-1..9).map(move |x| IVec2::new(x, z)))
            .collect();
        let (mut generating, mut reducing) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
        let mut edits = LodEdits::new();
        for &column in &columns {
            let started = std::time::Instant::now();
            let chunks = generator.generate_column(column.x, column.y);
            let generated = std::time::Instant::now();
            let edit = EditedColumn::from_chunks(&generator, column, chunks.iter().map(|(pos, chunk)| (*pos, chunk)));
            generating += generated - started;
            reducing += generated.elapsed();
            edits.insert(column, Arc::new(edit));
        }
        let count = columns.len() as u32;
        crate::bench::report_time(
            "сжатие изменённого столбца",
            reducing / count,
            std::time::Duration::from_micros(400),
        );
        println!(
            "генерация столбца без прогрева: {:.3} мс",
            (generating / count).as_secs_f64() * 1000.0
        );
        for level in 0..TREE_LEVELS {
            let tiles: Vec<LodTile> = (0..(8 >> level).max(1))
                .flat_map(|z| (0..(8 >> level).max(1)).map(move |x| LodTile { level, pos: IVec2::new(x, z) }))
                .take(16)
                .collect();
            let started = std::time::Instant::now();
            let mut vertices = 0;
            for &tile in &tiles {
                vertices += build_tile(&generator, tile, &edits).vertices.len();
            }
            crate::bench::report_time(
                &format!("плитка с правками, уровень {level}"),
                started.elapsed() / tiles.len() as u32,
                std::time::Duration::from_millis(6),
            );
            println!("вершин на плитку в среднем {}", vertices / tiles.len());
        }
    }
}
