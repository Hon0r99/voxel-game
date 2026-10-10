pub mod block;
pub mod chunk;
pub mod generation;
pub mod meshing;
pub mod noise;
pub mod raycast;

use std::collections::{HashMap, HashSet};

use glam::{IVec2, IVec3};

use block::BlockId;
use chunk::{CHUNK_SIZE, Chunk, ChunkPos};

/// Высота мира в чанках; блоки вне `0..WORLD_HEIGHT` не хранятся.
pub const WORLD_HEIGHT_CHUNKS: i32 = 8;
pub const WORLD_HEIGHT: i32 = WORLD_HEIGHT_CHUNKS * CHUNK_SIZE as i32;

const FACE_NEIGHBORS: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

/// Загруженные чанки мира. Данные блоков — источник истины: любое изменение только
/// помечает чанки «грязными», а меши перестраиваются отдельно по этому списку.
/// Для отсутствующего чанка «перестройка» означает удаление его меша.
#[derive(Default)]
pub struct World {
    chunks: HashMap<ChunkPos, Chunk>,
    dirty: HashSet<ChunkPos>,
    /// Чанки, изменённые игроком: их нельзя просто выбросить при выгрузке.
    modified: HashSet<ChunkPos>,
}

impl World {
    pub fn chunk(&self, pos: ChunkPos) -> Option<&Chunk> {
        self.chunks.get(&pos)
    }

    pub fn chunk_count(&self) -> usize {
        self.chunks.len()
    }

    /// Блок по мировым координатам. В незагруженных чанках — воздух.
    pub fn block(&self, pos: IVec3) -> BlockId {
        let (chunk_pos, local) = ChunkPos::split(pos);
        self.chunks
            .get(&chunk_pos)
            .map_or(BlockId::AIR, |chunk| chunk.get_local(local))
    }

    /// Добавляет чанк. Соседи тоже помечаются: их граничные грани могли стать закрытыми.
    pub fn insert_chunk(&mut self, pos: ChunkPos, chunk: Chunk) {
        self.chunks.insert(pos, chunk);
        self.modified.remove(&pos);
        self.dirty.insert(pos);
        for offset in FACE_NEIGHBORS {
            self.mark_dirty_if_loaded(pos.offset(offset));
        }
    }

    /// Добавляет чанк, который уже отличается от процедурной основы (например, прочитан с диска):
    /// при следующем сохранении столбца он должен попасть в файл вместе с новыми изменениями.
    pub fn insert_modified_chunk(&mut self, pos: ChunkPos, chunk: Chunk) {
        self.insert_chunk(pos, chunk);
        self.modified.insert(pos);
    }

    /// Изменённые чанки столбца — то, что нужно записать на диск.
    pub fn modified_chunks_in_column(&self, column: IVec2) -> Vec<(ChunkPos, Chunk)> {
        (0..WORLD_HEIGHT_CHUNKS)
            .map(|cy| ChunkPos(IVec3::new(column.x, cy, column.y)))
            .filter(|pos| self.modified.contains(pos))
            .filter_map(|pos| Some((pos, self.chunks.get(&pos)?.clone())))
            .collect()
    }

    /// Столбцы, в которых есть изменённые чанки.
    pub fn modified_columns(&self) -> HashSet<IVec2> {
        self.modified
            .iter()
            .map(|pos| IVec2::new(pos.0.x, pos.0.z))
            .collect()
    }

    /// Убирает чанк из мира. Возвращает его и признак изменения игроком.
    pub fn remove_chunk(&mut self, pos: ChunkPos) -> Option<(Chunk, bool)> {
        let chunk = self.chunks.remove(&pos)?;
        self.dirty.insert(pos);
        Some((chunk, self.modified.remove(&pos)))
    }

    /// Помечает все загруженные чанки столбца, например когда меняется загруженность соседей.
    pub fn mark_column_dirty(&mut self, column: IVec2) {
        for cy in 0..WORLD_HEIGHT_CHUNKS {
            self.mark_dirty_if_loaded(ChunkPos(IVec3::new(column.x, cy, column.y)));
        }
    }

    /// Изменение блока игроком. Блоки за пределами высоты мира игнорируются.
    pub fn set_block(&mut self, pos: IVec3, block: BlockId) {
        if !(0..WORLD_HEIGHT).contains(&pos.y) {
            return;
        }
        let (chunk_pos, local) = ChunkPos::split(pos);

        let Some(chunk) = self.chunks.get_mut(&chunk_pos) else {
            if block != BlockId::AIR {
                let mut chunk = Chunk::default();
                chunk.set_local(local, block);
                self.insert_chunk(chunk_pos, chunk);
                self.modified.insert(chunk_pos);
            }
            return;
        };

        if chunk.get_local(local) == block {
            return;
        }
        chunk.set_local(local, block);
        self.modified.insert(chunk_pos);
        self.dirty.insert(chunk_pos);

        // Блок на границе участвует в меше соседнего чанка.
        let last = CHUNK_SIZE as i32 - 1;
        for axis in 0..3 {
            let mut offset = IVec3::ZERO;
            if local[axis] == 0 {
                offset[axis] = -1;
            } else if local[axis] == last {
                offset[axis] = 1;
            } else {
                continue;
            }
            self.mark_dirty_if_loaded(chunk_pos.offset(offset));
        }
    }

    fn mark_dirty_if_loaded(&mut self, pos: ChunkPos) {
        if self.chunks.contains_key(&pos) {
            self.dirty.insert(pos);
        }
    }

    /// Чанки, требующие перестройки меша, от ближайших к `center` к дальним.
    pub fn dirty_chunks_by_distance(&self, center: ChunkPos) -> Vec<ChunkPos> {
        let mut dirty: Vec<_> = self.dirty.iter().copied().collect();
        dirty.sort_by_key(|pos| (pos.0 - center.0).length_squared());
        dirty
    }

    pub fn dirty_count(&self) -> usize {
        self.dirty.len()
    }

    pub fn mark_clean(&mut self, pos: ChunkPos) {
        self.dirty.remove(&pos);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean_world_with_chunks(positions: &[IVec3]) -> World {
        let mut world = World::default();
        for &pos in positions {
            world.insert_chunk(ChunkPos(pos), Chunk::default());
        }
        world.dirty.clear();
        world
    }

    #[test]
    fn block_coordinates_map_to_chunks_with_negative_positions() {
        let (chunk, local) = ChunkPos::split(IVec3::new(-1, 16, 31));
        assert_eq!(chunk, ChunkPos(IVec3::new(-1, 1, 1)));
        assert_eq!(local, IVec3::new(15, 0, 15));
    }

    #[test]
    fn set_block_creates_missing_chunk() {
        let mut world = World::default();
        world.set_block(IVec3::new(-5, 3, 40), BlockId::STONE);
        assert_eq!(world.block(IVec3::new(-5, 3, 40)), BlockId::STONE);
        assert_eq!(world.chunk_count(), 1);
    }

    #[test]
    fn interior_edit_marks_only_its_chunk() {
        let mut world = clean_world_with_chunks(&[IVec3::ZERO, IVec3::X]);
        world.set_block(IVec3::new(5, 5, 5), BlockId::STONE);
        assert_eq!(
            world.dirty_chunks_by_distance(ChunkPos(IVec3::ZERO)),
            [ChunkPos(IVec3::ZERO)]
        );
    }

    #[test]
    fn border_edit_marks_loaded_neighbor() {
        let mut world = clean_world_with_chunks(&[IVec3::ZERO, IVec3::X]);
        world.set_block(IVec3::new(15, 5, 0), BlockId::STONE);
        // Сосед по +X загружен и помечается; соседа по -Z нет — он пропускается.
        assert_eq!(
            world.dirty_chunks_by_distance(ChunkPos(IVec3::ZERO)),
            [ChunkPos(IVec3::ZERO), ChunkPos(IVec3::X)]
        );
    }

    #[test]
    fn edits_mark_chunk_modified_and_removal_reports_it() {
        let mut world = clean_world_with_chunks(&[IVec3::ZERO, IVec3::X]);
        world.set_block(IVec3::new(1, 1, 1), BlockId::STONE);

        let (_, modified) = world.remove_chunk(ChunkPos(IVec3::ZERO)).unwrap();
        assert!(modified);
        let (_, modified) = world.remove_chunk(ChunkPos(IVec3::X)).unwrap();
        assert!(!modified);
        // Удалённые чанки помечены, чтобы их меши были убраны.
        assert_eq!(
            world.dirty_chunks_by_distance(ChunkPos(IVec3::ZERO)).len(),
            2
        );
    }

    #[test]
    fn blocks_outside_world_height_are_ignored() {
        let mut world = World::default();
        world.set_block(IVec3::new(0, -1, 0), BlockId::STONE);
        world.set_block(IVec3::new(0, WORLD_HEIGHT, 0), BlockId::STONE);
        assert_eq!(world.chunk_count(), 0);
    }

    #[test]
    fn unchanged_block_does_not_mark_dirty() {
        let mut world = clean_world_with_chunks(&[IVec3::ZERO]);
        world.set_block(IVec3::new(1, 1, 1), BlockId::AIR);
        assert!(
            world
                .dirty_chunks_by_distance(ChunkPos(IVec3::ZERO))
                .is_empty()
        );
    }
}
