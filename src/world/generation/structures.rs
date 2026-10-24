//! Постройки из шаблонов в генерации: сетка клеток, как у деревьев, — в клетке одна
//! основная постройка (и связанные с ней части сценария — `scenarios.rs`), вид, поворот и
//! место заданы хешем клетки, а пригодность места (биом, уклон, суша) — рельефом. Всё — чистые функции seed и координат. Устройство —
//! docs/structures.md.

use glam::{IVec2, IVec3};

use super::{Biome, ColumnBuilder, TerrainGenerator, trees::MAX_REACH};
use crate::{
    items::{ArmorSlot, ArmorTier, ItemId, ItemStack, ToolKind, ToolTier},
    world::{
        WORLD_MAX_Y, WORLD_MIN_Y,
        block::BlockId,
        chunk::CHUNK_SIZE,
        noise::{SplitMix64, derive_seed, hash2},
        structure::{Rotation, STRUCTURES_DIR, TEMPLATE_EXTENSION, Template},
    },
};

/// Сторона клетки сетки построек.
pub const STRUCTURE_CELL: i32 = 128;
/// Отступ постройки от края клетки: в нём не растут деревья и декор этой постройки, и
/// полоса целиком лежит в своей клетке — столбцу хватает проверить одну клетку.
pub(super) const CLEARANCE: i32 = MAX_REACH + 1;
/// Доля клеток, в которых выбирается постройка (дальше её место ещё проверяется).
const STRUCTURE_CHANCE: f32 = 0.85;
/// Доля таких клеток с подземной постройкой; в остальных — наземная по биому.
const UNDERGROUND_SHARE: f32 = 0.2;
/// Ячеек в кэше вида клетки (`KindCache`).
const KIND_CACHE_SIZE: usize = 4096;
/// Выше пола рельеф в следе постройки срезается на столько блоков, ниже нижнего слоя —
/// фундамент до земли не глубже стольких.
const MAX_CUT: i32 = 16;
const MAX_FOUNDATION: i32 = 24;

const _: () = assert!(
    STRUCTURE_CELL - 2 * CLEARANCE >= crate::world::structure::MAX_TEMPLATE_SIDE,
    "шаблон любого размера помещается в клетку"
);

/// Где ставится постройка.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Siting {
    /// На поверхности суши: перепад высот под постройкой не больше `max_drop`; рельеф
    /// над полом срезается, под нижним слоем — фундамент.
    Surface { max_drop: i32 },
    /// Под землёй, низом на высоте `min_y..max_y`, — в породе как есть.
    Underground { min_y: i32, max_y: i32 },
}

/// Вид постройки: шаблон и правила размещения.
pub struct StructureKind {
    pub name: &'static str,
    /// Шаблон, вшитый в игру.
    file: &'static [u8],
    /// Биомы, где постройка встречается (для поверхности).
    biomes: &'static [Biome],
    pub siting: Siting,
    /// Вес среди видов при выборе постройки клетки.
    weight: u32,
    /// Чем заполнить фундамент; `None` — блоком нижнего слоя.
    pub foundation: Option<BlockId>,
    /// Добыча сундуков и бочек постройки.
    loot: &'static [LootEntry],
}

/// Строка добычи: предмет с вероятностью `chance`, от `min` до `max` штук.
pub struct LootEntry {
    item: ItemId,
    chance: f32,
    min: u8,
    max: u8,
}

const fn loot(item: ItemId, chance: f32, min: u8, max: u8) -> LootEntry {
    LootEntry {
        item,
        chance,
        min,
        max,
    }
}

const HUT_LOOT: &[LootEntry] = &[
    loot(ItemId::BREAD, 0.7, 1, 3),
    loot(ItemId::APPLE, 0.5, 1, 3),
    loot(ItemId::WHEAT, 0.4, 2, 6),
    loot(ItemId::SEEDS, 0.5, 2, 5),
    loot(ItemId::TORCH, 0.6, 2, 6),
    loot(ItemId::COAL, 0.4, 2, 5),
    loot(ItemId::IRON_INGOT, 0.25, 1, 2),
    loot(ItemId::tool(ToolKind::Pickaxe, ToolTier::Stone), 0.2, 1, 1),
];
const RUINS_LOOT: &[LootEntry] = &[
    loot(ItemId::IRON_INGOT, 0.5, 1, 3),
    loot(ItemId::GOLD_INGOT, 0.3, 1, 3),
    loot(ItemId::COAL, 0.5, 2, 6),
    loot(ItemId::BREAD, 0.4, 1, 2),
    loot(ItemId::DIAMOND, 0.08, 1, 1),
    loot(ItemId::tool(ToolKind::Sword, ToolTier::Iron), 0.1, 1, 1),
];
const WATCHTOWER_LOOT: &[LootEntry] = &[
    loot(ItemId::TORCH, 0.7, 3, 8),
    loot(ItemId::COOKED_BEEF, 0.5, 1, 3),
    loot(ItemId::IRON_INGOT, 0.4, 1, 3),
    loot(ItemId::LEATHER, 0.4, 1, 3),
    loot(ItemId::armor(ArmorSlot::Head, ArmorTier::Iron), 0.1, 1, 1),
];
const DUNGEON_LOOT: &[LootEntry] = &[
    loot(ItemId::IRON_INGOT, 0.6, 1, 4),
    loot(ItemId::GOLD_INGOT, 0.4, 1, 4),
    loot(ItemId::COAL, 0.5, 3, 8),
    loot(ItemId::BREAD, 0.4, 1, 3),
    loot(ItemId::BUCKET, 0.2, 1, 1),
    loot(ItemId::DIAMOND, 0.15, 1, 2),
    loot(ItemId::tool(ToolKind::Pickaxe, ToolTier::Iron), 0.15, 1, 1),
    loot(ItemId::armor(ArmorSlot::Chest, ArmorTier::Iron), 0.08, 1, 1),
    loot(ItemId::BONE, 0.5, 1, 4),
];
const DESERT_TEMPLE_LOOT: &[LootEntry] = &[
    loot(ItemId::GOLD_INGOT, 0.6, 2, 6),
    loot(ItemId::IRON_INGOT, 0.5, 1, 4),
    loot(ItemId::DIAMOND, 0.2, 1, 2),
    loot(ItemId::ROTTEN_FLESH, 0.5, 2, 6),
    loot(ItemId::BREAD, 0.3, 1, 3),
    loot(ItemId::armor(ArmorSlot::Head, ArmorTier::Gold), 0.12, 1, 1),
    loot(ItemId::armor(ArmorSlot::Chest, ArmorTier::Gold), 0.08, 1, 1),
];
const IGLOO_LOOT: &[LootEntry] = &[
    loot(ItemId::COOKED_MUTTON, 0.6, 1, 4),
    loot(ItemId::COAL, 0.6, 2, 8),
    loot(ItemId::LEATHER, 0.5, 1, 4),
    loot(ItemId::TORCH, 0.5, 2, 6),
    loot(ItemId::APPLE, 0.3, 1, 2),
    loot(
        ItemId::armor(ArmorSlot::Feet, ArmorTier::Leather),
        0.15,
        1,
        1,
    ),
];
const SWAMP_HUT_LOOT: &[LootEntry] = &[
    loot(ItemId::BROWN_MUSHROOM, 0.6, 1, 4),
    loot(ItemId::RED_MUSHROOM, 0.6, 1, 4),
    loot(ItemId::ROTTEN_FLESH, 0.5, 1, 5),
    loot(ItemId::GOLD_INGOT, 0.3, 1, 3),
    loot(ItemId::BUCKET, 0.25, 1, 1),
    loot(ItemId::SEEDS, 0.4, 2, 6),
];
const JUNGLE_TEMPLE_LOOT: &[LootEntry] = &[
    loot(ItemId::GOLD_INGOT, 0.6, 2, 7),
    loot(ItemId::IRON_INGOT, 0.4, 1, 4),
    loot(ItemId::DIAMOND, 0.15, 1, 2),
    loot(ItemId::JUNGLE_LOG, 0.4, 2, 6),
    loot(ItemId::ROTTEN_FLESH, 0.4, 1, 4),
    loot(ItemId::tool(ToolKind::Axe, ToolTier::Iron), 0.1, 1, 1),
];
const FARM_LOOT: &[LootEntry] = &[
    loot(ItemId::WHEAT, 0.8, 3, 9),
    loot(ItemId::SEEDS, 0.7, 3, 8),
    loot(ItemId::BREAD, 0.5, 1, 4),
    loot(ItemId::APPLE, 0.3, 1, 3),
    loot(ItemId::tool(ToolKind::Hoe, ToolTier::Stone), 0.2, 1, 1),
];
const CAMPSITE_LOOT: &[LootEntry] = &[
    loot(ItemId::COOKED_BEEF, 0.5, 1, 3),
    loot(ItemId::BREAD, 0.5, 1, 3),
    loot(ItemId::TORCH, 0.6, 2, 8),
    loot(ItemId::LEATHER, 0.3, 1, 3),
    loot(ItemId::STICK, 0.4, 2, 6),
    loot(ItemId::tool(ToolKind::Axe, ToolTier::Stone), 0.2, 1, 1),
];
const MINESHAFT_LOOT: &[LootEntry] = &[
    loot(ItemId::COAL, 0.7, 3, 10),
    loot(ItemId::IRON_INGOT, 0.5, 1, 5),
    loot(ItemId::GOLD_INGOT, 0.3, 1, 3),
    loot(ItemId::TORCH, 0.5, 4, 12),
    loot(ItemId::BREAD, 0.4, 1, 3),
    loot(ItemId::DIAMOND, 0.12, 1, 2),
    loot(ItemId::tool(ToolKind::Pickaxe, ToolTier::Iron), 0.12, 1, 1),
];
const RUINED_PORTAL_LOOT: &[LootEntry] = &[
    loot(ItemId::OBSIDIAN, 0.6, 1, 4),
    loot(ItemId::GOLD_INGOT, 0.6, 2, 6),
    loot(ItemId::IRON_INGOT, 0.3, 1, 3),
    loot(ItemId::COAL, 0.4, 2, 5),
    loot(ItemId::LAVA_BUCKET, 0.08, 1, 1),
    loot(ItemId::armor(ArmorSlot::Legs, ArmorTier::Gold), 0.1, 1, 1),
];
/// Подвал под развалинами: за ним ныряют (в болоте он затоплен).
const CELLAR_LOOT: &[LootEntry] = &[
    loot(ItemId::GOLD_INGOT, 0.6, 2, 5),
    loot(ItemId::IRON_INGOT, 0.5, 2, 4),
    loot(ItemId::DIAMOND, 0.3, 1, 2),
    loot(ItemId::BUCKET, 0.2, 1, 1),
    loot(ItemId::armor(ArmorSlot::Legs, ArmorTier::Gold), 0.15, 1, 1),
];
/// Бочка у старого кострища.
const CAMP_LOOT: &[LootEntry] = &[
    loot(ItemId::TORCH, 0.6, 2, 5),
    loot(ItemId::BREAD, 0.5, 1, 2),
    loot(ItemId::COAL, 0.4, 1, 4),
    loot(ItemId::LEATHER, 0.3, 1, 2),
    loot(ItemId::RESIN, 0.3, 1, 3),
    loot(ItemId::BEDROLL, 0.08, 1, 1),
    loot(ItemId::BLUEBERRIES, 0.3, 2, 5),
];

/// Виды построек. Новый — строка здесь и файл `assets/structures/<name>.vxs`; порядок
/// строк — часть генерации (выбор по весам), новые — в конец.
pub const STRUCTURE_KINDS: &[StructureKind] = &[
    StructureKind {
        name: "hut",
        file: include_bytes!("../../../assets/structures/hut.vxs"),
        biomes: &[
            Biome::Plains,
            Biome::Forest,
            Biome::BirchForest,
            Biome::AutumnForest,
            Biome::FlowerMeadow,
            Biome::Taiga,
            Biome::SnowyPlains,
            Biome::Savanna,
        ],
        siting: Siting::Surface { max_drop: 3 },
        weight: 4,
        foundation: Some(BlockId::COBBLESTONE),
        loot: HUT_LOOT,
    },
    StructureKind {
        name: "well",
        file: include_bytes!("../../../assets/structures/well.vxs"),
        biomes: &[
            Biome::Plains,
            Biome::FlowerMeadow,
            Biome::Savanna,
            Biome::Forest,
        ],
        siting: Siting::Surface { max_drop: 2 },
        weight: 2,
        foundation: None,
        loot: &[],
    },
    StructureKind {
        name: "desert_well",
        file: include_bytes!("../../../assets/structures/desert_well.vxs"),
        biomes: &[Biome::Desert, Biome::Badlands],
        siting: Siting::Surface { max_drop: 2 },
        weight: 3,
        foundation: None,
        loot: &[],
    },
    StructureKind {
        name: "ruins",
        file: include_bytes!("../../../assets/structures/ruins.vxs"),
        biomes: &[
            Biome::Forest,
            Biome::DarkForest,
            Biome::AutumnForest,
            Biome::Taiga,
            Biome::SnowyTaiga,
            Biome::Jungle,
            Biome::Swamp,
            Biome::Plains,
            Biome::OldGrowthTaiga,
        ],
        siting: Siting::Surface { max_drop: 4 },
        weight: 3,
        foundation: Some(BlockId::COBBLESTONE),
        loot: RUINS_LOOT,
    },
    StructureKind {
        name: "watchtower",
        file: include_bytes!("../../../assets/structures/watchtower.vxs"),
        biomes: &[
            Biome::Plains,
            Biome::Savanna,
            Biome::SnowyPlains,
            Biome::Taiga,
            Biome::AlpineMeadow,
        ],
        siting: Siting::Surface { max_drop: 3 },
        weight: 2,
        foundation: Some(BlockId::COBBLESTONE),
        loot: WATCHTOWER_LOOT,
    },
    StructureKind {
        name: "dungeon",
        file: include_bytes!("../../../assets/structures/dungeon.vxs"),
        biomes: &[],
        siting: Siting::Underground {
            min_y: -40,
            max_y: 30,
        },
        weight: 3,
        foundation: None,
        loot: DUNGEON_LOOT,
    },
    StructureKind {
        name: "desert_temple",
        file: include_bytes!("../../../assets/structures/desert_temple.vxs"),
        biomes: &[Biome::Desert],
        siting: Siting::Surface { max_drop: 4 },
        weight: 3,
        foundation: Some(BlockId::SANDSTONE),
        loot: DESERT_TEMPLE_LOOT,
    },
    StructureKind {
        name: "igloo",
        file: include_bytes!("../../../assets/structures/igloo.vxs"),
        biomes: &[Biome::SnowyPlains, Biome::SnowyTaiga, Biome::SnowySlopes],
        siting: Siting::Surface { max_drop: 2 },
        weight: 3,
        foundation: Some(BlockId::SNOW),
        loot: IGLOO_LOOT,
    },
    StructureKind {
        name: "swamp_hut",
        file: include_bytes!("../../../assets/structures/swamp_hut.vxs"),
        biomes: &[Biome::Swamp],
        siting: Siting::Surface { max_drop: 3 },
        weight: 4,
        foundation: None,
        loot: SWAMP_HUT_LOOT,
    },
    StructureKind {
        name: "jungle_temple",
        file: include_bytes!("../../../assets/structures/jungle_temple.vxs"),
        biomes: &[Biome::Jungle],
        siting: Siting::Surface { max_drop: 5 },
        weight: 4,
        foundation: Some(BlockId::MOSSY_COBBLESTONE),
        loot: JUNGLE_TEMPLE_LOOT,
    },
    StructureKind {
        name: "farm",
        file: include_bytes!("../../../assets/structures/farm.vxs"),
        biomes: &[
            Biome::Plains,
            Biome::FlowerMeadow,
            Biome::Savanna,
            Biome::BirchForest,
        ],
        siting: Siting::Surface { max_drop: 2 },
        weight: 3,
        foundation: Some(BlockId::DIRT),
        loot: FARM_LOOT,
    },
    StructureKind {
        name: "campsite",
        file: include_bytes!("../../../assets/structures/campsite.vxs"),
        biomes: &[
            Biome::Forest,
            Biome::BirchForest,
            Biome::DarkForest,
            Biome::AutumnForest,
            Biome::Taiga,
            Biome::AlpineMeadow,
            Biome::OldGrowthTaiga,
        ],
        siting: Siting::Surface { max_drop: 2 },
        weight: 3,
        foundation: Some(BlockId::DIRT),
        loot: CAMPSITE_LOOT,
    },
    StructureKind {
        name: "mineshaft",
        file: include_bytes!("../../../assets/structures/mineshaft.vxs"),
        biomes: &[],
        siting: Siting::Underground {
            min_y: -50,
            max_y: 10,
        },
        weight: 2,
        foundation: None,
        loot: MINESHAFT_LOOT,
    },
    StructureKind {
        name: "ruined_portal",
        file: include_bytes!("../../../assets/structures/ruined_portal.vxs"),
        biomes: &[
            Biome::Volcanic,
            Biome::Crags,
            Biome::StonyPeaks,
            Biome::Badlands,
        ],
        siting: Siting::Surface { max_drop: 4 },
        weight: 3,
        foundation: Some(BlockId::BASALT),
        loot: RUINED_PORTAL_LOOT,
    },
];

/// Шаблоны видов во всех четырёх поворотах (индексы — как в `STRUCTURE_KINDS`).
pub(super) struct Structures {
    rotations: Vec<[Template; 4]>,
    /// Коробки для дальнего рельефа в тех же поворотах — в координатах шаблона.
    boxes: Vec<[Vec<StructureBox>; 4]>,
    /// Наибольшая сторона следа среди всех видов: место в клетке выбирается до вида.
    max_side: i32,
    /// Вид наземной постройки клетки по биому — запомненный (`structure_site`).
    kinds: KindCache,
}

/// Кэш вида наземной постройки клетки: биом в середине места считается по рельефу, а
/// `structure_site` зовут для каждого дерева и пучка травы. Ячейка — `AtomicU64` с
/// клеткой и ответом; значение — чистая функция seed и клетки, поэтому гонки потоков
/// безвредны (в худшем случае посчитают дважды).
struct KindCache(Box<[std::sync::atomic::AtomicU64]>);

impl KindCache {
    fn new() -> Self {
        Self(
            (0..KIND_CACHE_SIZE)
                .map(|_| std::sync::atomic::AtomicU64::new(0))
                .collect(),
        )
    }

    /// Ключ клетки над младшим байтом ответа: по 25 бит на координату (клетка 128 блоков —
    /// весь диапазон `i32`) и бит «занято» — пустая ячейка ни с чем не совпадает.
    fn key(cell: IVec2) -> u64 {
        const MASK: u64 = (1 << 25) - 1;
        1 << 58 | (cell.x as u64 & MASK) << 33 | (cell.y as u64 & MASK) << 8
    }

    fn slot(&self, cell: IVec2) -> &std::sync::atomic::AtomicU64 {
        let index = hash2(0x5eed, cell.x, cell.y) as usize % self.0.len();
        &self.0[index]
    }

    /// Вид клетки (`u8::MAX` — нет вида) или `compute`, если клетки нет в кэше.
    fn get_or(&self, cell: IVec2, compute: impl FnOnce() -> Option<usize>) -> Option<usize> {
        use std::sync::atomic::Ordering::Relaxed;
        let key = Self::key(cell);
        let slot = self.slot(cell);
        let stored = slot.load(Relaxed);
        if stored & !0xff == key {
            let kind = stored & 0xff;
            return (kind != 0xff).then_some(kind as usize);
        }
        let kind = compute();
        slot.store(key | kind.map_or(0xff, |kind| kind as u64), Relaxed);
        kind
    }
}

/// Постройка вдали — коробками по карте высот шаблона над полом (`structure_boxes`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StructureBox {
    pub min: IVec3,
    /// Не включая.
    pub max: IVec3,
    /// Верхний блок — им окрашена коробка.
    pub block: BlockId,
}

/// Карта высот шаблона над полом — столбцы с одинаковыми высотой и верхним блоком,
/// слитые в прямоугольники (как верхние грани плиток LOD).
fn lod_boxes(template: &Template) -> Vec<StructureBox> {
    let size = template.size();
    let top = |x: i32, z: i32| {
        (template.ground..size.y).rev().find_map(|y| {
            template
                .get(IVec3::new(x, y, z))
                .filter(|&block| block != BlockId::AIR)
                .map(|block| (y + 1, block))
        })
    };
    let mut done = vec![false; (size.x * size.z) as usize];
    let mut boxes = Vec::new();
    for z in 0..size.z {
        for x in 0..size.x {
            let here = top(x, z);
            let Some((height, block)) = here else {
                continue;
            };
            if done[(z * size.x + x) as usize] {
                continue;
            }
            let free = |x: i32, z: i32, done: &[bool]| {
                !done[(z * size.x + x) as usize] && top(x, z) == here
            };
            let mut width = 1;
            while x + width < size.x && free(x + width, z, &done) {
                width += 1;
            }
            let mut depth = 1;
            while z + depth < size.z && (0..width).all(|i| free(x + i, z + depth, &done)) {
                depth += 1;
            }
            for row in z..z + depth {
                for column in x..x + width {
                    done[(row * size.x + column) as usize] = true;
                }
            }
            boxes.push(StructureBox {
                min: IVec3::new(x, template.ground, z),
                max: IVec3::new(x + width, height, z + depth),
                block,
            });
        }
    }
    boxes
}

impl Structures {
    /// Шаблоны, вшитые в игру; `from_disk` (дев-режим) — файлы из `assets/structures`, если
    /// они есть и читаются: новый шаблон виден без пересборки.
    pub(super) fn load(from_disk: bool) -> Self {
        let rotations = STRUCTURE_KINDS
            .iter()
            .map(|kind| {
                let disk = from_disk
                    .then(|| {
                        let path = std::path::Path::new(STRUCTURES_DIR)
                            .join(format!("{}.{TEMPLATE_EXTENSION}", kind.name));
                        let data = std::fs::read(&path).ok()?;
                        Template::decode(&data)
                            .inspect_err(|err| {
                                tracing::error!("Шаблон {} не прочитан: {err}", path.display())
                            })
                            .ok()
                    })
                    .flatten();
                let template = disk.unwrap_or_else(|| {
                    Template::decode(kind.file).unwrap_or_else(|err| {
                        panic!("вшитый шаблон {} повреждён: {err}", kind.name)
                    })
                });
                [0, 1, 2, 3].map(|quarters| template.rotated(Rotation(quarters)))
            })
            .collect::<Vec<_>>();
        let boxes = rotations
            .iter()
            .map(|turned: &[Template; 4]| turned.each_ref().map(lod_boxes))
            .collect();
        let max_side = rotations
            .iter()
            .map(|turned| turned[0].size().x.max(turned[0].size().z))
            .max()
            .unwrap_or(1);
        Self {
            rotations,
            boxes,
            max_side,
            kinds: KindCache::new(),
        }
    }

    pub(super) fn template(&self, kind: usize, rotation: Rotation) -> &Template {
        &self.rotations[kind][usize::from(rotation.quarters())]
    }

    /// Хеш всех шаблонов и правил видов — часть отпечатка генератора.
    pub(super) fn digest(&self, mut mix: impl FnMut(u64)) {
        for kind in STRUCTURE_KINDS {
            kind.name.bytes().for_each(|byte| mix(u64::from(byte)));
            mix(u64::from(kind.weight));
            kind.biomes.iter().for_each(|&biome| mix(biome as u64));
            match kind.siting {
                Siting::Surface { max_drop } => mix(max_drop as u64),
                Siting::Underground { min_y, max_y } => {
                    mix((min_y as u64) << 32 | max_y as u32 as u64)
                }
            }
        }
        for rotations in &self.rotations {
            let template = &rotations[0];
            let size = template.size();
            mix((size.x as u64) << 32 | (size.y as u64) << 16 | size.z as u64);
            mix(template.ground as u64);
            for (pos, block) in template.blocks() {
                mix(((pos.x as u64) << 48) | ((pos.y as u64) << 32) | ((pos.z as u64) << 16));
                mix(u64::from(block.0));
            }
        }
    }
}

/// Постройка, которую генератор поставил в клетке.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    /// Индекс в `STRUCTURE_KINDS`.
    pub kind: usize,
    pub rotation: Rotation,
    /// Угол шаблона с наименьшими координатами.
    pub origin: IVec3,
}

/// Место постройки клетки по одному хешу — до проверки рельефа.
#[derive(Clone, Copy, Debug)]
pub(super) struct Site {
    pub(super) kind: usize,
    pub(super) rotation: Rotation,
    /// Угол следа и его размер по X, Z.
    pub(super) corner: IVec2,
    pub(super) size: IVec2,
}

impl Site {
    /// След, раздвинутый на `margin`, содержит точку.
    pub(super) fn covers(&self, x: i32, z: i32, margin: i32) -> bool {
        let min = self.corner - IVec2::splat(margin);
        let max = self.corner + self.size + IVec2::splat(margin);
        (min.x..max.x).contains(&x) && (min.y..max.y).contains(&z)
    }
}

/// Куда ставится постройка: столбец генерации или мир сервера (`/test` дев-режима).
pub trait BlockAccess {
    /// Блок клетки; `None` — клетка недоступна (вне столбца или мира).
    fn get(&self, pos: IVec3) -> Option<BlockId>;
    fn set(&mut self, pos: IVec3, block: BlockId);
}

impl BlockAccess for ColumnBuilder {
    fn get(&self, pos: IVec3) -> Option<BlockId> {
        ColumnBuilder::get(self, pos)
    }

    fn set(&mut self, pos: IVec3, block: BlockId) {
        ColumnBuilder::set(self, pos, block);
    }
}

/// Земля, на которой держится постройка и до которой идёт фундамент.
fn is_ground(block: BlockId) -> bool {
    let def = block.def();
    def.solid && !def.shape.is_ground_cover()
}

/// Ставит шаблон углом `origin` со вписыванием в рельеф по `siting`, только в столбцах
/// `columns` (`[min, max)` по X, Z). На поверхности: в следе (столбцы, где у шаблона есть
/// клетки) рельеф выше пола срезается, под нижним слоем с блоком — фундамент до земли.
pub fn build_structure(
    template: &Template,
    siting: Siting,
    foundation: Option<BlockId>,
    origin: IVec3,
    columns: (IVec2, IVec2),
    access: &mut impl BlockAccess,
) {
    let size = template.size();
    let floor = origin.y + template.ground;
    let min = columns.0.max(IVec2::new(origin.x, origin.z));
    let max = columns
        .1
        .min(IVec2::new(origin.x + size.x, origin.z + size.z));
    for z in min.y..max.y {
        for x in min.x..max.x {
            let local = |y: i32| IVec3::new(x - origin.x, y, z - origin.z);
            if (0..size.y).all(|y| template.get(local(y)).is_none()) {
                continue;
            }
            if matches!(siting, Siting::Surface { .. }) {
                for y in floor + 1..(floor + MAX_CUT).min(WORLD_MAX_Y) {
                    let pos = IVec3::new(x, y, z);
                    match access.get(pos) {
                        Some(BlockId::AIR) | None => break,
                        Some(_) => access.set(pos, BlockId::AIR),
                    }
                }
                if let Some(bottom) = template.get(local(0))
                    && is_ground(bottom)
                {
                    let fill = foundation.unwrap_or(bottom);
                    for y in ((origin.y - MAX_FOUNDATION).max(WORLD_MIN_Y)..origin.y).rev() {
                        let pos = IVec3::new(x, y, z);
                        match access.get(pos) {
                            Some(block) if !is_ground(block) => access.set(pos, fill),
                            _ => break,
                        }
                    }
                }
            }
            for y in 0..size.y {
                if let Some(block) = template.get(local(y)) {
                    access.set(origin + local(y), block);
                }
            }
        }
    }
}

/// Вид по весам среди `candidates` (индексы `STRUCTURE_KINDS`).
fn pick_kind(candidates: impl Iterator<Item = usize> + Clone, pick: u32) -> Option<usize> {
    let total: u32 = candidates
        .clone()
        .map(|kind| STRUCTURE_KINDS[kind].weight)
        .sum();
    if total == 0 {
        return None;
    }
    let mut pick = pick % total;
    candidates.into_iter().find(|&kind| {
        let weight = STRUCTURE_KINDS[kind].weight;
        let chosen = pick < weight;
        pick = pick.saturating_sub(weight);
        chosen
    })
}

fn is_underground(kind: usize) -> bool {
    matches!(STRUCTURE_KINDS[kind].siting, Siting::Underground { .. })
}

impl TerrainGenerator {
    /// Вид, поворот и след постройки клетки. По хешу — есть ли постройка, подземная ли,
    /// поворот и место: квадрат под наибольший след, шаблон ставится в его угол. Подземный
    /// вид — по весам среди подземных; наземный — среди видов биома в середине квадрата
    /// (биом — по рельефу, ответ запомнен в `KindCache`).
    pub(super) fn structure_site(&self, cell_x: i32, cell_z: i32) -> Option<Site> {
        if self.options.flat {
            return None;
        }
        let hash = hash2(derive_seed(self.seed, 600), cell_x, cell_z);
        if (hash & 0xffff) as f32 / 65535.0 >= STRUCTURE_CHANCE {
            return None;
        }
        let underground = ((hash >> 16) & 0xff) as f32 / 255.0 < UNDERGROUND_SHARE;
        let rotation = Rotation(((hash >> 24) & 3) as u8);
        let side = self.structures.max_side;
        let span = STRUCTURE_CELL - 2 * CLEARANCE - side + 1;
        let offset = IVec2::new(
            ((hash >> 26) % span as u64) as i32,
            ((hash >> 34) % span as u64) as i32,
        );
        let corner = IVec2::new(cell_x, cell_z) * STRUCTURE_CELL + IVec2::splat(CLEARANCE) + offset;
        let pick = (hash >> 42) as u32;
        let kinds = 0..STRUCTURE_KINDS.len();
        let kind = if underground {
            pick_kind(kinds.filter(|&kind| is_underground(kind)), pick)?
        } else {
            self.structures
                .kinds
                .get_or(IVec2::new(cell_x, cell_z), || {
                    let center = corner + IVec2::splat(side / 2);
                    let biome = self.biome_at(center.x, center.y);
                    pick_kind(
                        kinds.filter(|&kind| {
                            !is_underground(kind) && STRUCTURE_KINDS[kind].biomes.contains(&biome)
                        }),
                        pick,
                    )
                })?
        };
        let size = self.structures.template(kind, rotation).size();
        Some(Site {
            kind,
            rotation,
            corner,
            size: IVec2::new(size.x, size.z),
        })
    }

    /// Пол постройки на поверхности в следе `site`: середина и углы — суша без навесов,
    /// перепад высот не больше `max_drop`; пол — средняя высота.
    pub(super) fn surface_floor(&self, site: &Site, max_drop: i32) -> Option<i32> {
        let center = site.corner + site.size / 2;
        let far = site.corner + site.size - IVec2::ONE;
        let mut heights = Vec::with_capacity(5);
        for (x, z) in [
            (center.x, center.y),
            (site.corner.x, site.corner.y),
            (far.x, site.corner.y),
            (site.corner.x, far.y),
            (far.x, far.y),
        ] {
            let (height, _, water) = self.terrain(x, z);
            if height < water || self.relief(x, z).overhang > 0.0 {
                return None;
            }
            heights.push(height);
        }
        let low = *heights.iter().min()?;
        let high = *heights.iter().max()?;
        if high - low > max_drop {
            return None;
        }
        Some((heights.iter().sum::<i32>() as f32 / heights.len() as f32).round() as i32)
    }

    /// Постройка клетки, если место ей подходит: на поверхности — суша и перепад высот
    /// по углам и середине следа (биом проверен при выборе вида), под землёй — глубина:
    /// постройка целиком ниже рельефа в середине и по углам.
    pub fn structure_in_cell(&self, cell_x: i32, cell_z: i32) -> Option<Placement> {
        let site = self.structure_site(cell_x, cell_z)?;
        let template = self.structures.template(site.kind, site.rotation);
        let y = match STRUCTURE_KINDS[site.kind].siting {
            Siting::Surface { max_drop } => self.surface_floor(&site, max_drop)? - template.ground,
            Siting::Underground { min_y, max_y } => {
                let hash = hash2(derive_seed(self.seed, 601), cell_x, cell_z);
                let y = min_y + (hash % (max_y - min_y).max(1) as u64) as i32;
                let top = y + template.size().y + 4;
                let center = site.corner + site.size / 2;
                let far = site.corner + site.size - IVec2::ONE;
                let probes = [
                    center,
                    site.corner,
                    IVec2::new(far.x, site.corner.y),
                    IVec2::new(site.corner.x, far.y),
                    far,
                ];
                if probes
                    .iter()
                    .any(|probe| top > self.terrain(probe.x, probe.y).0)
                {
                    return None;
                }
                y
            }
        };
        Some(Placement {
            kind: site.kind,
            rotation: site.rotation,
            origin: IVec3::new(site.corner.x, y, site.corner.y),
        })
    }

    /// Постройки, задевающие столбец, — после руд, до травы и деревьев.
    pub(super) fn place_structures(&self, column: &mut ColumnBuilder) {
        let min = IVec2::new(column.origin.x, column.origin.z);
        let max = min + IVec2::splat(CHUNK_SIZE as i32);
        for cell_z in min.y.div_euclid(STRUCTURE_CELL)..=(max.y - 1).div_euclid(STRUCTURE_CELL) {
            for cell_x in min.x.div_euclid(STRUCTURE_CELL)..=(max.x - 1).div_euclid(STRUCTURE_CELL)
            {
                let Some(site) = self.structure_site(cell_x, cell_z) else {
                    continue;
                };
                let touches =
                    site.corner.cmplt(max).all() && (site.corner + site.size).cmpgt(min).all();
                let layout = self.scenario_layout(&site, IVec2::new(cell_x, cell_z));
                if !touches && !layout.is_some_and(|layout| layout.touches(min, max)) {
                    continue;
                }
                let Some(plan) = self.cell_plan(cell_x, cell_z) else {
                    continue;
                };
                for placement in &plan.parts {
                    let kind = &STRUCTURE_KINDS[placement.kind];
                    build_structure(
                        self.structures.template(placement.kind, placement.rotation),
                        kind.siting,
                        kind.foundation,
                        placement.origin,
                        (min, max),
                        column,
                    );
                }
                self.build_features(&plan, (min, max), column);
            }
        }
        self.place_traces((min, max), column);
    }

    /// Точка у постройки на поверхности (в её следе с полосой `CLEARANCE`): деревья и декор
    /// здесь не растут.
    pub(super) fn near_surface_structure(&self, x: i32, z: i32) -> bool {
        let (cell_x, cell_z) = (x.div_euclid(STRUCTURE_CELL), z.div_euclid(STRUCTURE_CELL));
        if self.near_trace(x, z) {
            return true;
        }
        let Some(site) = self.structure_site(cell_x, cell_z) else {
            return false;
        };
        let primary = matches!(STRUCTURE_KINDS[site.kind].siting, Siting::Surface { .. })
            && site.covers(x, z, CLEARANCE);
        if primary {
            return self.structure_in_cell(cell_x, cell_z).is_some();
        }
        // Части сценария: сначала раскладка по хешу, рельеф — только если точка рядом.
        self.scenario_layout(&site, IVec2::new(cell_x, cell_z))
            .is_some_and(|layout| layout.near_surface(x, z))
            && self
                .cell_plan(cell_x, cell_z)
                .is_some_and(|plan| self.near_scenario(&plan, x, z))
    }

    /// Ближайшая к `near` постройка вида `name` не дальше `radius` клеток: угол шаблона.
    pub fn locate_structure(&self, name: &str, near: IVec3, radius: i32) -> Option<Placement> {
        let kind = STRUCTURE_KINDS.iter().position(|kind| kind.name == name)?;
        let center = IVec2::new(near.x, near.z).div_euclid(IVec2::splat(STRUCTURE_CELL));
        (0..=radius).find_map(|ring| {
            let mut found: Option<(i64, Placement)> = None;
            for dz in -ring..=ring {
                for dx in -ring..=ring {
                    if dx.abs().max(dz.abs()) != ring {
                        continue;
                    }
                    let cell = center + IVec2::new(dx, dz);
                    let Some(placement) = self.cell_plan(cell.x, cell.y).and_then(|plan| {
                        plan.parts
                            .into_iter()
                            .find(|placement| placement.kind == kind)
                    }) else {
                        continue;
                    };
                    let offset = placement.origin - near;
                    let distance = i64::from(offset.x).pow(2) + i64::from(offset.z).pow(2);
                    if found.is_none_or(|(best, _)| distance < best) {
                        found = Some((distance, placement));
                    }
                }
            }
            found.map(|(_, placement)| placement)
        })
    }

    /// Добыча сундука или бочки постройки в `pos` — по `hash(seed, pos)`; `None` — в этой
    /// клетке шаблона нет хранилища. Хотя бы один предмет есть всегда (если у вида есть
    /// добыча).
    pub fn structure_loot(&self, pos: IVec3) -> Option<Vec<ItemStack>> {
        let table = self.loot_table(pos)?;
        let salt = hash2(derive_seed(self.seed, 602), pos.x, pos.z);
        let mut rng = SplitMix64(derive_seed(salt, pos.y as u64));
        let mut stacks = Vec::new();
        for entry in table {
            let roll = (rng.next() & 0xffff) as f32 / 65535.0;
            let count = entry.min + (rng.next() % u64::from(entry.max - entry.min + 1)) as u8;
            if roll < entry.chance {
                stacks.push(ItemStack::new(entry.item, count));
            }
        }
        if stacks.is_empty()
            && let Some(entry) = table.first()
        {
            stacks.push(ItemStack::new(entry.item, entry.min));
        }
        Some(stacks)
    }

    /// Таблица добычи хранилища в `pos`: часть-шаблон постройки, подвал или след прошлого.
    fn loot_table(&self, pos: IVec3) -> Option<&'static [LootEntry]> {
        if let Some(placement) = self.storage_part(pos) {
            return Some(STRUCTURE_KINDS[placement.kind].loot);
        }
        let cell = (
            pos.x.div_euclid(STRUCTURE_CELL),
            pos.z.div_euclid(STRUCTURE_CELL),
        );
        if let Some(plan) = self.cell_plan(cell.0, cell.1)
            && plan
                .features
                .iter()
                .any(|feature| feature.chest() == Some(pos))
        {
            return Some(CELLAR_LOOT);
        }
        self.trace_storage(pos).then_some(CAMP_LOOT)
    }

    /// Часть постройки, у которой в `pos` сундук или бочка.
    pub(super) fn storage_part(&self, pos: IVec3) -> Option<Placement> {
        let plan = self.cell_plan(
            pos.x.div_euclid(STRUCTURE_CELL),
            pos.z.div_euclid(STRUCTURE_CELL),
        )?;
        plan.parts.into_iter().find(|placement| {
            let template = self.structures.template(placement.kind, placement.rotation);
            matches!(
                template.get(pos - placement.origin),
                Some(BlockId::CHEST | BlockId::BARREL)
            )
        })
    }

    /// Постройки на поверхности с углом в прямоугольнике `[min, max)` (блоки x, z) — для
    /// дальнего рельефа: коробки по карте высот шаблона в мире.
    pub fn structure_boxes(&self, min: IVec2, max: IVec2) -> Vec<StructureBox> {
        let mut boxes = Vec::new();
        let cells = |low: i32, high: i32| {
            low.div_euclid(STRUCTURE_CELL)..=(high - 1).div_euclid(STRUCTURE_CELL)
        };
        for cell_z in cells(min.y, max.y) {
            for cell_x in cells(min.x, max.x) {
                let Some(site) = self.structure_site(cell_x, cell_z) else {
                    continue;
                };
                let inside = |corner: IVec2| corner.cmpge(min).all() && corner.cmplt(max).all();
                let layout = self.scenario_layout(&site, IVec2::new(cell_x, cell_z));
                if !inside(site.corner)
                    && !layout.is_some_and(|layout| layout.parts_inside(&inside))
                {
                    continue;
                }
                let Some(plan) = self.cell_plan(cell_x, cell_z) else {
                    continue;
                };
                for placement in plan.parts {
                    let surface = matches!(
                        STRUCTURE_KINDS[placement.kind].siting,
                        Siting::Surface { .. }
                    );
                    if !surface || !inside(IVec2::new(placement.origin.x, placement.origin.z)) {
                        continue;
                    }
                    let rotation = usize::from(placement.rotation.quarters());
                    boxes.extend(self.structures.boxes[placement.kind][rotation].iter().map(
                        |part| StructureBox {
                            min: placement.origin + part.min,
                            max: placement.origin + part.max,
                            block: part.block,
                        },
                    ));
                }
            }
        }
        boxes
    }

    /// Середины построек на поверхности (вид, x, z), чьи клетки сетки задевают
    /// прямоугольник `[min, max)` — значки на карте.
    pub fn structure_marks(&self, min: IVec2, max: IVec2) -> Vec<(usize, IVec2)> {
        let cells = |low: i32, high: i32| {
            low.div_euclid(STRUCTURE_CELL)..=(high - 1).div_euclid(STRUCTURE_CELL)
        };
        let mut marks = Vec::new();
        for cell_z in cells(min.y, max.y) {
            for cell_x in cells(min.x, max.x) {
                let Some(plan) = self.cell_plan(cell_x, cell_z) else {
                    continue;
                };
                for placement in plan.parts {
                    if matches!(
                        STRUCTURE_KINDS[placement.kind].siting,
                        Siting::Surface { .. }
                    ) {
                        let size = self
                            .structures
                            .template(placement.kind, placement.rotation)
                            .size();
                        let corner = IVec2::new(placement.origin.x, placement.origin.z);
                        marks.push((placement.kind, corner + IVec2::new(size.x, size.z) / 2));
                    }
                }
            }
        }
        marks
    }

    /// Шаблон вида постройки в повороте — для дев-режима.
    pub fn structure_template(&self, kind: usize, rotation: Rotation) -> &Template {
        self.structures.template(kind, rotation)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::world::chunk::{Chunk, ChunkPos};

    #[test]
    fn embedded_templates_load_and_fit_cells() {
        let structures = Structures::load(false);
        assert!(structures.max_side <= STRUCTURE_CELL - 2 * CLEARANCE);
        for (index, kind) in STRUCTURE_KINDS.iter().enumerate() {
            let size = structures.template(index, Rotation(0)).size();
            assert!(size.x.max(size.z) <= structures.max_side, "{}", kind.name);
            assert!(kind.weight > 0, "{}", kind.name);
            // Наземный вид без биомов не встретится никогда.
            let surface = matches!(kind.siting, Siting::Surface { .. });
            assert_eq!(surface, !kind.biomes.is_empty(), "{}", kind.name);
            assert_eq!(
                STRUCTURE_KINDS
                    .iter()
                    .filter(|other| other.name == kind.name)
                    .count(),
                1
            );
        }
    }

    /// Кэш вида отдаёт то же, что посчитано, и не путает клетки, попавшие в одну ячейку.
    #[test]
    fn kind_cache_keeps_cells_apart() {
        let cache = KindCache::new();
        let answer = |cell: IVec2| (cell.x * 7 + cell.y).rem_euclid(5) as usize;
        let answer = |cell: IVec2| (answer(cell) != 4).then(|| answer(cell));
        for round in 0..2 {
            for z in -60..60 {
                for x in -60..60 {
                    let cell = IVec2::new(x * 1_000_003, z);
                    let got = cache.get_or(cell, || answer(cell));
                    assert_eq!(got, answer(cell), "клетка {cell}, круг {round}");
                }
            }
        }
    }

    /// Каждый вид где-то встречается: биомы и правила места не исключают его.
    #[test]
    fn every_kind_generates_somewhere() {
        let generator = TerrainGenerator::new(42);
        let mut seen = vec![0; STRUCTURE_KINDS.len()];
        for cell_z in -SEARCH..SEARCH {
            for cell_x in -SEARCH..SEARCH {
                if let Some(placement) = generator.structure_in_cell(cell_x, cell_z) {
                    seen[placement.kind] += 1;
                }
            }
        }
        for (kind, count) in STRUCTURE_KINDS.iter().zip(seen) {
            assert!(count > 0, "{} не найдено", kind.name);
        }
    }
    const SEARCH: i32 = 40;

    /// Постройки встречаются, их блоки в сгенерированных столбцах — как в шаблоне (воздух
    /// шаблона могут занять только трава и снег сверху), деревья в них не растут, у
    /// сундуков есть добыча, а `/locate` находит ту же постройку.
    #[test]
    fn structures_generate_as_their_templates() {
        let generator = TerrainGenerator::new(42);
        let mut found: HashMap<usize, Placement> = HashMap::new();
        for cell_z in -12..12 {
            for cell_x in -12..12 {
                if let Some(placement) = generator.structure_in_cell(cell_x, cell_z) {
                    found.entry(placement.kind).or_insert(placement);
                }
            }
        }
        assert!(found.len() >= 4, "видов в области: {}", found.len());
        assert!(found.values().any(|placement| {
            matches!(
                STRUCTURE_KINDS[placement.kind].siting,
                Siting::Surface { .. }
            )
        }));

        for placement in found.values() {
            let template = generator.structure_template(placement.kind, placement.rotation);
            let min = placement.origin.div_euclid(IVec3::splat(CHUNK_SIZE as i32));
            let max = (placement.origin + template.size() - IVec3::ONE)
                .div_euclid(IVec3::splat(CHUNK_SIZE as i32));
            let mut chunks: HashMap<ChunkPos, Chunk> = HashMap::new();
            for cz in min.z..=max.z {
                for cx in min.x..=max.x {
                    chunks.extend(generator.generate_column(cx, cz));
                }
            }
            let block_at = |pos: IVec3| {
                let (chunk, local) = ChunkPos::split(pos);
                chunks
                    .get(&chunk)
                    .map_or(BlockId::AIR, |chunk| chunk.get_local(local))
            };
            for (pos, block) in template.blocks() {
                let world = block_at(placement.origin + pos);
                let covered = block == BlockId::AIR
                    && (world.def().shape.is_ground_cover()
                        || world.snow_layer_eighths().is_some());
                // Лаз в подвал развалин пробит в полу.
                let hatch = world.base() == BlockId::LADDER;
                assert!(
                    world == block || covered || hatch,
                    "{}: {:?} вместо {block:?} в {}",
                    STRUCTURE_KINDS[placement.kind].name,
                    world,
                    placement.origin + pos
                );
            }
            for (pos, block) in template.blocks() {
                let loot = generator.structure_loot(placement.origin + pos);
                let storage = matches!(block, BlockId::CHEST | BlockId::BARREL);
                assert_eq!(loot.is_some(), storage);
                if storage && !STRUCTURE_KINDS[placement.kind].loot.is_empty() {
                    assert!(!loot.unwrap().is_empty());
                }
            }
            if matches!(
                STRUCTURE_KINDS[placement.kind].siting,
                Siting::Surface { .. }
            ) {
                let corner = IVec2::new(placement.origin.x, placement.origin.z);
                let boxes = generator.structure_boxes(corner, corner + IVec2::ONE);
                assert!(!boxes.is_empty());
                // Коробки стоят на полу и не выше шаблона.
                let floor = placement.origin.y + template.ground;
                let top = placement.origin.y + template.size().y;
                assert!(
                    boxes
                        .iter()
                        .all(|part| part.min.y == floor && part.max.y <= top)
                );
            }
            let name = STRUCTURE_KINDS[placement.kind].name;
            let located = generator
                .locate_structure(name, placement.origin, 2)
                .expect("постройка рядом находится");
            assert_eq!(located, *placement);
        }
    }
}
