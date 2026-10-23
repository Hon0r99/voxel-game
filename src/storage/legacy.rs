//! Сохранения до ключей блоков и предметов: регионы версии 2, столбцы версии 1 и текстовые
//! файлы (`world.meta`, `players/*.meta`, `containers.txt`, `mobs.txt`). Только чтение: при
//! записи всё переезжает в новые форматы. Файл можно удалить, когда старых миров не останется.
//!
//! ID в старых данных — индексы в таблицах ниже: до перехода на ключи блоки и предметы только
//! дописывались в конец, поэтому любое старое сохранение пользуется началом этих таблиц, как
//! бы ни менялся порядок потом.

use std::io;

use glam::{IVec3, Vec3};

use super::{PlayerRecord, WorldMeta, format::BlockRemap};
use crate::{
    containers::{CHEST_SLOTS, Container, Furnace, SavedContainers},
    items::{ARMOR_SLOTS, INVENTORY_SLOTS, Inventory, ItemId, ItemKind, ItemStack},
    simulation::{
        mobs::{MobKind, SavedMob},
        weather::Weather,
    },
    world::block::BlockId,
};

/// Ключи блоков по ID на момент перехода на ключи.
pub const BLOCK_KEYS: [&str; 188] = [
    "air",
    "stone",
    "dirt",
    "grass",
    "sand",
    "oak_log",
    "oak_leaves",
    "gravel",
    "snow",
    "water",
    "bedrock",
    "coal_ore",
    "iron_ore",
    "gold_ore",
    "diamond_ore",
    "sandstone",
    "birch_log",
    "birch_leaves",
    "spruce_log",
    "spruce_leaves",
    "cactus",
    "tall_grass",
    "yellow_flower",
    "red_flower",
    "lava",
    "cobblestone",
    "planks",
    "crafting_table",
    "torch",
    "chest",
    "furnace",
    "furnace_lit",
    "glass",
    "wool",
    "bed",
    "grass_slab",
    "dirt_slab",
    "sand_slab",
    "gravel_slab",
    "snow_slab",
    "stone_slab",
    "cobblestone_slab",
    "planks_slab",
    "sandstone_slab",
    "oak_trunk",
    "birch_trunk",
    "spruce_trunk",
    "oak_branch",
    "birch_branch",
    "spruce_branch",
    "granite",
    "diorite",
    "andesite",
    "deepslate",
    "clay",
    "terracotta",
    "white_terracotta",
    "orange_terracotta",
    "yellow_terracotta",
    "red_terracotta",
    "brown_terracotta",
    "red_sand",
    "basalt",
    "ice",
    "packed_ice",
    "podzol",
    "mud",
    "dry_grass",
    "acacia_log",
    "acacia_leaves",
    "acacia_trunk",
    "acacia_branch",
    "dark_oak_log",
    "dark_oak_leaves",
    "dark_oak_trunk",
    "dark_oak_branch",
    "jungle_log",
    "jungle_leaves",
    "jungle_trunk",
    "jungle_branch",
    "palm_leaves",
    "mossy_cobblestone",
    "fern",
    "dead_bush",
    "bed[facing=1,head=0]",
    "bed[facing=2,head=0]",
    "bed[facing=3,head=0]",
    "bed[facing=0,head=1]",
    "bed[facing=1,head=1]",
    "bed[facing=2,head=1]",
    "bed[facing=3,head=1]",
    "farmland",
    "farmland_wet",
    "wheat_seedling",
    "wheat_seedling[stage=1]",
    "wheat_seedling[stage=2]",
    "wheat_seedling[stage=3]",
    "wheat_seedling[stage=4]",
    "wheat_seedling[stage=5]",
    "wheat_seedling[stage=6]",
    "wheat_seedling[stage=7]",
    "fence",
    "ladder",
    "ladder[facing=1]",
    "ladder[facing=2]",
    "ladder[facing=3]",
    "door",
    "door[facing=1,open=0,upper=0]",
    "door[facing=2,open=0,upper=0]",
    "door[facing=3,open=0,upper=0]",
    "door[facing=0,open=1,upper=0]",
    "door[facing=1,open=1,upper=0]",
    "door[facing=2,open=1,upper=0]",
    "door[facing=3,open=1,upper=0]",
    "door[facing=0,open=0,upper=1]",
    "door[facing=1,open=0,upper=1]",
    "door[facing=2,open=0,upper=1]",
    "door[facing=3,open=0,upper=1]",
    "door[facing=0,open=1,upper=1]",
    "door[facing=1,open=1,upper=1]",
    "door[facing=2,open=1,upper=1]",
    "door[facing=3,open=1,upper=1]",
    "short_grass",
    "pebbles",
    "twigs",
    "clover",
    "brown_mushroom",
    "red_mushroom",
    "campfire",
    "campfire_off",
    "snow_layer",
    "snow_layer[layers=1]",
    "snow_layer[layers=2]",
    "snow_layer[layers=3]",
    "snow_layer[layers=4]",
    "snow_layer[layers=5]",
    "snow_layer[layers=6]",
    "lantern",
    "lantern_hanging",
    "chain",
    "trapdoor",
    "trapdoor[facing=1,open=0]",
    "trapdoor[facing=2,open=0]",
    "trapdoor[facing=3,open=0]",
    "trapdoor[facing=0,open=1]",
    "trapdoor[facing=1,open=1]",
    "trapdoor[facing=2,open=1]",
    "trapdoor[facing=3,open=1]",
    "bookshelf",
    "barrel",
    "water[level=1,falling=0]",
    "water[level=2,falling=0]",
    "water[level=3,falling=0]",
    "water[level=4,falling=0]",
    "water[level=5,falling=0]",
    "water[level=6,falling=0]",
    "water[level=7,falling=0]",
    "water[level=0,falling=1]",
    "water[level=1,falling=1]",
    "water[level=2,falling=1]",
    "water[level=3,falling=1]",
    "water[level=4,falling=1]",
    "water[level=5,falling=1]",
    "water[level=6,falling=1]",
    "water[level=7,falling=1]",
    "lava[level=1,falling=0]",
    "lava[level=2,falling=0]",
    "lava[level=3,falling=0]",
    "lava[level=4,falling=0]",
    "lava[level=5,falling=0]",
    "lava[level=6,falling=0]",
    "lava[level=7,falling=0]",
    "lava[level=0,falling=1]",
    "lava[level=1,falling=1]",
    "lava[level=2,falling=1]",
    "lava[level=3,falling=1]",
    "lava[level=4,falling=1]",
    "lava[level=5,falling=1]",
    "lava[level=6,falling=1]",
    "lava[level=7,falling=1]",
    "obsidian",
    "oak_leaves[persistent=1]",
    "birch_leaves[persistent=1]",
    "spruce_leaves[persistent=1]",
    "acacia_leaves[persistent=1]",
    "dark_oak_leaves[persistent=1]",
    "jungle_leaves[persistent=1]",
    "palm_leaves[persistent=1]",
];

/// Ключи предметов по ID на момент перехода на ключи.
pub const ITEM_KEYS: [&str; 137] = [
    "stone",
    "cobblestone",
    "dirt",
    "grass_block",
    "sand",
    "gravel",
    "sandstone",
    "snow",
    "oak_log",
    "birch_log",
    "spruce_log",
    "planks",
    "oak_leaves",
    "birch_leaves",
    "spruce_leaves",
    "cactus",
    "coal_ore",
    "iron_ore",
    "gold_ore",
    "diamond_ore",
    "bedrock",
    "crafting_table",
    "yellow_flower",
    "red_flower",
    "tall_grass",
    "stick",
    "coal",
    "iron_ingot",
    "gold_ingot",
    "diamond",
    "apple",
    "wood_pickaxe",
    "wood_axe",
    "wood_shovel",
    "wood_sword",
    "stone_pickaxe",
    "stone_axe",
    "stone_shovel",
    "stone_sword",
    "iron_pickaxe",
    "iron_axe",
    "iron_shovel",
    "iron_sword",
    "diamond_pickaxe",
    "diamond_axe",
    "diamond_shovel",
    "diamond_sword",
    "torch",
    "raw_porkchop",
    "chest",
    "furnace",
    "glass",
    "cooked_porkchop",
    "wool",
    "bed",
    "raw_beef",
    "cooked_beef",
    "dirt_slab",
    "sand_slab",
    "gravel_slab",
    "snow_slab",
    "stone_slab",
    "cobblestone_slab",
    "planks_slab",
    "sandstone_slab",
    "granite",
    "diorite",
    "andesite",
    "deepslate",
    "clay",
    "terracotta",
    "white_terracotta",
    "orange_terracotta",
    "yellow_terracotta",
    "red_terracotta",
    "brown_terracotta",
    "red_sand",
    "basalt",
    "ice",
    "packed_ice",
    "podzol",
    "mud",
    "dry_grass",
    "acacia_log",
    "dark_oak_log",
    "jungle_log",
    "acacia_leaves",
    "dark_oak_leaves",
    "jungle_leaves",
    "palm_leaves",
    "mossy_cobblestone",
    "fern",
    "dead_bush",
    "wood_hoe",
    "stone_hoe",
    "iron_hoe",
    "diamond_hoe",
    "seeds",
    "wheat",
    "bread",
    "fence",
    "ladder",
    "door",
    "clover",
    "brown_mushroom",
    "red_mushroom",
    "campfire",
    "snow_layer",
    "lantern",
    "chain",
    "trapdoor",
    "bookshelf",
    "barrel",
    "obsidian",
    "bucket",
    "water_bucket",
    "lava_bucket",
    "leather",
    "leather_head",
    "leather_chest",
    "leather_legs",
    "leather_feet",
    "gold_head",
    "gold_chest",
    "gold_legs",
    "gold_feet",
    "iron_head",
    "iron_chest",
    "iron_legs",
    "iron_feet",
    "diamond_head",
    "diamond_chest",
    "diamond_legs",
    "diamond_feet",
    "raw_mutton",
    "cooked_mutton",
    "rotten_flesh",
];

/// Перевод ID блоков старых регионов и столбцов; `None` — порядок не менялся.
pub fn block_remap() -> Option<BlockRemap> {
    BlockRemap::new(&BLOCK_KEYS)
}

/// Блок по старому ID (шаблоны построек версии 1); `None` — такого больше нет.
pub fn block(raw: u16) -> Option<BlockId> {
    BlockId::from_key(BLOCK_KEYS.get(usize::from(raw))?)
}

/// Предмет по старому ID; `None` — такого больше нет.
fn item(raw: u16) -> Option<ItemId> {
    ItemId::from_key(ITEM_KEYS.get(usize::from(raw))?)
}

/// Слоты через запятую: `id:количество`, у изношенного инструмента `id:количество:износ`,
/// `-` — пусто. `None` — строка повреждена или слотов не `len`. Предмета, которого больше
/// нет, слот пустеет.
fn parse_slots(text: &str, len: usize) -> Option<Vec<Option<ItemStack>>> {
    let parts: Vec<&str> = text.split(',').collect();
    if parts.len() != len {
        return None;
    }
    parts
        .into_iter()
        .map(|part| {
            if part == "-" {
                return Some(None);
            }
            let mut fields = part.split(':');
            let raw: u16 = fields.next()?.parse().ok()?;
            let count: u8 = fields.next()?.parse().ok()?;
            let wear: u16 = match fields.next() {
                Some(wear) => wear.parse().ok()?,
                None => 0,
            };
            if fields.next().is_some() {
                return None;
            }
            let Some(item) = item(raw) else {
                return Some(None);
            };
            let intact = item.def().durability().is_none_or(|max| wear < max);
            (count > 0 && count <= item.def().max_stack && intact).then_some(Some(ItemStack {
                item,
                count,
                wear,
            }))
        })
        .collect()
}

/// Инвентарь: слоты, выбранный слот хотбара и (необязательно) броня.
fn inventory(slots: &str, selected: usize, armor: Option<&str>) -> Option<Inventory> {
    let mut inventory = Inventory {
        selected,
        ..Inventory::default()
    };
    inventory
        .slots
        .copy_from_slice(&parse_slots(slots, INVENTORY_SLOTS)?);
    if let Some(armor) = armor {
        let armor = parse_slots(armor, ARMOR_SLOTS)?;
        for (index, stack) in armor.iter().enumerate() {
            let fits = stack.is_none_or(|stack| {
                matches!(stack.item.def().kind, ItemKind::Armor(slot, _) if slot as usize == index)
            });
            if !fits {
                return None;
            }
        }
        inventory.armor.copy_from_slice(&armor);
    }
    Some(inventory)
}

/// `world.meta`.
pub fn parse_meta(text: &str) -> io::Result<WorldMeta> {
    parse_fields(text, true)
}

/// `players/<имя>.meta`: те же ключи игрока, что в `world.meta`, без seed.
pub fn parse_player(text: &str) -> io::Result<PlayerRecord> {
    parse_fields(text, false).map(|meta| meta.owner)
}

/// Текстовые пары `ключ=значение`; `world_file = false` — файл игрока, seed не нужен.
fn parse_fields(text: &str, world_file: bool) -> io::Result<WorldMeta> {
    let invalid =
        |what: &str| io::Error::new(io::ErrorKind::InvalidData, format!("world.meta: {what}"));

    let mut seed = None;
    let mut position = Vec3::ZERO;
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
                [x, y, z] => position = Vec3::new(x, y, z),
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
            "bed" => {
                let parts: Vec<i32> = value
                    .split(',')
                    .map(|part| part.trim().parse().map_err(|_| invalid(line)))
                    .collect::<io::Result<_>>()?;
                match parts[..] {
                    [x, y, z] => bed = Some(IVec3::new(x, y, z)),
                    _ => return Err(invalid(line)),
                }
            }
            "weather" => {
                weather = Some(Weather::from_legacy_text(value).ok_or_else(|| invalid(line))?);
            }
            "kind" => flat = value.trim() == "flat",
            // Неизвестные ключи пропускаются: их могла записать более новая версия.
            _ => {}
        }
    }

    let inventory = match inventory_text {
        Some(text) => inventory(&text, selected.min(8), armor_text.as_deref())
            .ok_or_else(|| invalid("inventory"))?,
        None => Inventory::default(),
    };
    Ok(WorldMeta {
        seed: match seed {
            Some(seed) => seed,
            None if !world_file => 0,
            None => return Err(invalid("нет seed")),
        },
        flat,
        world_time: world_time.unwrap_or_default(),
        spawn: spawn.unwrap_or(position),
        weather,
        farms_away: Vec::new(),
        owner: PlayerRecord {
            position,
            yaw,
            pitch,
            flying,
            creative,
            inventory,
            health,
            food,
            bed,
            camp: None,
        },
    })
}

/// `containers.txt`: `chest x y z слоты`, `furnace x y z слоты горит всего готово`,
/// `looted x y z`. Повреждённые строки пропускаются с предупреждением.
pub fn parse_containers(text: &str) -> SavedContainers {
    let mut saved = SavedContainers::default();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let coordinate = |i: usize| parts.get(i)?.parse::<i32>().ok();
        let number = |i: usize| parts.get(i)?.parse::<f32>().ok();
        let pos = || Some(IVec3::new(coordinate(1)?, coordinate(2)?, coordinate(3)?));
        let parsed = match parts.first() {
            Some(&"looted") => pos().map(|pos| saved.looted.push(pos)),
            Some(&"chest") => (|| {
                let slots = parse_slots(parts.get(4)?, CHEST_SLOTS)?;
                let chest = Container::Chest(Box::new(slots.try_into().ok()?));
                saved.containers.push((pos()?, chest));
                Some(())
            })(),
            Some(&"furnace") => (|| {
                let furnace = Furnace {
                    slots: parse_slots(parts.get(4)?, 3)?.try_into().ok()?,
                    burn_left: number(5)?,
                    burn_total: number(6)?,
                    progress: number(7)?,
                };
                saved.containers.push((pos()?, Container::Furnace(furnace)));
                Some(())
            })(),
            _ => None,
        };
        if parsed.is_none() {
            tracing::warn!("Повреждённая запись контейнера: {line}");
        }
    }
    saved
}

/// `mobs.txt`: `вид x y z здоровье возраст`; повреждённые строки пропускаются.
pub fn parse_mobs(text: &str) -> Vec<SavedMob> {
    text.lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.split_whitespace().collect();
            let [kind, numbers @ ..] = parts.as_slice() else {
                return None;
            };
            let kind = MobKind::from_name(kind)?;
            let numbers = numbers
                .iter()
                .map(|part| part.parse::<f32>())
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            match numbers[..] {
                [x, y, z, health, age] => Some(SavedMob {
                    kind,
                    position: Vec3::new(x, y, z),
                    health,
                    age,
                }),
                _ => None,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::items::{ArmorSlot, ArmorTier, ToolKind, ToolTier};

    /// Таблицы — начало текущих: пока порядок не меняли, старые ID значат то же самое.
    #[test]
    fn frozen_tables_match_current_ids_until_reordered() {
        assert_eq!(item(11), Some(ItemId::PLANKS));
        assert_eq!(BlockId::from_key(BLOCK_KEYS[1]), Some(BlockId::STONE));
        assert!(
            BLOCK_KEYS
                .iter()
                .all(|key| BlockId::from_key(key).is_some())
        );
        assert!(ITEM_KEYS.iter().all(|key| ItemId::from_key(key).is_some()));
    }

    #[test]
    fn slots_keep_wear_and_reject_garbage() {
        let pickaxe = ItemId::tool(ToolKind::Pickaxe, ToolTier::Wood);
        assert_eq!(
            parse_slots(&format!("{}:1:10,2:5,-", pickaxe.0), 3).unwrap(),
            [
                Some(ItemStack {
                    item: pickaxe,
                    count: 1,
                    wear: 10
                }),
                Some(ItemStack::new(ItemId::DIRT, 5)),
                None
            ]
        );
        assert_eq!(
            parse_slots("11:4", 1).unwrap(),
            [Some(ItemStack::new(ItemId::PLANKS, 4))]
        );
        // Сломанный износом инструмент, лишние поля, не то число слотов — повреждено.
        assert_eq!(parse_slots(&format!("{}:1:60", pickaxe.0), 1), None);
        assert_eq!(parse_slots("11:4:0:1", 1), None);
        assert_eq!(parse_slots("1:5,2:3", 1), None);
        // Предмета с таким ID нет — слот пустеет.
        assert_eq!(parse_slots("9999:1", 1).unwrap(), [None]);
    }

    #[test]
    fn old_world_meta_is_read() {
        let helmet = ItemId::armor(ArmorSlot::Head, ArmorTier::Iron);
        let mut slots = vec!["-"; INVENTORY_SLOTS];
        slots[0] = "11:30";
        let text = format!(
            "seed=42\nplayer=1,70.5,-3\nlook=1.5,-0.25\nflying=true\nmode=creative\n\
             selected=3\ninventory={}\narmor={}:1,-,-,-\ntime=1234.5\nhealth=13\n\
             food=7.5\nspawn=0.5,70,0.5\nbed=-3,64,12\nweather=rain,100,1,0,3,77\nkind=flat\n",
            slots.join(","),
            helmet.0
        );
        let meta = parse_meta(&text).unwrap();
        assert_eq!(meta.seed, 42);
        assert!(meta.flat);
        assert_eq!(meta.world_time, 1234.5);
        assert_eq!(meta.owner.position, Vec3::new(1.0, 70.5, -3.0));
        assert!(meta.owner.creative && meta.owner.flying);
        assert_eq!(meta.owner.inventory.selected, 3);
        assert_eq!(
            meta.owner.inventory.slots[0],
            Some(ItemStack::new(ItemId::PLANKS, 30))
        );
        assert_eq!(
            meta.owner.inventory.armor[0].map(|stack| stack.item),
            Some(helmet)
        );
        assert_eq!(meta.owner.bed, Some(IVec3::new(-3, 64, 12)));
        assert!(meta.weather.is_some());

        // Без seed мир отвергается, файл игрока — нет; броня не в своём слоте — повреждение.
        assert!(parse_meta("player=1,2,3\n").is_err());
        assert!(parse_player("player=1,2,3\n").is_ok());
        let wrong = format!(
            "seed=1\ninventory={}\narmor=-,{}:1,-,-\n",
            slots.join(","),
            helmet.0
        );
        assert!(parse_meta(&wrong).is_err());
    }

    #[test]
    fn old_containers_and_mobs_are_read() {
        let mut chest = vec!["-"; CHEST_SLOTS];
        chest[7] = "29:5";
        let text = format!(
            "looted 5 70 5\nchest 1 64 -3 {}\nfurnace -10 20 4 48:2,-,- 3.5 80 0.25\nмусор\n",
            chest.join(",")
        );
        let saved = parse_containers(&text);
        assert_eq!(saved.looted, [IVec3::new(5, 70, 5)]);
        assert_eq!(saved.containers.len(), 2);
        let Container::Chest(slots) = &saved.containers[0].1 else {
            panic!("ожидался сундук");
        };
        assert_eq!(slots[7], Some(ItemStack::new(ItemId::DIAMOND, 5)));
        let Container::Furnace(furnace) = &saved.containers[1].1 else {
            panic!("ожидалась печь");
        };
        assert_eq!(
            furnace.slots[0],
            Some(ItemStack::new(ItemId::RAW_PORKCHOP, 2))
        );
        assert_eq!(furnace.burn_left, 3.5);

        let mobs = parse_mobs("sheep 0.5 11 0.5 8 -10\ncow 1 2\nдракон 1 2 3 4 5\n");
        assert_eq!(mobs.len(), 1);
        assert_eq!(mobs[0].kind, MobKind::Sheep);
        assert_eq!(mobs[0].age, -10.0);
    }
}
