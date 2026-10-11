//! Бинарные форматы сохранений (все числа little-endian).
//!
//! Файл региона (`regions/r.<rx>.<rz>.bin`, `REGION_SIZE`² столбцов):
//!
//! ```text
//! magic    4 байта  "VXRG"
//! version  u16      FORMAT_VERSION
//! count    u16      число столбцов
//! столбец × count (по возрастанию z, затем x):
//!   x, z   u8, u8   координаты столбца внутри региона
//!   length u32      размер сжатых данных
//!   data            кадр zstd с контрольной суммой; внутри — чанки столбца
//! ```
//!
//! Чанки столбца (внутри кадра zstd; так же — после заголовка в старом файле столбца):
//!
//! ```text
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
//! длинные серии воздуха, камня и воды встречаются постоянно; zstd поверх RLE убирает
//! повторы между сериями и чанками.
//!
//! Версия 1 — файл на каждый столбец (`columns/<cx>_<cz>.bin`): magic "VXCL", version u16,
//! затем чанки столбца без сжатия. Такие файлы читаются и переезжают в регион при записи.

use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
};

use glam::{IVec2, IVec3};

use crate::world::{
    MAX_CHUNK_Y, MIN_CHUNK_Y,
    block::BlockId,
    chunk::{CHUNK_VOLUME, Chunk, ChunkPos},
};

const REGION_MAGIC: &[u8; 4] = b"VXRG";
const FORMAT_VERSION: u16 = 2;

const LEGACY_MAGIC: &[u8; 4] = b"VXCL";
const LEGACY_VERSION: u16 = 1;

/// Сторона региона в столбцах.
pub const REGION_SIZE: i32 = 32;

/// Уровень zstd: запись идёт в потоке ввода-вывода и редко, поэтому выше уровня по умолчанию.
const ZSTD_LEVEL: i32 = 9;

/// Больше чанков в столбце не бывает; распакованные данные — не больше худшего случая RLE.
const MAX_COLUMN_BYTES: usize = 2 + (MAX_CHUNK_Y - MIN_CHUNK_Y) as usize * (8 + CHUNK_VOLUME * 4);

/// Сжатые столбцы одного региона по координатам внутри него `(x, z)`.
pub type Region = BTreeMap<(u8, u8), Vec<u8>>;

/// Регион столбца и координаты столбца внутри него.
pub fn region_of(column: IVec2) -> (IVec2, (u8, u8)) {
    let region = column.div_euclid(IVec2::splat(REGION_SIZE));
    let local = column - region * REGION_SIZE;
    (region, (local.x as u8, local.y as u8))
}

/// Чанки столбца в сжатом виде — запись региона.
pub fn compress_column(chunks: &[(ChunkPos, Chunk)]) -> io::Result<Vec<u8>> {
    let mut raw = Vec::new();
    encode_chunks(&mut raw, chunks);
    let mut encoder = zstd::Encoder::new(Vec::new(), ZSTD_LEVEL)?;
    encoder.include_checksum(true)?;
    encoder.write_all(&raw)?;
    encoder.finish()
}

pub fn decompress_column(column: IVec2, compressed: &[u8]) -> io::Result<Vec<(ChunkPos, Chunk)>> {
    let mut raw = Vec::new();
    zstd::Decoder::new(compressed)?
        .take(MAX_COLUMN_BYTES as u64 + 1)
        .read_to_end(&mut raw)
        .map_err(|err| invalid(&format!("сжатые данные повреждены: {err}")))?;
    if raw.len() > MAX_COLUMN_BYTES {
        return Err(invalid("слишком большой столбец"));
    }
    let mut reader = Reader { bytes: &raw };
    let chunks = decode_chunks(&mut reader, column)?;
    reader.finish()?;
    Ok(chunks)
}

pub fn encode_region(region: &Region) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(REGION_MAGIC);
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&(region.len() as u16).to_le_bytes());
    for (&(x, z), data) in region {
        out.extend_from_slice(&[x, z]);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
    }
    out
}

pub fn decode_region(bytes: &[u8]) -> io::Result<Region> {
    let mut reader = Reader { bytes };
    if reader.take(4)? != REGION_MAGIC {
        return Err(invalid("неверная сигнатура региона"));
    }
    let version = reader.u16()?;
    if version != FORMAT_VERSION {
        return Err(invalid(&format!(
            "неподдерживаемая версия региона {version}"
        )));
    }

    let count = reader.u16()?;
    let mut region = Region::new();
    for _ in 0..count {
        let [x, z] = reader.array()?;
        if i32::from(x) >= REGION_SIZE || i32::from(z) >= REGION_SIZE {
            return Err(invalid("столбец за пределами региона"));
        }
        let length = reader.u32()? as usize;
        let data = reader.take(length)?.to_vec();
        if region.insert((x, z), data).is_some() {
            return Err(invalid("столбец записан дважды"));
        }
    }
    reader.finish()?;
    Ok(region)
}

/// Старый файл одного столбца (версия 1).
pub fn decode_legacy_column(column: IVec2, bytes: &[u8]) -> io::Result<Vec<(ChunkPos, Chunk)>> {
    let mut reader = Reader { bytes };
    if reader.take(4)? != LEGACY_MAGIC {
        return Err(invalid("неверная сигнатура"));
    }
    let version = reader.u16()?;
    if version != LEGACY_VERSION {
        return Err(invalid(&format!("неподдерживаемая версия {version}")));
    }
    let chunks = decode_chunks(&mut reader, column)?;
    reader.finish()?;
    Ok(chunks)
}

fn encode_chunks(out: &mut Vec<u8>, chunks: &[(ChunkPos, Chunk)]) {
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
}

fn decode_chunks(reader: &mut Reader, column: IVec2) -> io::Result<Vec<(ChunkPos, Chunk)>> {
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
    Ok(chunks)
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("сохранение столбца: {what}"),
    )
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

    fn finish(&self) -> io::Result<()> {
        if self.bytes.is_empty() {
            Ok(())
        } else {
            Err(invalid("лишние данные в конце"))
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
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

    /// Файл столбца в формате версии 1 — так его писала прежняя версия игры.
    pub fn legacy_column_file(chunks: &[(ChunkPos, Chunk)]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(LEGACY_MAGIC);
        out.extend_from_slice(&LEGACY_VERSION.to_le_bytes());
        encode_chunks(&mut out, chunks);
        out
    }

    #[test]
    fn round_trips_random_chunks() {
        let (column, chunks) = sample();
        let compressed = compress_column(&chunks).unwrap();
        assert_eq!(decompress_column(column, &compressed).unwrap(), chunks);
    }

    #[test]
    fn reads_legacy_column_files() {
        let (column, chunks) = sample();
        let bytes = legacy_column_file(&chunks);
        assert_eq!(decode_legacy_column(column, &bytes).unwrap(), chunks);
        // Первые байты файла версии 1 не меняются: заголовок и число чанков.
        assert_eq!(&bytes[..8], b"VXCL\x01\x00\x03\x00");
    }

    #[test]
    fn compression_beats_rle() {
        let (_, chunks) = sample();
        let rle = legacy_column_file(&chunks).len();
        let compressed = compress_column(&chunks).unwrap().len();
        assert!(
            compressed * 2 < rle,
            "zstd {compressed} байт, RLE {rle} байт"
        );

        let uniform = vec![(ChunkPos(IVec3::ZERO), Chunk::default())];
        assert!(compress_column(&uniform).unwrap().len() < 40);
    }

    /// На настоящем рельефе (столбец целиком, как после больших правок игрока).
    #[test]
    fn generated_column_compresses_well() {
        let generator = crate::world::generation::TerrainGenerator::new(5);
        let mut rle = 0;
        let mut compressed = 0;
        for (cx, cz) in [(0, 0), (7, -3), (-20, 11)] {
            let chunks = generator.generate_column(cx, cz);
            rle += legacy_column_file(&chunks).len();
            let data = compress_column(&chunks).unwrap();
            assert_eq!(
                decompress_column(IVec2::new(cx, cz), &data).unwrap(),
                chunks
            );
            compressed += data.len();
        }
        eprintln!("RLE {rle} байт, zstd {compressed} байт");
        assert!(
            compressed * 3 < rle,
            "RLE {rle} байт, zstd {compressed} байт"
        );
    }

    #[test]
    fn region_round_trips_and_region_of_wraps_negative_columns() {
        let (column, chunks) = sample();
        let (region_pos, local) = region_of(column);
        assert_eq!(region_pos, IVec2::new(0, -1));
        assert_eq!(local, (3, 23));
        assert_eq!(region_of(IVec2::new(-1, 32)), (IVec2::new(-1, 1), (31, 0)));

        let mut region = Region::new();
        region.insert(local, compress_column(&chunks).unwrap());
        region.insert((0, 0), compress_column(&[]).unwrap());
        let decoded = decode_region(&encode_region(&region)).unwrap();
        assert_eq!(decoded, region);
        assert_eq!(decompress_column(column, &decoded[&local]).unwrap(), chunks);
    }

    #[test]
    fn rejects_corrupted_data() {
        let (column, chunks) = sample();
        let compressed = compress_column(&chunks).unwrap();
        let mut flipped = compressed.clone();
        let middle = flipped.len() / 2;
        flipped[middle] ^= 0x55;
        assert!(decompress_column(column, &flipped).is_err());
        assert!(decompress_column(column, &compressed[..compressed.len() - 3]).is_err());

        let mut region = Region::new();
        region.insert((1, 2), compressed);
        let bytes = encode_region(&region);
        let mut bad_magic = bytes.clone();
        bad_magic[0] = b'X';
        assert!(decode_region(&bad_magic).is_err());
        assert!(decode_region(&bytes[..bytes.len() - 1]).is_err());
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(decode_region(&trailing).is_err());

        let legacy = legacy_column_file(&chunks);
        assert!(decode_legacy_column(column, &legacy[..legacy.len() - 3]).is_err());
        let outside = legacy_column_file(&[(ChunkPos(IVec3::Y * MAX_CHUNK_Y), Chunk::default())]);
        assert!(decode_legacy_column(column, &outside).is_err());
        let mut unknown_block = legacy_column_file(&[(ChunkPos(IVec3::ZERO), Chunk::default())]);
        let last = unknown_block.len();
        unknown_block[last - 2..].copy_from_slice(&999u16.to_le_bytes());
        assert!(decode_legacy_column(column, &unknown_block).is_err());
    }
}
