//! Какие плитки дальнего рельефа нужны вокруг центра загрузки: у каждого уровня детализации
//! своё кольцо (`lod::LodRings`) — от края загруженных чанков (или прошлого уровня) до горизонта.
//! Здесь же сжатые правки игроков (`LodEdits`): столбец с правками сжимается в рабочем потоке,
//! и плитки на его площади строятся заново.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use glam::{IVec2, Vec2};

use super::{
    ColumnPos, EditedColumnChunks,
    jobs::{WorldJob, WorldTasks, job_priority},
};
use crate::world::{
    chunk::{CHUNK_SIZE, Chunk, ChunkPos},
    lod::{self, EditedColumn, LodEdits, LodRings, LodTile},
};

/// Сколько дальних столбцов с правками клиент ждёт от сервера одновременно.
pub const MAX_FAR_REQUESTS: usize = 16;

/// Где нужны плитки, в блоках от середины центрального столбца.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LodReach {
    /// Ближе этого радиуса плиток нет: там чанки (и их тени).
    pub inner: f32,
    /// Плитки, задевающие круг этого радиуса, — только нулевого уровня. Под чанками плитки
    /// нужны лишь дальнему каскаду теней (`shadows::SHADOW_TILES_FROM`) и должны совпадать с
    /// чанками столбец в столбец, иначе неровности рельефа затеняют сами себя; 0 — нет.
    pub fine: f32,
}

impl LodReach {
    /// Плитки от начала полосы перехода `edge − blend` (с запасом в полчанка). С плитками для
    /// теней (`shadow_tiles` — радиус, дальше которого дальний каскад берёт рельеф плитками)
    /// — и под чанками от него, всё ближе края чанков — нулевого уровня.
    pub fn new(edge: f32, blend: f32, shadow_tiles: Option<f32>) -> Self {
        let chunks = (edge - blend - CHUNK_SIZE as f32 / 2.0).max(0.0);
        match shadow_tiles {
            None => Self {
                inner: chunks,
                fine: 0.0,
            },
            Some(from) => Self {
                inner: from.clamp(0.0, chunks),
                fine: (edge - blend).max(0.0),
            },
        }
    }
}

pub struct LodStreamer {
    /// Где нужны плитки.
    reach: LodReach,
    /// Кольца уровней; `None` — дальний рельеф выключен.
    rings: Option<LodRings>,
    center: Option<ColumnPos>,
    needed: HashSet<LodTile>,
    /// Заказанные плитки и ревизия последнего заказа: принимается только она (правка,
    /// пришедшая во время построения, заказывает плитку заново).
    requested: HashMap<LodTile, u64>,
    loaded: HashSet<LodTile>,
    /// Ставшие ненужными плитки, которые ещё на GPU: их убирают, только когда место
    /// закроют новые плитки, — иначе при движении вдали мелькают дыры.
    retiring: HashSet<LodTile>,
    /// Сжатые правки игроков по столбцам.
    edits: LodEdits,
    /// Столбцы, отданные на сжатие, и ревизия последнего заказа.
    compressing: HashMap<ColumnPos, u64>,
    /// Последняя выданная ревизия (общая для плиток и сжатия).
    revision: u64,
    /// Столбцы с правками, о которых сказал сервер (`EditedColumns`), ещё не запрошенные.
    far: HashSet<ColumnPos>,
    /// Дальние столбцы, запрошенные у сервера и ещё без ответа.
    far_pending: HashSet<ColumnPos>,
    /// Пора заново выбрать дальние запросы: сменился центр, пришёл список или ответ.
    far_scan: bool,
}

impl LodStreamer {
    pub fn new() -> Self {
        Self {
            reach: LodReach::default(),
            rings: None,
            center: None,
            needed: HashSet::new(),
            requested: HashMap::new(),
            loaded: HashSet::new(),
            retiring: HashSet::new(),
            edits: LodEdits::new(),
            compressing: HashMap::new(),
            revision: 0,
            far: HashSet::new(),
            far_pending: HashSet::new(),
            far_scan: false,
        }
    }

    /// Где нужны плитки и кольца уровней (`None` — без дальнего рельефа).
    pub fn configure(&mut self, reach: LodReach, rings: Option<LodRings>) {
        if (self.reach, self.rings) == (reach, rings) {
            return;
        }
        self.reach = reach;
        self.rings = rings;
        // Сброс центра заставит `update` пересчитать нужные плитки.
        self.center = None;
    }

    pub fn loaded_tiles(&self) -> usize {
        self.loaded.len() + self.retiring.len()
    }

    /// Заказывает недостающие плитки при смене центра. Возвращает плитки, которые пора
    /// убрать с GPU.
    pub fn update(&mut self, center: Option<ColumnPos>, tasks: &WorldTasks) -> Vec<LodTile> {
        let Some(center) = center else {
            return Vec::new();
        };
        if self.center != Some(center) {
            self.center = Some(center);
            self.far_scan = true;
            self.retarget(center, tasks);
        }
        if self.retiring.is_empty() {
            return Vec::new();
        }
        let removed: Vec<LodTile> = self
            .retiring
            .iter()
            .copied()
            .filter(|&tile| self.rings.is_none() || self.replaced(tile))
            .collect();
        for tile in &removed {
            self.retiring.remove(tile);
        }
        removed
    }

    fn retarget(&mut self, center: ColumnPos, tasks: &WorldTasks) {
        self.needed = match self.rings {
            Some(rings) => tiles_around(center, self.reach, rings)
                .into_iter()
                .collect(),
            None => HashSet::new(),
        };
        let needed = &self.needed;
        // Вернувшиеся в нужные плитки ещё на GPU — заказывать их не надо.
        let back: Vec<LodTile> = self
            .retiring
            .iter()
            .copied()
            .filter(|tile| needed.contains(tile))
            .collect();
        for tile in back {
            self.retiring.remove(&tile);
            self.loaded.insert(tile);
        }
        let missing: Vec<LodTile> = needed
            .iter()
            .copied()
            .filter(|tile| !self.loaded.contains(tile) && !self.requested.contains_key(tile))
            .collect();
        for tile in missing {
            self.submit(tile, center, tasks);
        }
        let needed = &self.needed;
        self.requested.retain(|tile, _| needed.contains(tile));
        let stale: Vec<LodTile> = self
            .loaded
            .iter()
            .copied()
            .filter(|tile| !needed.contains(tile))
            .collect();
        for tile in stale {
            self.loaded.remove(&tile);
            self.retiring.insert(tile);
        }
    }

    /// Заказывает плитку с правками на её площади; прежний заказ этой плитки устаревает.
    fn submit(&mut self, tile: LodTile, center: ColumnPos, tasks: &WorldTasks) {
        self.revision += 1;
        self.requested.insert(tile, self.revision);
        let job = WorldJob::Lod {
            tile,
            revision: self.revision,
            edits: self.edits_for(tile),
        };
        let mut priority = job_priority(&job, center);
        // Плитки только для теней под чанками — после всего, что видно.
        if distances(column_middle(center), tile).1 <= self.reach.fine {
            priority += (self.reach.fine / CHUNK_SIZE as f32).powi(2) as u32 * 3;
        }
        tasks.submit(job, priority);
    }

    /// Правки, которые видит плитка: столбцы на её площади с рамкой в клетку.
    fn edits_for(&self, tile: LodTile) -> LodEdits {
        if self.edits.is_empty() {
            return LodEdits::new();
        }
        let step = tile.step();
        let first = column_of_block(tile.origin() - step);
        let last = column_of_block(tile.origin() + IVec2::splat(tile.blocks() - 1 + step));
        let size = last - first + 1;
        let inside = |column: IVec2| column.cmpge(first).all() && column.cmple(last).all();
        if (size.x * size.y) as usize > self.edits.len() {
            self.edits
                .iter()
                .filter(|(column, _)| inside(**column))
                .map(|(column, edit)| (*column, Arc::clone(edit)))
                .collect()
        } else {
            (first.y..=last.y)
                .flat_map(|z| (first.x..=last.x).map(move |x| IVec2::new(x, z)))
                .filter_map(|column| Some((column, Arc::clone(self.edits.get(&column)?))))
                .collect()
        }
    }

    /// Отдаёт столбец с правками на сжатие (`WorldJob::LodEdit`).
    pub fn compress(&mut self, (column, chunks): EditedColumnChunks, tasks: &WorldTasks) {
        self.revision += 1;
        self.compressing.insert(column, self.revision);
        let job = WorldJob::LodEdit {
            column,
            revision: self.revision,
            chunks,
        };
        let priority = job_priority(&job, self.center.unwrap_or(column));
        tasks.submit(job, priority);
    }

    /// Сервер сообщил столбцы с правками (`EditedColumns`: при входе — все, после каждого
    /// сохранения — изменённые с прошлого): их нужно запросить заново, даже уже сжатые.
    /// Столбец, запрошенный и ещё без ответа, запросится ещё раз после ответа.
    pub fn add_far_columns(&mut self, columns: impl IntoIterator<Item = ColumnPos>) {
        self.far.extend(columns);
        self.far_scan = true;
    }

    /// Дальние столбцы, которые пора запросить у сервера: в горизонте дальнего рельефа,
    /// ближние первыми, не больше `MAX_FAR_REQUESTS` в работе. Загруженные (`loaded`) не
    /// нужны — их правки приходят через подписку и сжимаются при загрузке.
    pub fn take_far_requests(&mut self, loaded: impl Fn(ColumnPos) -> bool) -> Vec<ColumnPos> {
        let (Some(center), Some(rings)) = (self.center, self.rings) else {
            return Vec::new();
        };
        if !std::mem::take(&mut self.far_scan) || self.far.is_empty() {
            return Vec::new();
        }
        self.far.retain(|column| !loaded(*column));
        let free = MAX_FAR_REQUESTS.saturating_sub(self.far_pending.len());
        let horizon = (rings.horizon + 1).pow(2);
        let mut wanted: Vec<ColumnPos> = self
            .far
            .iter()
            .copied()
            .filter(|column| {
                (*column - center).length_squared() <= horizon
                    && !self.far_pending.contains(column)
            })
            .collect();
        wanted.sort_by_key(|column| (*column - center).length_squared());
        wanted.truncate(free);
        for column in &wanted {
            self.far.remove(column);
            self.far_pending.insert(*column);
        }
        wanted
    }

    /// Ответ сервера на дальний запрос: изменённые чанки столбца → сжатие (`WorldJob::LodFar`),
    /// оно заменяет прежнее сжатие столбца. Пустой ответ — правок больше нет: плитки снова
    /// из генератора.
    pub fn on_far_column(
        &mut self,
        column: ColumnPos,
        stored: Vec<(ChunkPos, Chunk)>,
        tasks: &WorldTasks,
    ) {
        if !self.far_pending.remove(&column) {
            return;
        }
        self.far_scan = true;
        if stored.is_empty() {
            self.compressing.remove(&column);
            if self.edits.remove(&column).is_some() {
                self.rebuild_tiles(column, tasks);
            }
            return;
        }
        self.revision += 1;
        self.compressing.insert(column, self.revision);
        let job = WorldJob::LodFar {
            column,
            revision: self.revision,
            stored,
        };
        let priority = job_priority(&job, self.center.unwrap_or(column));
        tasks.submit(job, priority);
    }

    /// Принимает сжатый столбец (только последний заказ) и заказывает заново плитки, которые
    /// его видят.
    pub fn accept_edit(
        &mut self,
        column: ColumnPos,
        revision: u64,
        edit: EditedColumn,
        tasks: &WorldTasks,
    ) {
        if self.compressing.get(&column) != Some(&revision) {
            return;
        }
        self.compressing.remove(&column);
        self.edits.insert(column, Arc::new(edit));
        self.rebuild_tiles(column, tasks);
    }

    /// Заказывает заново нужные загруженные или заказанные плитки, которые видят столбец:
    /// на каждом уровне — площадь столбца с рамкой в клетку.
    fn rebuild_tiles(&mut self, column: ColumnPos, tasks: &WorldTasks) {
        let Some(center) = self.center else {
            return;
        };
        let min = column * CHUNK_SIZE as i32;
        let max = min + IVec2::splat(CHUNK_SIZE as i32 - 1);
        for level in 0..lod::MAX_LEVELS as u8 {
            let cell = 1 << level;
            let first = LodTile::containing(level, min - cell).pos;
            let last = LodTile::containing(level, max + cell).pos;
            for z in first.y..=last.y {
                for x in first.x..=last.x {
                    let tile = LodTile {
                        level,
                        pos: IVec2::new(x, z),
                    };
                    if self.needed.contains(&tile)
                        && (self.loaded.contains(&tile) || self.requested.contains_key(&tile))
                    {
                        self.submit(tile, center, tasks);
                    }
                }
            }
        }
    }

    /// Место ненужной плитки закрыто: нужные плитки на её площади загружены (или их там
    /// нет — там чанки).
    fn replaced(&self, tile: LodTile) -> bool {
        for level in tile.level + 1..lod::MAX_LEVELS as u8 {
            let ancestor = LodTile::containing(level, tile.origin());
            if self.needed.contains(&ancestor) {
                return self.loaded.contains(&ancestor);
            }
        }
        self.covered(tile)
    }

    fn covered(&self, tile: LodTile) -> bool {
        if self.needed.contains(&tile) {
            return self.loaded.contains(&tile);
        }
        tile.level == 0 || tile.children().into_iter().all(|child| self.covered(child))
    }

    /// Принимает готовую плитку, если она всё ещё нужна и построена по последнему заказу.
    pub fn accept(&mut self, tile: LodTile, revision: u64) -> bool {
        if self.requested.get(&tile) != Some(&revision) {
            return false;
        }
        self.requested.remove(&tile);
        if self.needed.contains(&tile) {
            self.loaded.insert(tile);
            true
        } else {
            false
        }
    }
}

/// Столбец чанков, в котором лежит блок (x, z).
fn column_of_block(block: IVec2) -> ColumnPos {
    block.div_euclid(IVec2::splat(CHUNK_SIZE as i32))
}

/// Середина столбца `center` в блоках — центр колец плиток.
fn column_middle(center: ColumnPos) -> Vec2 {
    (center.as_vec2() + 0.5) * CHUNK_SIZE as f32
}

/// Расстояния по горизонтали от `middle` до ближней и дальней точек плитки.
fn distances(middle: Vec2, tile: LodTile) -> (f32, f32) {
    let size = tile.blocks() as f32;
    let min = tile.origin().as_vec2();
    let max = min + Vec2::splat(size);
    let nearest = middle.clamp(min, max).distance(middle);
    let farthest = (middle - min).abs().max((middle - max).abs()).length();
    (nearest, farthest)
}

/// Плитки вокруг центра `center` — квадродерево: плитка самого грубого уровня в круге
/// горизонта делится на четыре более подробные, если заходит в кольцо следующего уровня
/// (или в круг `reach.fine`); плитки целиком ближе `reach.inner` не нужны. Плитки не
/// перекрываются и покрывают весь круг.
pub fn tiles_around(center: ColumnPos, reach: LodReach, rings: LodRings) -> Vec<LodTile> {
    let block = CHUNK_SIZE as f32;
    let middle = column_middle(center);
    let radius = |columns: i32| columns as f32 * block;
    let distances = |tile: LodTile| distances(middle, tile);

    let top = rings.levels() - 1;
    let outer = radius(rings.horizon);
    let span = outer as i32 + LodTile::blocks_at(top);
    let first = LodTile::containing(top, middle.as_ivec2() - span).pos;
    let last = LodTile::containing(top, middle.as_ivec2() + span).pos;
    let mut pending = Vec::new();
    for z in first.y..=last.y {
        for x in first.x..=last.x {
            let tile = LodTile {
                level: top,
                pos: glam::IVec2::new(x, z),
            };
            if distances(tile).0 < outer {
                pending.push(tile);
            }
        }
    }

    let mut tiles = Vec::new();
    while let Some(tile) = pending.pop() {
        let (nearest, farthest) = distances(tile);
        if farthest <= reach.inner {
            continue;
        }
        let split_within = radius(rings.radius(tile.level.saturating_sub(1))).max(reach.fine);
        if tile.level > 0 && nearest < split_within {
            pending.extend(tile.children());
        } else {
            tiles.push(tile);
        }
    }
    tiles
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use glam::IVec2;

    use super::*;

    #[test]
    fn tiles_cover_the_disk_once_and_get_coarser_outward() {
        let rings = LodRings {
            first: 16,
            horizon: 256,
        };
        let reach = |inner| LodReach { inner, fine: 0.0 };
        let tiles = tiles_around(IVec2::ZERO, reach(128.0), rings);
        // Каждая точка круга покрыта ровно одной плиткой (кроме области чанков).
        let mut cover: HashMap<IVec2, u32> = HashMap::new();
        let step = LodTile::blocks_at(0);
        assert_eq!(step, CHUNK_SIZE as i32);
        for tile in &tiles {
            let cells = tile.blocks() / step;
            for z in 0..cells {
                for x in 0..cells {
                    *cover
                        .entry(tile.origin() / step + IVec2::new(x, z))
                        .or_default() += 1;
                }
            }
        }
        assert!(cover.values().all(|&count| count == 1));
        let covered = |x: i32, z: i32| cover.contains_key(&(IVec2::new(x, z) / step));
        assert!(!covered(8, 8), "в области чанков плиток нет");
        assert!(covered(600, 0) && covered(0, -2000) && covered(-3000, 2500));
        assert!(!covered(5000, 0));

        let level_at = |x: i32, z: i32| {
            tiles
                .iter()
                .find(|tile| {
                    let (min, size) = (tile.origin(), tile.blocks());
                    (min.x..min.x + size).contains(&x) && (min.y..min.y + size).contains(&z)
                })
                .map(|tile| tile.level)
        };
        assert_eq!(level_at(200, 0), Some(0));
        assert_eq!(level_at(400, 0), Some(1));
        assert_eq!(level_at(600, 0), Some(2));
        assert_eq!(level_at(1600, 0), Some(3));
        assert_eq!(level_at(3500, 0), Some(4));
        // Чанки дальше ближнего кольца — плиток нулевого уровня нет.
        assert!(
            tiles_around(IVec2::ZERO, reach(600.0), rings)
                .iter()
                .all(|tile| tile.level > 0)
        );
    }

    /// Сжатая правка перестраивает плитку на её площади; плитка прежнего заказа не
    /// принимается.
    #[test]
    fn edits_rebuild_tiles_and_stale_tiles_are_rejected() {
        use std::{
            sync::Arc,
            time::{Duration, Instant},
        };

        use crate::{
            streaming::{WorldJobResult, spawn_world_tasks_with},
            world::{block::BlockId, generation::TerrainGenerator, lod::set_block_in},
        };

        let generator = Arc::new(TerrainGenerator::new(42));
        let tasks = spawn_world_tasks_with("lod-test", Arc::clone(&generator), 2);
        let mut streamer = LodStreamer::new();
        let reach = LodReach {
            inner: 0.0,
            fine: 0.0,
        };
        streamer.configure(reach, Some(LodRings { first: 1, horizon: 2 }));
        streamer.update(Some(IVec2::ZERO), &tasks);
        let tile = LodTile {
            level: 0,
            pos: IVec2::ZERO,
        };
        let first = *streamer.requested.get(&tile).expect("плитка у центра заказана");

        // Ждёт результатов, пока `done` ложно; плитки принимает, правки — тоже.
        let tallest = std::cell::Cell::new(f32::MIN);
        let run = |streamer: &mut LodStreamer, done: &dyn Fn(&LodStreamer) -> bool| {
            let started = Instant::now();
            while !done(streamer) {
                assert!(started.elapsed() < Duration::from_secs(30), "задачи зависли");
                match tasks.recv_timeout(Duration::from_millis(10)) {
                    Some(WorldJobResult::Lod {
                        tile: built,
                        revision,
                        mesh,
                    }) => {
                        if streamer.accept(built, revision) && built == tile {
                            tallest.set(
                                mesh.vertices
                                    .iter()
                                    .map(|vertex| vertex.position[1])
                                    .fold(f32::MIN, f32::max),
                            );
                        }
                    }
                    Some(WorldJobResult::LodEdit {
                        column,
                        revision,
                        edit,
                    }) => streamer.accept_edit(column, revision, *edit, &tasks),
                    _ => {}
                }
            }
        };
        run(&mut streamer, &|streamer| streamer.requested.is_empty());
        assert!(streamer.loaded.contains(&tile));
        let ground = generator.height(8, 8);
        assert!(tallest.get() < (ground + 40) as f32);

        // Башня в центре столбца (0, 0).
        let mut chunks = generator.generate_column(0, 0);
        for y in ground + 1..=ground + 40 {
            set_block_in(&mut chunks, glam::IVec3::new(8, y, 8), BlockId::COBBLESTONE);
        }
        let chunks = chunks
            .into_iter()
            .map(|(pos, chunk)| (pos, Arc::new(chunk)))
            .collect();
        streamer.compress((IVec2::ZERO, chunks), &tasks);
        run(&mut streamer, &|streamer| streamer.compressing.is_empty());
        assert!(streamer.requested.contains_key(&tile), "плитка заказана заново");
        assert!(!streamer.accept(tile, first), "плитка прежнего заказа");
        run(&mut streamer, &|streamer| streamer.requested.is_empty());
        assert_eq!(tallest.get(), (ground + 41) as f32);
    }

    /// Дальние столбцы с правками: запросы в горизонте, ближние первыми, не больше
    /// `MAX_FAR_REQUESTS`; ответ сжимается поверх генерации и попадает в правки.
    #[test]
    fn far_columns_are_requested_nearest_first_and_compressed() {
        use std::{
            sync::Arc,
            time::{Duration, Instant},
        };

        use crate::{
            streaming::{WorldJobResult, spawn_world_tasks_with},
            world::{block::BlockId, generation::TerrainGenerator, lod::set_block_in},
        };

        let generator = Arc::new(TerrainGenerator::new(42));
        let tasks = spawn_world_tasks_with("lod-far-test", Arc::clone(&generator), 2);
        let mut streamer = LodStreamer::new();
        let reach = LodReach {
            inner: 0.0,
            fine: 0.0,
        };
        streamer.configure(
            reach,
            Some(LodRings {
                first: 1,
                horizon: 4,
            }),
        );
        streamer.update(Some(IVec2::ZERO), &tasks);
        let loaded = IVec2::new(1, 0);
        streamer.add_far_columns(
            (-10..=10).flat_map(|z| (-10..=10).map(move |x| IVec2::new(x, z))),
        );

        let requests = streamer.take_far_requests(|column| column == loaded);
        assert_eq!(requests.len(), MAX_FAR_REQUESTS);
        assert!(!requests.contains(&loaded));
        let distance = |column: &IVec2| column.length_squared();
        assert!(requests.windows(2).all(|pair| distance(&pair[0]) <= distance(&pair[1])));
        assert_eq!(requests[0], IVec2::ZERO);
        assert!(
            streamer.take_far_requests(|_| false).is_empty(),
            "все места заняты"
        );

        // Ответ с башней в столбце (0, 0): сервер шлёт только изменённые чанки.
        let ground = generator.height(8, 8);
        let mut chunks = generator.generate_column(0, 0);
        let tower: Vec<glam::IVec3> = (ground + 1..=ground + 40)
            .map(|y| glam::IVec3::new(8, y, 8))
            .collect();
        for &pos in &tower {
            set_block_in(&mut chunks, pos, BlockId::COBBLESTONE);
        }
        chunks.retain(|(pos, _)| tower.iter().any(|block| ChunkPos::split(*block).0 == *pos));
        let tile = LodTile {
            level: 0,
            pos: IVec2::ZERO,
        };
        let before = streamer.requested.get(&tile).copied();
        streamer.on_far_column(IVec2::ZERO, chunks, &tasks);
        let started = Instant::now();
        while !streamer.edits.contains_key(&IVec2::ZERO) {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "сжатие зависло"
            );
            if let Some(WorldJobResult::LodEdit {
                column,
                revision,
                edit,
            }) = tasks.recv_timeout(Duration::from_millis(10))
            {
                streamer.accept_edit(column, revision, *edit, &tasks);
            }
        }
        let after = streamer.requested.get(&tile).copied();
        assert!(after.is_some() && after != before, "плитка заказана заново");

        // Освободилось одно место — ещё один запрос, следующий по удалённости.
        let next = streamer.take_far_requests(|column| column == loaded);
        assert_eq!(next.len(), 1);
        assert!(distance(&next[0]) >= distance(requests.last().unwrap()));

        // Столбец изменился после сохранения: запрос заново; пустой ответ убирает правку.
        streamer.on_far_column(next[0], Vec::new(), &tasks);
        streamer.add_far_columns([IVec2::ZERO]);
        assert_eq!(
            streamer.take_far_requests(|column| column == loaded),
            vec![IVec2::ZERO]
        );
        let before = streamer.requested.get(&tile).copied();
        streamer.on_far_column(IVec2::ZERO, Vec::new(), &tasks);
        assert!(!streamer.edits.contains_key(&IVec2::ZERO));
        let after = streamer.requested.get(&tile).copied();
        assert!(after.is_some() && after != before, "плитка снова из генератора");
    }

    /// Плитки для теней под чанками: до `fine` — только нулевого уровня, покрытие то же.
    #[test]
    fn tiles_under_chunks_are_finest() {
        let rings = LodRings {
            first: 16,
            horizon: 64,
        };
        let reach = LodReach {
            inner: 120.0,
            fine: 420.0,
        };
        let tiles = tiles_around(IVec2::ZERO, reach, rings);
        let middle = column_middle(IVec2::ZERO);
        let mut area = 0;
        for &tile in &tiles {
            let (nearest, farthest) = distances(middle, tile);
            assert!(farthest > reach.inner);
            if nearest < reach.fine {
                assert_eq!(tile.level, 0, "{tile:?}");
            }
            area += tile.blocks() * tile.blocks();
        }
        let coarse = tiles_around(
            IVec2::ZERO,
            LodReach {
                inner: 120.0,
                fine: 0.0,
            },
            rings,
        );
        assert_eq!(
            area,
            coarse
                .iter()
                .map(|tile| tile.blocks() * tile.blocks())
                .sum::<i32>()
        );
        assert!(tiles.len() > coarse.len());
    }
}
