//! Загрузка и выгрузка столбцов чанков вокруг камеры и поддержание их мешей в актуальном виде.
//! Генерация и мешинг выполняются в рабочих потоках; главный поток только раздаёт задачи
//! и встраивает готовые результаты.

mod jobs;
mod mesh_scheduler;

pub use jobs::{WorldJobResult, WorldTasks, spawn_world_tasks};
pub use mesh_scheduler::MeshScheduler;

use std::collections::{HashMap, HashSet};

use glam::{IVec2, IVec3, Vec3};

use crate::world::{
    WORLD_HEIGHT_CHUNKS, World,
    chunk::{Chunk, ChunkPos},
};
use jobs::{WorldJob, job_priority};

/// Столбцы выгружаются не сразу за радиусом обзора, а с запасом — чтобы при движении
/// вдоль границы они не загружались и не выгружались каждый кадр.
const UNLOAD_MARGIN: i32 = 2;

/// Столбец чанков по координатам `(cx, cz)`.
pub type ColumnPos = IVec2;

pub fn column_of(pos: ChunkPos) -> ColumnPos {
    IVec2::new(pos.0.x, pos.0.z)
}

pub struct ChunkStreamer {
    /// Радиус загрузки в столбцах.
    view_distance: i32,
    loaded: HashSet<ColumnPos>,
    /// Столбцы, отправленные на генерацию.
    requested: HashSet<ColumnPos>,
    center: Option<ColumnPos>,
    /// Изменённые игроком чанки выгруженных столбцов. На этапе сохранений заменится файлами.
    stored: HashMap<ColumnPos, Vec<(ChunkPos, Chunk)>>,
}

impl ChunkStreamer {
    pub fn new(view_distance: i32) -> Self {
        Self {
            view_distance,
            loaded: HashSet::new(),
            requested: HashSet::new(),
            center: None,
            stored: HashMap::new(),
        }
    }

    /// Столбец, вокруг которого сейчас загружается мир.
    pub fn center(&self) -> Option<ColumnPos> {
        self.center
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

    /// При переходе камеры в другой столбец выгружает дальние столбцы, пересчитывает
    /// приоритеты задач, отменяет ставшие ненужными и заказывает недостающие столбцы.
    pub fn update(&mut self, world: &mut World, tasks: &WorldTasks, camera_position: Vec3) {
        let center = column_of(ChunkPos::split(camera_position.floor().as_ivec3()).0);
        if self.center == Some(center) {
            return;
        }
        self.center = Some(center);
        self.unload_far_columns(world, center);

        let mut cancelled = Vec::new();
        let loaded = &self.loaded;
        let keep_limit = self.unload_limit_sq();
        tasks.reprioritize(|job| {
            let keep = match job {
                WorldJob::Generate(column) => {
                    let keep = (*column - center).length_squared() <= keep_limit;
                    if !keep {
                        cancelled.push(*column);
                    }
                    keep
                }
                // Мешинг выгруженного столбца уже не нужен.
                WorldJob::Mesh { pos, .. } => loaded.contains(&column_of(*pos)),
            };
            keep.then(|| job_priority(job, center))
        });
        for column in cancelled {
            self.requested.remove(&column);
        }

        let radius = self.view_distance;
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let column = center + IVec2::new(dx, dz);
                let inside = dx * dx + dz * dz <= radius * radius;
                if inside && !self.loaded.contains(&column) && self.requested.insert(column) {
                    let job = WorldJob::Generate(column);
                    let priority = job_priority(&job, center);
                    tasks.submit(job, priority);
                }
            }
        }
    }

    /// Встраивает сгенерированный столбец, если он всё ещё нужен.
    pub fn on_generated(
        &mut self,
        world: &mut World,
        column: ColumnPos,
        mut chunks: Vec<(ChunkPos, Chunk)>,
    ) {
        if !self.requested.remove(&column) {
            return;
        }
        // Камера могла уйти, пока столбец генерировался.
        if let Some(center) = self.center
            && (column - center).length_squared() > self.unload_limit_sq()
        {
            return;
        }

        // Изменения игрока важнее процедурной основы.
        if let Some(stored) = self.stored.remove(&column) {
            for (pos, chunk) in stored {
                chunks.retain(|(generated, _)| *generated != pos);
                chunks.push((pos, chunk));
            }
        }

        for (pos, chunk) in chunks {
            world.insert_chunk(pos, chunk);
        }
        self.loaded.insert(column);
        mark_neighborhood_dirty(world, column);
    }

    fn unload_limit_sq(&self) -> i32 {
        let limit = self.view_distance + UNLOAD_MARGIN;
        limit * limit
    }

    fn unload_far_columns(&mut self, world: &mut World, center: ColumnPos) {
        let limit_sq = self.unload_limit_sq();
        let far: Vec<_> = self
            .loaded
            .iter()
            .copied()
            .filter(|column| (*column - center).length_squared() > limit_sq)
            .collect();

        for column in far {
            self.unload_column(world, column);
        }
    }

    fn unload_column(&mut self, world: &mut World, column: ColumnPos) {
        let mut modified = Vec::new();
        for cy in 0..WORLD_HEIGHT_CHUNKS {
            let pos = ChunkPos(IVec3::new(column.x, cy, column.y));
            if let Some((chunk, true)) = world.remove_chunk(pos) {
                modified.push((pos, chunk));
            }
        }
        if !modified.is_empty() {
            self.stored.insert(column, modified);
        }

        self.loaded.remove(&column);
        // Соседи перестают быть отрисовываемыми — их меши будут убраны.
        mark_neighborhood_dirty(world, column);
    }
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
    use std::{sync::Arc, time::Duration};

    use super::*;
    use crate::world::{block::BlockId, generation::TerrainGenerator};

    struct Harness {
        world: World,
        streamer: ChunkStreamer,
        scheduler: MeshScheduler,
        tasks: WorldTasks,
    }

    impl Harness {
        fn new(view_distance: i32) -> Self {
            Self {
                world: World::default(),
                streamer: ChunkStreamer::new(view_distance),
                scheduler: MeshScheduler::default(),
                tasks: spawn_world_tasks(Arc::new(TerrainGenerator::new(5))),
            }
        }

        /// Переводит камеру в столбец и ждёт, пока все сгенерированные столбцы встроятся.
        fn move_to(&mut self, column: ColumnPos) {
            let camera = Vec3::new(
                column.x as f32 * 16.0 + 8.0,
                64.0,
                column.y as f32 * 16.0 + 8.0,
            );
            self.streamer.update(&mut self.world, &self.tasks, camera);
            while self.streamer.pending_columns() > 0 {
                match self.tasks.recv_timeout(Duration::from_secs(10)) {
                    Some(WorldJobResult::Generated { column, chunks }) => {
                        self.streamer.on_generated(&mut self.world, column, chunks)
                    }
                    Some(WorldJobResult::Meshed { .. }) => {}
                    None => panic!("генерация не завершилась"),
                }
            }
        }
    }

    #[test]
    fn loads_circle_around_camera() {
        let mut harness = Harness::new(2);
        harness.move_to(IVec2::ZERO);

        // Круг радиуса 2: 13 столбцов.
        assert_eq!(harness.streamer.loaded_columns(), 13);
        assert!(harness.streamer.is_renderable(IVec2::ZERO));
        assert!(!harness.streamer.is_renderable(IVec2::new(2, 0)));
    }

    #[test]
    fn unloads_far_columns_and_their_chunks() {
        let mut harness = Harness::new(2);
        harness.move_to(IVec2::ZERO);
        harness.move_to(IVec2::new(50, 0));

        assert!(!harness.streamer.is_loaded(IVec2::ZERO));
        assert!(harness.world.chunk(ChunkPos(IVec3::ZERO)).is_none());
        assert_eq!(harness.streamer.loaded_columns(), 13);
    }

    #[test]
    fn player_edits_survive_unload_and_reload() {
        let mut harness = Harness::new(2);
        harness.move_to(IVec2::ZERO);

        let pos = IVec3::new(3, 120, 5);
        harness.world.set_block(pos, BlockId::OAK_LOG);

        harness.move_to(IVec2::new(50, 0));
        assert_eq!(harness.world.block(pos), BlockId::AIR);

        harness.move_to(IVec2::ZERO);
        assert_eq!(harness.world.block(pos), BlockId::OAK_LOG);
    }

    #[test]
    fn mesh_results_follow_latest_revision() {
        let mut harness = Harness::new(2);
        harness.move_to(IVec2::ZERO);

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
