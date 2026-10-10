use glam::{IVec2, IVec3};

use super::block::BlockId;

pub const CHUNK_SIZE: usize = 16;
const CHUNK_SIZE_I32: i32 = CHUNK_SIZE as i32;
pub const CHUNK_VOLUME: usize = CHUNK_SIZE * CHUNK_SIZE * CHUNK_SIZE;

/// Координаты чанка в сетке чанков (не в блоках).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChunkPos(pub IVec3);

impl ChunkPos {
    /// Чанк, содержащий блок с мировыми координатами `block`, и координаты блока внутри него.
    pub fn split(block: IVec3) -> (Self, IVec3) {
        let size = IVec3::splat(CHUNK_SIZE_I32);
        (Self(block.div_euclid(size)), block.rem_euclid(size))
    }

    /// Мировые координаты блока `(0, 0, 0)` этого чанка.
    pub fn origin(self) -> IVec3 {
        self.0 * CHUNK_SIZE_I32
    }

    pub fn offset(self, delta: IVec3) -> Self {
        Self(self.0 + delta)
    }

    /// Столбец чанков `(cx, cz)`, к которому относится чанк.
    pub fn column(self) -> IVec2 {
        IVec2::new(self.0.x, self.0.z)
    }
}

/// Секция мира `16×16×16`. Хранит только ID блоков; меш строится отдельно в `meshing`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Chunk {
    blocks: Box<[BlockId]>,
}

impl Default for Chunk {
    fn default() -> Self {
        Self {
            blocks: vec![BlockId::AIR; CHUNK_VOLUME].into_boxed_slice(),
        }
    }
}

impl Chunk {
    /// Чанк из готового массива блоков во внутреннем порядке (как отдаёт `blocks`).
    pub fn from_blocks(blocks: Box<[BlockId]>) -> Self {
        assert_eq!(blocks.len(), CHUNK_VOLUME);
        Self { blocks }
    }

    /// Все блоки во внутреннем порядке хранения — для сериализации.
    pub fn blocks(&self) -> &[BlockId] {
        &self.blocks
    }

    #[inline]
    fn index(x: usize, y: usize, z: usize) -> usize {
        debug_assert!(x < CHUNK_SIZE && y < CHUNK_SIZE && z < CHUNK_SIZE);
        (y * CHUNK_SIZE + z) * CHUNK_SIZE + x
    }

    pub fn get(&self, x: usize, y: usize, z: usize) -> BlockId {
        self.blocks[Self::index(x, y, z)]
    }

    pub fn set(&mut self, x: usize, y: usize, z: usize, block: BlockId) {
        self.blocks[Self::index(x, y, z)] = block;
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.iter().all(|&block| block == BlockId::AIR)
    }

    /// Блок по локальным координатам из `ChunkPos::split`.
    pub fn get_local(&self, local: IVec3) -> BlockId {
        self.get(local.x as usize, local.y as usize, local.z as usize)
    }

    pub fn set_local(&mut self, local: IVec3, block: BlockId) {
        self.set(local.x as usize, local.y as usize, local.z as usize, block);
    }
}
