//! Бинарный формат файла столбца (все числа little-endian):
//!
//! ```text
//! magic    4 байта  "VXCL"
//! version  u16      FORMAT_VERSION
//! count    u16      число чанков
//! чанк × count:
//!   cy     i32      высота чанка в столбце (`MIN_CHUNK_Y..MAX_CHUNK_Y`)
//!   runs   u32      число серий
//!   серия × runs:
//!     length u16    сколько блоков подряд (1..=4096)
//!     block  u16    ID блока
//! ```
//!
//! Блоки идут во внутреннем порядке `Chunk::iter`, сжаты RLE — в воксельных данных
//! длинные серии воздуха, камня и воды встречаются постоянно.

use std::io;

use glam::{IVec2, IVec3};

use crate::world::{
    MAX_CHUNK_Y, MIN_CHUNK_Y,
    block::BlockId,
    chunk::{CHUNK_VOLUME, Chunk, ChunkPos},
};

const MAGIC: &[u8; 4] = b"VXCL";
const FORMAT_VERSION: u16 = 1;

pub fn encode_column(chunks: &[(ChunkPos, Chunk)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&(chunks.len() as u16).to_le_bytes());

    for (pos, chunk) in chunks {
        out.extend_from_slice(&pos.0.y.to_le_bytes());

        let mut runs: Vec<(u16, BlockId)> = Vec::new();
        for block in chunk.iter() {
            match runs.last_mut() {
                Some((length, current)) if *current == block => *length += 1,
                _ => runs.push((1, block)),
            }
        }

        out.extend_from_slice(&(runs.len() as u32).to_le_bytes());
        for (length, block) in runs {
            out.extend_from_slice(&length.to_le_bytes());
            out.extend_from_slice(&block.0.to_le_bytes());
        }
    }

    out
}

pub fn decode_column(column: IVec2, bytes: &[u8]) -> io::Result<Vec<(ChunkPos, Chunk)>> {
    let mut reader = Reader { bytes };

    if reader.take(4)? != MAGIC {
        return Err(invalid("неверная сигнатура"));
    }
    let version = reader.u16()?;
    if version != FORMAT_VERSION {
        return Err(invalid(&format!("неподдерживаемая версия {version}")));
    }

    let count = reader.u16()?;
    let mut chunks = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let cy = reader.i32()?;
        if !(MIN_CHUNK_Y..MAX_CHUNK_Y).contains(&cy) {
            return Err(invalid("чанк за пределами высоты мира"));
        }
        let runs = reader.u32()?;

        let mut blocks = Vec::with_capacity(CHUNK_VOLUME);
        for _ in 0..runs {
            let length = reader.u16()? as usize;
            let block =
                BlockId::from_raw(reader.u16()?).ok_or_else(|| invalid("неизвестный ID блока"))?;
            if length == 0 || blocks.len() + length > CHUNK_VOLUME {
                return Err(invalid("неверная длина серии"));
            }
            blocks.resize(blocks.len() + length, block);
        }
        if blocks.len() != CHUNK_VOLUME {
            return Err(invalid("неполный чанк"));
        }

        let pos = ChunkPos(IVec3::new(column.x, cy, column.y));
        chunks.push((pos, Chunk::from_blocks(&blocks)));
    }

    if !reader.bytes.is_empty() {
        return Err(invalid("лишние данные в конце файла"));
    }
    Ok(chunks)
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("файл столбца: {what}"))
}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl Reader<'_> {
    fn take(&mut self, count: usize) -> io::Result<&[u8]> {
        if self.bytes.len() < count {
            return Err(invalid("файл обрезан"));
        }
        let (head, tail) = self.bytes.split_at(count);
        self.bytes = tail;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        Ok(self.take(N)?.try_into().expect("длина проверена в take"))
    }

    fn u16(&mut self) -> io::Result<u16> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn i32(&mut self) -> io::Result<i32> {
        Ok(i32::from_le_bytes(self.array()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn random_chunk(seed: u32) -> Chunk {
        let palette = [
            BlockId::AIR,
            BlockId::STONE,
            BlockId::WATER,
            BlockId::OAK_LEAVES,
        ];
        let mut state = seed;
        let mut chunk = Chunk::default();
        for y in 0..16 {
            for z in 0..16 {
                for x in 0..16 {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    // Блоки сериями, чтобы RLE было что сжимать.
                    if state.is_multiple_of(7) {
                        chunk.set(x, y, z, palette[(state >> 8) as usize % palette.len()]);
                    }
                }
            }
        }
        chunk
    }

    fn sample() -> (IVec2, Vec<(ChunkPos, Chunk)>) {
        let column = IVec2::new(3, -9);
        let chunks = (0..3)
            .map(|cy| (ChunkPos(IVec3::new(3, cy, -9)), random_chunk(cy as u32 + 1)))
            .collect();
        (column, chunks)
    }

    #[test]
    fn round_trips_random_chunks() {
        let (column, chunks) = sample();
        let bytes = encode_column(&chunks);
        assert_eq!(decode_column(column, &bytes).unwrap(), chunks);
    }

    #[test]
    fn rle_compresses_uniform_chunk() {
        let chunks = vec![(ChunkPos(IVec3::ZERO), Chunk::default())];
        // Заголовок 8 байт + cy 4 + число серий 4 + одна серия 4.
        assert_eq!(encode_column(&chunks).len(), 20);
    }

    #[test]
    fn rejects_corrupted_files() {
        let (column, chunks) = sample();
        let bytes = encode_column(&chunks);

        let mut bad_magic = bytes.clone();
        bad_magic[0] = b'X';
        assert!(decode_column(column, &bad_magic).is_err());

        assert!(decode_column(column, &bytes[..bytes.len() - 3]).is_err());

        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(decode_column(column, &trailing).is_err());

        let outside = encode_column(&[(ChunkPos(IVec3::Y * MAX_CHUNK_Y), Chunk::default())]);
        assert!(decode_column(column, &outside).is_err());

        let mut unknown_block = encode_column(&[(ChunkPos(IVec3::ZERO), Chunk::default())]);
        let last = unknown_block.len();
        unknown_block[last - 2..].copy_from_slice(&999u16.to_le_bytes());
        assert!(decode_column(column, &unknown_block).is_err());
    }
}
