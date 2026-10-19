//! Сохранение мира на диск: изменённые игроком чанки и метаданные (seed, игрок).
//!
//! Раскладка каталога мира:
//! - `world.meta` — текстовые пары `ключ=значение`;
//! - `regions/r.<rx>.<rz>.bin` — сжатые изменённые чанки столбцов региона (`REGION_SIZE`²);
//! - `columns/<cx>_<cz>.bin` — старый формат (столбец на файл), только чтение: при записи
//!   столбец переезжает в регион, а старый файл удаляется.
//!
//! Процедурная основа не сохраняется: она восстанавливается из seed.

mod format;

use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::SystemTime,
};

use glam::{IVec2, IVec3, Vec3};

use crate::{
    items::Inventory,
    simulation::weather::Weather,
    world::chunk::{Chunk, ChunkPos},
};

use format::{Region, region_of};

/// Столбец внутри региона и его новые сжатые данные; `None` — удалить из сохранения.
type ColumnUpdate = ((u8, u8), Option<Vec<u8>>);

/// Сундуки и печи всего мира: их немного, поэтому один файл, а не по столбцам.
const CONTAINERS_FILE: &str = "containers.txt";
const MOBS_FILE: &str = "mobs.txt";
const EXPLORED_FILE: &str = "explored.txt";
const MARKS_FILE: &str = "marks.txt";
const META_FILE: &str = "world.meta";
/// Игроки сетевой игры — по файлу на имя (`<имя>.meta`, ключи как у игрока в `world.meta`).
const PLAYERS_DIR: &str = "players";
const COLUMNS_DIR: &str = "columns";
const REGIONS_DIR: &str = "regions";

/// Состояние мира, которое не выводится из seed.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldMeta {
    pub seed: u64,
    pub player_position: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub flying: bool,
    pub creative: bool,
    pub inventory: Inventory,
    /// Секунды с создания мира (время суток).
    pub world_time: f64,
    pub health: f32,
    pub food: f32,
    /// Точка возрождения мира.
    pub spawn: Vec3,
    /// Изголовье кровати, у которой игрок возрождается; `None` — у точки мира.
    pub bed: Option<IVec3>,
    /// Стоянка спальника — возрождение здесь один раз.
    pub camp: Option<IVec3>,
    /// Погода; `None` — мир сохранён до появления погоды.
    pub weather: Option<Weather>,
    /// Плоский мир (мастерская дев-режима) — ключ `kind=flat`.
    pub flat: bool,
}

/// Игрок мира: где он, что у него с собой. Хозяин мира (одиночная игра) хранится в
/// `world.meta`, остальные игроки сервера — в `players/<имя>.meta`.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerRecord {
    pub position: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub flying: bool,
    pub creative: bool,
    pub inventory: Inventory,
    pub health: f32,
    pub food: f32,
    pub bed: Option<IVec3>,
    /// Стоянка спальника — возрождение здесь один раз.
    pub camp: Option<IVec3>,
}

impl WorldMeta {
    /// Хозяин мира.
    pub fn player(&self) -> PlayerRecord {
        PlayerRecord {
            position: self.player_position,
            yaw: self.yaw,
            pitch: self.pitch,
            flying: self.flying,
            creative: self.creative,
            inventory: self.inventory.clone(),
            health: self.health,
            food: self.food,
            bed: self.bed,
            camp: self.camp,
        }
    }

    pub fn set_player(&mut self, player: &PlayerRecord) {
        self.player_position = player.position;
        self.yaw = player.yaw;
        self.pitch = player.pitch;
        self.flying = player.flying;
        self.creative = player.creative;
        self.inventory = player.inventory.clone();
        self.health = player.health;
        self.food = player.food;
        self.bed = player.bed;
        self.camp = player.camp;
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

/// Строки игрока в формате `world.meta`.
fn player_text(player: &PlayerRecord) -> String {
    let p = player.position;
    let mut text = format!(
        "player={},{},{}\nlook={},{}\nflying={}\nmode={}\nselected={}\ninventory={}\nhealth={}\nfood={}\n",
        p.x,
        p.y,
        p.z,
        player.yaw,
        player.pitch,
        player.flying,
        if player.creative {
            "creative"
        } else {
            "survival"
        },
        player.inventory.selected,
        player.inventory.serialize(),
        player.health,
        player.food,
    );
    if player.inventory.armor.iter().any(Option::is_some) {
        text += &format!("armor={}\n", player.inventory.serialize_armor());
    }
    if let Some(bed) = player.bed {
        text += &format!("bed={},{},{}\n", bed.x, bed.y, bed.z);
    }
    if let Some(camp) = player.camp {
        text += &format!("camp={},{},{}\n", camp.x, camp.y, camp.z);
    }
    text
}

/// Каталог одного мира. Делится между потоками: столбцы читает и пишет поток ввода-вывода,
/// метаданные — главный поток.
pub struct WorldStorage {
    root: PathBuf,
    /// Прочитанные регионы. Файл региона перезаписывается целиком, поэтому его столбцы
    /// держатся в памяти (сжатыми — это килобайты на изменённый столбец).
    regions: Mutex<HashMap<IVec2, Region>>,
}

impl WorldStorage {
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        fs::create_dir_all(root.join(REGIONS_DIR))?;
        Ok(Self {
            root,
            regions: Mutex::default(),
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
                    Ok(bytes) => format::decode_region(&bytes)?,
                    Err(err) if err.kind() == io::ErrorKind::NotFound => Region::new(),
                    Err(err) => return Err(err),
                };
                Ok(entry.insert(loaded))
            }
        }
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
        format::decode_legacy_column(column, &bytes)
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
        let text = match fs::read_to_string(self.root.join(META_FILE)) {
            Ok(text) => text,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        };
        parse_meta(&text).map(Some)
    }

    /// Содержимое сундуков и печей (текст, см. `containers.rs`); пусто, если файла нет.
    pub fn load_containers(&self) -> io::Result<String> {
        match fs::read_to_string(self.root.join(CONTAINERS_FILE)) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(String::new()),
            result => result,
        }
    }

    pub fn save_containers(&self, text: &str) -> io::Result<()> {
        write_atomically(&self.root.join(CONTAINERS_FILE), text.as_bytes())
    }

    /// Прирученные животные (текст, см. `Mobs::serialize`); пусто, если файла нет.
    pub fn load_mobs(&self) -> io::Result<String> {
        match fs::read_to_string(self.root.join(MOBS_FILE)) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(String::new()),
            result => result,
        }
    }

    pub fn save_mobs(&self, text: &str) -> io::Result<()> {
        write_atomically(&self.root.join(MOBS_FILE), text.as_bytes())
    }

    /// Разведанная карта (текст, см. `Exploration::serialize`); пусто, если файла нет.
    pub fn load_exploration(&self) -> io::Result<String> {
        match fs::read_to_string(self.root.join(EXPLORED_FILE)) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(String::new()),
            result => result,
        }
    }

    pub fn save_exploration(&self, text: &str) -> io::Result<()> {
        write_atomically(&self.root.join(EXPLORED_FILE), text.as_bytes())
    }

    /// Метки карты (текст, см. `Marks::serialize`); пусто, если файла нет.
    pub fn load_marks(&self) -> io::Result<String> {
        match fs::read_to_string(self.root.join(MARKS_FILE)) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(String::new()),
            result => result,
        }
    }

    pub fn save_marks(&self, text: &str) -> io::Result<()> {
        write_atomically(&self.root.join(MARKS_FILE), text.as_bytes())
    }

    pub fn save_meta(&self, meta: &WorldMeta) -> io::Result<()> {
        let mut text = format!(
            "seed={}\n{}time={}\nspawn={},{},{}\n",
            meta.seed,
            player_text(&meta.player()),
            meta.world_time,
            meta.spawn.x,
            meta.spawn.y,
            meta.spawn.z,
        );
        if let Some(weather) = &meta.weather {
            text += &format!("weather={}\n", weather.serialize());
        }
        if meta.flat {
            text += "kind=flat\n";
        }
        write_atomically(&self.root.join(META_FILE), text.as_bytes())
    }

    fn player_path(&self, name: &str) -> PathBuf {
        self.root.join(PLAYERS_DIR).join(format!("{name}.meta"))
    }

    /// Игрок сервера по имени; `None` — ещё не заходил. Имя проверяет сервер
    /// (`server::valid_name`): только буквы, цифры, `_` и `-`.
    pub fn load_player(&self, name: &str) -> io::Result<Option<PlayerRecord>> {
        let text = match fs::read_to_string(self.player_path(name)) {
            Ok(text) => text,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        };
        parse_fields(&text, false).map(|meta| Some(meta.player()))
    }

    pub fn save_player(&self, name: &str, player: &PlayerRecord) -> io::Result<()> {
        fs::create_dir_all(self.root.join(PLAYERS_DIR))?;
        write_atomically(&self.player_path(name), player_text(player).as_bytes())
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
            let meta_path = dir.join(META_FILE);
            let meta = fs::read_to_string(&meta_path)
                .ok()
                .and_then(|text| parse_meta(&text).ok());
            let last_played = fs::metadata(&meta_path)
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

fn parse_meta(text: &str) -> io::Result<WorldMeta> {
    parse_fields(text, true)
}

/// Разбор `world.meta` или файла игрока (`world_file = false`: seed не нужен).
fn parse_fields(text: &str, world_file: bool) -> io::Result<WorldMeta> {
    let invalid =
        |what: &str| io::Error::new(io::ErrorKind::InvalidData, format!("world.meta: {what}"));

    let mut seed = None;
    let mut player_position = Vec3::ZERO;
    let (mut yaw, mut pitch) = (0.0, 0.0);
    let mut flying = false;
    let mut creative = false;
    let mut selected = 0;
    let mut inventory_text = None;
    let mut armor_text = None;
    let mut world_time = None;
    let (mut health, mut food) = (20.0, 20.0);
    let mut spawn = None;
    let mut bed = None;
    let mut camp = None;
    let mut weather = None;
    let mut flat = false;

    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let (key, value) = line.split_once('=').ok_or_else(|| invalid(line))?;
        let floats = || -> io::Result<Vec<f32>> {
            value
                .split(',')
                .map(|part| part.trim().parse().map_err(|_| invalid(line)))
                .collect()
        };
        match key.trim() {
            "seed" => seed = Some(value.trim().parse().map_err(|_| invalid(line))?),
            "player" => match floats()?[..] {
                [x, y, z] => player_position = Vec3::new(x, y, z),
                _ => return Err(invalid(line)),
            },
            "look" => match floats()?[..] {
                [y, p] => (yaw, pitch) = (y, p),
                _ => return Err(invalid(line)),
            },
            "flying" => flying = value.trim().parse().map_err(|_| invalid(line))?,
            "mode" => creative = value.trim() == "creative",
            "selected" => selected = value.trim().parse().map_err(|_| invalid(line))?,
            "inventory" => inventory_text = Some(value.trim().to_string()),
            "armor" => armor_text = Some(value.trim().to_string()),
            "time" => world_time = Some(value.trim().parse().map_err(|_| invalid(line))?),
            "health" => health = value.trim().parse().map_err(|_| invalid(line))?,
            "food" => food = value.trim().parse().map_err(|_| invalid(line))?,
            "spawn" => match floats()?[..] {
                [x, y, z] => spawn = Some(Vec3::new(x, y, z)),
                _ => return Err(invalid(line)),
            },
            "bed" | "camp" => {
                let parts: Vec<i32> = value
                    .split(',')
                    .map(|part| part.trim().parse().map_err(|_| invalid(line)))
                    .collect::<io::Result<_>>()?;
                let cell = match parts[..] {
                    [x, y, z] => Some(IVec3::new(x, y, z)),
                    _ => return Err(invalid(line)),
                };
                if key.trim() == "bed" {
                    bed = cell;
                } else {
                    camp = cell;
                }
            }
            "weather" => weather = Some(Weather::parse(value).ok_or_else(|| invalid(line))?),
            "kind" => flat = value.trim() == "flat",
            // Неизвестные ключи пропускаются: их могла записать более новая версия.
            _ => {}
        }
    }

    Ok(WorldMeta {
        seed: match seed {
            Some(seed) => seed,
            None if !world_file => 0,
            None => return Err(invalid("нет seed")),
        },
        player_position,
        yaw,
        pitch,
        flying,
        creative,
        inventory: {
            let mut inventory = match inventory_text {
                Some(text) => {
                    Inventory::deserialize(&text, selected).ok_or_else(|| invalid("inventory"))?
                }
                None => Inventory::default(),
            };
            if let Some(text) = armor_text {
                inventory
                    .deserialize_armor(&text)
                    .ok_or_else(|| invalid("armor"))?;
            }
            inventory
        },
        world_time: world_time.unwrap_or_default(),
        health,
        food,
        spawn: spawn.unwrap_or(player_position),
        bed,
        camp,
        weather,
        flat,
    })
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

    #[test]
    fn meta_round_trips_and_is_optional() {
        let dir = TempDir::new();
        let storage = WorldStorage::open(&dir.0).unwrap();
        assert_eq!(storage.load_meta().unwrap(), None);

        let meta = WorldMeta {
            seed: 9_876_543_210,
            player_position: Vec3::new(-12.5, 70.25, 3.0),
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
            world_time: 1234.5,
            health: 13.0,
            food: 7.5,
            spawn: Vec3::new(0.5, 70.0, 0.5),
            bed: Some(IVec3::new(-3, 64, 12)),
            camp: Some(IVec3::new(7, 65, -2)),
            weather: Some({
                let mut weather = Weather::new(5);
                weather.set(crate::simulation::weather::Sky::Thunder);
                weather
            }),
            flat: true,
        };
        storage.save_meta(&meta).unwrap();
        assert_eq!(storage.load_meta().unwrap(), Some(meta.clone()));

        // Игрок сервера — в своём файле, те же поля.
        assert_eq!(storage.load_player("Друг_1").unwrap(), None);
        let mut player = meta.player();
        player.bed = None;
        player.creative = false;
        storage.save_player("Друг_1", &player).unwrap();
        assert_eq!(storage.load_player("Друг_1").unwrap(), Some(player));
    }

    #[test]
    fn worlds_are_listed_and_new_names_do_not_collide() {
        let saves = TempDir::new();
        assert!(list_worlds(&saves.0).is_empty());

        let storage = WorldStorage::open(saves.0.join("Мир")).unwrap();
        let meta = WorldMeta {
            seed: 7,
            player_position: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            flying: false,
            creative: true,
            inventory: Inventory::default(),
            world_time: 0.0,
            health: 20.0,
            food: 20.0,
            spawn: Vec3::ZERO,
            bed: None,
            camp: None,
            weather: None,
            flat: false,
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

    #[test]
    fn meta_without_seed_is_rejected() {
        assert!(parse_meta("player=1,2,3\n").is_err());
    }
}
