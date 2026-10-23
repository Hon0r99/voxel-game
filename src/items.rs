//! Предметы, стеки и инвентарь игрока.
//!
//! Предмет — не блок: блоки ставятся в мир, а предметы лежат в инвентаре. Блочный предмет
//! ссылается на блок, остальные (материалы, инструменты, еда) существуют только в инвентаре.

use crate::world::block::{
    BUILDING_FORMS, BUILDING_MATERIALS, BlockId, BlockShape, FIRST_FORM, Face, Loot, NEW_SLABS,
    TextureId,
};

/// Компактный ID предмета. Сохраняется в мир, поэтому новые предметы — только в конец таблицы.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(into = "u16", try_from = "u16")]
#[repr(transparent)]
pub struct ItemId(pub u16);

/// Из сети приходят только существующие ID: несуществующий уронил бы `def()`.
impl TryFrom<u16> for ItemId {
    type Error = String;

    fn try_from(raw: u16) -> Result<Self, Self::Error> {
        Self::from_raw(raw).ok_or_else(|| format!("нет предмета с ID {raw}"))
    }
}

impl From<ItemId> for u16 {
    fn from(item: ItemId) -> Self {
        item.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    Pickaxe,
    Axe,
    Shovel,
    Sword,
    /// Мотыга вспахивает землю; ID — отдельно от остальных инструментов, в конце таблицы.
    Hoe,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ToolTier {
    Wood,
    Stone,
    Iron,
    Diamond,
}

/// Куда надевается броня; порядок — индекс слота брони (`Inventory::armor`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArmorSlot {
    Head,
    Chest,
    Legs,
    Feet,
}

impl ArmorSlot {
    pub const ALL: [ArmorSlot; ARMOR_SLOTS] = [Self::Head, Self::Chest, Self::Legs, Self::Feet];

    /// Название пустого слота (подсказка в окне инвентаря).
    pub fn name(self) -> &'static str {
        match self {
            Self::Head => "Шлем",
            Self::Chest => "Нагрудник",
            Self::Legs => "Поножи",
            Self::Feet => "Ботинки",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ArmorTier {
    Leather,
    Gold,
    Iron,
    Diamond,
}

impl ArmorTier {
    pub const ALL: [ArmorTier; 4] = [Self::Leather, Self::Gold, Self::Iron, Self::Diamond];

    /// Цвет материала: иконки и броня на моделях игроков.
    pub const fn color(self) -> [u8; 3] {
        match self {
            Self::Leather => [140, 88, 50],
            Self::Gold => [235, 195, 60],
            Self::Iron => [205, 205, 212],
            Self::Diamond => [90, 222, 212],
        }
    }

    /// Из чего крафтится.
    pub fn material(self) -> ItemId {
        match self {
            Self::Leather => ItemId::LEATHER,
            Self::Gold => ItemId::GOLD_INGOT,
            Self::Iron => ItemId::IRON_INGOT,
            Self::Diamond => ItemId::DIAMOND,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Block(BlockId),
    Material,
    Tool(ToolKind, ToolTier),
    /// Сколько единиц голода восстанавливает.
    Food(u8),
    /// Семена: сажаются на пашню и становятся этим блоком.
    Seed(BlockId),
    /// Ведро: пустое (`None`) черпает источник жидкости, полное выливает этот источник.
    Bucket(Option<BlockId>),
    /// Часть брони: надевается в свой слот и снижает урон от ударов.
    Armor(ArmorSlot, ArmorTier),
}

#[derive(Clone, Copy)]
pub struct ItemDef {
    pub name: &'static str,
    pub kind: ItemKind,
    pub max_stack: u8,
    /// Иконка предмета; `None` у блоков — берётся боковая текстура блока.
    icon: Option<TextureId>,
}

impl ItemDef {
    /// Сколько использований выдерживает инструмент; `None` — предмет не изнашивается.
    pub fn durability(&self) -> Option<u16> {
        match self.kind {
            ItemKind::Tool(_, tier) => Some(match tier {
                ToolTier::Wood => 60,
                ToolTier::Stone => 132,
                ToolTier::Iron => 251,
                ToolTier::Diamond => 1562,
            }),
            // Как в Minecraft: основа части × множитель материала.
            ItemKind::Armor(slot, tier) => {
                let base = [11, 16, 15, 13][slot as usize];
                let factor = [5, 7, 15, 33][tier as usize];
                Some(base * factor)
            }
            _ => None,
        }
    }

    /// Очки защиты части брони (полный алмазный комплект — 20, максимум); у прочих — 0.
    pub fn defense(&self) -> u8 {
        match self.kind {
            ItemKind::Armor(slot, tier) => {
                const POINTS: [[u8; ARMOR_SLOTS]; 4] =
                    [[1, 3, 2, 1], [2, 5, 3, 1], [2, 6, 5, 2], [3, 8, 6, 3]];
                POINTS[tier as usize][slot as usize]
            }
            _ => 0,
        }
    }

    const fn armor(name: &'static str, slot: ArmorSlot, tier: ArmorTier, icon: TextureId) -> Self {
        Self {
            name,
            kind: ItemKind::Armor(slot, tier),
            max_stack: 1,
            icon: Some(icon),
        }
    }

    const fn block(name: &'static str, block: BlockId) -> Self {
        Self {
            name,
            kind: ItemKind::Block(block),
            max_stack: 64,
            icon: None,
        }
    }

    /// Блочный предмет со своей иконкой (кровать — не боковая грань половины).
    const fn block_with_icon(name: &'static str, block: BlockId, icon: TextureId) -> Self {
        let mut def = Self::block_icon(name, block, icon);
        def.max_stack = 1;
        def
    }

    /// Блок со своей иконкой вместо грани (забор, дверь).
    const fn block_icon(name: &'static str, block: BlockId, icon: TextureId) -> Self {
        let mut def = Self::block(name, block);
        def.icon = Some(icon);
        def
    }

    const fn material(name: &'static str, icon: TextureId) -> Self {
        Self {
            name,
            kind: ItemKind::Material,
            max_stack: 64,
            icon: Some(icon),
        }
    }

    const fn tool(name: &'static str, kind: ToolKind, tier: ToolTier, icon: TextureId) -> Self {
        Self {
            name,
            kind: ItemKind::Tool(kind, tier),
            max_stack: 1,
            icon: Some(icon),
        }
    }

    const fn seed(name: &'static str, crop: BlockId, icon: TextureId) -> Self {
        Self {
            name,
            kind: ItemKind::Seed(crop),
            max_stack: 64,
            icon: Some(icon),
        }
    }

    const fn bucket(name: &'static str, contents: Option<BlockId>, icon: TextureId) -> Self {
        Self {
            name,
            kind: ItemKind::Bucket(contents),
            max_stack: if contents.is_some() { 1 } else { 16 },
            icon: Some(icon),
        }
    }

    const fn food(name: &'static str, nourishment: u8, icon: TextureId) -> Self {
        Self {
            name,
            kind: ItemKind::Food(nourishment),
            max_stack: 64,
            icon: Some(icon),
        }
    }
}

// Полный реестр ID: часть предметов пока используется только через таблицу.
#[allow(dead_code)]
impl ItemId {
    pub const STONE: Self = Self(0);
    pub const COBBLESTONE: Self = Self(1);
    pub const DIRT: Self = Self(2);
    pub const GRASS_BLOCK: Self = Self(3);
    pub const SAND: Self = Self(4);
    pub const GRAVEL: Self = Self(5);
    pub const SANDSTONE: Self = Self(6);
    pub const SNOW: Self = Self(7);
    pub const OAK_LOG: Self = Self(8);
    pub const BIRCH_LOG: Self = Self(9);
    pub const SPRUCE_LOG: Self = Self(10);
    pub const PLANKS: Self = Self(11);
    pub const OAK_LEAVES: Self = Self(12);
    pub const BIRCH_LEAVES: Self = Self(13);
    pub const SPRUCE_LEAVES: Self = Self(14);
    pub const CACTUS: Self = Self(15);
    pub const COAL_ORE: Self = Self(16);
    pub const IRON_ORE: Self = Self(17);
    pub const GOLD_ORE: Self = Self(18);
    pub const DIAMOND_ORE: Self = Self(19);
    pub const BEDROCK: Self = Self(20);
    pub const CRAFTING_TABLE: Self = Self(21);
    pub const YELLOW_FLOWER: Self = Self(22);
    pub const RED_FLOWER: Self = Self(23);
    pub const TALL_GRASS: Self = Self(24);
    pub const STICK: Self = Self(25);
    pub const COAL: Self = Self(26);
    pub const IRON_INGOT: Self = Self(27);
    pub const GOLD_INGOT: Self = Self(28);
    pub const DIAMOND: Self = Self(29);
    pub const APPLE: Self = Self(30);
    pub const TORCH: Self = Self(47);
    pub const RAW_PORKCHOP: Self = Self(48);
    pub const CHEST: Self = Self(49);
    pub const FURNACE: Self = Self(50);
    pub const GLASS: Self = Self(51);
    pub const COOKED_PORKCHOP: Self = Self(52);
    pub const WOOL: Self = Self(53);
    pub const BED: Self = Self(54);
    pub const RAW_BEEF: Self = Self(55);
    pub const COOKED_BEEF: Self = Self(56);
    pub const DIRT_SLAB: Self = Self(57);
    pub const SAND_SLAB: Self = Self(58);
    pub const GRAVEL_SLAB: Self = Self(59);
    pub const SNOW_SLAB: Self = Self(60);
    pub const STONE_SLAB: Self = Self(61);
    pub const COBBLESTONE_SLAB: Self = Self(62);
    pub const PLANKS_SLAB: Self = Self(63);
    pub const SANDSTONE_SLAB: Self = Self(64);
    pub const ACACIA_LOG: Self = Self(83);
    pub const DARK_OAK_LOG: Self = Self(84);
    pub const JUNGLE_LOG: Self = Self(85);
    pub const SEEDS: Self = Self(97);
    pub const WHEAT: Self = Self(98);
    pub const BREAD: Self = Self(99);
    pub const FENCE: Self = Self(100);
    pub const LADDER: Self = Self(101);
    pub const DOOR: Self = Self(102);
    pub const CLOVER: Self = Self(103);
    pub const BROWN_MUSHROOM: Self = Self(104);
    pub const RED_MUSHROOM: Self = Self(105);
    pub const CAMPFIRE: Self = Self(106);
    pub const SNOW_LAYER: Self = Self(107);
    pub const LANTERN: Self = Self(108);
    pub const CHAIN: Self = Self(109);
    pub const TRAPDOOR: Self = Self(110);
    pub const BOOKSHELF: Self = Self(111);
    pub const BARREL: Self = Self(112);
    pub const OBSIDIAN: Self = Self(113);
    pub const BUCKET: Self = Self(114);
    pub const WATER_BUCKET: Self = Self(115);
    pub const LAVA_BUCKET: Self = Self(116);
    pub const LEATHER: Self = Self(117);
    pub const RAW_MUTTON: Self = Self(134);
    pub const COOKED_MUTTON: Self = Self(135);
    pub const ROTTEN_FLESH: Self = Self(136);
    /// Первый из 16 инструментов: по 4 вида (кирка, топор, лопата, меч) на материал.
    const FIRST_TOOL: u16 = 31;
    /// Первая из 4 мотыг (по материалам).
    const FIRST_HOE: u16 = 93;
    /// Первая из 16 частей брони: по 4 части (шлем, нагрудник, поножи, ботинки) на материал.
    const FIRST_ARMOR: u16 = 118;

    pub const fn armor(slot: ArmorSlot, tier: ArmorTier) -> Self {
        Self(Self::FIRST_ARMOR + tier as u16 * 4 + slot as u16)
    }

    pub const fn tool(kind: ToolKind, tier: ToolTier) -> Self {
        match kind {
            ToolKind::Hoe => Self(Self::FIRST_HOE + tier as u16),
            _ => Self(Self::FIRST_TOOL + tier as u16 * 4 + kind as u16),
        }
    }

    pub fn def(self) -> &'static ItemDef {
        &ITEMS[self.0 as usize]
    }

    /// ID из сохранённых данных; `None`, если такого предмета нет.
    pub fn from_raw(raw: u16) -> Option<Self> {
        ((raw as usize) < ITEMS.len()).then_some(Self(raw))
    }

    /// Все предметы — для творческого режима.
    pub fn all() -> impl Iterator<Item = ItemId> {
        (0..ITEMS.len() as u16).map(ItemId)
    }

    /// Блочный предмет для блока (например, чтобы взять блок в творческом режиме).
    /// Ведро с источником этой жидкости.
    pub fn bucket_of(source: BlockId) -> Option<Self> {
        Self::all().find(|item| item.def().kind == ItemKind::Bucket(Some(source)))
    }

    pub fn for_block(block: BlockId) -> Option<Self> {
        Self::all().find(|item| item.def().kind == ItemKind::Block(block))
    }

    pub fn block(self) -> Option<BlockId> {
        match self.def().kind {
            ItemKind::Block(block) => Some(block),
            _ => None,
        }
    }

    /// Слой texture array для иконки.
    pub fn icon_layer(self) -> u32 {
        let def = self.def();
        match (def.icon, def.kind) {
            (Some(icon), _) => icon.layer(),
            (None, ItemKind::Block(block)) => block
                .def()
                .textures
                .map_or(0, |textures| textures[Face::PosZ.index()].layer()),
            (None, _) => 0,
        }
    }

    /// Силуэт иконки: части квадрата `[x0, y0, x1, y1]` (доли, y вниз), в которых рисуется
    /// иконка, и их число. У полублока — нижняя половина, у ступенек — ещё правая верхняя
    /// четверть, у бруса — полоса посередине; у остального — весь квадрат.
    pub fn icon_parts(self) -> ([[f32; 4]; 2], usize) {
        const FULL: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
        const LOWER: [f32; 4] = [0.0, 0.5, 1.0, 1.0];
        let def = self.def();
        let shape = match (def.icon, def.kind) {
            (None, ItemKind::Block(block)) => block.def().shape,
            _ => BlockShape::Cube,
        };
        match shape {
            BlockShape::Slab => ([LOWER, FULL], 1),
            BlockShape::Stairs { .. } => ([LOWER, [0.5, 0.0, 1.0, 0.5]], 2),
            BlockShape::Post { radius } => {
                let half = f32::from(radius) / 16.0;
                ([[0.5 - half, 0.0, 0.5 + half, 1.0], FULL], 1)
            }
            _ => ([FULL, FULL], 1),
        }
    }
}

/// Предметов, записанных строками; за ними — формы строительных материалов.
const BASE_ITEM_COUNT: usize = 137;
const ITEM_COUNT: usize = BASE_ITEM_COUNT + NEW_SLABS + 2 * BUILDING_MATERIALS;

/// Все предметы: `BASE_ITEMS` и за ними формы строительных материалов по материалам
/// (новый полублок, брус, ступеньки) — в творческом они рядом.
static ITEMS: [ItemDef; ITEM_COUNT] = with_building_forms();

const fn with_building_forms() -> [ItemDef; ITEM_COUNT] {
    let mut all = [ItemDef::block("", BlockId::AIR); ITEM_COUNT];
    let mut index = 0;
    while index < BASE_ITEM_COUNT {
        all[index] = BASE_ITEMS[index];
        index += 1;
    }
    let mut row = 0;
    while row < BUILDING_MATERIALS {
        let forms = &BUILDING_FORMS[row];
        if forms.slab.0 >= FIRST_FORM {
            all[index] = ItemDef::block(forms.names[0], forms.slab);
            index += 1;
        }
        all[index] = ItemDef::block(forms.names[1], forms.post);
        all[index + 1] = ItemDef::block(forms.names[2], forms.stairs);
        index += 2;
        row += 1;
    }
    assert!(index == ITEM_COUNT, "число предметов форм не сходится");
    all
}

const BASE_ITEMS: [ItemDef; BASE_ITEM_COUNT] = [
    ItemDef::block("Камень", BlockId::STONE),
    ItemDef::block("Булыжник", BlockId::COBBLESTONE),
    ItemDef::block("Земля", BlockId::DIRT),
    ItemDef::block("Дёрн", BlockId::GRASS),
    ItemDef::block("Песок", BlockId::SAND),
    ItemDef::block("Гравий", BlockId::GRAVEL),
    ItemDef::block("Песчаник", BlockId::SANDSTONE),
    ItemDef::block("Снег", BlockId::SNOW),
    ItemDef::block("Бревно дуба", BlockId::OAK_LOG),
    ItemDef::block("Бревно берёзы", BlockId::BIRCH_LOG),
    ItemDef::block("Бревно ели", BlockId::SPRUCE_LOG),
    ItemDef::block("Доски", BlockId::PLANKS),
    ItemDef::block("Листва дуба", BlockId::OAK_LEAVES),
    ItemDef::block("Листва берёзы", BlockId::BIRCH_LEAVES),
    ItemDef::block("Хвоя ели", BlockId::SPRUCE_LEAVES),
    ItemDef::block("Кактус", BlockId::CACTUS),
    ItemDef::block("Угольная руда", BlockId::COAL_ORE),
    ItemDef::block("Железная руда", BlockId::IRON_ORE),
    ItemDef::block("Золотая руда", BlockId::GOLD_ORE),
    ItemDef::block("Алмазная руда", BlockId::DIAMOND_ORE),
    ItemDef::block("Бедрок", BlockId::BEDROCK),
    ItemDef::block("Верстак", BlockId::CRAFTING_TABLE),
    ItemDef::block("Одуванчик", BlockId::YELLOW_FLOWER),
    ItemDef::block("Мак", BlockId::RED_FLOWER),
    ItemDef::block("Высокая трава", BlockId::TALL_GRASS),
    ItemDef::material("Палка", TextureId::Stick),
    ItemDef::material("Уголь", TextureId::Coal),
    ItemDef::material("Железный слиток", TextureId::IronIngot),
    ItemDef::material("Золотой слиток", TextureId::GoldIngot),
    ItemDef::material("Алмаз", TextureId::Diamond),
    ItemDef::food("Яблоко", 4, TextureId::Apple),
    ItemDef::tool(
        "Деревянная кирка",
        ToolKind::Pickaxe,
        ToolTier::Wood,
        TextureId::WoodenPickaxe,
    ),
    ItemDef::tool(
        "Деревянный топор",
        ToolKind::Axe,
        ToolTier::Wood,
        TextureId::WoodenAxe,
    ),
    ItemDef::tool(
        "Деревянная лопата",
        ToolKind::Shovel,
        ToolTier::Wood,
        TextureId::WoodenShovel,
    ),
    ItemDef::tool(
        "Деревянный меч",
        ToolKind::Sword,
        ToolTier::Wood,
        TextureId::WoodenSword,
    ),
    ItemDef::tool(
        "Каменная кирка",
        ToolKind::Pickaxe,
        ToolTier::Stone,
        TextureId::StonePickaxe,
    ),
    ItemDef::tool(
        "Каменный топор",
        ToolKind::Axe,
        ToolTier::Stone,
        TextureId::StoneAxe,
    ),
    ItemDef::tool(
        "Каменная лопата",
        ToolKind::Shovel,
        ToolTier::Stone,
        TextureId::StoneShovel,
    ),
    ItemDef::tool(
        "Каменный меч",
        ToolKind::Sword,
        ToolTier::Stone,
        TextureId::StoneSword,
    ),
    ItemDef::tool(
        "Железная кирка",
        ToolKind::Pickaxe,
        ToolTier::Iron,
        TextureId::IronPickaxe,
    ),
    ItemDef::tool(
        "Железный топор",
        ToolKind::Axe,
        ToolTier::Iron,
        TextureId::IronAxe,
    ),
    ItemDef::tool(
        "Железная лопата",
        ToolKind::Shovel,
        ToolTier::Iron,
        TextureId::IronShovel,
    ),
    ItemDef::tool(
        "Железный меч",
        ToolKind::Sword,
        ToolTier::Iron,
        TextureId::IronSword,
    ),
    ItemDef::tool(
        "Алмазная кирка",
        ToolKind::Pickaxe,
        ToolTier::Diamond,
        TextureId::DiamondPickaxe,
    ),
    ItemDef::tool(
        "Алмазный топор",
        ToolKind::Axe,
        ToolTier::Diamond,
        TextureId::DiamondAxe,
    ),
    ItemDef::tool(
        "Алмазная лопата",
        ToolKind::Shovel,
        ToolTier::Diamond,
        TextureId::DiamondShovel,
    ),
    ItemDef::tool(
        "Алмазный меч",
        ToolKind::Sword,
        ToolTier::Diamond,
        TextureId::DiamondSword,
    ),
    ItemDef::block("Факел", BlockId::TORCH),
    ItemDef::food("Сырая свинина", 3, TextureId::RawPorkchop),
    ItemDef::block("Сундук", BlockId::CHEST),
    ItemDef::block("Печь", BlockId::FURNACE),
    ItemDef::block("Стекло", BlockId::GLASS),
    ItemDef::food("Жареная свинина", 8, TextureId::CookedPorkchop),
    ItemDef::block("Шерсть", BlockId::WOOL),
    ItemDef::block_with_icon("Кровать", BlockId::BED, TextureId::BedItem),
    ItemDef::food("Сырая говядина", 3, TextureId::RawBeef),
    ItemDef::food("Стейк", 8, TextureId::CookedBeef),
    ItemDef::block("Полублок земли", BlockId::DIRT_SLAB),
    ItemDef::block("Полублок песка", BlockId::SAND_SLAB),
    ItemDef::block("Полублок гравия", BlockId::GRAVEL_SLAB),
    ItemDef::block("Полублок снега", BlockId::SNOW_SLAB),
    ItemDef::block("Полублок камня", BlockId::STONE_SLAB),
    ItemDef::block("Полублок булыжника", BlockId::COBBLESTONE_SLAB),
    ItemDef::block("Полублок досок", BlockId::PLANKS_SLAB),
    ItemDef::block("Полублок песчаника", BlockId::SANDSTONE_SLAB),
    ItemDef::block("Гранит", BlockId::GRANITE),
    ItemDef::block("Диорит", BlockId::DIORITE),
    ItemDef::block("Андезит", BlockId::ANDESITE),
    ItemDef::block("Глубинный сланец", BlockId::DEEPSLATE),
    ItemDef::block("Глина", BlockId::CLAY),
    ItemDef::block("Терракота", BlockId::TERRACOTTA),
    ItemDef::block("Белая терракота", BlockId::WHITE_TERRACOTTA),
    ItemDef::block("Оранжевая терракота", BlockId::ORANGE_TERRACOTTA),
    ItemDef::block("Жёлтая терракота", BlockId::YELLOW_TERRACOTTA),
    ItemDef::block("Красная терракота", BlockId::RED_TERRACOTTA),
    ItemDef::block("Коричневая терракота", BlockId::BROWN_TERRACOTTA),
    ItemDef::block("Красный песок", BlockId::RED_SAND),
    ItemDef::block("Базальт", BlockId::BASALT),
    ItemDef::block("Лёд", BlockId::ICE),
    ItemDef::block("Плотный лёд", BlockId::PACKED_ICE),
    ItemDef::block("Подзол", BlockId::PODZOL),
    ItemDef::block("Ил", BlockId::MUD),
    ItemDef::block("Сухой дёрн", BlockId::DRY_GRASS),
    ItemDef::block("Бревно акации", BlockId::ACACIA_LOG),
    ItemDef::block("Бревно тёмного дуба", BlockId::DARK_OAK_LOG),
    ItemDef::block("Бревно тропического дерева", BlockId::JUNGLE_LOG),
    ItemDef::block("Листва акации", BlockId::ACACIA_LEAVES),
    ItemDef::block("Листва тёмного дуба", BlockId::DARK_OAK_LEAVES),
    ItemDef::block("Листва тропического дерева", BlockId::JUNGLE_LEAVES),
    ItemDef::block("Листья пальмы", BlockId::PALM_LEAVES),
    ItemDef::block("Замшелый булыжник", BlockId::MOSSY_COBBLESTONE),
    ItemDef::block("Папоротник", BlockId::FERN),
    ItemDef::block("Сухой куст", BlockId::DEAD_BUSH),
    ItemDef::tool(
        "Деревянная мотыга",
        ToolKind::Hoe,
        ToolTier::Wood,
        TextureId::WoodenHoe,
    ),
    ItemDef::tool(
        "Каменная мотыга",
        ToolKind::Hoe,
        ToolTier::Stone,
        TextureId::StoneHoe,
    ),
    ItemDef::tool(
        "Железная мотыга",
        ToolKind::Hoe,
        ToolTier::Iron,
        TextureId::IronHoe,
    ),
    ItemDef::tool(
        "Алмазная мотыга",
        ToolKind::Hoe,
        ToolTier::Diamond,
        TextureId::DiamondHoe,
    ),
    ItemDef::seed("Семена пшеницы", BlockId::WHEAT_SEEDLING, TextureId::Seeds),
    ItemDef::material("Пшеница", TextureId::Wheat),
    ItemDef::food("Хлеб", 5, TextureId::Bread),
    ItemDef::block_icon("Забор", BlockId::FENCE, TextureId::FenceItem),
    ItemDef::block("Лестница", BlockId::LADDER),
    ItemDef::block_icon("Дверь", BlockId::DOOR, TextureId::DoorItem),
    ItemDef::block("Клевер", BlockId::CLOVER),
    ItemDef::block("Бурый гриб", BlockId::BROWN_MUSHROOM),
    ItemDef::block("Красный гриб", BlockId::RED_MUSHROOM),
    ItemDef::block_icon("Костёр", BlockId::CAMPFIRE, TextureId::CampfireItem),
    ItemDef::block("Слой снега", BlockId::SNOW_LAYER),
    ItemDef::block("Фонарь", BlockId::LANTERN),
    ItemDef::block("Цепь", BlockId::CHAIN),
    ItemDef::block("Люк", BlockId::TRAPDOOR),
    ItemDef::block("Книжная полка", BlockId::BOOKSHELF),
    ItemDef::block("Бочка", BlockId::BARREL),
    ItemDef::block("Обсидиан", BlockId::OBSIDIAN),
    ItemDef::bucket("Ведро", None, TextureId::Bucket),
    ItemDef::bucket("Ведро воды", Some(BlockId::WATER), TextureId::WaterBucket),
    ItemDef::bucket("Ведро лавы", Some(BlockId::LAVA), TextureId::LavaBucket),
    ItemDef::material("Кожа", TextureId::Leather),
    ItemDef::armor(
        "Кожаный шлем",
        ArmorSlot::Head,
        ArmorTier::Leather,
        TextureId::LeatherHelmet,
    ),
    ItemDef::armor(
        "Кожаная куртка",
        ArmorSlot::Chest,
        ArmorTier::Leather,
        TextureId::LeatherChestplate,
    ),
    ItemDef::armor(
        "Кожаные штаны",
        ArmorSlot::Legs,
        ArmorTier::Leather,
        TextureId::LeatherLeggings,
    ),
    ItemDef::armor(
        "Кожаные ботинки",
        ArmorSlot::Feet,
        ArmorTier::Leather,
        TextureId::LeatherBoots,
    ),
    ItemDef::armor(
        "Золотой шлем",
        ArmorSlot::Head,
        ArmorTier::Gold,
        TextureId::GoldHelmet,
    ),
    ItemDef::armor(
        "Золотой нагрудник",
        ArmorSlot::Chest,
        ArmorTier::Gold,
        TextureId::GoldChestplate,
    ),
    ItemDef::armor(
        "Золотые поножи",
        ArmorSlot::Legs,
        ArmorTier::Gold,
        TextureId::GoldLeggings,
    ),
    ItemDef::armor(
        "Золотые ботинки",
        ArmorSlot::Feet,
        ArmorTier::Gold,
        TextureId::GoldBoots,
    ),
    ItemDef::armor(
        "Железный шлем",
        ArmorSlot::Head,
        ArmorTier::Iron,
        TextureId::IronHelmet,
    ),
    ItemDef::armor(
        "Железный нагрудник",
        ArmorSlot::Chest,
        ArmorTier::Iron,
        TextureId::IronChestplate,
    ),
    ItemDef::armor(
        "Железные поножи",
        ArmorSlot::Legs,
        ArmorTier::Iron,
        TextureId::IronLeggings,
    ),
    ItemDef::armor(
        "Железные ботинки",
        ArmorSlot::Feet,
        ArmorTier::Iron,
        TextureId::IronBoots,
    ),
    ItemDef::armor(
        "Алмазный шлем",
        ArmorSlot::Head,
        ArmorTier::Diamond,
        TextureId::DiamondHelmet,
    ),
    ItemDef::armor(
        "Алмазный нагрудник",
        ArmorSlot::Chest,
        ArmorTier::Diamond,
        TextureId::DiamondChestplate,
    ),
    ItemDef::armor(
        "Алмазные поножи",
        ArmorSlot::Legs,
        ArmorTier::Diamond,
        TextureId::DiamondLeggings,
    ),
    ItemDef::armor(
        "Алмазные ботинки",
        ArmorSlot::Feet,
        ArmorTier::Diamond,
        TextureId::DiamondBoots,
    ),
    ItemDef::food("Сырая баранина", 2, TextureId::RawMutton),
    ItemDef::food("Жареная баранина", 6, TextureId::CookedMutton),
    ItemDef::food("Гнилая плоть", 2, TextureId::RottenFlesh),
];

/// Что выпадает из сломанного блока (`BlockDef::loot`). `roll` — случайное число места:
/// у каждого из выпадений свои биты, они не зависят друг от друга.
pub fn block_loot(block: BlockId, roll: u64) -> impl Iterator<Item = (ItemId, u8)> {
    block
        .def()
        .loot
        .into_iter()
        .enumerate()
        .filter_map(move |(index, loot)| {
            let roll = roll.rotate_right(32 * index as u32);
            match loot {
                Loot::Itself => ItemId::for_block(block.base()).map(|item| (item, 1)),
                Loot::Nothing => None,
                Loot::Item { item, min, max } => {
                    Some((item, min + (roll % u64::from(max - min + 1)) as u8))
                }
                Loot::Rare { item, one_in } => {
                    roll.is_multiple_of(u64::from(one_in)).then_some((item, 1))
                }
            }
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ItemStack {
    pub item: ItemId,
    pub count: u8,
    /// Износ инструмента: сколько использований из `ItemDef::durability` потрачено.
    pub wear: u16,
}

impl ItemStack {
    pub fn new(item: ItemId, count: u8) -> Self {
        Self {
            item,
            count,
            wear: 0,
        }
    }

    /// Оставшаяся прочность (0–1); `None` — у предмета нет прочности или он новый.
    pub fn durability_left(&self) -> Option<f32> {
        let max = self.item.def().durability()?;
        (self.wear > 0).then(|| 1.0 - self.wear as f32 / max as f32)
    }

    /// Износ на `amount` использований; `true` — инструмент сломался.
    pub fn wear_out(&mut self, amount: u16) -> bool {
        let Some(max) = self.item.def().durability() else {
            return false;
        };
        self.wear = self.wear.saturating_add(amount);
        self.wear >= max
    }
}

pub const HOTBAR_SLOTS: usize = 9;
pub const INVENTORY_SLOTS: usize = 36;
/// Слоты брони: голова, грудь, ноги, ступни (`ArmorSlot`).
pub const ARMOR_SLOTS: usize = 4;
/// Очки защиты сверх этого не помогают; каждое снимает 1/25 урона (максимум — 80 %).
pub const MAX_DEFENSE: u8 = 20;

/// Кнопка мыши в экране инвентаря.
/// Слоты через запятую: `id:количество`, у изношенного инструмента `id:количество:износ`,
/// или `-` для пустого.
pub fn serialize_slots(slots: &[Option<ItemStack>]) -> String {
    slots
        .iter()
        .map(|slot| match slot {
            Some(stack) if stack.wear > 0 => {
                format!("{}:{}:{}", stack.item.0, stack.count, stack.wear)
            }
            Some(stack) => format!("{}:{}", stack.item.0, stack.count),
            None => "-".to_string(),
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Обратное к `serialize_slots`; `None`, если строка повреждена или слотов не `len`.
pub fn parse_slots(text: &str, len: usize) -> Option<Vec<Option<ItemStack>>> {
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
            let item = ItemId::from_raw(fields.next()?.parse().ok()?)?;
            let count: u8 = fields.next()?.parse().ok()?;
            let wear: u16 = match fields.next() {
                Some(wear) => wear.parse().ok()?,
                None => 0,
            };
            let intact = item.def().durability().is_none_or(|max| wear < max);
            (count > 0 && count <= item.def().max_stack && intact && fields.next().is_none())
                .then_some(Some(ItemStack { item, count, wear }))
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ClickButton {
    Primary,
    Secondary,
}

/// Клик по слоту с предметом «в руке» (`cursor`), как в Minecraft:
/// левой кнопкой — взять стек, положить, объединить или поменять местами;
/// правой — взять половину или положить один предмет.
pub fn click_slot(
    target: &mut Option<ItemStack>,
    cursor: &mut Option<ItemStack>,
    button: ClickButton,
) {
    match (button, *cursor, *target) {
        (_, None, None) => {}
        (ClickButton::Primary, None, Some(stack)) => {
            *cursor = Some(stack);
            *target = None;
        }
        (ClickButton::Secondary, None, Some(mut stack)) => {
            let taken = stack.count.div_ceil(2);
            // Копия стека, а не новый: износ инструмента сохраняется.
            *cursor = Some(ItemStack {
                count: taken,
                ..stack
            });
            stack.count -= taken;
            *target = (stack.count > 0).then_some(stack);
        }
        (ClickButton::Primary, Some(held), None) => {
            *target = Some(held);
            *cursor = None;
        }
        (ClickButton::Secondary, Some(mut held), None) => {
            *target = Some(ItemStack { count: 1, ..held });
            held.count -= 1;
            *cursor = (held.count > 0).then_some(held);
        }
        (button, Some(mut held), Some(mut stack))
            if held.item == stack.item && stack.item.def().max_stack > 1 =>
        {
            let max = stack.item.def().max_stack;
            let wanted = if button == ClickButton::Primary {
                held.count
            } else {
                1
            };
            let moved = wanted.min(max - stack.count);
            stack.count += moved;
            held.count -= moved;
            *target = Some(stack);
            *cursor = (held.count > 0).then_some(held);
        }
        (_, Some(held), Some(stack)) => {
            *target = Some(held);
            *cursor = Some(stack);
        }
    }
}

/// 36 слотов (первые 9 — хотбар) и надетая броня.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(into = "InventoryData", try_from = "InventoryData")]
pub struct Inventory {
    pub slots: [Option<ItemStack>; INVENTORY_SLOTS],
    pub selected: usize,
    /// Надетая броня по `ArmorSlot`; в слоте — только подходящая часть.
    pub armor: [Option<ItemStack>; ARMOR_SLOTS],
}

/// Инвентарь в сети: `serde` не умеет массивы длиннее 32, а выбранный слот и броню надо
/// проверить.
#[derive(serde::Serialize, serde::Deserialize)]
struct InventoryData {
    slots: Vec<Option<ItemStack>>,
    selected: u8,
    armor: [Option<ItemStack>; ARMOR_SLOTS],
}

impl From<Inventory> for InventoryData {
    fn from(inventory: Inventory) -> Self {
        Self {
            slots: inventory.slots.to_vec(),
            selected: inventory.selected as u8,
            armor: inventory.armor,
        }
    }
}

/// Подходит ли стек в слот брони `index`.
fn fits_armor_slot(index: usize, stack: &ItemStack) -> bool {
    matches!(stack.item.def().kind, ItemKind::Armor(slot, _) if slot as usize == index)
}

impl TryFrom<InventoryData> for Inventory {
    type Error = String;

    fn try_from(data: InventoryData) -> Result<Self, Self::Error> {
        let slots = data
            .slots
            .try_into()
            .map_err(|slots: Vec<_>| format!("в инвентаре {} слотов", slots.len()))?;
        let selected = usize::from(data.selected);
        if selected >= HOTBAR_SLOTS {
            return Err(format!("выбран слот {selected}"));
        }
        for (index, stack) in data.armor.iter().enumerate() {
            if stack.is_some_and(|stack| !fits_armor_slot(index, &stack)) {
                return Err(format!("в слоте брони {index} не та часть"));
            }
        }
        Ok(Self {
            slots,
            selected,
            armor: data.armor,
        })
    }
}

impl Default for Inventory {
    fn default() -> Self {
        Self {
            slots: [None; INVENTORY_SLOTS],
            selected: 0,
            armor: [None; ARMOR_SLOTS],
        }
    }
}

impl Inventory {
    /// Кладёт стек целиком, сохраняя износ инструмента. Возвращает, сколько не поместилось.
    pub fn add_stack(&mut self, stack: ItemStack) -> u8 {
        if stack.wear == 0 {
            return self.add(stack.item, stack.count);
        }
        match self.slots.iter_mut().find(|slot| slot.is_none()) {
            Some(slot) => {
                *slot = Some(stack);
                0
            }
            None => stack.count,
        }
    }

    /// Кладёт предметы: сначала в неполные стеки того же предмета, потом в пустые слоты
    /// (хотбар раньше рюкзака). Возвращает, сколько не поместилось.
    pub fn add(&mut self, item: ItemId, mut count: u8) -> u8 {
        let max = item.def().max_stack;
        for stack in self.slots.iter_mut().flatten() {
            if count == 0 {
                break;
            }
            if stack.item == item && stack.count < max {
                let moved = count.min(max - stack.count);
                stack.count += moved;
                count -= moved;
            }
        }
        for slot in &mut self.slots {
            if count == 0 {
                break;
            }
            if slot.is_none() {
                let moved = count.min(max);
                *slot = Some(ItemStack::new(item, moved));
                count -= moved;
            }
        }
        count
    }

    pub fn selected_stack(&self) -> Option<ItemStack> {
        self.slots[self.selected]
    }

    /// Забирает один предмет из выбранного слота.
    pub fn take_selected(&mut self) -> Option<ItemId> {
        self.take_selected_one().map(|stack| stack.item)
    }

    /// Забирает один предмет из выбранного слота стеком из одного — с износом инструмента.
    pub fn take_selected_one(&mut self) -> Option<ItemStack> {
        let slot = &mut self.slots[self.selected];
        let stack = slot.as_mut()?;
        let one = ItemStack { count: 1, ..*stack };
        stack.count -= 1;
        if stack.count == 0 {
            *slot = None;
        }
        Some(one)
    }

    /// Клик по слоту с предметом «в руке» (`cursor`), как в Minecraft:
    /// левой кнопкой — взять стек, положить, объединить или поменять местами;
    /// правой — взять половину или положить один предмет.
    pub fn click(&mut self, slot: usize, cursor: &mut Option<ItemStack>, button: ClickButton) {
        click_slot(&mut self.slots[slot], cursor, button);
    }

    /// Клик по слоту брони: класть можно только подходящую часть, забирать — всегда.
    pub fn click_armor(
        &mut self,
        index: usize,
        cursor: &mut Option<ItemStack>,
        button: ClickButton,
    ) {
        if index < ARMOR_SLOTS && cursor.is_none_or(|stack| fits_armor_slot(index, &stack)) {
            click_slot(&mut self.armor[index], cursor, button);
        }
    }

    /// Надеть броню из выбранного слота (правая кнопка): снятая часть, если была, встаёт
    /// на её место. `false` — в руке не броня.
    pub fn equip_selected(&mut self) -> bool {
        let Some(stack) = self.selected_stack() else {
            return false;
        };
        let ItemKind::Armor(slot, _) = stack.item.def().kind else {
            return false;
        };
        let slot = slot as usize;
        self.slots[self.selected] = self.armor[slot].replace(stack);
        true
    }

    /// Сумма очков защиты надетой брони.
    pub fn defense(&self) -> u8 {
        self.armor
            .iter()
            .flatten()
            .map(|stack| stack.item.def().defense())
            .sum()
    }

    /// Доля урона от удара, которую снимает броня (0–0.8).
    pub fn protection(&self) -> f32 {
        f32::from(self.defense().min(MAX_DEFENSE)) / 25.0
    }

    /// Броня приняла удар силой `damage`: каждая часть изнашивается на четверть урона (не
    /// меньше 1). `true` — какая-то часть сломалась и исчезла.
    pub fn wear_armor(&mut self, damage: f32) -> bool {
        let amount = ((damage / 4.0) as u16).max(1);
        let mut broke = false;
        for slot in &mut self.armor {
            if slot.as_mut().is_some_and(|stack| stack.wear_out(amount)) {
                *slot = None;
                broke = true;
            }
        }
        broke
    }

    /// Броня для сохранения — в формате `serialize_slots`.
    pub fn serialize_armor(&self) -> String {
        serialize_slots(&self.armor)
    }

    /// Надеть броню из сохранения; `None` — строка повреждена или часть не в своём слоте.
    pub fn deserialize_armor(&mut self, text: &str) -> Option<()> {
        let armor = parse_slots(text, ARMOR_SLOTS)?;
        for (index, stack) in armor.iter().enumerate() {
            if stack.is_some_and(|stack| !fits_armor_slot(index, &stack)) {
                return None;
            }
        }
        self.armor.copy_from_slice(&armor);
        Some(())
    }

    /// Текстовая форма для сохранения: `id:количество` через запятую, `-` — пустой слот.
    pub fn serialize(&self) -> String {
        serialize_slots(&self.slots)
    }

    /// Обратное к `serialize`; `None`, если строка повреждена.
    pub fn deserialize(text: &str, selected: usize) -> Option<Self> {
        let slots = parse_slots(text, INVENTORY_SLOTS)?;
        let mut inventory = Self {
            selected: selected.min(HOTBAR_SLOTS - 1),
            ..Self::default()
        };
        inventory.slots.copy_from_slice(&slots);
        Some(inventory)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::block::{Facing, WHEAT_STAGES};

    #[test]
    fn add_fills_existing_stacks_then_empty_slots() {
        let mut inventory = Inventory::default();
        inventory.slots[3] = Some(ItemStack::new(ItemId::DIRT, 60));
        assert_eq!(inventory.add(ItemId::DIRT, 10), 0);
        assert_eq!(inventory.slots[3], Some(ItemStack::new(ItemId::DIRT, 64)));
        assert_eq!(inventory.slots[0], Some(ItemStack::new(ItemId::DIRT, 6)));

        // Инструменты не складываются, переполнение возвращается.
        let mut full = Inventory::default();
        let pickaxe = ItemId::tool(ToolKind::Pickaxe, ToolTier::Iron);
        assert_eq!(full.add(pickaxe, 40), 4);
    }

    #[test]
    fn clicks_follow_minecraft_rules() {
        let mut inventory = Inventory::default();
        let mut cursor = None;
        inventory.slots[0] = Some(ItemStack::new(ItemId::PLANKS, 9));

        // Правой кнопкой — половина (с округлением вверх).
        inventory.click(0, &mut cursor, ClickButton::Secondary);
        assert_eq!(cursor, Some(ItemStack::new(ItemId::PLANKS, 5)));
        assert_eq!(inventory.slots[0], Some(ItemStack::new(ItemId::PLANKS, 4)));

        // Правой в пустой слот — один предмет.
        inventory.click(1, &mut cursor, ClickButton::Secondary);
        assert_eq!(inventory.slots[1], Some(ItemStack::new(ItemId::PLANKS, 1)));

        // Левой на тот же предмет — объединение.
        inventory.click(0, &mut cursor, ClickButton::Primary);
        assert_eq!(inventory.slots[0], Some(ItemStack::new(ItemId::PLANKS, 8)));
        assert_eq!(cursor, None);

        // Левой с другим предметом — обмен.
        cursor = Some(ItemStack::new(ItemId::STICK, 2));
        inventory.click(0, &mut cursor, ClickButton::Primary);
        assert_eq!(inventory.slots[0], Some(ItemStack::new(ItemId::STICK, 2)));
        assert_eq!(cursor, Some(ItemStack::new(ItemId::PLANKS, 8)));
    }

    #[test]
    fn serialization_round_trips_and_rejects_garbage() {
        let mut inventory = Inventory::default();
        inventory.add(ItemId::COBBLESTONE, 70);
        inventory.slots[20] = Some(ItemStack::new(
            ItemId::tool(ToolKind::Sword, ToolTier::Stone),
            1,
        ));
        inventory.selected = 4;

        let text = inventory.serialize();
        assert_eq!(Inventory::deserialize(&text, 4), Some(inventory));
        assert_eq!(Inventory::deserialize("1:5,2:3", 0), None);
    }

    #[test]
    fn every_block_item_maps_back_to_its_block() {
        for item in ItemId::all() {
            if let Some(block) = item.block() {
                assert_eq!(ItemId::for_block(block), Some(item), "{}", item.def().name);
            }
        }
        let loot = |block, roll| block_loot(block, roll).collect::<Vec<_>>();
        assert_eq!(loot(BlockId::STONE, 1), [(ItemId::COBBLESTONE, 1)]);
        assert_eq!(loot(BlockId::TALL_GRASS, 1), []);
        assert_eq!(loot(BlockId::SHORT_GRASS, 1), []);
        assert_eq!(loot(BlockId::SHORT_GRASS, 8), [(ItemId::SEEDS, 1)]);
        assert_eq!(loot(BlockId::PEBBLES, 1), [(ItemId::COBBLESTONE, 1)]);
        assert_eq!(loot(BlockId::TWIGS, 1), [(ItemId::STICK, 1)]);
        assert_eq!(loot(BlockId::CLOVER, 1), [(ItemId::CLOVER, 1)]);
        assert_eq!(loot(BlockId::RED_MUSHROOM, 1), [(ItemId::RED_MUSHROOM, 1)]);
        assert_eq!(loot(BlockId::door(true, Facing::West, true), 1), [(ItemId::DOOR, 1)]);
        assert_eq!(loot(BlockId::snow_layer(5), 1), [(ItemId::SNOW_LAYER, 5)]);
        // Спелая пшеница: пшеница и 1–3 семени.
        let ripe = BlockId::wheat(WHEAT_STAGES - 1);
        for roll in 0..64u64 {
            let drops = loot(ripe, roll.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            assert_eq!(drops[0], (ItemId::WHEAT, 1));
            assert!(matches!(drops[1], (ItemId::SEEDS, 1..=3)));
        }
    }

    #[test]
    fn tool_wear_survives_saving_moving_and_breaks_at_limit() {
        let pickaxe = ItemId::tool(ToolKind::Pickaxe, ToolTier::Wood);
        let mut worn = ItemStack::new(pickaxe, 1);
        assert_eq!(worn.durability_left(), None);
        assert!(!worn.wear_out(10));
        assert!(
            worn.durability_left()
                .is_some_and(|left| left > 0.8 && left < 0.9)
        );

        // Износ сохраняется; старый формат без износа читается.
        let slots = [Some(worn), Some(ItemStack::new(ItemId::DIRT, 5)), None];
        let text = serialize_slots(&slots);
        assert_eq!(parse_slots(&text, 3).unwrap(), slots.to_vec());
        assert_eq!(
            parse_slots("11:4", 1).unwrap(),
            [Some(ItemStack::new(ItemId::PLANKS, 4))]
        );
        assert_eq!(parse_slots(&format!("{}:1:60", pickaxe.0), 1), None);

        // В инвентарь — с износом; два инструмента меняются местами, а не сливаются.
        let mut inventory = Inventory::default();
        assert_eq!(inventory.add_stack(worn), 0);
        assert_eq!(inventory.slots[0], Some(worn));
        let mut cursor = Some(ItemStack::new(pickaxe, 1));
        inventory.click(0, &mut cursor, ClickButton::Primary);
        assert_eq!(cursor, Some(worn));

        // Правая кнопка и выброс не чинят инструмент.
        inventory.click(5, &mut cursor, ClickButton::Secondary);
        assert_eq!((inventory.slots[5], cursor), (Some(worn), None));
        inventory.click(5, &mut cursor, ClickButton::Secondary);
        assert_eq!((inventory.slots[5], cursor), (None, Some(worn)));
        inventory.slots[inventory.selected] = cursor.take();
        assert_eq!(inventory.take_selected_one(), Some(worn));

        assert!(worn.wear_out(50));
        assert!(!ItemStack::new(ItemId::DIRT, 1).wear_out(1000));
    }

    #[test]
    fn armor_fits_its_slot_protects_and_wears_out() {
        let helmet = ItemStack::new(ItemId::armor(ArmorSlot::Head, ArmorTier::Iron), 1);
        let boots = ItemStack::new(ItemId::armor(ArmorSlot::Feet, ArmorTier::Leather), 1);
        let mut inventory = Inventory::default();

        // В слот шлема ботинки не кладутся, шлем — кладётся.
        let mut cursor = Some(boots);
        inventory.click_armor(0, &mut cursor, ClickButton::Primary);
        assert_eq!((inventory.armor[0], cursor), (None, Some(boots)));
        cursor = Some(helmet);
        inventory.click_armor(0, &mut cursor, ClickButton::Primary);
        assert_eq!((inventory.armor[0], cursor), (Some(helmet), None));

        // Правая кнопка с бронёй в руке надевает её, снятая встаёт на её место.
        let other = ItemStack::new(ItemId::armor(ArmorSlot::Head, ArmorTier::Gold), 1);
        inventory.slots[0] = Some(other);
        assert!(inventory.equip_selected());
        assert_eq!((inventory.armor[0], inventory.slots[0]), (Some(other), Some(helmet)));
        inventory.slots[0] = Some(ItemStack::new(ItemId::DIRT, 1));
        assert!(!inventory.equip_selected());

        // Полный алмазный комплект — 20 очков, 80 % урона.
        let mut diamond = Inventory::default();
        for slot in ArmorSlot::ALL {
            diamond.armor[slot as usize] =
                Some(ItemStack::new(ItemId::armor(slot, ArmorTier::Diamond), 1));
        }
        assert_eq!(diamond.defense(), MAX_DEFENSE);
        assert!((diamond.protection() - 0.8).abs() < 1e-6);
        assert_eq!(Inventory::default().protection(), 0.0);

        // Кожаные ботинки (65 ударов) ломаются, сильный удар изнашивает больше.
        let mut leather = Inventory::default();
        leather.armor[3] = Some(boots);
        assert!(!leather.wear_armor(12.0));
        assert_eq!(leather.armor[3].map(|stack| stack.wear), Some(3));
        assert!((0..70).any(|_| leather.wear_armor(1.0)));
        assert_eq!(leather.armor[3], None);

        // Сохранение и сеть: часть не в своём слоте отвергается.
        let text = diamond.serialize_armor();
        let mut loaded = Inventory::default();
        assert_eq!(loaded.deserialize_armor(&text), Some(()));
        assert_eq!(loaded.armor, diamond.armor);
        assert_eq!(loaded.deserialize_armor(&serialize_slots(&[None, None, None, Some(helmet)])), None);
        let body = postcard::to_stdvec(&diamond).unwrap();
        assert_eq!(postcard::from_bytes::<Inventory>(&body).unwrap(), diamond);
        let mut wrong = diamond.clone();
        wrong.armor.swap(0, 1);
        let body = postcard::to_stdvec(&wrong).unwrap();
        assert!(postcard::from_bytes::<Inventory>(&body).is_err());
    }
}
