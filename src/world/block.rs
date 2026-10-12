use super::shape::Cuboid;

/// Сторона блока. Порядок вариантов задаёт индексы в `BlockDef::textures`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    PosX,
    NegX,
    PosY,
    NegY,
    PosZ,
    NegZ,
}

impl Face {
    pub const ALL: [Face; 6] = [
        Face::PosX,
        Face::NegX,
        Face::PosY,
        Face::NegY,
        Face::PosZ,
        Face::NegZ,
    ];

    /// Смещение к соседнему блоку, с которым граничит эта сторона.
    pub const fn normal(self) -> [i32; 3] {
        match self {
            Face::PosX => [1, 0, 0],
            Face::NegX => [-1, 0, 0],
            Face::PosY => [0, 1, 0],
            Face::NegY => [0, -1, 0],
            Face::PosZ => [0, 0, 1],
            Face::NegZ => [0, 0, -1],
        }
    }

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn opposite(self) -> Face {
        match self {
            Face::PosX => Face::NegX,
            Face::NegX => Face::PosX,
            Face::PosY => Face::NegY,
            Face::NegY => Face::PosY,
            Face::PosZ => Face::NegZ,
            Face::NegZ => Face::PosZ,
        }
    }

    /// Ось нормали: 0 — X, 1 — Y, 2 — Z.
    pub const fn axis(self) -> usize {
        match self {
            Face::PosX | Face::NegX => 0,
            Face::PosY | Face::NegY => 1,
            Face::PosZ | Face::NegZ => 2,
        }
    }
}

/// Текстура блока. Значение варианта — номер слоя в GPU texture array.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum TextureId {
    GrassTop,
    GrassSide,
    Dirt,
    Stone,
    Sand,
    LogTop,
    LogSide,
    Leaves,
    Gravel,
    Snow,
    Water,
    Bedrock,
    CoalOre,
    IronOre,
    GoldOre,
    DiamondOre,
    SandstoneTop,
    SandstoneSide,
    BirchLogSide,
    BirchLeaves,
    SpruceLogSide,
    SpruceLeaves,
    CactusTop,
    CactusSide,
    TallGrass,
    YellowFlower,
    RedFlower,
    Lava,
    Cobblestone,
    Planks,
    CraftingTableTop,
    CraftingTableSide,
    // Иконки предметов, которые не являются блоками.
    Stick,
    Coal,
    IronIngot,
    GoldIngot,
    Diamond,
    Apple,
    WoodenPickaxe,
    WoodenAxe,
    WoodenShovel,
    WoodenSword,
    StonePickaxe,
    StoneAxe,
    StoneShovel,
    StoneSword,
    IronPickaxe,
    IronAxe,
    IronShovel,
    IronSword,
    DiamondPickaxe,
    DiamondAxe,
    DiamondShovel,
    DiamondSword,
    Torch,
    RawPorkchop,
    ChestTop,
    ChestSide,
    FurnaceFront,
    FurnaceFrontLit,
    Glass,
    CookedPorkchop,
    Wool,
    BedHeadTop,
    BedHeadSide,
    RawBeef,
    CookedBeef,
    // Породы и поверхности биомов (фаза D).
    Granite,
    Diorite,
    Andesite,
    Deepslate,
    Clay,
    Terracotta,
    WhiteTerracotta,
    OrangeTerracotta,
    YellowTerracotta,
    RedTerracotta,
    BrownTerracotta,
    RedSand,
    BasaltTop,
    BasaltSide,
    Ice,
    PackedIce,
    PodzolTop,
    Mud,
    DryGrassTop,
    DryGrassSide,
    // Породы деревьев и декор (фаза E).
    AcaciaLogSide,
    AcaciaLeaves,
    DarkOakLogSide,
    DarkOakLeaves,
    JungleLogSide,
    JungleLeaves,
    PalmLeaves,
    MossyCobblestone,
    Fern,
    DeadBush,
    // Кровать из двух половин: изголовье (`BedHead*`, с подушкой) и изножье.
    BedFootTop,
    BedFootSide,
    BedHeadEnd,
    BedFootEnd,
    BedItem,
    // Фермерство.
    WoodenHoe,
    StoneHoe,
    IronHoe,
    DiamondHoe,
    Seeds,
    Wheat,
    Bread,
    FarmlandTop,
    FarmlandWetTop,
    WheatStage0,
    WheatStage1,
    WheatStage2,
    WheatStage3,
    WheatStage4,
    WheatStage5,
    WheatStage6,
    WheatStage7,
    // Дверь, лестница, забор.
    Ladder,
    DoorLower,
    DoorUpper,
    DoorItem,
    FenceItem,
    // Трещины добычи: стадии 0–9 (рисуются поверх блока, не в мешах).
    Crack0,
    Crack1,
    Crack2,
    Crack3,
    Crack4,
    Crack5,
    Crack6,
    Crack7,
    Crack8,
    Crack9,
    // Мелочь на земле.
    Clover,
    BrownMushroom,
    RedMushroom,
    // Костёр.
    CampfireFlame,
    CampfireItem,
    // Декоративные блоки.
    Lantern,
    Chain,
    Trapdoor,
    BookshelfSide,
    BarrelTop,
    BarrelSide,
}

impl TextureId {
    /// Все текстуры в порядке слоёв.
    pub const ALL: [TextureId; 145] = [
        TextureId::GrassTop,
        TextureId::GrassSide,
        TextureId::Dirt,
        TextureId::Stone,
        TextureId::Sand,
        TextureId::LogTop,
        TextureId::LogSide,
        TextureId::Leaves,
        TextureId::Gravel,
        TextureId::Snow,
        TextureId::Water,
        TextureId::Bedrock,
        TextureId::CoalOre,
        TextureId::IronOre,
        TextureId::GoldOre,
        TextureId::DiamondOre,
        TextureId::SandstoneTop,
        TextureId::SandstoneSide,
        TextureId::BirchLogSide,
        TextureId::BirchLeaves,
        TextureId::SpruceLogSide,
        TextureId::SpruceLeaves,
        TextureId::CactusTop,
        TextureId::CactusSide,
        TextureId::TallGrass,
        TextureId::YellowFlower,
        TextureId::RedFlower,
        TextureId::Lava,
        TextureId::Cobblestone,
        TextureId::Planks,
        TextureId::CraftingTableTop,
        TextureId::CraftingTableSide,
        TextureId::Stick,
        TextureId::Coal,
        TextureId::IronIngot,
        TextureId::GoldIngot,
        TextureId::Diamond,
        TextureId::Apple,
        TextureId::WoodenPickaxe,
        TextureId::WoodenAxe,
        TextureId::WoodenShovel,
        TextureId::WoodenSword,
        TextureId::StonePickaxe,
        TextureId::StoneAxe,
        TextureId::StoneShovel,
        TextureId::StoneSword,
        TextureId::IronPickaxe,
        TextureId::IronAxe,
        TextureId::IronShovel,
        TextureId::IronSword,
        TextureId::DiamondPickaxe,
        TextureId::DiamondAxe,
        TextureId::DiamondShovel,
        TextureId::DiamondSword,
        TextureId::Torch,
        TextureId::RawPorkchop,
        TextureId::ChestTop,
        TextureId::ChestSide,
        TextureId::FurnaceFront,
        TextureId::FurnaceFrontLit,
        TextureId::Glass,
        TextureId::CookedPorkchop,
        TextureId::Wool,
        TextureId::BedHeadTop,
        TextureId::BedHeadSide,
        TextureId::RawBeef,
        TextureId::CookedBeef,
        TextureId::Granite,
        TextureId::Diorite,
        TextureId::Andesite,
        TextureId::Deepslate,
        TextureId::Clay,
        TextureId::Terracotta,
        TextureId::WhiteTerracotta,
        TextureId::OrangeTerracotta,
        TextureId::YellowTerracotta,
        TextureId::RedTerracotta,
        TextureId::BrownTerracotta,
        TextureId::RedSand,
        TextureId::BasaltTop,
        TextureId::BasaltSide,
        TextureId::Ice,
        TextureId::PackedIce,
        TextureId::PodzolTop,
        TextureId::Mud,
        TextureId::DryGrassTop,
        TextureId::DryGrassSide,
        TextureId::AcaciaLogSide,
        TextureId::AcaciaLeaves,
        TextureId::DarkOakLogSide,
        TextureId::DarkOakLeaves,
        TextureId::JungleLogSide,
        TextureId::JungleLeaves,
        TextureId::PalmLeaves,
        TextureId::MossyCobblestone,
        TextureId::Fern,
        TextureId::DeadBush,
        TextureId::BedFootTop,
        TextureId::BedFootSide,
        TextureId::BedHeadEnd,
        TextureId::BedFootEnd,
        TextureId::BedItem,
        TextureId::WoodenHoe,
        TextureId::StoneHoe,
        TextureId::IronHoe,
        TextureId::DiamondHoe,
        TextureId::Seeds,
        TextureId::Wheat,
        TextureId::Bread,
        TextureId::FarmlandTop,
        TextureId::FarmlandWetTop,
        TextureId::WheatStage0,
        TextureId::WheatStage1,
        TextureId::WheatStage2,
        TextureId::WheatStage3,
        TextureId::WheatStage4,
        TextureId::WheatStage5,
        TextureId::WheatStage6,
        TextureId::WheatStage7,
        TextureId::Ladder,
        TextureId::DoorLower,
        TextureId::DoorUpper,
        TextureId::DoorItem,
        TextureId::FenceItem,
        TextureId::Crack0,
        TextureId::Crack1,
        TextureId::Crack2,
        TextureId::Crack3,
        TextureId::Crack4,
        TextureId::Crack5,
        TextureId::Crack6,
        TextureId::Crack7,
        TextureId::Crack8,
        TextureId::Crack9,
        TextureId::Clover,
        TextureId::BrownMushroom,
        TextureId::RedMushroom,
        TextureId::CampfireFlame,
        TextureId::CampfireItem,
        TextureId::Lantern,
        TextureId::Chain,
        TextureId::Trapdoor,
        TextureId::BookshelfSide,
        TextureId::BarrelTop,
        TextureId::BarrelSide,
    ];

    pub const fn layer(self) -> u32 {
        self as u32
    }

    /// В текстуре блока есть прозрачные пиксели (альфа-вырез): листва, растения, факел,
    /// стекло. Грани с остальными текстурами рисуются в тени и проход глубины без
    /// фрагментного шейдера (`renderer/texture.rs` проверяет список по пикселям).
    /// Трещина добычи стадии `stage` (0–9, больше — последняя).
    pub const fn crack(stage: u8) -> TextureId {
        const STAGES: [TextureId; 10] = [
            TextureId::Crack0,
            TextureId::Crack1,
            TextureId::Crack2,
            TextureId::Crack3,
            TextureId::Crack4,
            TextureId::Crack5,
            TextureId::Crack6,
            TextureId::Crack7,
            TextureId::Crack8,
            TextureId::Crack9,
        ];
        STAGES[if (stage as usize) < STAGES.len() { stage as usize } else { STAGES.len() - 1 }]
    }

    /// Соседние блоки с этой текстурой сливаются: рамки между ними нет (стекло).
    pub const fn connects(self) -> bool {
        matches!(self, TextureId::Glass)
    }

    pub const fn has_holes(self) -> bool {
        use TextureId::*;
        matches!(
            self,
            Leaves
                | Lantern
                | Chain
                | Trapdoor
                | CampfireFlame
                | Clover
                | BrownMushroom
                | RedMushroom
                | BirchLeaves
                | SpruceLeaves
                | AcaciaLeaves
                | DarkOakLeaves
                | JungleLeaves
                | PalmLeaves
                | TallGrass
                | YellowFlower
                | RedFlower
                | Fern
                | DeadBush
                | Torch
                | Glass
                | WheatStage0
                | WheatStage1
                | WheatStage2
                | WheatStage3
                | WheatStage4
                | WheatStage5
                | WheatStage6
                | WheatStage7
                | Ladder
                | DoorUpper
        )
    }
}

/// Компактный ID типа блока. Свойства блока берутся из общей таблицы, а не хранятся в каждом блоке.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(into = "u16", try_from = "u16")]
#[repr(transparent)]
pub struct BlockId(pub u16);

/// Из сети приходят только существующие ID: несуществующий уронил бы `def()`.
impl TryFrom<u16> for BlockId {
    type Error = String;

    fn try_from(raw: u16) -> Result<Self, Self::Error> {
        Self::from_raw(raw).ok_or_else(|| format!("нет блока с ID {raw}"))
    }
}

impl From<BlockId> for u16 {
    fn from(block: BlockId) -> Self {
        block.0
    }
}

impl BlockId {
    pub const AIR: Self = Self(0);
    pub const STONE: Self = Self(1);
    pub const DIRT: Self = Self(2);
    pub const GRASS: Self = Self(3);
    pub const SAND: Self = Self(4);
    pub const OAK_LOG: Self = Self(5);
    pub const OAK_LEAVES: Self = Self(6);
    pub const GRAVEL: Self = Self(7);
    pub const SNOW: Self = Self(8);
    pub const WATER: Self = Self(9);
    pub const BEDROCK: Self = Self(10);
    pub const COAL_ORE: Self = Self(11);
    pub const IRON_ORE: Self = Self(12);
    pub const GOLD_ORE: Self = Self(13);
    pub const DIAMOND_ORE: Self = Self(14);
    pub const SANDSTONE: Self = Self(15);
    pub const BIRCH_LOG: Self = Self(16);
    pub const BIRCH_LEAVES: Self = Self(17);
    pub const SPRUCE_LOG: Self = Self(18);
    pub const SPRUCE_LEAVES: Self = Self(19);
    pub const CACTUS: Self = Self(20);
    pub const TALL_GRASS: Self = Self(21);
    pub const YELLOW_FLOWER: Self = Self(22);
    pub const RED_FLOWER: Self = Self(23);
    pub const LAVA: Self = Self(24);
    pub const COBBLESTONE: Self = Self(25);
    pub const PLANKS: Self = Self(26);
    pub const CRAFTING_TABLE: Self = Self(27);
    pub const TORCH: Self = Self(28);
    pub const CHEST: Self = Self(29);
    pub const FURNACE: Self = Self(30);
    /// Горящая печь: тот же блок с огнём в топке, светится.
    pub const FURNACE_LIT: Self = Self(31);
    pub const GLASS: Self = Self(32);
    pub const WOOL: Self = Self(33);
    /// Изножье кровати изголовьем на север; остальные половины — `BlockId::bed`.
    pub const BED: Self = Self(34);
    pub const GRASS_SLAB: Self = Self(35);
    pub const DIRT_SLAB: Self = Self(36);
    pub const SAND_SLAB: Self = Self(37);
    pub const GRAVEL_SLAB: Self = Self(38);
    pub const SNOW_SLAB: Self = Self(39);
    pub const STONE_SLAB: Self = Self(40);
    pub const COBBLESTONE_SLAB: Self = Self(41);
    pub const PLANKS_SLAB: Self = Self(42);
    pub const SANDSTONE_SLAB: Self = Self(43);
    pub const OAK_TRUNK: Self = Self(44);
    pub const BIRCH_TRUNK: Self = Self(45);
    pub const SPRUCE_TRUNK: Self = Self(46);
    pub const OAK_BRANCH: Self = Self(47);
    pub const BIRCH_BRANCH: Self = Self(48);
    pub const SPRUCE_BRANCH: Self = Self(49);
    pub const GRANITE: Self = Self(50);
    pub const DIORITE: Self = Self(51);
    pub const ANDESITE: Self = Self(52);
    /// Глубинный сланец — камень ниже нуля.
    pub const DEEPSLATE: Self = Self(53);
    pub const CLAY: Self = Self(54);
    pub const TERRACOTTA: Self = Self(55);
    pub const WHITE_TERRACOTTA: Self = Self(56);
    pub const ORANGE_TERRACOTTA: Self = Self(57);
    pub const YELLOW_TERRACOTTA: Self = Self(58);
    pub const RED_TERRACOTTA: Self = Self(59);
    pub const BROWN_TERRACOTTA: Self = Self(60);
    pub const RED_SAND: Self = Self(61);
    pub const BASALT: Self = Self(62);
    /// Лёд на воде: полупрозрачный, твёрдый.
    pub const ICE: Self = Self(63);
    pub const PACKED_ICE: Self = Self(64);
    pub const PODZOL: Self = Self(65);
    pub const MUD: Self = Self(66);
    /// Трава саванны — выгоревшая.
    pub const DRY_GRASS: Self = Self(67);
    pub const ACACIA_LOG: Self = Self(68);
    pub const ACACIA_LEAVES: Self = Self(69);
    pub const ACACIA_TRUNK: Self = Self(70);
    pub const ACACIA_BRANCH: Self = Self(71);
    pub const DARK_OAK_LOG: Self = Self(72);
    pub const DARK_OAK_LEAVES: Self = Self(73);
    pub const DARK_OAK_TRUNK: Self = Self(74);
    pub const DARK_OAK_BRANCH: Self = Self(75);
    pub const JUNGLE_LOG: Self = Self(76);
    pub const JUNGLE_LEAVES: Self = Self(77);
    pub const JUNGLE_TRUNK: Self = Self(78);
    pub const JUNGLE_BRANCH: Self = Self(79);
    pub const PALM_LEAVES: Self = Self(80);
    pub const MOSSY_COBBLESTONE: Self = Self(81);
    pub const FERN: Self = Self(82);
    pub const DEAD_BUSH: Self = Self(83);
    /// Вспаханная земля: сухая и влажная (вода в 4 блоках) — на ней растёт пшеница.
    pub const FARMLAND: Self = Self(91);
    pub const FARMLAND_WET: Self = Self(92);
    /// Росток пшеницы — первая из `WHEAT_STAGES` стадий (ID подряд).
    pub const WHEAT_SEEDLING: Self = Self(93);
    const FIRST_WHEAT: u16 = 93;
    /// Деревянный забор: столб с перекладинами к соседним заборам и стенам.
    pub const FENCE: Self = Self(101);
    /// Лестница лицом на север (на стене с юга); остальные стороны — `BlockId::ladder`.
    pub const LADDER: Self = Self(102);
    /// Нижняя половина закрытой двери, поставленной взглядом на север; остальные — `BlockId::door`.
    pub const DOOR: Self = Self(106);
    /// Низкая трава на открытой траве: пучки вблизи, ломается сразу.
    pub const SHORT_GRASS: Self = Self(122);
    pub const PEBBLES: Self = Self(123);
    pub const TWIGS: Self = Self(124);
    pub const CLOVER: Self = Self(125);
    pub const BROWN_MUSHROOM: Self = Self(126);
    pub const RED_MUSHROOM: Self = Self(127);
    /// Горящий костёр: светит, дымит, обжигает; лопата тушит, факел зажигает.
    pub const CAMPFIRE: Self = Self(128);
    pub const CAMPFIRE_OFF: Self = Self(129);
    /// Тонкий слой снега 2/16; выше — `BlockId::snow_layer` (до 14/16, дальше — `SNOW`).
    pub const SNOW_LAYER: Self = Self(130);
    const FIRST_SNOW_LAYER: u16 = 130;
    /// Слоёв снега по 2/16: от 1 до `SNOW_LAYERS`, восемь — целый блок снега.
    pub const SNOW_LAYERS: u8 = 7;
    /// Фонарь на полу; `LANTERN_HANGING` — под потолком.
    pub const LANTERN: Self = Self(137);
    pub const LANTERN_HANGING: Self = Self(138);
    pub const CHAIN: Self = Self(139);
    /// Закрытый люк, поставленный взглядом на север; остальные — `BlockId::trapdoor`.
    pub const TRAPDOOR: Self = Self(140);
    const FIRST_TRAPDOOR: u16 = 140;
    pub const BOOKSHELF: Self = Self(148);
    /// Бочка — хранилище, как сундук.
    pub const BARREL: Self = Self(149);

    /// Люк: `facing` — куда смотрел игрок, ставя его, `open` — открыт ли.
    pub fn trapdoor(facing: Facing, open: bool) -> Self {
        Self(Self::FIRST_TRAPDOOR + open as u16 * 4 + facing as u16)
    }

    /// Люк: (направление, открыт ли).
    pub fn trapdoor_part(self) -> Option<(Facing, bool)> {
        match self.def().shape {
            BlockShape::Trapdoor { facing, open } => Some((facing, open)),
            _ => None,
        }
    }

    /// Снег высотой `eighths` восьмых блока: 1–7 — слой, 8 и больше — целый `SNOW`.
    pub fn snow_layer(eighths: u8) -> Self {
        match eighths {
            0 => Self::AIR,
            1..=Self::SNOW_LAYERS => Self(Self::FIRST_SNOW_LAYER + u16::from(eighths) - 1),
            _ => Self::SNOW,
        }
    }

    /// Высота слоя снега в восьмых; `None` — не слой.
    pub fn snow_layer_eighths(self) -> Option<u8> {
        let index = self.0.checked_sub(Self::FIRST_SNOW_LAYER)?;
        (index < u16::from(Self::SNOW_LAYERS)).then(|| index as u8 + 1)
    }
    const FIRST_LADDER: u16 = 102;
    const FIRST_DOOR: u16 = 106;
    /// Первый из семи остальных блоков кровати (после `BED`): изножья на юг, запад,
    /// восток, затем изголовья на север, юг, запад, восток.
    const FIRST_BED: u16 = 84;

    /// Половина кровати с изголовьем в сторону `facing`.
    pub fn bed(head: bool, facing: Facing) -> Self {
        let index = head as u16 * 4 + facing as u16;
        if index == 0 {
            Self::BED
        } else {
            Self(Self::FIRST_BED + index - 1)
        }
    }

    /// Лестница лицом в сторону `facing` (стена — с противоположной стороны).
    pub fn ladder(facing: Facing) -> Self {
        Self(Self::FIRST_LADDER + facing as u16)
    }

    /// Половина двери: `upper` — верхняя, `facing` — куда смотрел игрок, ставя её.
    pub fn door(upper: bool, facing: Facing, open: bool) -> Self {
        Self(Self::FIRST_DOOR + upper as u16 * 8 + open as u16 * 4 + facing as u16)
    }

    /// Половина двери: (верхняя ли, направление, открыта ли).
    pub fn door_part(self) -> Option<(bool, Facing, bool)> {
        match self.def().shape {
            BlockShape::Door {
                upper,
                facing,
                open,
            } => Some((upper, facing, open)),
            _ => None,
        }
    }

    /// Блок, которым ставится этот: половины кровати и двери, лестницы по сторонам —
    /// один предмет, одна добыча и звук.
    pub fn base(self) -> Self {
        match self.def().shape {
            BlockShape::Bed { .. } => Self::BED,
            BlockShape::Ladder { .. } => Self::LADDER,
            BlockShape::Door { .. } => Self::DOOR,
            BlockShape::Trapdoor { .. } => Self::TRAPDOOR,
            _ => self,
        }
    }

    /// Пшеница на стадии роста `stage` (0 — росток, `WHEAT_STAGES - 1` — спелая).
    pub fn wheat(stage: u8) -> Self {
        Self(Self::FIRST_WHEAT + stage.min(WHEAT_STAGES - 1) as u16)
    }

    pub fn wheat_stage(self) -> Option<u8> {
        let stage = self.0.checked_sub(Self::FIRST_WHEAT)?;
        (stage < WHEAT_STAGES as u16).then_some(stage as u8)
    }

    pub fn is_farmland(self) -> bool {
        self == Self::FARMLAND || self == Self::FARMLAND_WET
    }

    /// Половина кровати: изголовье ли это и куда оно смотрит.
    pub fn bed_part(self) -> Option<(bool, Facing)> {
        match self.def().shape {
            BlockShape::Bed { head, facing } => Some((head, facing)),
            _ => None,
        }
    }

    /// ID из сохранённых данных; `None`, если такого блока нет.
    pub fn from_raw(raw: u16) -> Option<Self> {
        ((raw as usize) < BLOCKS.len()).then_some(Self(raw))
    }

    pub fn def(self) -> &'static BlockDef {
        &BLOCKS[self.0 as usize]
    }

    pub fn is_opaque(self) -> bool {
        self.def().opaque
    }

    pub fn is_solid(self) -> bool {
        self.def().solid
    }

    /// Воздух или трава — их вытесняют кровать, дверь и лестница.
    pub fn is_replaceable(self) -> bool {
        matches!(
            self,
            BlockId::AIR
                | BlockId::TALL_GRASS
                | BlockId::SHORT_GRASS
                | BlockId::SNOW_LAYER
                | BlockId::FERN
                | BlockId::DEAD_BUSH
        )
    }

    /// Полный блок, в который превращаются два полублока одного вида.
    /// Вариант блока при установке по грани с нормалью `normal`, взглядом `forward`: фонарь
    /// под потолок — подвесной, люк — повёрнут по взгляду.
    pub fn placed_variant(self, normal: glam::IVec3, forward: glam::Vec3) -> BlockId {
        match self {
            BlockId::LANTERN if normal == glam::IVec3::NEG_Y => BlockId::LANTERN_HANGING,
            BlockId::TRAPDOOR => {
                BlockId::trapdoor(Facing::from_direction(forward.x, forward.z), false)
            }
            other => other,
        }
    }

    /// Блок, который получится, если поставить `self` в клетку с блоком `existing` по грани с
    /// нормалью `normal`: полублок на верх такого же — целый блок, слой снега на слой —
    /// слой выше. `None` — ставится в соседнюю клетку.
    pub fn stack_onto(self, existing: BlockId, normal: glam::IVec3) -> Option<BlockId> {
        if let Some(full) = self.slab_full()
            && normal == glam::IVec3::Y
            && existing == self
        {
            return Some(full);
        }
        let eighths = existing.snow_layer_eighths()?;
        (self == BlockId::SNOW_LAYER).then(|| BlockId::snow_layer(eighths + 1))
    }

    pub fn slab_full(self) -> Option<BlockId> {
        Some(match self {
            BlockId::GRASS_SLAB => BlockId::GRASS,
            BlockId::DIRT_SLAB => BlockId::DIRT,
            BlockId::SAND_SLAB => BlockId::SAND,
            BlockId::GRAVEL_SLAB => BlockId::GRAVEL,
            BlockId::SNOW_SLAB => BlockId::SNOW,
            BlockId::STONE_SLAB => BlockId::STONE,
            BlockId::COBBLESTONE_SLAB => BlockId::COBBLESTONE,
            BlockId::PLANKS_SLAB => BlockId::PLANKS,
            BlockId::SANDSTONE_SLAB => BlockId::SANDSTONE,
            _ => return None,
        })
    }
}

/// Стадий роста пшеницы.
pub const WHEAT_STAGES: u8 = 8;

/// В каком проходе рисуется блок.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderLayer {
    Opaque,
    /// Со смешиванием по альфе, после всех непрозрачных и от дальних чанков к ближним.
    Translucent,
}

/// Геометрия блока.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockShape {
    Cube,
    /// Две пересекающиеся по диагоналям плоскости — трава, цветы.
    Cross,
    /// Нижняя половина блока.
    Slab,
    /// Брус толщиной `2 · radius` шестнадцатых с отростками к соседней древесине
    /// (тонкий ствол, ветвь); см. `world::shape`.
    Post {
        radius: u8,
    },
    /// Половина кровати высотой 9/16 на ножках; `facing` — куда смотрит изголовье
    /// (от изножья к изголовью), см. `world::shape`.
    Bed {
        head: bool,
        facing: Facing,
    },
    /// Забор: столб с двумя перекладинами к соседним заборам и непрозрачным блокам;
    /// коллизия — полтора блока (не перепрыгнуть).
    Fence,
    /// Лестница — тонкая пластина у стены; `facing` — куда смотрит лицо (от стены).
    Ladder {
        facing: Facing,
    },
    /// Половина двери — пластина толщиной 3/16: закрытая — у края клетки со стороны
    /// игрока, открытая — повёрнута на петлях (слева) вдоль клетки.
    Door {
        upper: bool,
        facing: Facing,
        open: bool,
    },
    /// Низкая трава: пучки рисует `meshing::build_decor` — только у чанков рядом с игроком.
    Tufts,
    /// Неподвижный набор параллелепипедов (камешки, веточки, клевер).
    Parts(&'static [Cuboid]),
    /// Костёр: брёвна колодцем, у горящего — пламя «крестиком» (`CampfireFlame`).
    Campfire { lit: bool },
    /// Слой во всю клетку высотой `height` шестнадцатых (снег).
    Layer { height: u8 },
    /// Неподвижный набор параллелепипедов, который держится за соседа (фонарь, цепь) — в
    /// отличие от `Parts`, не мелочь на земле; опору проверяет `fixtures::supported_by`.
    Fixture(&'static [Cuboid]),
    /// Люк в нижней половине клетки: закрытый — пластина 3/16 на полу, открытый — у петель
    /// со стороны игрока (`facing.opposite()`).
    Trapdoor { facing: Facing, open: bool },
}

impl BlockShape {
    /// Мелкое на земле без опоры не держится и не считается поверхностью: растения,
    /// низкая трава, камешки и веточки.
    pub fn is_ground_cover(self) -> bool {
        matches!(self, BlockShape::Cross | BlockShape::Tufts | BlockShape::Parts(_))
    }
}

/// Горизонтальное направление блока (изголовье кровати).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Facing {
    North,
    South,
    West,
    East,
}

impl Facing {
    /// Сторона блока, в которую смотрит направление: север — −Z, восток — +X.
    pub const fn face(self) -> Face {
        match self {
            Facing::North => Face::NegZ,
            Facing::South => Face::PosZ,
            Facing::West => Face::NegX,
            Facing::East => Face::PosX,
        }
    }

    pub const fn opposite(self) -> Facing {
        match self {
            Facing::North => Facing::South,
            Facing::South => Facing::North,
            Facing::West => Facing::East,
            Facing::East => Facing::West,
        }
    }

    /// Налево, если смотреть в этом направлении (петли двери).
    pub const fn left(self) -> Facing {
        match self {
            Facing::North => Facing::West,
            Facing::West => Facing::South,
            Facing::South => Facing::East,
            Facing::East => Facing::North,
        }
    }

    /// Направление, в которое смотрит горизонтальная сторона блока.
    pub const fn from_face(face: Face) -> Option<Facing> {
        Some(match face {
            Face::NegZ => Facing::North,
            Face::PosZ => Facing::South,
            Face::NegX => Facing::West,
            Face::PosX => Facing::East,
            Face::PosY | Face::NegY => return None,
        })
    }

    /// Ближайшее направление к горизонтальной проекции вектора `(x, z)`.
    pub fn from_direction(x: f32, z: f32) -> Facing {
        if x.abs() > z.abs() {
            if x > 0.0 { Facing::East } else { Facing::West }
        } else if z > 0.0 {
            Facing::South
        } else {
            Facing::North
        }
    }
}

/// Описание типа блока.
pub struct BlockDef {
    pub shape: BlockShape,
    pub name: &'static str,
    /// Непрозрачный блок полностью закрывает грани соседей.
    pub opaque: bool,
    /// Твёрдый блок останавливает игрока.
    pub solid: bool,
    /// Можно ли навести на блок прицел (жидкости и воздух пропускаются).
    pub targetable: bool,
    /// Насколько блок ослабляет свет сверх обычной потери 1 за шаг:
    /// 0 — воздух, `MAX_LIGHT` и больше — свет не проходит.
    pub light_filter: u8,
    /// Собственное свечение блока (0–15): факелы, лава.
    pub light_emission: u8,
    pub layer: RenderLayer,
    /// Текстура для каждой стороны (индекс — `Face::index`). `None` — блок не рисуется.
    pub textures: Option<[TextureId; 6]>,
    /// Качается на ветру (листва целиком, растения — верхушкой).
    pub waves: bool,
    /// Древесина: к ней тянутся отростки стволов и ветвей.
    pub wood: bool,
}

impl BlockDef {
    const fn invisible(name: &'static str) -> Self {
        Self {
            name,
            shape: BlockShape::Cube,
            opaque: false,
            solid: false,
            targetable: false,
            light_filter: 0,
            light_emission: 0,
            layer: RenderLayer::Opaque,
            textures: None,
            waves: false,
            wood: false,
        }
    }

    /// Одна текстура на всех сторонах.
    const fn uniform(name: &'static str, texture: TextureId) -> Self {
        Self {
            name,
            shape: BlockShape::Cube,
            opaque: true,
            solid: true,
            targetable: true,
            light_filter: 15,
            light_emission: 0,
            layer: RenderLayer::Opaque,
            textures: Some([texture; 6]),
            waves: false,
            wood: false,
        }
    }

    /// Разные текстуры для верха, боков и низа.
    const fn column(
        name: &'static str,
        top: TextureId,
        side: TextureId,
        bottom: TextureId,
    ) -> Self {
        Self {
            name,
            shape: BlockShape::Cube,
            opaque: true,
            solid: true,
            targetable: true,
            light_filter: 15,
            light_emission: 0,
            layer: RenderLayer::Opaque,
            textures: Some([side, side, top, bottom, side, side]),
            waves: false,
            wood: false,
        }
    }

    /// Полублок: нижняя половина блока. Свет проходит (верхняя половина клетки пуста),
    /// соседей закрывает только снизу.
    const fn slab(name: &'static str, top: TextureId, side: TextureId, bottom: TextureId) -> Self {
        let mut def = Self::column(name, top, side, bottom);
        def.shape = BlockShape::Slab;
        def.opaque = false;
        def.light_filter = 0;
        def
    }

    /// Половина кровати: низкая, свет пропускает. Торец с подушкой — у изголовья, торец
    /// с краем одеяла — у изножья; грань между половинами не видна.
    const fn bed(head: bool, facing: Facing) -> Self {
        let (top, side, end) = if head {
            (
                TextureId::BedHeadTop,
                TextureId::BedHeadSide,
                TextureId::BedHeadEnd,
            )
        } else {
            (
                TextureId::BedFootTop,
                TextureId::BedFootSide,
                TextureId::BedFootEnd,
            )
        };
        let outer = if head { facing } else { facing.opposite() };
        let mut textures = [side; 6];
        textures[Face::PosY.index()] = top;
        textures[Face::NegY.index()] = TextureId::Planks;
        textures[outer.face().index()] = end;
        let mut def = Self::column("Кровать", top, side, TextureId::Planks);
        def.shape = BlockShape::Bed { head, facing };
        def.opaque = false;
        def.light_filter = 0;
        def.textures = Some(textures);
        def
    }

    /// Деревянный забор: свет проходит, соседей не закрывает.
    const fn fence() -> Self {
        let mut def = Self::uniform("Забор", TextureId::Planks);
        def.shape = BlockShape::Fence;
        def.opaque = false;
        def.light_filter = 0;
        def
    }

    /// Лестница: сквозь неё проходят (и по ней лезут), прицел ловит.
    const fn ladder(facing: Facing) -> Self {
        let mut def = Self::uniform("Лестница", TextureId::Ladder);
        def.shape = BlockShape::Ladder { facing };
        def.opaque = false;
        def.solid = false;
        def.light_filter = 0;
        def
    }

    /// Половина двери: на широких сторонах пластины — дверь, на торцах — доски.
    const fn door(upper: bool, facing: Facing, open: bool) -> Self {
        let face = if upper {
            TextureId::DoorUpper
        } else {
            TextureId::DoorLower
        };
        let normal = if open { facing.left() } else { facing }.face();
        let mut textures = [TextureId::Planks; 6];
        textures[normal.index()] = face;
        textures[normal.opposite().index()] = face;
        let mut def = Self::uniform("Дверь", TextureId::Planks);
        def.shape = BlockShape::Door {
            upper,
            facing,
            open,
        };
        def.opaque = false;
        def.light_filter = 0;
        def.textures = Some(textures);
        def
    }

    /// Тонкий ствол или ветвь: брус с отростками к соседней древесине и опоре снизу.
    const fn post(name: &'static str, side: TextureId, radius: u8) -> Self {
        let mut def = Self::log(name, side);
        def.shape = BlockShape::Post { radius };
        def.opaque = false;
        def.light_filter = 0;
        def
    }

    /// Бревно: древесина с кольцами на торцах — к нему тянутся ветви.
    const fn log(name: &'static str, side: TextureId) -> Self {
        let mut def = Self::column(name, TextureId::LogTop, side, TextureId::LogTop);
        def.wood = true;
        def
    }

    /// Листва: твёрдая, но с просветами в текстуре — соседей не закрывает (грани между
    /// листьями одного вида всё равно отсекаются) и пропускает ослабленный небесный свет.
    const fn foliage(name: &'static str, texture: TextureId) -> Self {
        let mut def = Self::uniform(name, texture);
        def.opaque = false;
        def.light_filter = 1;
        def.waves = true;
        def
    }

    /// Растение-«крестик»: не мешает ходить и не задерживает свет.
    const fn plant(name: &'static str, texture: TextureId) -> Self {
        Self {
            name,
            shape: BlockShape::Cross,
            opaque: false,
            solid: false,
            targetable: true,
            light_filter: 0,
            light_emission: 0,
            layer: RenderLayer::Opaque,
            textures: Some([texture; 6]),
            waves: true,
            wood: false,
        }
    }

    /// Стадия пшеницы: растение-«крестик», которое не качается целиком — только верхушкой.
    const fn crop(texture: TextureId) -> Self {
        Self::plant("Пшеница", texture)
    }

    /// Лава: непрозрачная на вид, но сквозь неё можно провалиться; светится.
    const fn lava(name: &'static str) -> Self {
        let mut def = Self::uniform(name, TextureId::Lava);
        def.solid = false;
        def.targetable = false;
        def.light_emission = 15;
        def
    }

    /// Низкая трава: как растение, но рисуется пучками декора у игрока.
    const fn short_grass() -> Self {
        let mut def = Self::plant("Низкая трава", TextureId::TallGrass);
        def.shape = BlockShape::Tufts;
        def
    }

    /// Мелочь на земле из параллелепипедов: не мешает ходить, свет не задерживает.
    const fn ground_parts(name: &'static str, texture: TextureId, parts: &'static [Cuboid]) -> Self {
        let mut def = Self::plant(name, texture);
        def.shape = BlockShape::Parts(parts);
        def.waves = false;
        def
    }

    /// Костёр: твёрдые брёвна (на них можно встать), свет проходит; горящий светит.
    const fn campfire(lit: bool) -> Self {
        Self {
            name: if lit { "Костёр" } else { "Потухший костёр" },
            shape: BlockShape::Campfire { lit },
            opaque: false,
            solid: true,
            targetable: true,
            light_filter: 0,
            light_emission: if lit { 15 } else { 0 },
            layer: RenderLayer::Opaque,
            textures: Some([
                TextureId::LogSide,
                TextureId::LogSide,
                TextureId::LogTop,
                TextureId::LogTop,
                TextureId::LogSide,
                TextureId::LogSide,
            ]),
            waves: false,
            wood: false,
        }
    }

    /// Слой снега высотой `height` шестнадцатых: твёрдый (игрок заходит на него, как на
    /// ступеньку), свет не задерживает.
    const fn snow_layer(height: u8) -> Self {
        let mut def = Self::uniform("Снег", TextureId::Snow);
        def.shape = BlockShape::Layer { height };
        def.opaque = false;
        def.light_filter = 0;
        def
    }

    /// Фонарь: светит, держится за пол или потолок.
    const fn lantern(parts: &'static [Cuboid]) -> Self {
        let mut def = Self::plant("Фонарь", TextureId::Lantern);
        def.shape = BlockShape::Fixture(parts);
        def.waves = false;
        def.solid = true;
        def.light_emission = 15;
        def
    }

    const fn chain() -> Self {
        let mut def = Self::plant("Цепь", TextureId::Chain);
        def.shape = BlockShape::Fixture(&CHAIN_PARTS);
        def.waves = false;
        def
    }

    /// Люк: твёрдая пластина, свет проходит.
    const fn trapdoor(facing: Facing, open: bool) -> Self {
        let mut def = Self::plant("Люк", TextureId::Trapdoor);
        def.shape = BlockShape::Trapdoor { facing, open };
        def.waves = false;
        def.solid = true;
        def
    }

    /// Гриб — «крестик» без качания.
    const fn mushroom(name: &'static str, texture: TextureId) -> Self {
        let mut def = Self::plant(name, texture);
        def.waves = false;
        def
    }

    /// Факел: «крестик», который светится.
    const fn torch(name: &'static str) -> Self {
        let mut def = Self::plant(name, TextureId::Torch);
        def.light_emission = 14;
        def.waves = false;
        def
    }

    const fn furnace_lit(name: &'static str) -> Self {
        let mut def = Self::column(
            name,
            TextureId::Cobblestone,
            TextureId::FurnaceFrontLit,
            TextureId::Cobblestone,
        );
        def.light_emission = 13;
        def
    }

    /// Стекло: прозрачные пиксели внутри рамки отбрасываются, как у листвы; свет проходит.
    const fn glass(name: &'static str) -> Self {
        let mut def = Self::uniform(name, TextureId::Glass);
        def.opaque = false;
        def.light_filter = 0;
        def
    }

    /// Лёд: твёрдый и полупрозрачный — рисуется вместе с водой, свет слегка гасит.
    const fn ice(name: &'static str) -> Self {
        let mut def = Self::uniform(name, TextureId::Ice);
        def.opaque = false;
        def.light_filter = 1;
        def.layer = RenderLayer::Translucent;
        def
    }

    /// Полупрозрачная жидкость: не закрывает соседей и не ловит прицел.
    const fn liquid(name: &'static str, texture: TextureId) -> Self {
        Self {
            name,
            shape: BlockShape::Cube,
            opaque: false,
            solid: false,
            targetable: false,
            light_filter: 1,
            light_emission: 0,
            layer: RenderLayer::Translucent,
            textures: Some([texture; 6]),
            waves: false,
            wood: false,
        }
    }
}

/// Таблица блоков; индекс совпадает с `BlockId`.
static BLOCKS: [BlockDef; 150] = [
    BlockDef::invisible("Воздух"),
    BlockDef::uniform("Камень", TextureId::Stone),
    BlockDef::uniform("Земля", TextureId::Dirt),
    BlockDef::column(
        "Трава",
        TextureId::GrassTop,
        TextureId::GrassSide,
        TextureId::Dirt,
    ),
    BlockDef::uniform("Песок", TextureId::Sand),
    BlockDef::log("Бревно дуба", TextureId::LogSide),
    BlockDef::foliage("Листва дуба", TextureId::Leaves),
    BlockDef::uniform("Гравий", TextureId::Gravel),
    BlockDef::uniform("Снег", TextureId::Snow),
    BlockDef::liquid("Вода", TextureId::Water),
    BlockDef::uniform("Бедрок", TextureId::Bedrock),
    BlockDef::uniform("Угольная руда", TextureId::CoalOre),
    BlockDef::uniform("Железная руда", TextureId::IronOre),
    BlockDef::uniform("Золотая руда", TextureId::GoldOre),
    BlockDef::uniform("Алмазная руда", TextureId::DiamondOre),
    BlockDef::column(
        "Песчаник",
        TextureId::SandstoneTop,
        TextureId::SandstoneSide,
        TextureId::SandstoneTop,
    ),
    BlockDef::log("Бревно берёзы", TextureId::BirchLogSide),
    BlockDef::foliage("Листва берёзы", TextureId::BirchLeaves),
    BlockDef::log("Бревно ели", TextureId::SpruceLogSide),
    BlockDef::foliage("Хвоя ели", TextureId::SpruceLeaves),
    BlockDef::column(
        "Кактус",
        TextureId::CactusTop,
        TextureId::CactusSide,
        TextureId::CactusTop,
    ),
    BlockDef::plant("Высокая трава", TextureId::TallGrass),
    BlockDef::plant("Одуванчик", TextureId::YellowFlower),
    BlockDef::plant("Мак", TextureId::RedFlower),
    BlockDef::lava("Лава"),
    BlockDef::uniform("Булыжник", TextureId::Cobblestone),
    BlockDef::uniform("Доски", TextureId::Planks),
    BlockDef::column(
        "Верстак",
        TextureId::CraftingTableTop,
        TextureId::CraftingTableSide,
        TextureId::Planks,
    ),
    BlockDef::torch("Факел"),
    BlockDef::column(
        "Сундук",
        TextureId::ChestTop,
        TextureId::ChestSide,
        TextureId::ChestTop,
    ),
    BlockDef::column(
        "Печь",
        TextureId::Cobblestone,
        TextureId::FurnaceFront,
        TextureId::Cobblestone,
    ),
    BlockDef::furnace_lit("Горящая печь"),
    BlockDef::glass("Стекло"),
    BlockDef::uniform("Шерсть", TextureId::Wool),
    BlockDef::bed(false, Facing::North),
    BlockDef::slab(
        "Полублок травы",
        TextureId::GrassTop,
        TextureId::GrassSide,
        TextureId::Dirt,
    ),
    BlockDef::slab(
        "Полублок земли",
        TextureId::Dirt,
        TextureId::Dirt,
        TextureId::Dirt,
    ),
    BlockDef::slab(
        "Полублок песка",
        TextureId::Sand,
        TextureId::Sand,
        TextureId::Sand,
    ),
    BlockDef::slab(
        "Полублок гравия",
        TextureId::Gravel,
        TextureId::Gravel,
        TextureId::Gravel,
    ),
    BlockDef::slab(
        "Слой снега",
        TextureId::Snow,
        TextureId::Snow,
        TextureId::Snow,
    ),
    BlockDef::slab(
        "Полублок камня",
        TextureId::Stone,
        TextureId::Stone,
        TextureId::Stone,
    ),
    BlockDef::slab(
        "Полублок булыжника",
        TextureId::Cobblestone,
        TextureId::Cobblestone,
        TextureId::Cobblestone,
    ),
    BlockDef::slab(
        "Полублок досок",
        TextureId::Planks,
        TextureId::Planks,
        TextureId::Planks,
    ),
    BlockDef::slab(
        "Полублок песчаника",
        TextureId::SandstoneTop,
        TextureId::SandstoneSide,
        TextureId::SandstoneTop,
    ),
    BlockDef::post("Ствол дуба", TextureId::LogSide, TRUNK_RADIUS),
    BlockDef::post("Ствол берёзы", TextureId::BirchLogSide, TRUNK_RADIUS),
    BlockDef::post("Ствол ели", TextureId::SpruceLogSide, TRUNK_RADIUS),
    BlockDef::post("Ветвь дуба", TextureId::LogSide, BRANCH_RADIUS),
    BlockDef::post("Ветвь берёзы", TextureId::BirchLogSide, BRANCH_RADIUS),
    BlockDef::post("Ветвь ели", TextureId::SpruceLogSide, BRANCH_RADIUS),
    BlockDef::uniform("Гранит", TextureId::Granite),
    BlockDef::uniform("Диорит", TextureId::Diorite),
    BlockDef::uniform("Андезит", TextureId::Andesite),
    BlockDef::uniform("Глубинный сланец", TextureId::Deepslate),
    BlockDef::uniform("Глина", TextureId::Clay),
    BlockDef::uniform("Терракота", TextureId::Terracotta),
    BlockDef::uniform("Белая терракота", TextureId::WhiteTerracotta),
    BlockDef::uniform("Оранжевая терракота", TextureId::OrangeTerracotta),
    BlockDef::uniform("Жёлтая терракота", TextureId::YellowTerracotta),
    BlockDef::uniform("Красная терракота", TextureId::RedTerracotta),
    BlockDef::uniform("Коричневая терракота", TextureId::BrownTerracotta),
    BlockDef::uniform("Красный песок", TextureId::RedSand),
    BlockDef::column(
        "Базальт",
        TextureId::BasaltTop,
        TextureId::BasaltSide,
        TextureId::BasaltTop,
    ),
    BlockDef::ice("Лёд"),
    BlockDef::uniform("Плотный лёд", TextureId::PackedIce),
    BlockDef::column(
        "Подзол",
        TextureId::PodzolTop,
        TextureId::Dirt,
        TextureId::Dirt,
    ),
    BlockDef::uniform("Ил", TextureId::Mud),
    BlockDef::column(
        "Сухая трава",
        TextureId::DryGrassTop,
        TextureId::DryGrassSide,
        TextureId::Dirt,
    ),
    BlockDef::log("Бревно акации", TextureId::AcaciaLogSide),
    BlockDef::foliage("Листва акации", TextureId::AcaciaLeaves),
    BlockDef::post("Ствол акации", TextureId::AcaciaLogSide, TRUNK_RADIUS),
    BlockDef::post("Ветвь акации", TextureId::AcaciaLogSide, BRANCH_RADIUS),
    BlockDef::log("Бревно тёмного дуба", TextureId::DarkOakLogSide),
    BlockDef::foliage("Листва тёмного дуба", TextureId::DarkOakLeaves),
    BlockDef::post(
        "Ствол тёмного дуба",
        TextureId::DarkOakLogSide,
        TRUNK_RADIUS,
    ),
    BlockDef::post(
        "Ветвь тёмного дуба",
        TextureId::DarkOakLogSide,
        BRANCH_RADIUS,
    ),
    BlockDef::log("Бревно тропического дерева", TextureId::JungleLogSide),
    BlockDef::foliage("Листва тропического дерева", TextureId::JungleLeaves),
    BlockDef::post(
        "Ствол тропического дерева",
        TextureId::JungleLogSide,
        TRUNK_RADIUS,
    ),
    BlockDef::post(
        "Ветвь тропического дерева",
        TextureId::JungleLogSide,
        BRANCH_RADIUS,
    ),
    BlockDef::foliage("Листья пальмы", TextureId::PalmLeaves),
    BlockDef::uniform("Замшелый булыжник", TextureId::MossyCobblestone),
    BlockDef::plant("Папоротник", TextureId::Fern),
    BlockDef::plant("Сухой куст", TextureId::DeadBush),
    BlockDef::bed(false, Facing::South),
    BlockDef::bed(false, Facing::West),
    BlockDef::bed(false, Facing::East),
    BlockDef::bed(true, Facing::North),
    BlockDef::bed(true, Facing::South),
    BlockDef::bed(true, Facing::West),
    BlockDef::bed(true, Facing::East),
    BlockDef::column(
        "Пашня",
        TextureId::FarmlandTop,
        TextureId::Dirt,
        TextureId::Dirt,
    ),
    BlockDef::column(
        "Влажная пашня",
        TextureId::FarmlandWetTop,
        TextureId::Dirt,
        TextureId::Dirt,
    ),
    BlockDef::crop(TextureId::WheatStage0),
    BlockDef::crop(TextureId::WheatStage1),
    BlockDef::crop(TextureId::WheatStage2),
    BlockDef::crop(TextureId::WheatStage3),
    BlockDef::crop(TextureId::WheatStage4),
    BlockDef::crop(TextureId::WheatStage5),
    BlockDef::crop(TextureId::WheatStage6),
    BlockDef::crop(TextureId::WheatStage7),
    BlockDef::fence(),
    BlockDef::ladder(Facing::North),
    BlockDef::ladder(Facing::South),
    BlockDef::ladder(Facing::West),
    BlockDef::ladder(Facing::East),
    BlockDef::door(false, Facing::North, false),
    BlockDef::door(false, Facing::South, false),
    BlockDef::door(false, Facing::West, false),
    BlockDef::door(false, Facing::East, false),
    BlockDef::door(false, Facing::North, true),
    BlockDef::door(false, Facing::South, true),
    BlockDef::door(false, Facing::West, true),
    BlockDef::door(false, Facing::East, true),
    BlockDef::door(true, Facing::North, false),
    BlockDef::door(true, Facing::South, false),
    BlockDef::door(true, Facing::West, false),
    BlockDef::door(true, Facing::East, false),
    BlockDef::door(true, Facing::North, true),
    BlockDef::door(true, Facing::South, true),
    BlockDef::door(true, Facing::West, true),
    BlockDef::door(true, Facing::East, true),
    BlockDef::short_grass(),
    BlockDef::ground_parts("Камешки", TextureId::Stone, &PEBBLE_PARTS),
    BlockDef::ground_parts("Веточки", TextureId::LogSide, &TWIG_PARTS),
    BlockDef::ground_parts("Клевер", TextureId::Clover, &CLOVER_PARTS),
    BlockDef::mushroom("Бурый гриб", TextureId::BrownMushroom),
    BlockDef::mushroom("Красный гриб", TextureId::RedMushroom),
    BlockDef::campfire(true),
    BlockDef::campfire(false),
    BlockDef::snow_layer(2),
    BlockDef::snow_layer(4),
    BlockDef::snow_layer(6),
    BlockDef::snow_layer(8),
    BlockDef::snow_layer(10),
    BlockDef::snow_layer(12),
    BlockDef::snow_layer(14),
    BlockDef::lantern(&LANTERN_PARTS),
    BlockDef::lantern(&LANTERN_HANGING_PARTS),
    BlockDef::chain(),
    BlockDef::trapdoor(Facing::North, false),
    BlockDef::trapdoor(Facing::South, false),
    BlockDef::trapdoor(Facing::West, false),
    BlockDef::trapdoor(Facing::East, false),
    BlockDef::trapdoor(Facing::North, true),
    BlockDef::trapdoor(Facing::South, true),
    BlockDef::trapdoor(Facing::West, true),
    BlockDef::trapdoor(Facing::East, true),
    BlockDef::column(
        "Книжная полка",
        TextureId::Planks,
        TextureId::BookshelfSide,
        TextureId::Planks,
    ),
    BlockDef::column(
        "Бочка",
        TextureId::BarrelTop,
        TextureId::BarrelSide,
        TextureId::BarrelTop,
    ),
];

/// Фонарь на полу: корпус и крышка.
const LANTERN_PARTS: [Cuboid; 2] = [part([5, 0, 5], [11, 7, 11]), part([6, 7, 6], [10, 9, 10])];

/// Фонарь под потолком: корпус, крышка и кольцо цепи до верха клетки.
const LANTERN_HANGING_PARTS: [Cuboid; 3] = [
    part([5, 1, 5], [11, 8, 11]),
    part([6, 8, 6], [10, 10, 10]),
    part([7, 10, 7], [9, 16, 9]),
];

/// Цепь — тонкий вертикальный брус.
const CHAIN_PARTS: [Cuboid; 1] = [part([7, 0, 7], [9, 16, 9])];

const fn part(min: [u8; 3], max: [u8; 3]) -> Cuboid {
    Cuboid { min, max }
}

/// Три плоских камешка разного размера.
const PEBBLE_PARTS: [Cuboid; 3] = [
    part([3, 0, 4], [7, 2, 8]),
    part([9, 0, 9], [12, 1, 13]),
    part([10, 0, 3], [12, 2, 5]),
];

/// Две веточки накрест и обломок.
const TWIG_PARTS: [Cuboid; 3] = [
    part([2, 0, 7], [13, 1, 8]),
    part([6, 0, 3], [7, 1, 12]),
    part([10, 0, 11], [14, 1, 12]),
];

/// Ковёр листиков у земли.
const CLOVER_PARTS: [Cuboid; 1] = [part([0, 0, 0], [16, 1, 16])];

/// Полутолщина тонкого ствола и ветви в 1/16 блока: ствол 8/16, ветвь 4/16.
const TRUNK_RADIUS: u8 = 4;
const BRANCH_RADIUS: u8 = 2;
