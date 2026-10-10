//! Связность граней чанка для отсечения невидимого под землёй: через какие пары своих
//! сторон чанк можно «просмотреть» по клеткам, не закрытым непрозрачными блоками.
//! По этим парам рендерер ищет чанки, до которых от камеры есть путь
//! (`renderer::occlusion`), — замкнутые пещеры за толщей камня не рисуются.

use super::{
    block::Face,
    chunk::{CHUNK_SIZE, CHUNK_VOLUME, Chunk},
};

/// Какие пары сторон чанка соединены проходимыми клетками: бит на каждую из 15 пар.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkVisibility(pub u16);

impl Default for ChunkVisibility {
    /// Неизвестный чанк (нет данных, не загружен) считается открытым.
    fn default() -> Self {
        Self::ALL
    }
}

/// Номер бита пары сторон `a ≠ b`.
const fn pair_bit(a: usize, b: usize) -> u16 {
    let (low, high) = if a < b { (a, b) } else { (b, a) };
    // Пары (0,1)…(0,5) — биты 0–4, (1,2)…(1,5) — 5–8, и так далее.
    let before = low * (11 - low) / 2;
    1 << (before + high - low - 1)
}

impl ChunkVisibility {
    pub const ALL: Self = Self((1 << 15) - 1);
    pub const NONE: Self = Self(0);

    /// Соединены ли стороны `a` и `b` (разные).
    pub fn connects(self, a: Face, b: Face) -> bool {
        a != b && self.0 & pair_bit(a.index(), b.index()) != 0
    }

    /// Связность сторон чанка: заливка по клеткам, не занятым непрозрачными блоками;
    /// каждая связная область соединяет все стороны, которых касается.
    pub fn of(chunk: &Chunk) -> Self {
        let open: Vec<bool> = chunk.palette().iter().map(|b| !b.is_opaque()).collect();
        if !open.contains(&true) {
            return Self::NONE;
        }
        if !open.contains(&false) {
            return Self::ALL;
        }

        // Посещённые и закрытые клетки — в одном битовом поле.
        let mut blocked = [0u64; CHUNK_VOLUME / 64];
        chunk.for_each_index(|i, index| {
            if !open[index] {
                blocked[i / 64] |= 1 << (i % 64);
            }
        });

        let size = CHUNK_SIZE;
        let mut visibility = 0u16;
        let mut stack = Vec::new();
        for start in 0..CHUNK_VOLUME {
            if blocked[start / 64] & 1 << (start % 64) != 0 {
                continue;
            }
            blocked[start / 64] |= 1 << (start % 64);
            stack.push(start);
            let mut faces = 0u8;
            while let Some(i) = stack.pop() {
                let (x, z, y) = (i % size, i / size % size, i / (size * size));
                // Шаги к соседям по осям (порядок индексов — `y, z, x`).
                let steps = [
                    (x + 1 < size, i + 1, Face::PosX),
                    (x > 0, i.wrapping_sub(1), Face::NegX),
                    (y + 1 < size, i + size * size, Face::PosY),
                    (y > 0, i.wrapping_sub(size * size), Face::NegY),
                    (z + 1 < size, i + size, Face::PosZ),
                    (z > 0, i.wrapping_sub(size), Face::NegZ),
                ];
                for (inside, next, face) in steps {
                    if !inside {
                        faces |= 1 << face.index();
                    } else if blocked[next / 64] & 1 << (next % 64) == 0 {
                        blocked[next / 64] |= 1 << (next % 64);
                        stack.push(next);
                    }
                }
            }
            for a in 0..6 {
                for b in a + 1..6 {
                    if faces & (1 << a) != 0 && faces & (1 << b) != 0 {
                        visibility |= pair_bit(a, b);
                    }
                }
            }
        }
        Self(visibility)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::block::BlockId;

    #[test]
    fn pair_bits_are_distinct() {
        let mut seen = 0u16;
        for a in 0..6 {
            for b in a + 1..6 {
                let bit = pair_bit(a, b);
                assert_eq!(bit, pair_bit(b, a));
                assert_eq!(seen & bit, 0);
                seen |= bit;
            }
        }
        assert_eq!(seen, ChunkVisibility::ALL.0);
    }

    #[test]
    fn uniform_chunks_are_fully_open_or_closed() {
        assert_eq!(ChunkVisibility::of(&Chunk::default()), ChunkVisibility::ALL);
        let stone = Chunk::uniform(BlockId::STONE);
        assert_eq!(ChunkVisibility::of(&stone), ChunkVisibility::NONE);
        // Листва и вода не закрывают обзор.
        let leaves = Chunk::uniform(BlockId::OAK_LEAVES);
        assert_eq!(ChunkVisibility::of(&leaves), ChunkVisibility::ALL);
    }

    #[test]
    fn tunnel_connects_only_its_ends() {
        let mut chunk = Chunk::uniform(BlockId::STONE);
        // Туннель вдоль X на высоте 5 с поворотом вверх у x = 8.
        for x in 0..=8 {
            chunk.set(x, 5, 7, BlockId::AIR);
        }
        for y in 5..16 {
            chunk.set(8, y, 7, BlockId::AIR);
        }
        let visibility = ChunkVisibility::of(&chunk);
        assert!(visibility.connects(Face::NegX, Face::PosY));
        assert!(!visibility.connects(Face::NegX, Face::PosX));
        assert!(!visibility.connects(Face::PosZ, Face::NegZ));
        assert!(!visibility.connects(Face::NegY, Face::PosY));
    }

    #[test]
    fn separate_pockets_do_not_connect() {
        let mut chunk = Chunk::uniform(BlockId::STONE);
        // Две несвязанные полости: у -X и у +X.
        chunk.set(0, 3, 3, BlockId::AIR);
        chunk.set(15, 3, 3, BlockId::AIR);
        let visibility = ChunkVisibility::of(&chunk);
        assert_eq!(visibility, ChunkVisibility::NONE);
    }
}
