pub mod block;
pub mod chunk;
pub mod generation;
pub mod meshing;
pub mod noise;
pub mod raycast;

use std::collections::{HashMap, HashSet};

use glam::IVec3;

use block::BlockId;
use chunk::{CHUNK_SIZE, Chunk, ChunkPos};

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
#[derive(Default)]
pub struct World {
    chunks: HashMap<ChunkPos, Chunk>,
    dirty: HashSet<ChunkPos>,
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
        self.dirty.insert(pos);
        for offset in FACE_NEIGHBORS {
            self.mark_dirty_if_loaded(pos.offset(offset));
        }
    }

    pub fn set_block(&mut self, pos: IVec3, block: BlockId) {
        let (chunk_pos, local) = ChunkPos::split(pos);

        let Some(chunk) = self.chunks.get_mut(&chunk_pos) else {
            if block != BlockId::AIR {
                let mut chunk = Chunk::default();
                chunk.set_local(local, block);
                self.insert_chunk(chunk_pos, chunk);
            }
            return;
        };

        if chunk.get_local(local) == block {
            return;
        }
        chunk.set_local(local, block);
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
