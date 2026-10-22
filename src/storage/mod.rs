//! Сохранение мира на диск: изменённые игроком чанки, метаданные, игроки, сундуки, мобы.
//!
//! Раскладка каталога мира:
//! - `world.json`, `players/<имя>.json`, `containers.json`, `mobs.json` — JSON (`serde`):
//!   предметы в нём — ключами (`ItemId::key`), новые поля — с `#[serde(default)]`;
//! - `regions/r.<rx>.<rz>.bin` — сжатые изменённые чанки столбцов региона (`REGION_SIZE`²)
//!   с таблицей ключей блоков;
//! - старые форматы (`world.meta` и другие текстовые файлы, `columns/<cx>_<cz>.bin`) только
//!   читаются (`legacy.rs`) и при записи переезжают в новые.
//!
//! Процедурная основа не сохраняется: она восстанавливается из seed.

mod format;
pub mod legacy;

use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::SystemTime,
};

use glam::{IVec2, IVec3, Vec3};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    containers::SavedContainers,
    items::Inventory,
    simulation::{mobs::SavedMob, weather::Weather},
    world::chunk::{Chunk, ChunkPos},
};

use format::{BlockRemap, Region, region_of};

/// Столбец внутри региона и его новые сжатые данные; `None` — удалить из сохранения.
type ColumnUpdate = ((u8, u8), Option<Vec<u8>>);

/// Файл мира в новом формате и старый текстовый, который читается, пока нового нет.
struct WorldFile {
    json: &'static str,
    legacy: &'static str,
}

const META_FILE: WorldFile = WorldFile {
    json: "world.json",
    legacy: "world.meta",
};
/// Сундуки и печи всего мира: их немного, поэтому один файл, а не по столбцам.
const CONTAINERS_FILE: WorldFile = WorldFile {
    json: "containers.json",
    legacy: "containers.txt",
};
const MOBS_FILE: WorldFile = WorldFile {
    json: "mobs.json",
    legacy: "mobs.txt",
};
/// Разведанная карта и метки карты — свои текстовые форматы (`Exploration::serialize`,
/// `Marks::serialize`).
const EXPLORED_FILE: &str = "explored.txt";
const MARKS_FILE: &str = "marks.txt";
/// Игроки сетевой игры — по файлу на имя: `<имя>.json` (старые — `<имя>.meta`).
const PLAYERS_DIR: &str = "players";
const COLUMNS_DIR: &str = "columns";
const REGIONS_DIR: &str = "regions";

/// Состояние мира, которое не выводится из seed (`world.json`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldMeta {
    pub seed: u64,
    /// Плоский мир (мастерская дев-режима).
    #[serde(default)]
    pub flat: bool,
    /// Секунды с создания мира (время суток).
    #[serde(default)]
    pub world_time: f64,
    /// Точка возрождения мира.
    pub spawn: Vec3,
    /// Погода; `None` — мир сохранён до появления погоды.
    #[serde(default)]
    pub weather: Option<Weather>,
    /// Столбцы с грядками, оставленные без игроков, и когда (секунды часов мира): по
    /// возвращении рост наверстывается (`Farming::away`).
    #[serde(default)]
    pub farms_away: Vec<(IVec2, f64)>,
    /// Хозяин мира — тот, кто играет в одиночную игру (его имя не важно).
    pub owner: PlayerRecord,
}

/// Игрок мира: где он, что у него с собой. Хозяин мира хранится в `world.json`, остальные
/// игроки сервера — в `players/<имя>.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerRecord {
    pub position: Vec3,
    #[serde(default)]
    pub yaw: f32,
    #[serde(default)]
    pub pitch: f32,
    #[serde(default)]
    pub flying: bool,
    #[serde(default)]
    pub creative: bool,
    #[serde(default)]
    pub inventory: Inventory,
    #[serde(default = "full_bar")]
    pub health: f32,
    #[serde(default = "full_bar")]
    pub food: f32,
    /// Изголовье кровати, у которой игрок возрождается; `None` — у точки мира.
    #[serde(default)]
    pub bed: Option<IVec3>,
    /// Стоянка спальника — возрождение здесь один раз.
    #[serde(default)]
    pub camp: Option<IVec3>,
}

/// Полные здоровье и сытость.
fn full_bar() -> f32 {
    20.0
}

impl PlayerRecord {
    /// Новый игрок в `position`: пустой инвентарь, полные здоровье и сытость.
    pub fn new(position: Vec3, creative: bool) -> Self {
        Self {
            position,
            yaw: 0.0,
            pitch: 0.0,
            flying: false,
            creative,
            inventory: Inventory::default(),
            health: full_bar(),
            food: full_bar(),
            bed: None,
            camp: None,
        }
    }
}

/// Изменённые чанки столбца в формате сохранений (RLE + zstd) — так их получает клиент
/// сервера.
pub fn encode_column(chunks: &[(ChunkPos, Chunk)]) -> io::Result<Vec<u8>> {
    format::compress_column(chunks)
}

pub fn decode_column(column: IVec2, bytes: &[u8]) -> io::Result<Vec<(ChunkPos, Chunk)>> {
    format::decompress_column(column, bytes)
}

/// Каталог одного мира. Делится между потоками: столбцы читает и пишет поток ввода-вывода,
/// метаданные — главный поток.
pub struct WorldStorage {
    root: PathBuf,
    /// Прочитанные регионы. Файл региона перезаписывается целиком, поэтому его столбцы
    /// держатся в памяти (сжатыми — это килобайты на изменённый столбец).
    regions: Mutex<HashMap<IVec2, Region>>,
    /// Перевод ID блоков в данных без своей таблицы ключей (`legacy::BLOCK_KEYS`); `None` —
    /// порядок блоков с тех пор не менялся.
    keyless: Option<BlockRemap>,
}

impl WorldStorage {
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        fs::create_dir_all(root.join(REGIONS_DIR))?;
        Ok(Self {
            root,
            regions: Mutex::default(),
            keyless: legacy::block_remap(),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn legacy_column_path(&self, column: IVec2) -> PathBuf {
        self.root
            .join(COLUMNS_DIR)
            .join(format!("{}_{}.bin", column.x, column.y))
    }

    fn region_path(&self, region: IVec2) -> PathBuf {
        self.root
            .join(REGIONS_DIR)
            .join(format!("r.{}.{}.bin", region.x, region.y))
    }

    /// Регион из кэша или с диска; нет файла — пустой.
    fn region<'a>(
        &self,
        regions: &'a mut HashMap<IVec2, Region>,
        region: IVec2,
    ) -> io::Result<&'a mut Region> {
        match regions.entry(region) {
            Entry::Occupied(entry) => Ok(entry.into_mut()),
            Entry::Vacant(entry) => {
                let loaded = match fs::read(self.region_path(region)) {
                    Ok(bytes) => self.current_ids(region, format::decode_region(&bytes)?)?,
                    Err(err) if err.kind() == io::ErrorKind::NotFound => Region::new(),
                    Err(err) => return Err(err),
                };
                Ok(entry.insert(loaded))
            }
        }
    }

    /// Столбцы региона в текущих ID блоков: записанные по другой таблице ключей
    /// переводятся сразу, и в кэше регионы всегда в текущих ID.
    fn current_ids(
        &self,
        region: IVec2,
        (mut columns, keys): (Region, Option<Vec<String>>),
    ) -> io::Result<Region> {
        let own;
        let remap = match &keys {
            Some(keys) => {
                own = BlockRemap::new(keys);
                own.as_ref()
            }
            None => self.keyless.as_ref(),
        };
        if let Some(remap) = remap {
            for (&(x, z), data) in &mut columns {
                let column = region * format::REGION_SIZE + IVec2::new(x.into(), z.into());
                *data = format::remap_column(column, data, remap)?;
            }
            tracing::info!(?region, "Регион переведён на текущие ID блоков");
        }
        Ok(columns)
    }

    fn lock_regions(&self) -> std::sync::MutexGuard<'_, HashMap<IVec2, Region>> {
        self.regions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Столбцы, для которых на диске есть изменения (в регионах или старых файлах).
    pub fn saved_columns(&self) -> io::Result<HashSet<IVec2>> {
        let mut columns = HashSet::new();

        let mut regions = self.lock_regions();
        for name in file_names(&self.root.join(REGIONS_DIR))? {
            let Some(coords) = name.strip_prefix("r.").and_then(|n| n.strip_suffix(".bin")) else {
                continue;
            };
            let Some(region_pos) = parse_pair(coords, '.') else {
                continue;
            };
            match self.region(&mut regions, region_pos) {
                Ok(region) => columns.extend(region.keys().map(|&(x, z)| {
                    region_pos * format::REGION_SIZE + IVec2::new(x.into(), z.into())
                })),
                Err(err) => tracing::error!(?region_pos, "Регион повреждён: {err}"),
            }
        }

        for name in file_names(&self.root.join(COLUMNS_DIR))? {
            if let Some(column) = name.strip_suffix(".bin").and_then(|n| parse_pair(n, '_')) {
                columns.insert(column);
            }
        }
        Ok(columns)
    }

    pub fn load_column(&self, column: IVec2) -> io::Result<Vec<(ChunkPos, Chunk)>> {
        let (region_pos, local) = region_of(column);
        {
            let mut regions = self.lock_regions();
            if let Some(data) = self.region(&mut regions, region_pos)?.get(&local) {
                return format::decompress_column(column, data);
            }
        }
        let bytes = fs::read(self.legacy_column_path(column))?;
        format::decode_legacy_column(column, &bytes, self.keyless.as_ref())
    }

    /// Записывает изменённые чанки столбцов; каждый затронутый регион перезаписывается один раз.
    /// Пустой список чанков удаляет столбец из сохранения.
    pub fn save_columns(&self, columns: &[(IVec2, Vec<(ChunkPos, Chunk)>)]) -> io::Result<()> {
        let mut by_region: HashMap<IVec2, Vec<ColumnUpdate>> = HashMap::new();
        for (column, chunks) in columns {
            let (region_pos, local) = region_of(*column);
            let data = if chunks.is_empty() {
                None
            } else {
                Some(format::compress_column(chunks)?)
            };
            by_region.entry(region_pos).or_default().push((local, data));
        }

        let mut regions = self.lock_regions();
        for (region_pos, updates) in by_region {
            let region = self.region(&mut regions, region_pos)?;
            for (local, data) in updates {
                match data {
                    Some(data) => region.insert(local, data),
                    None => region.remove(&local),
                };
            }
            let path = self.region_path(region_pos);
            if region.is_empty() {
                remove_if_exists(&path)?;
            } else {
                write_atomically(&path, &format::encode_region(region))?;
            }
        }
        drop(regions);

        // Только после записи региона: при сбое остаётся старый файл, а не пустота.
        for (column, _) in columns {
            remove_if_exists(&self.legacy_column_path(*column))?;
        }
        Ok(())
    }

    pub fn load_meta(&self) -> io::Result<Option<WorldMeta>> {
        read_world_file(&self.root, &META_FILE, legacy::parse_meta)
    }

    pub fn save_meta(&self, meta: &WorldMeta) -> io::Result<()> {
        write_world_file(&self.root, &META_FILE, meta)
    }

    /// Сундуки и печи; пусто, если файла нет.
    pub fn load_containers(&self) -> io::Result<SavedContainers> {
        read_world_file(&self.root, &CONTAINERS_FILE, |text| {
            Ok(legacy::parse_containers(text))
        })
        .map(Option::unwrap_or_default)
    }

    pub fn save_containers(&self, containers: &SavedContainers) -> io::Result<()> {
        write_world_file(&self.root, &CONTAINERS_FILE, containers)
    }

    /// Прирученные животные; пусто, если файла нет.
    pub fn load_mobs(&self) -> io::Result<Vec<SavedMob>> {
        read_world_file(&self.root, &MOBS_FILE, |text| Ok(legacy::parse_mobs(text)))
            .map(Option::unwrap_or_default)
    }

    pub fn save_mobs(&self, mobs: &[SavedMob]) -> io::Result<()> {
        write_world_file(&self.root, &MOBS_FILE, &mobs)
    }

    /// Разведанная карта (текст); пусто, если файла нет.
    pub fn load_exploration(&self) -> io::Result<String> {
        Ok(read_text(&self.root.join(EXPLORED_FILE))?.unwrap_or_default())
    }

    pub fn save_exploration(&self, text: &str) -> io::Result<()> {
        write_atomically(&self.root.join(EXPLORED_FILE), text.as_bytes())
    }

    /// Метки карты (текст); пусто, если файла нет.
    pub fn load_marks(&self) -> io::Result<String> {
        Ok(read_text(&self.root.join(MARKS_FILE))?.unwrap_or_default())
    }

    pub fn save_marks(&self, text: &str) -> io::Result<()> {
        write_atomically(&self.root.join(MARKS_FILE), text.as_bytes())
    }

    /// Игрок сервера по имени; `None` — ещё не заходил. Имя проверяет сервер
    /// (`server::valid_name`): только буквы, цифры, `_` и `-`.
    pub fn load_player(&self, name: &str) -> io::Result<Option<PlayerRecord>> {
        let dir = self.root.join(PLAYERS_DIR);
        match read_json(&dir.join(format!("{name}.json")))? {
            Some(player) => Ok(Some(player)),
            None => read_text(&dir.join(format!("{name}.meta")))?
                .map(|text| legacy::parse_player(&text))
                .transpose(),
        }
    }

    pub fn save_player(&self, name: &str, player: &PlayerRecord) -> io::Result<()> {
        let dir = self.root.join(PLAYERS_DIR);
        fs::create_dir_all(&dir)?;
        write_json(&dir.join(format!("{name}.json")), player)?;
        remove_if_exists(&dir.join(format!("{name}.meta")))
    }
}

/// Файл мира: JSON, а если его нет — старый текстовый (`parse_legacy`); `None` — нет ни того,
/// ни другого.
fn read_world_file<T: DeserializeOwned>(
    root: &Path,
    file: &WorldFile,
    parse_legacy: impl FnOnce(&str) -> io::Result<T>,
) -> io::Result<Option<T>> {
    match read_json(&root.join(file.json))? {
        Some(value) => Ok(Some(value)),
        None => read_text(&root.join(file.legacy))?
            .map(|text| parse_legacy(&text))
            .transpose(),
    }
}

/// Пишет JSON и удаляет старый текстовый файл: он переехал.
fn write_world_file<T: Serialize>(root: &Path, file: &WorldFile, value: &T) -> io::Result<()> {
    write_json(&root.join(file.json), value)?;
    remove_if_exists(&root.join(file.legacy))
}

fn read_json<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    let Some(bytes) = read_file(path)? else {
        return Ok(None);
    };
    serde_json::from_slice(&bytes).map(Some).map_err(|err| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {err}", path.display()),
        )
    })
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(io::Error::other)?;
    write_atomically(path, &bytes)
}

fn read_text(path: &Path) -> io::Result<Option<String>> {
    read_file(path)?
        .map(|bytes| {
            String::from_utf8(bytes).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
        })
        .transpose()
}

/// Содержимое файла; `None` — файла нет.
fn read_file(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// Мир в каталоге сохранений — для списка в главном меню.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldSummary {
    /// Имя каталога; оно же название мира.
    pub name: String,
    pub dir: PathBuf,
    /// `None` — метаданных нет или они повреждены.
    pub meta: Option<WorldMeta>,
    /// Когда мир последний раз сохранялся.
    pub last_played: Option<SystemTime>,
}

/// Миры в каталоге сохранений, недавние первыми. Нет каталога — пустой список.
pub fn list_worlds(saves: &Path) -> Vec<WorldSummary> {
    let Ok(entries) = fs::read_dir(saves) else {
        return Vec::new();
    };
    let mut worlds: Vec<WorldSummary> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if name.starts_with('.') {
                return None;
            }
            let dir = entry.path();
            let meta = read_world_file(&dir, &META_FILE, legacy::parse_meta)
                .ok()
                .flatten();
            let last_played = fs::metadata(dir.join(META_FILE.json))
                .or_else(|_| fs::metadata(dir.join(META_FILE.legacy)))
                .or_else(|_| fs::metadata(&dir))
                .and_then(|metadata| metadata.modified())
                .ok();
            Some(WorldSummary {
                name,
                dir,
                meta,
                last_played,
            })
        })
        .collect();
    worlds.sort_by(|a, b| {
        b.last_played
            .cmp(&a.last_played)
            .then_with(|| a.name.cmp(&b.name))
    });
    worlds
}

/// Имя каталога для нового мира: название без недопустимых в путях символов; если такой
/// каталог уже есть (macOS не различает регистр — это учитывает `exists`), добавляется номер.
pub fn new_world_dir_name(saves: &Path, title: &str) -> String {
    let cleaned: String = title
        .chars()
        .filter(|c| !c.is_control() && !"/\\:*?\"<>|".contains(*c))
        .collect();
    let base = cleaned.trim().trim_matches('.').trim();
    let base = if base.is_empty() { "Мир" } else { base };
    let mut name = base.to_string();
    let mut number = 2;
    while saves.join(&name).exists() {
        name = format!("{base} {number}");
        number += 1;
    }
    name
}

/// Удаляет мир целиком, со всеми изменениями игрока.
pub fn delete_world(dir: &Path) -> io::Result<()> {
    fs::remove_dir_all(dir)
}

/// Имена файлов каталога; нет каталога — пусто.
fn file_names(dir: &Path) -> io::Result<Vec<String>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut names = Vec::new();
    for entry in entries {
        if let Ok(name) = entry?.file_name().into_string() {
            names.push(name);
        }
    }
    Ok(names)
}

/// Пара целых `x<sep>z`.
fn parse_pair(text: &str, separator: char) -> Option<IVec2> {
    let (x, z) = text.split_once(separator)?;
    Some(IVec2::new(x.parse().ok()?, z.parse().ok()?))
}

fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

/// Запись во временный файл и переименование: при сбое на диске остаётся либо старая,
/// либо новая версия, но не обрезанная.
fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = path.with_extension("tmp");
    let mut file = fs::File::create(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&temporary, path)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use glam::IVec3;

    use super::*;
    use crate::world::block::BlockId;

    /// Уникальный временный каталог для теста; удаляется при выходе из области видимости.
    pub struct TempDir(pub PathBuf);

    impl TempDir {
        pub fn new() -> Self {
            static COUNTER: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "voxel-game-test-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn column_round_trips_through_disk() {
        let dir = TempDir::new();
        let storage = WorldStorage::open(&dir.0).unwrap();

        let mut chunk = Chunk::default();
        chunk.set(1, 2, 3, BlockId::STONE);
        let chunks = vec![
            (ChunkPos(IVec3::new(-4, 2, 7)), chunk),
            (ChunkPos(IVec3::new(-4, 5, 7)), Chunk::default()),
        ];
        let column = IVec2::new(-4, 7);
        let neighbour = IVec2::new(-3, 7);
        storage
            .save_columns(&[(column, chunks.clone()), (neighbour, chunks[1..].to_vec())])
            .unwrap();
        assert_eq!(storage.load_column(column).unwrap(), chunks);

        // Новый экземпляр читает с диска, а не из кэша; оба столбца — в одном файле региона.
        let reopened = WorldStorage::open(&dir.0).unwrap();
        assert_eq!(
            reopened.saved_columns().unwrap(),
            HashSet::from([column, neighbour])
        );
        assert_eq!(reopened.load_column(column).unwrap(), chunks);
        assert_eq!(fs::read_dir(dir.0.join(REGIONS_DIR)).unwrap().count(), 1);

        // Пустой список удаляет столбец, последний столбец — и файл региона.
        reopened.save_columns(&[(column, Vec::new())]).unwrap();
        assert!(reopened.load_column(column).is_err());
        reopened.save_columns(&[(neighbour, Vec::new())]).unwrap();
        assert_eq!(fs::read_dir(dir.0.join(REGIONS_DIR)).unwrap().count(), 0);
    }

    /// Сохранение прежней версии (столбец на файл) читается и при записи переезжает в регион.
    #[test]
    fn legacy_column_files_are_read_and_migrated() {
        let dir = TempDir::new();
        let column = IVec2::new(40, -70);
        let mut chunk = Chunk::default();
        chunk.set(5, 6, 7, BlockId::PLANKS);
        let chunks = vec![(ChunkPos(IVec3::new(40, 4, -70)), chunk)];
        fs::create_dir_all(dir.0.join(COLUMNS_DIR)).unwrap();
        let legacy = dir.0.join(COLUMNS_DIR).join("40_-70.bin");
        fs::write(&legacy, format::tests::legacy_column_file(&chunks)).unwrap();

        let storage = WorldStorage::open(&dir.0).unwrap();
        assert_eq!(storage.saved_columns().unwrap(), HashSet::from([column]));
        assert_eq!(storage.load_column(column).unwrap(), chunks);

        storage.save_columns(&[(column, chunks.clone())]).unwrap();
        assert!(!legacy.exists());
        let reopened = WorldStorage::open(&dir.0).unwrap();
        assert_eq!(reopened.saved_columns().unwrap(), HashSet::from([column]));
        assert_eq!(reopened.load_column(column).unwrap(), chunks);
    }

    /// Регион версии 2 (до ключей) читается в текущих ID и при записи становится версией 3
    /// со своей таблицей ключей.
    #[test]
    fn keyless_regions_are_read_and_rewritten_with_keys() {
        let dir = TempDir::new();
        let column = IVec2::new(2, 3);
        let mut chunk = Chunk::default();
        chunk.set(1, 1, 1, BlockId::PLANKS);
        let chunks = vec![(ChunkPos(IVec3::new(2, 0, 3)), chunk)];
        let (region_pos, local) = region_of(column);
        let mut region = Region::new();
        region.insert(local, format::compress_column(&chunks).unwrap());
        fs::create_dir_all(dir.0.join(REGIONS_DIR)).unwrap();
        let path = dir
            .0
            .join(REGIONS_DIR)
            .join(format!("r.{}.{}.bin", region_pos.x, region_pos.y));
        fs::write(&path, format::tests::keyless_region_file(&region)).unwrap();

        let storage = WorldStorage::open(&dir.0).unwrap();
        assert_eq!(storage.load_column(column).unwrap(), chunks);
        storage.save_columns(&[(column, chunks.clone())]).unwrap();
        let (_, keys) = format::decode_region(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(keys.as_deref(), Some(BlockId::keys()));
        assert_eq!(
            WorldStorage::open(&dir.0)
                .unwrap()
                .load_column(column)
                .unwrap(),
            chunks
        );
    }

    fn sample_meta() -> WorldMeta {
        WorldMeta {
            seed: 9_876_543_210,
            flat: true,
            world_time: 1234.5,
            spawn: Vec3::new(0.5, 70.0, 0.5),
            weather: Some({
                let mut weather = Weather::new(5);
                weather.set(crate::simulation::weather::Sky::Thunder);
                weather
            }),
            farms_away: vec![(IVec2::new(3, -4), 600.0)],
            owner: PlayerRecord {
                position: Vec3::new(-12.5, 70.25, 3.0),
                yaw: 1.5,
                pitch: -0.25,
                flying: true,
                creative: true,
                inventory: {
                    let mut inventory = Inventory::default();
                    inventory.add(crate::items::ItemId::PLANKS, 30);
                    inventory.selected = 3;
                    let mut boots = crate::items::ItemStack::new(
                        crate::items::ItemId::armor(
                            crate::items::ArmorSlot::Feet,
                            crate::items::ArmorTier::Iron,
                        ),
                        1,
                    );
                    boots.wear = 40;
                    inventory.armor[3] = Some(boots);
                    inventory
                },
                health: 13.0,
                food: 7.5,
                bed: Some(IVec3::new(-3, 64, 12)),
                camp: Some(IVec3::new(7, 65, -2)),
            },
        }
    }

    #[test]
    fn meta_round_trips_and_is_optional() {
        let dir = TempDir::new();
        let storage = WorldStorage::open(&dir.0).unwrap();
        assert_eq!(storage.load_meta().unwrap(), None);

        let meta = sample_meta();
        storage.save_meta(&meta).unwrap();
        assert_eq!(storage.load_meta().unwrap(), Some(meta.clone()));
        // Предметы в JSON — ключами, а не номерами.
        let text = fs::read_to_string(dir.0.join(META_FILE.json)).unwrap();
        assert!(
            text.contains("\"planks\"") && text.contains("\"iron_feet\""),
            "{text}"
        );

        // Игрок сервера — в своём файле, те же поля.
        assert_eq!(storage.load_player("Друг_1").unwrap(), None);
        let mut player = meta.owner.clone();
        player.bed = None;
        player.creative = false;
        storage.save_player("Друг_1", &player).unwrap();
        assert_eq!(storage.load_player("Друг_1").unwrap(), Some(player));

        // Новые поля пишутся с `#[serde(default)]`: файл без них читается.
        let minimal = r#"{"seed": 7, "spawn": [0, 64, 0], "owner": {"position": [1, 65, 2]}}"#;
        let meta: WorldMeta = serde_json::from_str(minimal).unwrap();
        assert_eq!(
            (meta.owner.health, meta.owner.inventory),
            (20.0, Inventory::default())
        );
    }

    /// Старые текстовые файлы читаются, пока нет JSON, и при записи заменяются им.
    #[test]
    fn legacy_text_files_are_read_and_replaced() {
        let dir = TempDir::new();
        let storage = WorldStorage::open(&dir.0).unwrap();
        fs::write(
            dir.0.join(META_FILE.legacy),
            "seed=5\nplayer=1,2,3\ntime=10\n",
        )
        .unwrap();
        fs::write(dir.0.join(MOBS_FILE.legacy), "cow 1 2 3 10 0\n").unwrap();
        fs::create_dir_all(dir.0.join(PLAYERS_DIR)).unwrap();
        fs::write(dir.0.join(PLAYERS_DIR).join("гость.meta"), "player=4,5,6\n").unwrap();

        let meta = storage.load_meta().unwrap().unwrap();
        assert_eq!((meta.seed, meta.world_time), (5, 10.0));
        assert_eq!(meta.owner.position, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(storage.load_mobs().unwrap().len(), 1);
        assert_eq!(
            storage.load_containers().unwrap(),
            SavedContainers::default()
        );
        let guest = storage.load_player("гость").unwrap().unwrap();
        assert_eq!(guest.position, Vec3::new(4.0, 5.0, 6.0));

        storage.save_meta(&meta).unwrap();
        storage.save_mobs(&storage.load_mobs().unwrap()).unwrap();
        storage.save_player("гость", &guest).unwrap();
        assert!(!dir.0.join(META_FILE.legacy).exists());
        assert!(!dir.0.join(MOBS_FILE.legacy).exists());
        assert!(!dir.0.join(PLAYERS_DIR).join("гость.meta").exists());
        assert_eq!(storage.load_meta().unwrap(), Some(meta));
        assert_eq!(storage.load_player("гость").unwrap(), Some(guest));
    }

    #[test]
    fn worlds_are_listed_and_new_names_do_not_collide() {
        let saves = TempDir::new();
        assert!(list_worlds(&saves.0).is_empty());

        let storage = WorldStorage::open(saves.0.join("Мир")).unwrap();
        let meta = WorldMeta {
            seed: 7,
            ..sample_meta()
        };
        storage.save_meta(&meta).unwrap();
        fs::create_dir_all(saves.0.join("пустой")).unwrap();
        fs::create_dir_all(saves.0.join(".скрытый")).unwrap();

        let worlds = list_worlds(&saves.0);
        let mut names: Vec<_> = worlds.iter().map(|world| world.name.as_str()).collect();
        names.sort();
        assert_eq!(names, ["Мир", "пустой"]);
        let world = worlds.iter().find(|world| world.name == "Мир").unwrap();
        assert_eq!(world.meta.as_ref().map(|meta| meta.seed), Some(7));

        assert_eq!(new_world_dir_name(&saves.0, "Мир"), "Мир 2");
        assert_eq!(new_world_dir_name(&saves.0, " a/b:c. "), "abc");
        assert_eq!(new_world_dir_name(&saves.0, "../.."), "Мир 2");

        delete_world(&world.dir).unwrap();
        assert_eq!(list_worlds(&saves.0).len(), 1);
    }
}
