//! Загрузка и выгрузка столбцов чанков вокруг камеры и поддержание их мешей в актуальном виде.
//! Генерация и мешинг выполняются в рабочих потоках, чтение и запись файлов — в отдельном
//! потоке ввода-вывода; главный поток только раздаёт задачи и встраивает готовые результаты.

mod jobs;
mod light_scheduler;
mod lod;
mod mesh_scheduler;

pub use jobs::{WorldJob, WorldJobResult, WorldTasks, spawn_world_tasks, spawn_world_tasks_with};
pub use light_scheduler::LightScheduler;
pub use lod::{LodReach, LodStreamer};
#[cfg(test)]
pub use lod::tiles_around;
pub use mesh_scheduler::MeshScheduler;

use std::{
    collections::HashSet,
    io,
    sync::Arc,
    time::{Duration, Instant},
};

use glam::{IVec2, IVec3, Vec3};

use crate::{
    storage::WorldStorage,
    tasks::TaskPool,
    world::{
        CoordMap, CoordSet, MAX_CHUNK_Y, MIN_CHUNK_Y, World,
        chunk::{Chunk, ChunkPos},
    },
};
use jobs::job_priority;

/// Столбцы выгружаются не сразу за радиусом обзора, а с запасом — чтобы при движении
/// вдоль границы они не загружались и не выгружались каждый кадр.
const UNLOAD_MARGIN: i32 = 2;

/// Сколько ждать записи изменений при выходе.
const FLUSH_TIMEOUT: Duration = Duration::from_secs(10);

/// Столбец чанков по координатам `(cx, cz)`.
pub type ColumnPos = IVec2;

pub fn column_of(pos: ChunkPos) -> ColumnPos {
    IVec2::new(pos.0.x, pos.0.z)
}

/// Изменённые чанки столбца для записи.
type ColumnSave = (ColumnPos, Vec<(ChunkPos, Chunk)>);

/// Столбец и его изменённые чанки.
pub type ColumnChunks = (ColumnPos, Vec<(ChunkPos, Chunk)>);

/// Все чанки столбца с правками игроков — для сжатия в дальний рельеф (`LodStreamer::compress`).
pub type EditedColumnChunks = (ColumnPos, Vec<(ChunkPos, Arc<Chunk>)>);

enum IoJob {
    Load(ColumnPos),
    /// Изменения столбца для клиента сервера (сам столбец в мир не встраивается).
    Read(ColumnPos),
    /// Пачка столбцов: каждый затронутый файл региона перезаписывается один раз.
    Save(Vec<ColumnSave>),
}

enum IoResult {
    Loaded {
        column: ColumnPos,
        result: io::Result<Vec<(ChunkPos, Chunk)>>,
    },
    Read {
        column: ColumnPos,
        result: io::Result<Vec<(ChunkPos, Chunk)>>,
    },
    Saved {
        columns: usize,
        result: io::Result<()>,
    },
}

/// Откуда берутся изменения игроков поверх сгенерированного столбца.
enum Source {
    /// Сохранения мира (одиночная игра до MP5 и сервер).
    Disk {
        /// Один поток и одинаковый приоритет у всех задач — строгий FIFO: чтение столбца,
        /// поставленное после его записи, всегда видит записанные данные.
        io: TaskPool<IoJob, IoResult>,
        /// Столбцы, у которых есть файл на диске или запись уже стоит в очереди.
        saved_columns: HashSet<ColumnPos>,
        pending_saves: usize,
        /// Прочитанные по `read_stored` изменения, ждущие `take_reads`.
        reads: Vec<ColumnChunks>,
    },
    /// Сервер: клиент спрашивает изменения сгенерированного столбца (`take_requests`)
    /// и встраивает ответ (`on_remote_column`). На диск клиент ничего не пишет.
    Remote {
        requests: Vec<ColumnPos>,
        forgotten: Vec<ColumnPos>,
        /// Столбцы с правками, загруженные или выгруженные, — для дальнего рельефа.
        edited: Vec<EditedColumnChunks>,
    },
}

pub struct ChunkStreamer {
    /// Радиус загрузки в столбцах.
    view_distance: i32,
    loaded: CoordSet<ColumnPos>,
    /// Столбцы, заказанные, но ещё не встроенные в мир (генерация или чтение изменений).
    requested: CoordSet<ColumnPos>,
    /// Вокруг чего загружается мир: камера клиента или все игроки сервера. Первый —
    /// главный (по нему считаются приоритеты света и мешинга).
    centers: Vec<ColumnPos>,
    source: Source,
    /// Сгенерированные столбцы, ждущие изменений игроков с диска или с сервера.
    awaiting_load: CoordMap<ColumnPos, Vec<(ChunkPos, Chunk)>>,
}

impl ChunkStreamer {
    pub fn new(view_distance: i32, storage: Arc<WorldStorage>) -> Self {
        let saved_columns = storage.saved_columns().unwrap_or_else(|err| {
            tracing::error!("Не удалось прочитать список сохранённых столбцов: {err}");
            HashSet::new()
        });

        let io = TaskPool::new("io", 1, move |job| match job {
            IoJob::Load(column) => IoResult::Loaded {
                column,
                result: storage.load_column(column),
            },
            IoJob::Read(column) => IoResult::Read {
                column,
                result: storage.load_column(column),
            },
            IoJob::Save(columns) => IoResult::Saved {
                columns: columns.len(),
                result: storage.save_columns(&columns),
            },
        });

        Self::with_source(
            view_distance,
            Source::Disk {
                io,
                saved_columns,
                pending_saves: 0,
                reads: Vec::new(),
            },
        )
    }

    /// Клиент сервера: изменения столбцов приходят по сети, на диск ничего не пишется.
    pub fn remote(view_distance: i32) -> Self {
        Self::with_source(
            view_distance,
            Source::Remote {
                requests: Vec::new(),
                forgotten: Vec::new(),
                edited: Vec::new(),
            },
        )
    }

    fn with_source(view_distance: i32, source: Source) -> Self {
        Self {
            view_distance,
            loaded: CoordSet::default(),
            requested: CoordSet::default(),
            centers: Vec::new(),
            source,
            awaiting_load: CoordMap::default(),
        }
    }

    /// Новый радиус загрузки; применяется на следующем `update`.
    pub fn set_view_distance(&mut self, view_distance: i32) {
        self.view_distance = view_distance;
        // Сброс центров заставит `update` заново выгрузить лишнее и заказать недостающее.
        self.centers.clear();
    }

    /// Столбец, вокруг которого сейчас загружается мир (главный центр).
    pub fn center(&self) -> Option<ColumnPos> {
        self.centers.first().copied()
    }

    pub fn loaded_columns(&self) -> usize {
        self.loaded.len()
    }

    pub fn pending_columns(&self) -> usize {
        self.requested.len()
    }

    pub fn is_loaded(&self, column: ColumnPos) -> bool {
        self.loaded.contains(&column)
    }

    /// Меш строится, только когда загружены все 8 соседних столбцов: иначе на границе
    /// появились бы грани, которые закроет ещё не сгенерированный сосед.
    pub fn is_renderable(&self, column: ColumnPos) -> bool {
        (-1..=1).all(|dz| (-1..=1).all(|dx| self.is_loaded(column + IVec2::new(dx, dz))))
    }

    /// Встраивает результаты ввода-вывода. При переходе камеры в другой столбец выгружает
    /// дальние столбцы, пересчитывает приоритеты задач, отменяет ставшие ненужными
    /// и заказывает недостающие столбцы.
    pub fn update(&mut self, world: &mut World, tasks: &WorldTasks, camera_position: Vec3) {
        self.update_around(world, tasks, &[camera_position]);
    }

    /// Как `update`, но мир держится вокруг нескольких точек (игроки сервера); первая —
    /// главная. Пустой список выгружает всё.
    pub fn update_around(&mut self, world: &mut World, tasks: &WorldTasks, positions: &[Vec3]) {
        self.process_io(world);

        let centers: Vec<ColumnPos> = positions
            .iter()
            .map(|position| column_of(ChunkPos::split(position.floor().as_ivec3()).0))
            .collect();
        if self.centers == centers && !centers.is_empty() {
            return;
        }
        self.centers = centers;
        self.unload_far_columns(world);

        let mut cancelled = Vec::new();
        let loaded = &self.loaded;
        let keep_limit = self.unload_limit_sq();
        let centers = &self.centers;
        tasks.reprioritize(|job| {
            let keep = match job {
                WorldJob::Generate(column) => {
                    let keep = nearest_distance_sq(centers, *column) <= keep_limit;
                    if !keep {
                        cancelled.push(*column);
                    }
                    keep
                }
                // Свет и мешинг выгруженного столбца уже не нужны.
                WorldJob::Light { column, .. } => loaded.contains(column),
                WorldJob::Mesh { pos, .. } => loaded.contains(&column_of(*pos)),
                // Ненужные плитки отбрасывает `LodStreamer` при приёме.
                WorldJob::Lod { .. }
                | WorldJob::LodEdit { .. }
                | WorldJob::LodFar { .. }
                | WorldJob::FoliageTint(_) => true,
            };
            keep.then(|| nearest_priority(job, centers))
        });
        for column in cancelled {
            self.requested.remove(&column);
        }

        let radius = self.view_distance;
        for center in self.centers.clone() {
            for dz in -radius..=radius {
                for dx in -radius..=radius {
                    let column = center + IVec2::new(dx, dz);
                    let inside = dx * dx + dz * dz <= radius * radius;
                    if inside && !self.loaded.contains(&column) && self.requested.insert(column) {
                        let job = WorldJob::Generate(column);
                        let priority = nearest_priority(&job, &self.centers);
                        tasks.submit(job, priority);
                    }
                }
            }
        }
    }

    /// Принимает сгенерированный столбец. Если у него есть изменения игроков,
    /// сначала дочитывает их с диска или спрашивает у сервера.
    pub fn on_generated(
        &mut self,
        world: &mut World,
        column: ColumnPos,
        chunks: Vec<(ChunkPos, Chunk)>,
    ) {
        if !self.requested.contains(&column) {
            return;
        }
        match &mut self.source {
            Source::Disk {
                io, saved_columns, ..
            } => {
                if saved_columns.contains(&column) {
                    self.awaiting_load.insert(column, chunks);
                    io.submit(IoJob::Load(column), 0);
                } else {
                    self.finish_load(world, column, chunks, Vec::new());
                }
            }
            Source::Remote { requests, .. } => {
                self.awaiting_load.insert(column, chunks);
                requests.push(column);
            }
        }
    }

    /// Столбцы, чьи изменения нужно спросить у сервера (`ClientMessage::RequestColumn`).
    pub fn take_requests(&mut self) -> Vec<ColumnPos> {
        match &mut self.source {
            Source::Remote { requests, .. } => std::mem::take(requests),
            Source::Disk { .. } => Vec::new(),
        }
    }

    /// Столбцы, выгруженные или ставшие ненужными, — серверу больше не слать их изменения
    /// (`ClientMessage::ForgetColumn`).
    pub fn take_forgotten(&mut self) -> Vec<ColumnPos> {
        match &mut self.source {
            Source::Remote { forgotten, .. } => std::mem::take(forgotten),
            Source::Disk { .. } => Vec::new(),
        }
    }

    /// Столбцы с правками игроков, пришедшие с сервера или выгруженные после изменений, со
    /// всеми чанками — дальний рельеф сжимает их и рисует правки вдали. Только у клиента.
    pub fn take_edited(&mut self) -> Vec<EditedColumnChunks> {
        match &mut self.source {
            Source::Remote { edited, .. } => std::mem::take(edited),
            Source::Disk { .. } => Vec::new(),
        }
    }

    /// Изменения столбца пришли с сервера.
    pub fn on_remote_column(
        &mut self,
        world: &mut World,
        column: ColumnPos,
        stored: Vec<(ChunkPos, Chunk)>,
    ) {
        match self.awaiting_load.remove(&column) {
            Some(generated) => self.finish_load(world, column, generated, stored),
            // Столбец уже не нужен: пусть сервер не шлёт изменения.
            None => self.forget(column),
        }
    }

    fn forget(&mut self, column: ColumnPos) {
        if let Source::Remote { forgotten, .. } = &mut self.source {
            forgotten.push(column);
        }
    }

    /// Сервер: прочитать сохранённые изменения столбца для клиента. `false` — сохранений
    /// нет, столбец таков, как сгенерирован; `true` — чтение в очереди (после всех записей),
    /// результат вернёт `take_reads`.
    pub fn read_stored(&mut self, column: ColumnPos) -> bool {
        match &mut self.source {
            Source::Disk {
                io, saved_columns, ..
            } if saved_columns.contains(&column) => {
                io.submit(IoJob::Read(column), 0);
                true
            }
            _ => false,
        }
    }

    /// Сервер: столбцы с файлом на диске или записью в очереди.
    pub fn saved_columns(&self) -> impl Iterator<Item = ColumnPos> + '_ {
        let saved = match &self.source {
            Source::Disk { saved_columns, .. } => Some(saved_columns.iter().copied()),
            Source::Remote { .. } => None,
        };
        saved.into_iter().flatten()
    }

    /// Прочитанные по `read_stored` изменения.
    pub fn take_reads(&mut self) -> Vec<ColumnChunks> {
        match &mut self.source {
            Source::Disk { reads, .. } => std::mem::take(reads),
            Source::Remote { .. } => Vec::new(),
        }
    }

    /// Неблокирующий разбор готовых результатов чтения и записи.
    pub fn process_io(&mut self, world: &mut World) {
        loop {
            let result = match &self.source {
                Source::Disk { io, .. } => io.try_recv(),
                Source::Remote { .. } => None,
            };
            let Some(result) = result else {
                break;
            };
            self.handle_io_result(world, result);
        }
    }

    /// Ставит в очередь запись всех изменённых загруженных столбцов, не дожидаясь её.
    pub fn save_loaded(&mut self, world: &World) {
        let columns = world
            .modified_columns()
            .into_iter()
            .filter(|column| self.loaded.contains(column))
            .map(|column| (column, world.modified_chunks_in_column(column)))
            .collect();
        self.save_columns(columns);
    }

    /// Записывает все изменённые загруженные столбцы и ждёт окончания записи. Вызывается при выходе.
    pub fn flush(&mut self, world: &mut World) {
        self.save_loaded(world);

        let started = Instant::now();
        loop {
            let Source::Disk {
                io, pending_saves, ..
            } = &self.source
            else {
                return;
            };
            if *pending_saves == 0 {
                return;
            }
            let remaining = FLUSH_TIMEOUT.saturating_sub(started.elapsed());
            let Some(result) = io.recv_timeout(remaining) else {
                tracing::error!(
                    pending = *pending_saves,
                    "Не все изменения успели записаться на диск"
                );
                return;
            };
            self.handle_io_result(world, result);
        }
    }

    fn handle_io_result(&mut self, world: &mut World, result: IoResult) {
        match result {
            IoResult::Loaded { column, result } => {
                let Some(generated) = self.awaiting_load.remove(&column) else {
                    return;
                };
                let stored = result.unwrap_or_else(|err| {
                    tracing::warn!(
                        ?column,
                        "Сохранение столбца повреждено, используется генерация: {err}"
                    );
                    Vec::new()
                });
                self.finish_load(world, column, generated, stored);
            }
            IoResult::Read { column, result } => {
                let stored = result.unwrap_or_else(|err| {
                    tracing::warn!(?column, "Сохранение столбца повреждено: {err}");
                    Vec::new()
                });
                if let Source::Disk { reads, .. } = &mut self.source {
                    reads.push((column, stored));
                }
            }
            IoResult::Saved { columns, result } => {
                if let Source::Disk { pending_saves, .. } = &mut self.source {
                    *pending_saves -= 1;
                }
                if let Err(err) = result {
                    tracing::error!(columns, "Не удалось сохранить столбцы: {err}");
                }
            }
        }
    }

    fn finish_load(
        &mut self,
        world: &mut World,
        column: ColumnPos,
        mut generated: Vec<(ChunkPos, Chunk)>,
        stored: Vec<(ChunkPos, Chunk)>,
    ) {
        self.requested.remove(&column);
        // Камера могла уйти, пока столбец генерировался или читался.
        if !self.centers.is_empty()
            && nearest_distance_sq(&self.centers, column) > self.unload_limit_sq()
        {
            self.forget(column);
            return;
        }

        // Изменения игрока важнее процедурной основы.
        generated.retain(|(pos, _)| stored.iter().all(|(saved, _)| saved != pos));
        let edited = !stored.is_empty();
        for (pos, chunk) in generated {
            world.insert_chunk(pos, chunk);
        }
        for (pos, chunk) in stored {
            world.insert_modified_chunk(pos, chunk);
        }
        if let (true, Source::Remote { edited: queue, .. }) = (edited, &mut self.source) {
            let chunks = (MIN_CHUNK_Y..MAX_CHUNK_Y)
                .filter_map(|cy| {
                    let pos = ChunkPos(IVec3::new(column.x, cy, column.y));
                    world.chunk_arc(pos).map(|chunk| (pos, chunk))
                })
                .collect();
            queue.push((column, chunks));
        }

        self.loaded.insert(column);
        mark_neighborhood_dirty(world, column);
    }

    fn save_columns(&mut self, columns: Vec<ColumnSave>) {
        let Source::Disk {
            io,
            saved_columns,
            pending_saves,
            ..
        } = &mut self.source
        else {
            return;
        };
        if columns.is_empty() {
            return;
        }
        saved_columns.extend(columns.iter().map(|(column, _)| *column));
        *pending_saves += 1;
        io.submit(IoJob::Save(columns), 0);
    }

    fn unload_limit_sq(&self) -> i32 {
        let limit = self.view_distance + UNLOAD_MARGIN;
        limit * limit
    }

    fn unload_far_columns(&mut self, world: &mut World) {
        let limit_sq = self.unload_limit_sq();
        let far: Vec<_> = self
            .loaded
            .iter()
            .copied()
            .filter(|column| nearest_distance_sq(&self.centers, *column) > limit_sq)
            .collect();

        let saves = far
            .into_iter()
            .filter_map(|column| self.unload_column(world, column))
            .collect();
        self.save_columns(saves);
    }

    /// Убирает столбец из мира; возвращает его изменённые чанки для записи. У клиента
    /// изменённый столбец со всеми чанками уходит в `take_edited`.
    fn unload_column(&mut self, world: &mut World, column: ColumnPos) -> Option<ColumnSave> {
        let mut modified = Vec::new();
        let mut all = Vec::new();
        let mut changed_any = false;
        let remote = matches!(self.source, Source::Remote { .. });
        for cy in MIN_CHUNK_Y..MAX_CHUNK_Y {
            let pos = ChunkPos(IVec3::new(column.x, cy, column.y));
            let Some((chunk, changed)) = world.remove_chunk(pos) else {
                continue;
            };
            if remote {
                changed_any |= changed;
                all.push((pos, Arc::new(chunk)));
            } else if changed {
                modified.push((pos, chunk));
            }
        }
        if let (true, Source::Remote { edited, .. }) = (changed_any, &mut self.source) {
            edited.push((column, all));
        }
        self.loaded.remove(&column);
        self.forget(column);
        world.remove_column_light(column);
        // Соседи перестают быть отрисовываемыми — их меши будут убраны.
        mark_neighborhood_dirty(world, column);
        (!modified.is_empty()).then_some((column, modified))
    }
}

/// Квадрат расстояния до ближайшего центра; без центров — бесконечность (всё выгружается).
fn nearest_distance_sq(centers: &[ColumnPos], column: ColumnPos) -> i32 {
    centers
        .iter()
        .map(|center| (column - *center).length_squared())
        .min()
        .unwrap_or(i32::MAX)
}

/// Приоритет задачи по ближайшему центру.
fn nearest_priority(job: &WorldJob, centers: &[ColumnPos]) -> u32 {
    centers
        .iter()
        .map(|center| job_priority(job, *center))
        .min()
        .unwrap_or(u32::MAX)
}

fn mark_neighborhood_dirty(world: &mut World, column: ColumnPos) {
    for dz in -1..=1 {
        for dx in -1..=1 {
            world.mark_column_dirty(column + IVec2::new(dx, dz));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::{
        storage::tests::TempDir,
        world::{block::BlockId, generation::TerrainGenerator},
    };

    struct Harness {
        world: World,
        streamer: ChunkStreamer,
        light_scheduler: LightScheduler,
        scheduler: MeshScheduler,
        tasks: WorldTasks,
    }

    impl Harness {
        fn new(view_distance: i32, save_dir: &Path) -> Self {
            let storage = Arc::new(WorldStorage::open(save_dir).unwrap());
            Self {
                world: World::default(),
                streamer: ChunkStreamer::new(view_distance, storage),
                light_scheduler: LightScheduler::default(),
                scheduler: MeshScheduler::default(),
                tasks: spawn_world_tasks(Arc::new(TerrainGenerator::new(5))),
            }
        }

        /// Переводит камеру в столбец и ждёт, пока все заказанные столбцы встроятся.
        fn move_to(&mut self, column: ColumnPos) {
            let camera = Vec3::new(
                column.x as f32 * 16.0 + 8.0,
                64.0,
                column.y as f32 * 16.0 + 8.0,
            );
            self.streamer.update(&mut self.world, &self.tasks, camera);
            self.wait_for_columns();
        }

        fn wait_for_columns(&mut self) {
            let started = Instant::now();
            while self.streamer.pending_columns() > 0 {
                assert!(
                    started.elapsed() < Duration::from_secs(20),
                    "загрузка зависла"
                );
                if let Some(WorldJobResult::Generated { column, chunks }) =
                    self.tasks.recv_timeout(Duration::from_millis(10))
                {
                    self.streamer.on_generated(&mut self.world, column, chunks);
                }
                self.streamer.process_io(&mut self.world);
            }
        }
    }

    impl Harness {
        /// Пересчитывает свет всех помеченных столбцов и ждёт результатов.
        fn compute_light(&mut self) {
            self.light_scheduler.dispatch(
                &mut self.world,
                &self.streamer,
                &self.tasks,
                Duration::from_secs(10),
            );
            while self.light_scheduler.in_flight() > 0 {
                match self.tasks.recv_timeout(Duration::from_secs(10)) {
                    Some(WorldJobResult::Lit {
                        column,
                        revision,
                        light,
                    }) => {
                        if self.light_scheduler.accept(column, revision) {
                            self.world.set_column_light(column, light);
                        }
                    }
                    Some(_) => {}
                    None => panic!("свет не посчитался"),
                }
            }
        }
    }

    /// Замер главного потока при загрузке мира: кадры как в `App::update_world`
    /// (те же бюджеты), время каждой фазы и всей загрузки. Запуск:
    /// `cargo test --release bench_streaming_frames -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_streaming_frames() {
        let view_distance = std::env::var("VIEW_DISTANCE")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(32);
        let dir = TempDir::new();
        let mut harness = Harness::new(view_distance, &dir.0);
        let frame = Duration::from_micros(8333);
        let mut phases = [Duration::ZERO; 4];
        let mut worst = [Duration::ZERO; 4];
        let mut frames = Vec::new();
        let mut meshes = 0usize;
        let started = Instant::now();
        let mut camera = Vec3::new(8.0, 64.0, 8.0);
        let mut moved_at = None;
        // Когда пришёл последний результат каждого вида и сколько их было.
        let mut last = [Duration::ZERO; 3];
        let mut counts = [0usize; 3];

        loop {
            let frame_start = Instant::now();
            let mut timings = [Duration::ZERO; 4];
            let mut lap = Instant::now();
            let mut mark = |slot: usize, lap: &mut Instant| {
                timings[slot] = lap.elapsed();
                *lap = Instant::now();
            };

            harness
                .streamer
                .update(&mut harness.world, &harness.tasks, camera);
            mark(0, &mut lap);
            let results_started = Instant::now();
            while results_started.elapsed() < Duration::from_millis(3) {
                let Some(result) = harness.tasks.try_recv() else {
                    break;
                };
                let kind = match &result {
                    WorldJobResult::Generated { .. } => 0,
                    WorldJobResult::Lit { .. } => 1,
                    WorldJobResult::Meshed { .. } => 2,
                    WorldJobResult::Lod { .. }
                    | WorldJobResult::LodEdit { .. }
                    | WorldJobResult::FoliageTint { .. } => continue,
                };
                if moved_at.is_none() {
                    last[kind] = started.elapsed();
                    counts[kind] += 1;
                }
                match result {
                    WorldJobResult::Generated { column, chunks } => {
                        harness
                            .streamer
                            .on_generated(&mut harness.world, column, chunks);
                    }
                    WorldJobResult::Lit {
                        column,
                        revision,
                        light,
                    } => {
                        if harness.light_scheduler.accept(column, revision)
                            && harness.streamer.is_loaded(column)
                        {
                            harness.world.set_column_light(column, light);
                        }
                    }
                    WorldJobResult::Meshed { pos, revision, .. } => {
                        if harness.scheduler.accept(pos, revision) {
                            meshes += 1;
                        }
                    }
                    WorldJobResult::Lod { .. }
                    | WorldJobResult::LodEdit { .. }
                    | WorldJobResult::FoliageTint { .. } => {}
                }
            }
            mark(1, &mut lap);
            harness.light_scheduler.dispatch(
                &mut harness.world,
                &harness.streamer,
                &harness.tasks,
                Duration::from_millis(1),
            );
            mark(2, &mut lap);
            harness.scheduler.dispatch(
                &mut harness.world,
                &harness.streamer,
                &harness.tasks,
                Duration::from_millis(2),
            );
            mark(3, &mut lap);

            for slot in 0..4 {
                phases[slot] += timings[slot];
                worst[slot] = worst[slot].max(timings[slot]);
            }
            let spent = frame_start.elapsed();
            frames.push(spent);

            let idle = harness.streamer.pending_columns() == 0
                && harness.light_scheduler.in_flight() == 0
                && harness.scheduler.in_flight() == 0
                && harness.world.light_dirty_count() == 0
                && harness.world.dirty_count() == 0;
            if idle {
                match moved_at {
                    None => {
                        eprintln!(
                            "загрузка дальности {view_distance}: {:?}, столбцов {}, чанков {}, мешей {meshes}",
                            started.elapsed(),
                            harness.streamer.loaded_columns(),
                            harness.world.chunk_count(),
                        );
                        eprintln!(
                            "последние результаты: генерация {:?} ({}), свет {:?} ({}), меши {:?} ({})",
                            last[0], counts[0], last[1], counts[1], last[2], counts[2]
                        );
                        let memory = harness.world.memory_usage();
                        eprintln!(
                            "память: блоки {:.1} МБ, свет {:.1} МБ",
                            memory.blocks as f64 / 1048576.0,
                            memory.light as f64 / 1048576.0
                        );
                        // Цели — для дальности 32 (по умолчанию).
                        crate::bench::report_time(
                            "загрузка дальности 32",
                            started.elapsed(),
                            Duration::from_millis(1500),
                        );
                        crate::bench::report(
                            "память блоков и света",
                            (memory.blocks + memory.light) as f64 / 1048576.0,
                            100.0,
                            "МБ",
                        );
                        // Перелёт на 8 столбцов: догрузка полосы.
                        camera.x += 8.0 * 16.0;
                        moved_at = Some(Instant::now());
                    }
                    Some(moved) => {
                        eprintln!("догрузка после сдвига на 8 столбцов: {:?}", moved.elapsed());
                        break;
                    }
                }
            }
            assert!(
                started.elapsed() < Duration::from_secs(300),
                "загрузка зависла"
            );
            // `sleep` при загруженных рабочими потоками ядрах просыпается с опозданием
            // в десятки миллисекунд, а настоящий кадр задаёт vsync.
            while frame_start.elapsed() < frame {
                std::thread::yield_now();
            }
        }

        frames.sort();
        let percentile = |p: f32| frames[((frames.len() - 1) as f32 * p) as usize];
        eprintln!(
            "кадров {}, главный поток: медиана {:?}, p99 {:?}, максимум {:?}",
            frames.len(),
            percentile(0.5),
            percentile(0.99),
            frames.last().unwrap(),
        );
        crate::bench::report_time(
            "p99 главного потока при загрузке",
            percentile(0.99),
            Duration::from_millis(7),
        );
        for (name, slot) in [
            ("streamer", 0),
            ("результаты", 1),
            ("свет", 2),
            ("мешинг", 3),
        ] {
            eprintln!(
                "  {name}: всего {:?}, максимум за кадр {:?}",
                phases[slot], worst[slot]
            );
        }
    }

    #[test]
    fn light_is_computed_only_for_columns_with_loaded_neighbors() {
        let dir = TempDir::new();
        let mut harness = Harness::new(2, &dir.0);
        harness.move_to(IVec2::ZERO);
        harness.compute_light();

        assert!(harness.world.column_light(IVec2::ZERO).is_some());
        assert!(harness.world.column_light(IVec2::new(2, 0)).is_none());
        assert_eq!(harness.world.light_dirty_count(), 0);
    }

    #[test]
    fn loads_circle_around_camera() {
        let dir = TempDir::new();
        let mut harness = Harness::new(2, &dir.0);
        harness.move_to(IVec2::ZERO);

        // Круг радиуса 2: 13 столбцов.
        assert_eq!(harness.streamer.loaded_columns(), 13);
        assert!(harness.streamer.is_renderable(IVec2::ZERO));
        assert!(!harness.streamer.is_renderable(IVec2::new(2, 0)));
    }

    #[test]
    fn unloads_far_columns_and_their_chunks() {
        let dir = TempDir::new();
        let mut harness = Harness::new(2, &dir.0);
        harness.move_to(IVec2::ZERO);
        harness.move_to(IVec2::new(50, 0));

        assert!(!harness.streamer.is_loaded(IVec2::ZERO));
        assert!(harness.world.chunk(ChunkPos(IVec3::ZERO)).is_none());
        assert_eq!(harness.streamer.loaded_columns(), 13);
    }

    #[test]
    fn keeps_columns_around_every_center() {
        let dir = TempDir::new();
        let mut harness = Harness::new(2, &dir.0);
        let at = |column: IVec2| {
            Vec3::new(
                column.x as f32 * 16.0 + 8.0,
                64.0,
                column.y as f32 * 16.0 + 8.0,
            )
        };
        let (a, b) = (IVec2::ZERO, IVec2::new(40, 0));
        harness
            .streamer
            .update_around(&mut harness.world, &harness.tasks, &[at(a), at(b)]);
        harness.wait_for_columns();
        assert_eq!(harness.streamer.loaded_columns(), 26);
        assert!(harness.streamer.is_loaded(a) && harness.streamer.is_loaded(b));

        // Второй игрок ушёл — его область выгружается, первая остаётся.
        harness
            .streamer
            .update_around(&mut harness.world, &harness.tasks, &[at(a)]);
        assert_eq!(harness.streamer.loaded_columns(), 13);
        assert!(!harness.streamer.is_loaded(b));
    }

    #[test]
    fn stored_columns_are_read_after_their_saves() {
        let dir = TempDir::new();
        let mut harness = Harness::new(2, &dir.0);
        harness.move_to(IVec2::ZERO);
        let pos = IVec3::new(3, 120, 5);
        harness.world.set_block(pos, BlockId::OAK_LOG);
        // Выгрузка ставит запись в очередь; чтение после неё видит правку.
        harness.move_to(IVec2::new(50, 0));
        assert!(!harness.streamer.read_stored(IVec2::new(1, 1)));
        assert!(harness.streamer.read_stored(IVec2::ZERO));
        let started = Instant::now();
        let reads = loop {
            harness.streamer.process_io(&mut harness.world);
            let reads = harness.streamer.take_reads();
            if !reads.is_empty() {
                break reads;
            }
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "чтение зависло"
            );
            std::thread::yield_now();
        };
        let (column, chunks) = &reads[0];
        assert_eq!(*column, IVec2::ZERO);
        let (chunk_pos, local) = ChunkPos::split(pos);
        let (_, chunk) = chunks.iter().find(|(p, _)| *p == chunk_pos).unwrap();
        assert_eq!(chunk.get_local(local), BlockId::OAK_LOG);
    }

    #[test]
    fn remote_streamer_asks_server_for_edits() {
        let mut streamer = ChunkStreamer::remote(1);
        let mut world = World::default();
        let tasks = spawn_world_tasks(Arc::new(TerrainGenerator::new(5)));
        streamer.update(&mut world, &tasks, Vec3::new(8.0, 64.0, 8.0));
        let mut requested = Vec::new();
        let started = Instant::now();
        while requested.len() < 5 {
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "генерация зависла"
            );
            if let Some(WorldJobResult::Generated { column, chunks }) =
                tasks.recv_timeout(Duration::from_millis(10))
            {
                streamer.on_generated(&mut world, column, chunks);
            }
            requested.extend(streamer.take_requests());
        }
        // Пока сервер не ответил, столбцы не встроены.
        assert_eq!(streamer.loaded_columns(), 0);
        let pos = IVec3::new(2, 200, 2);
        let (chunk_pos, local) = ChunkPos::split(pos);
        let mut chunk = Chunk::default();
        chunk.set_local(local, BlockId::GLASS);
        for column in requested {
            let stored = if column == IVec2::ZERO {
                vec![(chunk_pos, chunk.clone())]
            } else {
                Vec::new()
            };
            streamer.on_remote_column(&mut world, column, stored);
        }
        assert_eq!(streamer.loaded_columns(), 5);
        assert_eq!(world.block(pos), BlockId::GLASS);
        // Столбец с правками с сервера — в дальний рельеф, со всеми чанками мира (пустых из
        // воздуха мир не хранит: при сжатии нет чанка — воздух).
        let edited = streamer.take_edited();
        assert_eq!(edited.len(), 1);
        assert_eq!(edited[0].0, IVec2::ZERO);
        assert!(edited[0].1.len() > 1);
        assert!(edited[0].1.iter().any(|(at, _)| *at == chunk_pos));
        // Правка в столбце без правок с сервера.
        world.set_block(IVec3::new(20, 150, 3), BlockId::GLASS);

        // Ушли далеко: выгруженные столбцы больше не нужны серверу.
        streamer.update(&mut world, &tasks, Vec3::new(800.0, 64.0, 8.0));
        let mut forgotten = streamer.take_forgotten();
        forgotten.sort_by_key(|column| (column.x, column.y));
        assert_eq!(forgotten.len(), 5);
        assert!(streamer.take_requests().is_empty());
        // Выгруженные столбцы с правками — снова на сжатие, остальные — нет.
        let mut unloaded: Vec<ColumnPos> =
            streamer.take_edited().into_iter().map(|(column, _)| column).collect();
        unloaded.sort_by_key(|column| (column.x, column.y));
        assert_eq!(unloaded, [IVec2::ZERO, IVec2::new(1, 0)]);
    }

    #[test]
    fn player_edits_survive_unload_and_reload() {
        let dir = TempDir::new();
        let mut harness = Harness::new(2, &dir.0);
        harness.move_to(IVec2::ZERO);

        let pos = IVec3::new(3, 120, 5);
        harness.world.set_block(pos, BlockId::OAK_LOG);

        harness.move_to(IVec2::new(50, 0));
        assert_eq!(harness.world.block(pos), BlockId::AIR);

        harness.move_to(IVec2::ZERO);
        assert_eq!(harness.world.block(pos), BlockId::OAK_LOG);
    }

    #[test]
    fn edits_from_earlier_session_are_kept_with_new_edits() {
        let dir = TempDir::new();
        let first = IVec3::new(3, 120, 5);
        let second = IVec3::new(4, 20, 6);
        {
            let mut harness = Harness::new(2, &dir.0);
            harness.move_to(IVec2::ZERO);
            harness.world.set_block(first, BlockId::OAK_LOG);
            harness.streamer.flush(&mut harness.world);
        }

        // Вторая сессия: правка другого чанка того же столбца не должна стереть первую.
        {
            let mut harness = Harness::new(2, &dir.0);
            harness.move_to(IVec2::ZERO);
            assert_eq!(harness.world.block(first), BlockId::OAK_LOG);
            harness.world.set_block(second, BlockId::GRAVEL);
            harness.streamer.flush(&mut harness.world);
        }

        let mut harness = Harness::new(2, &dir.0);
        harness.move_to(IVec2::ZERO);
        assert_eq!(harness.world.block(first), BlockId::OAK_LOG);
        assert_eq!(harness.world.block(second), BlockId::GRAVEL);
    }

    #[test]
    fn mesh_results_follow_latest_revision() {
        let dir = TempDir::new();
        let mut harness = Harness::new(2, &dir.0);
        harness.move_to(IVec2::ZERO);
        harness.compute_light();

        // Две отправки подряд: принимается только последняя ревизия.
        let pos = ChunkPos(IVec3::new(0, 3, 0));
        harness
            .world
            .set_block(IVec3::new(1, 50, 1), BlockId::STONE);
        let budget = Duration::from_secs(10);
        harness.scheduler.dispatch(
            &mut harness.world,
            &harness.streamer,
            &harness.tasks,
            budget,
        );
        harness
            .world
            .set_block(IVec3::new(2, 50, 1), BlockId::STONE);
        harness.scheduler.dispatch(
            &mut harness.world,
            &harness.streamer,
            &harness.tasks,
            budget,
        );

        let mut accepted = Vec::new();
        while harness.scheduler.in_flight() > 0 {
            match harness.tasks.recv_timeout(Duration::from_secs(10)) {
                Some(WorldJobResult::Meshed {
                    pos: meshed,
                    revision,
                    ..
                }) => {
                    if harness.scheduler.accept(meshed, revision) && meshed == pos {
                        accepted.push(revision);
                    }
                }
                Some(_) => {}
                None => panic!("мешинг не завершился"),
            }
        }
        assert_eq!(accepted.len(), 1);
    }
}
