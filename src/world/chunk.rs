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
///
/// Блоки сжаты палитрой: `palette` — встречающиеся ID, `words` — индексы в палитре
/// по `bits` бит (0, 1, 2, 4, 8 или 16 — индекс никогда не пересекает границу слова).
/// Однородная секция (весь воздух, весь камень) — `bits = 0` и пустой `words`:
/// почти ничего не весит. Обычная секция рельефа — 4 бита на блок, вчетверо меньше `u16`.
/// Запись нового ID расширяет палитру; ставшие ненужными ID в ней остаются до
/// пересборки (`from_blocks`), поэтому проверки по палитре — консервативные.
#[derive(Clone, Debug)]
pub struct Chunk {
    palette: Vec<BlockId>,
    bits: u32,
    words: Box<[u64]>,
}

impl Default for Chunk {
    fn default() -> Self {
        Self::uniform(BlockId::AIR)
    }
}

impl PartialEq for Chunk {
    fn eq(&self, other: &Self) -> bool {
        match (self.uniform_block(), other.uniform_block()) {
            (Some(a), Some(b)) => a == b,
            _ => self.iter().eq(other.iter()),
        }
    }
}

impl Eq for Chunk {}

impl Chunk {
    /// Секция из одного блока.
    pub fn uniform(block: BlockId) -> Self {
        Self {
            palette: vec![block],
            bits: 0,
            words: Box::new([]),
        }
    }

    /// Секция из массива блоков во внутреннем порядке (как отдаёт `iter`) с минимальной палитрой.
    pub fn from_blocks(blocks: &[BlockId]) -> Self {
        assert_eq!(blocks.len(), CHUNK_VOLUME);
        let mut palette: Vec<BlockId> = Vec::new();
        let mut indices = vec![0u16; CHUNK_VOLUME];
        // Блоки идут сериями: сначала сравнение с предыдущим, поиск — только на смене.
        let mut last = None;
        for (slot, &block) in indices.iter_mut().zip(blocks) {
            let index = match last {
                Some((previous, index)) if previous == block => index,
                _ => {
                    let index = palette.iter().position(|&b| b == block).unwrap_or_else(|| {
                        palette.push(block);
                        palette.len() - 1
                    }) as u16;
                    last = Some((block, index));
                    index
                }
            };
            *slot = index;
        }

        let bits = bits_for(palette.len());
        let mut chunk = Self {
            palette,
            bits,
            words: vec![0; words_for(bits)].into_boxed_slice(),
        };
        if bits > 0 {
            let per_word = 64 / bits as usize;
            for (word, indices) in chunk.words.iter_mut().zip(indices.chunks_exact(per_word)) {
                *word = indices.iter().enumerate().fold(0, |word, (k, &index)| {
                    word | (index as u64) << (k as u32 * bits)
                });
            }
        }
        chunk
    }

    /// Все блоки во внутреннем порядке хранения (`(y * 16 + z) * 16 + x`).
    pub fn iter(&self) -> impl Iterator<Item = BlockId> + '_ {
        (0..CHUNK_VOLUME).map(|i| self.palette[self.read_index(i)])
    }

    /// ID палитры и индекс в ней для каждого блока — для обхода, где свойства блока
    /// удобнее посчитать один раз на запись палитры.
    pub fn palette(&self) -> &[BlockId] {
        &self.palette
    }

    /// Вызывает `f(i, индекс в палитре)` для всех блоков по порядку `iter` — быстрее
    /// поблочного чтения: слово распаковывается целиком.
    #[inline]
    pub fn for_each_index(&self, mut f: impl FnMut(usize, usize)) {
        if self.bits == 0 {
            (0..CHUNK_VOLUME).for_each(|i| f(i, 0));
            return;
        }
        let per_word = 64 / self.bits as usize;
        let mask = (1u64 << self.bits) - 1;
        for (w, &word) in self.words.iter().enumerate() {
            let mut word = word;
            for k in 0..per_word {
                f(w * per_word + k, (word & mask) as usize);
                word >>= self.bits;
            }
        }
    }

    /// Байт на блок по порядку `iter`: `values[i]` — значение для записи палитры `i`
    /// (`values.len()` — длина палитры). Слова распаковываются целиком через таблицу.
    pub fn map_palette(&self, values: &[u8], out: &mut [u8; CHUNK_VOLUME]) {
        assert_eq!(values.len(), self.palette.len());
        match self.bits {
            0 => out.fill(values[0]),
            1 => self.map_words::<1>(values, out),
            2 => self.map_words::<2>(values, out),
            4 => self.map_words::<4>(values, out),
            8 => self.map_words::<8>(values, out),
            _ => self.for_each_index(|i, index| out[i] = values[index]),
        }
    }

    #[inline]
    fn map_words<const BITS: u32>(&self, values: &[u8], out: &mut [u8; CHUNK_VOLUME]) {
        let per_word = 64 / BITS as usize;
        let mask = (1u64 << BITS) - 1;
        let mut table = [0u8; 256];
        table[..values.len()].copy_from_slice(values);
        for (word, out) in self.words.iter().zip(out.chunks_exact_mut(per_word)) {
            for (k, value) in out.iter_mut().enumerate() {
                *value = table[((word >> (k as u32 * BITS)) & mask) as usize];
            }
        }
    }

    /// Блок, из которого состоит вся секция, если он один.
    pub fn uniform_block(&self) -> Option<BlockId> {
        (self.bits == 0).then(|| self.palette[0])
    }

    /// Все ли блоки удовлетворяют условию. Сначала проверяется палитра: обычно ответ
    /// ясен по ней, и только если не подходит лишь часть её ID, просматриваются блоки.
    pub fn all(&self, mut predicate: impl FnMut(BlockId) -> bool) -> bool {
        let failing: Vec<bool> = self.palette.iter().map(|&b| !predicate(b)).collect();
        if !failing.contains(&true) {
            return true;
        }
        if self.bits == 0 {
            return false;
        }
        (0..CHUNK_VOLUME).all(|i| !failing[self.read_index(i)])
    }

    /// Байты в куче — для замеров памяти.
    pub fn heap_bytes(&self) -> usize {
        self.palette.capacity() * size_of::<BlockId>() + self.words.len() * size_of::<u64>()
    }

    #[inline]
    fn index(x: usize, y: usize, z: usize) -> usize {
        debug_assert!(x < CHUNK_SIZE && y < CHUNK_SIZE && z < CHUNK_SIZE);
        (y * CHUNK_SIZE + z) * CHUNK_SIZE + x
    }

    #[inline]
    fn read_index(&self, i: usize) -> usize {
        if self.bits == 0 {
            return 0;
        }
        // `bits` — степень двойки: в слове `64 / bits` индексов, номер слова — сдвигом.
        let per_word_log = 6 - self.bits.trailing_zeros();
        let word = self.words[i >> per_word_log];
        let shift = (i & ((1 << per_word_log) - 1)) as u32 * self.bits;
        ((word >> shift) & ((1 << self.bits) - 1)) as usize
    }

    #[inline]
    fn write_index(&mut self, i: usize, index: u64) {
        let per_word_log = 6 - self.bits.trailing_zeros();
        let shift = (i & ((1 << per_word_log) - 1)) as u32 * self.bits;
        let mask = ((1u64 << self.bits) - 1) << shift;
        let word = &mut self.words[i >> per_word_log];
        *word = (*word & !mask) | (index << shift);
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize, z: usize) -> BlockId {
        self.palette[self.read_index(Self::index(x, y, z))]
    }

    pub fn set(&mut self, x: usize, y: usize, z: usize, block: BlockId) {
        let i = Self::index(x, y, z);
        let index = match self.palette.iter().position(|&b| b == block) {
            Some(index) => index,
            None => {
                if self.palette.len() >= 1 << self.bits {
                    self.grow();
                }
                self.palette.push(block);
                self.palette.len() - 1
            }
        };
        if self.bits > 0 {
            self.write_index(i, index as u64);
        }
    }

    /// Удваивает ширину индекса (из однородной секции — до 1 бита).
    fn grow(&mut self) {
        let bits = if self.bits == 0 { 1 } else { self.bits * 2 };
        let mut grown = Self {
            palette: std::mem::take(&mut self.palette),
            bits,
            words: vec![0; words_for(bits)].into_boxed_slice(),
        };
        if self.bits > 0 {
            for i in 0..CHUNK_VOLUME {
                grown.write_index(i, self.read_index(i) as u64);
            }
        }
        *self = grown;
    }

    pub fn is_empty(&self) -> bool {
        self.all(|block| block == BlockId::AIR)
    }

    /// Блок по локальным координатам из `ChunkPos::split`.
    #[inline]
    pub fn get_local(&self, local: IVec3) -> BlockId {
        self.get(local.x as usize, local.y as usize, local.z as usize)
    }

    pub fn set_local(&mut self, local: IVec3, block: BlockId) {
        self.set(local.x as usize, local.y as usize, local.z as usize, block);
    }
}

/// Ширина индекса для палитры из `len` ID: 0, 1, 2, 4, 8 или 16 бит.
fn bits_for(len: usize) -> u32 {
    match len {
        0 | 1 => 0,
        2 => 1,
        3..=4 => 2,
        5..=16 => 4,
        17..=256 => 8,
        _ => 16,
    }
}

fn words_for(bits: u32) -> usize {
    CHUNK_VOLUME * bits as usize / 64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pseudo_random_blocks(kinds: u16, seed: u32) -> Vec<BlockId> {
        let mut state = seed;
        (0..CHUNK_VOLUME)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                BlockId::from_raw((state % kinds as u32) as u16).unwrap()
            })
            .collect()
    }

    #[test]
    fn uniform_chunk_has_no_index_data() {
        let chunk = Chunk::from_blocks(&[BlockId::STONE; CHUNK_VOLUME]);
        assert_eq!(chunk.uniform_block(), Some(BlockId::STONE));
        assert_eq!(chunk.words.len(), 0);
        assert!(Chunk::default().is_empty());
    }

    #[test]
    fn packed_chunk_round_trips_for_every_index_width() {
        for kinds in [2, 3, 5, 17, 50] {
            let blocks = pseudo_random_blocks(kinds, kinds as u32 * 7 + 1);
            let chunk = Chunk::from_blocks(&blocks);
            assert!(chunk.iter().eq(blocks.iter().copied()), "{kinds} видов");
            assert_eq!(chunk.bits, bits_for(chunk.palette.len()));
        }
    }

    #[test]
    fn writes_grow_palette_and_keep_other_blocks() {
        let blocks = pseudo_random_blocks(50, 99);
        let mut chunk = Chunk::default();
        for (i, &block) in blocks.iter().enumerate() {
            let (x, z, y) = (i % 16, i / 16 % 16, i / 256);
            chunk.set(x, y, z, block);
        }
        assert!(chunk.iter().eq(blocks.iter().copied()));
        assert_eq!(chunk, Chunk::from_blocks(&blocks));
    }

    #[test]
    fn checks_go_through_palette_and_then_blocks() {
        let mut chunk = Chunk::uniform(BlockId::STONE);
        chunk.set(3, 4, 5, BlockId::AIR);
        assert!(!chunk.is_empty());
        assert!(!chunk.all(|block| block == BlockId::STONE));
        // Камень вернули — в палитре воздух остался, но блоков воздуха нет.
        chunk.set(3, 4, 5, BlockId::STONE);
        assert!(chunk.all(|block| block == BlockId::STONE));
        assert_eq!(chunk, Chunk::uniform(BlockId::STONE));
    }
}
