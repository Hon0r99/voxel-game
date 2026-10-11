//! Сохранение мира на диск: изменённые игроком чанки и метаданные (seed, игрок).
//!
//! Раскладка каталога мира:
//! - `world.meta` — текстовые пары `ключ=значение`;
//! - `columns/<cx>_<cz>.bin` — изменённые чанки одного столбца.
//!
//! Процедурная основа не сохраняется: она восстанавливается из seed.

mod format;

use std::{
    collections::HashSet,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

use glam::{IVec2, Vec3};

use crate::{
    items::Inventory,
    world::chunk::{Chunk, ChunkPos},
};

pub use format::{decode_column, encode_column};

/// Сундуки и печи всего мира: их немного, поэтому один файл, а не по столбцам.
const CONTAINERS_FILE: &str = "containers.txt";
const META_FILE: &str = "world.meta";
const COLUMNS_DIR: &str = "columns";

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
    /// Точка возрождения.
    pub spawn: Vec3,
}

/// Каталог одного мира. Сам по себе не хранит состояния, поэтому безопасно делится между потоками.
pub struct WorldStorage {
    root: PathBuf,
}

impl WorldStorage {
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        fs::create_dir_all(root.join(COLUMNS_DIR))?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn column_path(&self, column: IVec2) -> PathBuf {
        self.root
            .join(COLUMNS_DIR)
            .join(format!("{}_{}.bin", column.x, column.y))
    }

    /// Столбцы, для которых на диске есть файл.
    pub fn saved_columns(&self) -> io::Result<HashSet<IVec2>> {
        let mut columns = HashSet::new();
        for entry in fs::read_dir(self.root.join(COLUMNS_DIR))? {
            let name = entry?.file_name();
            let Some(stem) = name.to_str().and_then(|name| name.strip_suffix(".bin")) else {
                continue;
            };
            if let Some((x, z)) = stem.split_once('_')
                && let (Ok(x), Ok(z)) = (x.parse(), z.parse())
            {
                columns.insert(IVec2::new(x, z));
            }
        }
        Ok(columns)
    }

    pub fn load_column(&self, column: IVec2) -> io::Result<Vec<(ChunkPos, Chunk)>> {
        let bytes = fs::read(self.column_path(column))?;
        decode_column(column, &bytes)
    }

    pub fn save_column(&self, column: IVec2, chunks: &[(ChunkPos, Chunk)]) -> io::Result<()> {
        write_atomically(&self.column_path(column), &encode_column(chunks))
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

    pub fn save_meta(&self, meta: &WorldMeta) -> io::Result<()> {
        let p = meta.player_position;
        let text = format!(
            "seed={}\nplayer={},{},{}\nlook={},{}\nflying={}\nmode={}\nselected={}\ninventory={}\ntime={}\nhealth={}\nfood={}\nspawn={},{},{}\n",
            meta.seed,
            p.x,
            p.y,
            p.z,
            meta.yaw,
            meta.pitch,
            meta.flying,
            if meta.creative {
                "creative"
            } else {
                "survival"
            },
            meta.inventory.selected,
            meta.inventory.serialize(),
            meta.world_time,
            meta.health,
            meta.food,
            meta.spawn.x,
            meta.spawn.y,
            meta.spawn.z,
        );
        write_atomically(&self.root.join(META_FILE), text.as_bytes())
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
    let invalid =
        |what: &str| io::Error::new(io::ErrorKind::InvalidData, format!("world.meta: {what}"));

    let mut seed = None;
    let mut player_position = Vec3::ZERO;
    let (mut yaw, mut pitch) = (0.0, 0.0);
    let mut flying = false;
    let mut creative = false;
    let mut selected = 0;
    let mut inventory_text = None;
    let mut world_time = None;
    let (mut health, mut food) = (20.0, 20.0);
    let mut spawn = None;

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
            "time" => world_time = Some(value.trim().parse().map_err(|_| invalid(line))?),
            "health" => health = value.trim().parse().map_err(|_| invalid(line))?,
            "food" => food = value.trim().parse().map_err(|_| invalid(line))?,
            "spawn" => match floats()?[..] {
                [x, y, z] => spawn = Some(Vec3::new(x, y, z)),
                _ => return Err(invalid(line)),
            },
            // Неизвестные ключи пропускаются: их могла записать более новая версия.
            _ => {}
        }
    }

    Ok(WorldMeta {
        seed: seed.ok_or_else(|| invalid("нет seed"))?,
        player_position,
        yaw,
        pitch,
        flying,
        creative,
        inventory: match inventory_text {
            Some(text) => {
                Inventory::deserialize(&text, selected).ok_or_else(|| invalid("inventory"))?
            }
            None => Inventory::default(),
        },
        world_time: world_time.unwrap_or_default(),
        health,
        food,
        spawn: spawn.unwrap_or(player_position),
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
        storage.save_column(column, &chunks).unwrap();

        assert_eq!(storage.load_column(column).unwrap(), chunks);
        assert_eq!(storage.saved_columns().unwrap(), HashSet::from([column]));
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
                inventory
            },
            world_time: 1234.5,
            health: 13.0,
            food: 7.5,
            spawn: Vec3::new(0.5, 70.0, 0.5),
        };
        storage.save_meta(&meta).unwrap();
        assert_eq!(storage.load_meta().unwrap(), Some(meta));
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
