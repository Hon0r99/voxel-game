//! Загрузка и выгрузка столбцов чанков вокруг камеры.

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use glam::{IVec2, IVec3, Vec3};

use crate::world::{
    WORLD_HEIGHT_CHUNKS, World,
    chunk::{Chunk, ChunkPos},
    generation::TerrainGenerator,
};

/// Столбцы выгружаются не сразу за радиусом обзора, а с запасом — чтобы при движении
/// вдоль границы они не загружались и не выгружались каждый кадр.
const UNLOAD_MARGIN: i32 = 2;

/// Столбец чанков по координатам `(cx, cz)`.
pub type ColumnPos = IVec2;

pub fn column_of(pos: ChunkPos) -> ColumnPos {
    IVec2::new(pos.0.x, pos.0.z)
}

pub struct ChunkStreamer {
    generator: TerrainGenerator,
    /// Радиус загрузки в столбцах.
    view_distance: i32,
    loaded: HashSet<ColumnPos>,
    /// Столбцы, ожидающие загрузки; ближайший к камере — в конце.
    queue: Vec<ColumnPos>,
    center: Option<ColumnPos>,
    /// Изменённые игроком чанки выгруженных столбцов. На этапе сохранений заменится файлами.
    stored: HashMap<ColumnPos, Vec<(ChunkPos, Chunk)>>,
}

impl ChunkStreamer {
    pub fn new(generator: TerrainGenerator, view_distance: i32) -> Self {
        Self {
            generator,
            view_distance,
            loaded: HashSet::new(),
            queue: Vec::new(),
            center: None,
            stored: HashMap::new(),
        }
    }

    pub fn loaded_columns(&self) -> usize {
        self.loaded.len()
    }

    pub fn pending_columns(&self) -> usize {
        self.queue.len()
    }

    pub fn is_loaded(&self, column: ColumnPos) -> bool {
        self.loaded.contains(&column)
    }

    /// Меш строится, только когда загружены все 8 соседних столбцов: иначе на границе
    /// появились бы грани, которые закроет ещё не сгенерированный сосед.
    pub fn is_renderable(&self, column: ColumnPos) -> bool {
        (-1..=1).all(|dz| (-1..=1).all(|dx| self.is_loaded(column + IVec2::new(dx, dz))))
    }

    /// Выгружает дальние столбцы и загружает ближайшие недостающие в пределах бюджета времени.
    pub fn update(&mut self, world: &mut World, camera_position: Vec3, budget: Duration) {
        let started = Instant::now();
        let center = column_of(ChunkPos::split(camera_position.floor().as_ivec3()).0);

        if self.center != Some(center) {
            self.center = Some(center);
            self.unload_far_columns(world, center);
            self.rebuild_queue(center);
        }

        while started.elapsed() < budget {
            let Some(column) = self.queue.pop() else {
                break;
            };
            if !self.loaded.contains(&column) {
                self.load_column(world, column);
            }
        }
    }

    fn rebuild_queue(&mut self, center: ColumnPos) {
        let radius = self.view_distance;
        self.queue.clear();
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let column = center + IVec2::new(dx, dz);
                if dx * dx + dz * dz <= radius * radius && !self.loaded.contains(&column) {
                    self.queue.push(column);
                }
            }
        }
        // Ближайшие в конец, чтобы `pop` отдавал их первыми.
        self.queue
            .sort_by_key(|column| std::cmp::Reverse((*column - center).length_squared()));
    }

    fn unload_far_columns(&mut self, world: &mut World, center: ColumnPos) {
        let limit = self.view_distance + UNLOAD_MARGIN;
        let far: Vec<_> = self
            .loaded
            .iter()
            .copied()
            .filter(|column| (*column - center).length_squared() > limit * limit)
            .collect();

        for column in far {
            self.unload_column(world, column);
        }
    }

    fn load_column(&mut self, world: &mut World, column: ColumnPos) {
        let mut chunks = self.generator.generate_column(column.x, column.y);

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
        self.mark_neighborhood_dirty(world, column);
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
        self.mark_neighborhood_dirty(world, column);
    }

    fn mark_neighborhood_dirty(&self, world: &mut World, column: ColumnPos) {
        for dz in -1..=1 {
            for dx in -1..=1 {
                world.mark_column_dirty(column + IVec2::new(dx, dz));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::block::BlockId;

    const UNLIMITED: Duration = Duration::from_secs(60);

    fn camera_at_column(column: ColumnPos) -> Vec3 {
        Vec3::new(
            column.x as f32 * 16.0 + 8.0,
            64.0,
            column.y as f32 * 16.0 + 8.0,
        )
    }

    fn streamer(view_distance: i32) -> ChunkStreamer {
        ChunkStreamer::new(TerrainGenerator::new(5), view_distance)
    }

    #[test]
    fn loads_circle_around_camera() {
        let mut world = World::default();
        let mut streamer = streamer(2);
        streamer.update(&mut world, camera_at_column(IVec2::ZERO), UNLIMITED);

        // Круг радиуса 2: 13 столбцов.
        assert_eq!(streamer.loaded_columns(), 13);
        assert_eq!(streamer.pending_columns(), 0);
        assert!(streamer.is_renderable(IVec2::ZERO));
        assert!(!streamer.is_renderable(IVec2::new(2, 0)));
    }

    #[test]
    fn zero_budget_loads_nothing_and_keeps_queue() {
        let mut world = World::default();
        let mut streamer = streamer(2);
        streamer.update(&mut world, camera_at_column(IVec2::ZERO), Duration::ZERO);
        assert_eq!(streamer.loaded_columns(), 0);
        assert_eq!(streamer.pending_columns(), 13);
    }

    #[test]
    fn unloads_far_columns_and_their_chunks() {
        let mut world = World::default();
        let mut streamer = streamer(2);
        streamer.update(&mut world, camera_at_column(IVec2::ZERO), UNLIMITED);
        streamer.update(&mut world, camera_at_column(IVec2::new(50, 0)), UNLIMITED);

        assert!(!streamer.is_loaded(IVec2::ZERO));
        assert!(world.chunk(ChunkPos(IVec3::new(0, 0, 0))).is_none());
        assert_eq!(streamer.loaded_columns(), 13);
    }

    #[test]
    fn player_edits_survive_unload_and_reload() {
        let mut world = World::default();
        let mut streamer = streamer(2);
        streamer.update(&mut world, camera_at_column(IVec2::ZERO), UNLIMITED);

        let pos = IVec3::new(3, 120, 5);
        world.set_block(pos, BlockId::OAK_LOG);

        streamer.update(&mut world, camera_at_column(IVec2::new(50, 0)), UNLIMITED);
        assert_eq!(world.block(pos), BlockId::AIR);

        streamer.update(&mut world, camera_at_column(IVec2::ZERO), UNLIMITED);
        assert_eq!(world.block(pos), BlockId::OAK_LOG);
    }
}
