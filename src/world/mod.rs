pub mod block;
pub mod chunk;
pub mod fixtures;
pub mod generation;
pub mod lighting;
pub mod lod;
pub mod map;
pub mod meshing;
pub mod noise;
pub mod pixel_plate;
pub mod raycast;
mod relight;
pub mod shape;
pub mod structure;
pub mod visibility;

use std::{
    collections::{HashMap, HashSet},
    hash::{BuildHasherDefault, Hasher},
    sync::Arc,
};

use glam::{IVec2, IVec3, Vec3};

use block::BlockId;
use chunk::{CHUNK_SIZE, Chunk, ChunkPos};
use lighting::ColumnLight;
use relight::LightEdit;

/// Больше правок света до очередного `apply_light_edits` — массовая правка (команды
/// дев-режима): её столбцы пересчитываются целиком в рабочих потоках.
const MAX_LIGHT_EDITS: usize = 256;

/// Мир по высоте — блоки с `WORLD_MIN_Y` до `WORLD_MAX_Y` (не включая), 384 блока;
/// блоки вне этого диапазона не хранятся.
pub const WORLD_MIN_Y: i32 = -64;
pub const WORLD_MAX_Y: i32 = 320;
pub const WORLD_HEIGHT: i32 = WORLD_MAX_Y - WORLD_MIN_Y;
/// Те же границы в чанках: секции столбца — `MIN_CHUNK_Y..MAX_CHUNK_Y`.
pub const MIN_CHUNK_Y: i32 = WORLD_MIN_Y / CHUNK_SIZE as i32;
pub const MAX_CHUNK_Y: i32 = WORLD_MAX_Y / CHUNK_SIZE as i32;
pub const WORLD_HEIGHT_CHUNKS: i32 = MAX_CHUNK_Y - MIN_CHUNK_Y;
const _: () = assert!(WORLD_MIN_Y % CHUNK_SIZE as i32 == 0 && WORLD_MAX_Y % CHUNK_SIZE as i32 == 0);

/// Хешер для ключей-координат (`ChunkPos`, `IVec2`, `IVec3`): сложение и умножение на
/// слово, как FxHash, вместо SipHash. Таблицы чанков и столбцов опрашиваются тысячи раз за кадр
/// (сбор окрестностей для мешинга и света, пометки соседей), и SipHash был заметной долей
/// главного потока при загрузке. Ключи — координаты мира, защита от подобранных коллизий
/// таблицам не нужна.
#[derive(Clone, Copy, Default)]
pub struct CoordHasher(u64);

impl Hasher for CoordHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.add(u64::from(byte));
        }
    }

    fn write_i32(&mut self, value: i32) {
        self.add(u64::from(value as u32));
    }

    fn write_u32(&mut self, value: u32) {
        self.add(u64::from(value));
    }

    fn write_u64(&mut self, value: u64) {
        self.add(value);
    }

    fn write_usize(&mut self, value: usize) {
        self.add(value as u64);
    }

    fn finish(&self) -> u64 {
        // Старшие биты произведения перемешаны лучше младших, а корзину таблица берёт по
        // младшим.
        self.0.rotate_left(26)
    }
}

impl CoordHasher {
    #[inline]
    fn add(&mut self, value: u64) {
        self.0 = self
            .0
            .wrapping_add(value)
            .wrapping_mul(0xf135_7aea_2e62_a9c5);
    }
}

/// Таблица и множество по координатам с `CoordHasher`.
pub type CoordMap<K, V> = HashMap<K, V, BuildHasherDefault<CoordHasher>>;
pub type CoordSet<K> = HashSet<K, BuildHasherDefault<CoordHasher>>;

/// Загруженные чанки мира. Данные блоков — источник истины: любое изменение только
/// помечает производные данные устаревшими — меши чанков и свет столбцов, —
/// а пересчитываются они отдельно по этим спискам.
/// Для отсутствующего чанка «перестройка меша» означает удаление его меша.
#[derive(Default)]
pub struct World {
    /// `Arc` позволяет отдавать чанки рабочим потокам без копирования;
    /// запись копирует чанк, только если на него ещё ссылается задача.
    chunks: CoordMap<ChunkPos, Arc<Chunk>>,
    dirty: CoordSet<ChunkPos>,
    /// Чанки, изменённые игроком: их нельзя просто выбросить при выгрузке.
    modified: CoordSet<ChunkPos>,
    /// Небесный свет столбцов — производные данные, как меши.
    light: CoordMap<IVec2, Arc<ColumnLight>>,
    light_dirty: CoordSet<IVec2>,
    /// Правки блоков, чей свет обновится пошагово (`apply_light_edits`).
    light_edits: Vec<LightEdit>,
    /// Клетки, изменённые `set_block`, — сервер рассылает их клиентам. `None` — не нужно
    /// (клиент), иначе копится до `take_changes`.
    changes: Option<Vec<IVec3>>,
}

/// Память под данные загруженного мира, байт (см. `World::memory_usage`).
#[derive(Clone, Copy, Debug, Default)]
pub struct WorldMemory {
    pub blocks: usize,
    pub light: usize,
}

impl World {
    /// Сколько памяти занимают блоки и свет. Обходит все чанки — не для каждого кадра.
    pub fn memory_usage(&self) -> WorldMemory {
        WorldMemory {
            blocks: self
                .chunks
                .values()
                .map(|chunk| size_of::<Chunk>() + chunk.heap_bytes())
                .sum(),
            light: self.light.values().map(|light| light.heap_bytes()).sum(),
        }
    }

    pub fn chunk(&self, pos: ChunkPos) -> Option<&Chunk> {
        self.chunks.get(&pos).map(|chunk| &**chunk)
    }

    /// Ссылка на чанк для передачи в рабочий поток.
    pub fn chunk_arc(&self, pos: ChunkPos) -> Option<Arc<Chunk>> {
        self.chunks.get(&pos).cloned()
    }

    pub fn chunk_count(&self) -> usize {
        self.chunks.len()
    }

    /// Блок по мировым координатам. В незагруженных чанках — воздух.
    /// Жидкость в точке с учётом высоты течения: над его поверхностью — `None`.
    pub fn liquid_at(&self, point: Vec3) -> Option<BlockId> {
        let cell = point.floor().as_ivec3();
        let block = self.block(cell);
        let liquid = block.liquid()?;
        let depth = (point.y - cell.y as f32) * 16.0;
        (depth < f32::from(liquid.height(block))).then_some(block)
    }

    pub fn block(&self, pos: IVec3) -> BlockId {
        let (chunk_pos, local) = ChunkPos::split(pos);
        self.chunks
            .get(&chunk_pos)
            .map_or(BlockId::AIR, |chunk| chunk.get_local(local))
    }

    /// Высота, до которой падают осадки в столбце: над верхним блоком, задерживающим их
    /// (всё, кроме воздуха и растений-«крестиков»). `None` — у столбца ещё нет света, то есть
    /// он не загружен целиком. Пустые секции пропускаются целиком.
    pub fn precipitation_height(&self, x: i32, z: i32) -> Option<i32> {
        let (column_pos, local) = ChunkPos::split(IVec3::new(x, 0, z));
        self.light.get(&column_pos.column())?;
        for cy in (MIN_CHUNK_Y..MAX_CHUNK_Y).rev() {
            let pos = ChunkPos(IVec3::new(column_pos.0.x, cy, column_pos.0.z));
            let Some(chunk) = self.chunk(pos) else {
                continue;
            };
            if chunk.palette() == [BlockId::AIR] {
                continue;
            }
            for ly in (0..CHUNK_SIZE).rev() {
                let block = chunk.get(local.x as usize, ly, local.z as usize);
                if block != BlockId::AIR && !block.def().shape.is_ground_cover() {
                    return Some(cy * CHUNK_SIZE as i32 + ly as i32 + 1);
                }
            }
        }
        Some(WORLD_MIN_Y)
    }

    /// Добавляет чанк. Соседи тоже помечаются: их граничные грани и AO могли измениться.
    pub fn insert_chunk(&mut self, pos: ChunkPos, chunk: Chunk) {
        self.chunks.insert(pos, Arc::new(chunk));
        self.modified.remove(&pos);
        self.dirty.insert(pos);
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    self.mark_dirty_if_loaded(pos.offset(IVec3::new(dx, dy, dz)));
                }
            }
        }
        self.mark_light_dirty_around(pos.column());
    }

    /// Добавляет чанк, который уже отличается от процедурной основы (например, прочитан с диска):
    /// при следующем сохранении столбца он должен попасть в файл вместе с новыми изменениями.
    pub fn insert_modified_chunk(&mut self, pos: ChunkPos, chunk: Chunk) {
        self.insert_chunk(pos, chunk);
        self.modified.insert(pos);
    }

    /// Изменённые чанки столбца — то, что нужно записать на диск.
    pub fn modified_chunks_in_column(&self, column: IVec2) -> Vec<(ChunkPos, Chunk)> {
        (MIN_CHUNK_Y..MAX_CHUNK_Y)
            .map(|cy| ChunkPos(IVec3::new(column.x, cy, column.y)))
            .filter(|pos| self.modified.contains(pos))
            .filter_map(|pos| Some((pos, Chunk::clone(self.chunks.get(&pos)?))))
            .collect()
    }

    /// Чанк отличается от процедурной основы (его меняли игроки или симуляция).
    pub fn is_modified(&self, pos: ChunkPos) -> bool {
        self.modified.contains(&pos)
    }

    /// Столбцы, в которых есть изменённые чанки.
    pub fn modified_columns(&self) -> HashSet<IVec2> {
        self.modified.iter().map(|pos| pos.column()).collect()
    }

    /// Убирает чанк из мира. Возвращает его и признак изменения игроком.
    pub fn remove_chunk(&mut self, pos: ChunkPos) -> Option<(Chunk, bool)> {
        let chunk = Arc::unwrap_or_clone(self.chunks.remove(&pos)?);
        self.dirty.insert(pos);
        Some((chunk, self.modified.remove(&pos)))
    }

    /// Помечает все загруженные чанки столбца, например когда меняется загруженность соседей.
    pub fn mark_column_dirty(&mut self, column: IVec2) {
        for cy in MIN_CHUNK_Y..MAX_CHUNK_Y {
            self.mark_dirty_if_loaded(ChunkPos(IVec3::new(column.x, cy, column.y)));
        }
    }

    /// Сервер: запоминать изменённые `set_block` клетки (см. `take_changes`).
    pub fn record_changes(&mut self) {
        self.changes.get_or_insert_with(Vec::new);
    }

    /// Клетки, изменённые с прошлого вызова (могут повторяться).
    pub fn take_changes(&mut self) -> Vec<IVec3> {
        self.changes
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// Сервер не строит меши: пометки для мешинга ему не нужны.
    pub fn clear_dirty(&mut self) {
        self.dirty.clear();
    }

    /// Изменение блока игроком. Блоки за пределами высоты мира игнорируются.
    pub fn set_block(&mut self, pos: IVec3, block: BlockId) {
        if !(WORLD_MIN_Y..WORLD_MAX_Y).contains(&pos.y) {
            return;
        }
        let (chunk_pos, local) = ChunkPos::split(pos);

        let Some(chunk) = self.chunks.get_mut(&chunk_pos) else {
            if block != BlockId::AIR {
                let mut chunk = Chunk::default();
                chunk.set_local(local, block);
                self.insert_chunk(chunk_pos, chunk);
                self.modified.insert(chunk_pos);
                if let Some(changes) = &mut self.changes {
                    changes.push(pos);
                }
            }
            return;
        };

        let before = chunk.get_local(local);
        if before == block {
            return;
        }
        Arc::make_mut(chunk).set_local(local, block);
        if let Some(changes) = &mut self.changes {
            changes.push(pos);
        }
        self.modified.insert(chunk_pos);
        self.dirty.insert(chunk_pos);
        // Свет обновится пошагово; при лавине правок дешевле пересчитать столбцы.
        if self.light_edits.len() < MAX_LIGHT_EDITS {
            self.light_edits.push(LightEdit { pos, before });
        } else {
            self.mark_light_dirty_around(chunk_pos.column());
        }

        // Блок на границе попадает в рамку мешей соседних чанков, в том числе диагональных
        // (через AO): для каждой оси — смещение 0 и, если блок на краю, ещё ±1.
        let last = CHUNK_SIZE as i32 - 1;
        let offsets = |coordinate: i32| match coordinate {
            0 => [0, -1],
            c if c == last => [0, 1],
            _ => [0, 0],
        };
        for dz in offsets(local.z) {
            for dy in offsets(local.y) {
                for dx in offsets(local.x) {
                    self.mark_dirty_if_loaded(chunk_pos.offset(IVec3::new(dx, dy, dz)));
                }
            }
        }
    }

    /// Перестроить меш чанка (если он загружен) — например, чтобы добавить декор.
    pub fn mark_dirty_if_loaded(&mut self, pos: ChunkPos) {
        if self.chunks.contains_key(&pos) {
            self.dirty.insert(pos);
        }
    }

    /// До `limit` чанков, требующих перестройки меша, от ближайших к `center` к дальним.
    pub fn dirty_chunks_by_distance(&self, center: ChunkPos, limit: usize) -> Vec<ChunkPos> {
        nearest_first(
            &self.dirty,
            |pos| (pos.0 - center.0).length_squared(),
            limit,
        )
    }

    pub fn dirty_count(&self) -> usize {
        self.dirty.len()
    }

    pub fn mark_clean(&mut self, pos: ChunkPos) {
        self.dirty.remove(&pos);
    }

    /// Оба канала света в точке (см. `lighting::pack`); без посчитанного света — полный день.
    pub fn light_at(&self, pos: IVec3) -> u8 {
        let (chunk, local) = ChunkPos::split(pos);
        self.light
            .get(&chunk.column())
            .map_or(lighting::pack(lighting::MAX_LIGHT, 0), |light| {
                light.packed(local.x, pos.y, local.z)
            })
    }

    pub fn column_light(&self, column: IVec2) -> Option<&Arc<ColumnLight>> {
        self.light.get(&column)
    }

    fn mark_light_dirty_around(&mut self, column: IVec2) {
        for dz in -1..=1 {
            for dx in -1..=1 {
                self.light_dirty.insert(column + IVec2::new(dx, dz));
            }
        }
    }

    /// До `limit` столбцов, чей свет нужно пересчитать, от ближайших к `center` к дальним.
    pub fn light_dirty_by_distance(&self, center: IVec2, limit: usize) -> Vec<IVec2> {
        nearest_first(
            &self.light_dirty,
            |column| (*column - center).length_squared(),
            limit,
        )
    }

    pub fn light_dirty_count(&self) -> usize {
        self.light_dirty.len()
    }

    pub fn mark_light_clean(&mut self, column: IVec2) {
        self.light_dirty.remove(&column);
    }

    /// Обновляет свет после правок блоков пошагово (`relight`) в пределах `budget`; `busy` —
    /// столбец, чей свет сейчас считается в рабочем потоке. Вызывает `LightScheduler::dispatch`.
    pub fn apply_light_edits(&mut self, busy: impl Fn(IVec2) -> bool, budget: std::time::Duration) {
        if self.light_edits.is_empty() {
            return;
        }
        let edits = std::mem::take(&mut self.light_edits);
        relight::apply(self, edits, busy, budget);
    }

    /// Принимает пересчитанный свет столбца и помечает на перестройку только те чанки,
    /// для которых видимый мешу свет действительно изменился.
    pub fn set_column_light(&mut self, column: IVec2, light: ColumnLight) {
        let changed: Vec<i32> = (MIN_CHUNK_Y..MAX_CHUNK_Y)
            .filter(|&cy| {
                self.light
                    .get(&column)
                    .is_none_or(|previous| !previous.section_equals(&light, cy))
            })
            .collect();
        self.light.insert(column, Arc::new(light));
        for cy in changed {
            self.mark_dirty_if_loaded(ChunkPos(IVec3::new(column.x, cy, column.y)));
        }
    }

    /// Свет выгруженного столбца больше не нужен.
    pub fn remove_column_light(&mut self, column: IVec2) {
        self.light.remove(&column);
        self.light_dirty.remove(&column);
    }
}

/// До `limit` ближайших элементов по возрастанию `distance`. При загрузке мира грязных
/// чанков — десятки тысяч, а за кадр разбирается несколько сотен: полная сортировка
/// каждый кадр стоила миллисекунды, отбор ближайших — линейный.
fn nearest_first<T: Copy>(
    items: &CoordSet<T>,
    distance: impl Fn(&T) -> i32,
    limit: usize,
) -> Vec<T> {
    let mut keyed: Vec<(i32, T)> = items.iter().map(|item| (distance(item), *item)).collect();
    if keyed.len() > limit {
        keyed.select_nth_unstable_by_key(limit, |(key, _)| *key);
        keyed.truncate(limit);
    }
    keyed.sort_unstable_by_key(|(key, _)| *key);
    keyed.into_iter().map(|(_, item)| item).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precipitation_stops_on_roofs_but_not_on_plants() {
        let mut world = World::default();
        assert_eq!(world.precipitation_height(3, 4), None, "столбец без света");
        world.set_block(IVec3::new(3, 70, 4), BlockId::TALL_GRASS);
        world.set_block(IVec3::new(3, 40, 4), BlockId::STONE);
        world.set_block(IVec3::new(5, 90, 4), BlockId::OAK_LEAVES);
        let light =
            lighting::compute_column_light(&lighting::LightRegion::gather(&world, IVec2::ZERO));
        world.set_column_light(IVec2::ZERO, light);

        assert_eq!(world.precipitation_height(3, 4), Some(41));
        assert_eq!(world.precipitation_height(5, 4), Some(91));
        assert_eq!(world.precipitation_height(0, 0), Some(WORLD_MIN_Y));
    }

    fn clean_world_with_chunks(positions: &[IVec3]) -> World {
        let mut world = World::default();
        for &pos in positions {
            world.insert_chunk(ChunkPos(pos), Chunk::default());
        }
        world.dirty.clear();
        world
    }

    /// Соседние координаты расходятся по разным корзинам: таблица берёт младшие биты хеша.
    #[test]
    fn coordinate_hashes_spread_over_buckets() {
        use std::hash::BuildHasher;
        let build = BuildHasherDefault::<CoordHasher>::default();
        let mut buckets = HashSet::new();
        for z in -16..16 {
            for y in MIN_CHUNK_Y..MAX_CHUNK_Y {
                for x in -16..16 {
                    let hash = build.hash_one(ChunkPos(IVec3::new(x, y, z)));
                    buckets.insert(hash & ((1 << 15) - 1));
                }
            }
        }
        let keys = 32 * 32 * WORLD_HEIGHT_CHUNKS as usize;
        // У случайного хеша — около 70 % (24 576 ключей в 32 768 корзин).
        assert!(
            buckets.len() * 10 > keys * 6,
            "{} корзин на {keys} ключей",
            buckets.len()
        );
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
            world.dirty_chunks_by_distance(ChunkPos(IVec3::ZERO), usize::MAX),
            [ChunkPos(IVec3::ZERO)]
        );
    }

    #[test]
    fn border_edit_marks_loaded_neighbor() {
        let mut world = clean_world_with_chunks(&[IVec3::ZERO, IVec3::X]);
        world.set_block(IVec3::new(15, 5, 0), BlockId::STONE);
        // Сосед по +X загружен и помечается; соседа по -Z нет — он пропускается.
        assert_eq!(
            world.dirty_chunks_by_distance(ChunkPos(IVec3::ZERO), usize::MAX),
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
            world
                .dirty_chunks_by_distance(ChunkPos(IVec3::ZERO), usize::MAX)
                .len(),
            2
        );
    }

    #[test]
    fn blocks_outside_world_height_are_ignored() {
        let mut world = World::default();
        world.set_block(IVec3::new(0, WORLD_MIN_Y - 1, 0), BlockId::STONE);
        world.set_block(IVec3::new(0, WORLD_MAX_Y, 0), BlockId::STONE);
        assert_eq!(world.chunk_count(), 0);
    }

    #[test]
    fn unchanged_block_does_not_mark_dirty() {
        let mut world = clean_world_with_chunks(&[IVec3::ZERO]);
        world.set_block(IVec3::new(1, 1, 1), BlockId::AIR);
        assert!(
            world
                .dirty_chunks_by_distance(ChunkPos(IVec3::ZERO), usize::MAX)
                .is_empty()
        );
    }
}
