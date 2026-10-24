use std::{collections::HashMap, sync::OnceLock};

use super::shape::Cuboid;
use crate::{
    items::{ItemId, ToolKind, ToolTier},
    registry::{Keys, constant_key},
};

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
    // Жидкости и вёдра.
    Obsidian,
    Bucket,
    WaterBucket,
    LavaBucket,
    // Кожа и броня: по 4 части (шлем, нагрудник, поножи, ботинки) на материал.
    Leather,
    LeatherHelmet,
    LeatherChestplate,
    LeatherLeggings,
    LeatherBoots,
    GoldHelmet,
    GoldChestplate,
    GoldLeggings,
    GoldBoots,
    IronHelmet,
    IronChestplate,
    IronLeggings,
    IronBoots,
    DiamondHelmet,
    DiamondChestplate,
    DiamondLeggings,
    DiamondBoots,
    RawMutton,
    CookedMutton,
    RottenFlesh,
    RawVenison,
    CookedVenison,
    Resin,
    Bedroll,
    DivingHelmet,
    ObsidianBoots,
    Glider,
    // Ресурсы биомов: глина и кирпич, кости, черника, тропа.
    Bricks,
    BrickItem,
    ClayBall,
    Bone,
    BoneMeal,
    BoneBlockSide,
    BoneBlockTop,
    BerryBush,
    BerryBushRipe,
    Blueberries,
    BerryPie,
    PathTop,
    RawDuck,
    CookedDuck,
    GlowMark,
    // Осенняя листва.
    RedLeaves,
    OrangeLeaves,
    YellowLeaves,
    // Старая тайга, лианы и подземные биомы.
    MossBlock,
    Vine,
    CaveVine,
    CaveVineBerries,
    GlowBerries,
    DripstoneBlock,
    Stalagmite,
    Stalactite,
    Calcite,
    AmethystBlock,
    AmethystCluster,
    // Убранство пещер и болот, цветы.
    Icicle,
    GlowMushroom,
    LilyPad,
    Cornflower,
    Daisy,
    Bellflower,
    Tulip,
}

impl TextureId {
    /// Все текстуры в порядке слоёв.
    pub const ALL: [TextureId; 212] = [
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
        TextureId::Obsidian,
        TextureId::Bucket,
        TextureId::WaterBucket,
        TextureId::LavaBucket,
        TextureId::Leather,
        TextureId::LeatherHelmet,
        TextureId::LeatherChestplate,
        TextureId::LeatherLeggings,
        TextureId::LeatherBoots,
        TextureId::GoldHelmet,
        TextureId::GoldChestplate,
        TextureId::GoldLeggings,
        TextureId::GoldBoots,
        TextureId::IronHelmet,
        TextureId::IronChestplate,
        TextureId::IronLeggings,
        TextureId::IronBoots,
        TextureId::DiamondHelmet,
        TextureId::DiamondChestplate,
        TextureId::DiamondLeggings,
        TextureId::DiamondBoots,
        TextureId::RawMutton,
        TextureId::CookedMutton,
        TextureId::RottenFlesh,
        TextureId::RawVenison,
        TextureId::CookedVenison,
        TextureId::Resin,
        TextureId::Bedroll,
        TextureId::DivingHelmet,
        TextureId::ObsidianBoots,
        TextureId::Glider,
        TextureId::Bricks,
        TextureId::BrickItem,
        TextureId::ClayBall,
        TextureId::Bone,
        TextureId::BoneMeal,
        TextureId::BoneBlockSide,
        TextureId::BoneBlockTop,
        TextureId::BerryBush,
        TextureId::BerryBushRipe,
        TextureId::Blueberries,
        TextureId::BerryPie,
        TextureId::PathTop,
        TextureId::RawDuck,
        TextureId::CookedDuck,
        TextureId::GlowMark,
        TextureId::RedLeaves,
        TextureId::OrangeLeaves,
        TextureId::YellowLeaves,
        TextureId::MossBlock,
        TextureId::Vine,
        TextureId::CaveVine,
        TextureId::CaveVineBerries,
        TextureId::GlowBerries,
        TextureId::DripstoneBlock,
        TextureId::Stalagmite,
        TextureId::Stalactite,
        TextureId::Calcite,
        TextureId::AmethystBlock,
        TextureId::AmethystCluster,
        TextureId::Icicle,
        TextureId::GlowMushroom,
        TextureId::LilyPad,
        TextureId::Cornflower,
        TextureId::Daisy,
        TextureId::Bellflower,
        TextureId::Tulip,
    ];

    pub const fn layer(self) -> u32 {
        self as u32
    }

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

    /// Окраска по климату (карта оттенков вокруг игрока, `renderer/biome_tint.rs`).
    pub const fn tint(self) -> Tint {
        use TextureId::*;
        match self {
            GrassTop | Clover | TallGrass | Fern => Tint::Whole,
            GrassSide => Tint::Masked,
            Leaves | JungleLeaves | DarkOakLeaves | Vine => Tint::Foliage,
            Water => Tint::Water,
            _ => Tint::None,
        }
    }

    /// Поверхность текстуры: из неё и пикселей текстуры считаются рельеф, гладкость и
    /// пористость (`renderer/material_maps.rs`). Без `_`: новая текстура требует решения.
    pub const fn surface(self) -> Surface {
        use TextureId::*;
        match self {
            Cobblestone | MossyCobblestone | Bricks | FurnaceFront => Surface::Masonry,
            Stone | Bedrock | SandstoneTop | SandstoneSide
            | Granite | Diorite | Andesite | Deepslate | Terracotta | WhiteTerracotta
            | OrangeTerracotta | YellowTerracotta | RedTerracotta | BrownTerracotta | BasaltTop
            | BasaltSide | DripstoneBlock | Stalagmite
            | Stalactite | BoneBlockSide | BoneBlockTop | CoalOre | IronOre | GoldOre
            | DiamondOre => Surface::Stone,
            Obsidian | Calcite => Surface::Polished,
            GrassTop | GrassSide | Dirt | Sand | Gravel | Clay | RedSand | PodzolTop | Mud
            | DryGrassTop | DryGrassSide | FarmlandTop | FarmlandWetTop | PathTop | MossBlock => {
                Surface::Soil
            }
            LogTop | LogSide | BirchLogSide | SpruceLogSide | AcaciaLogSide | DarkOakLogSide
            | JungleLogSide | Planks | CraftingTableTop | CraftingTableSide | ChestTop
            | ChestSide | Ladder | DoorLower | DoorUpper | Trapdoor | BookshelfSide | BarrelTop
            | BarrelSide => Surface::Wood,
            Leaves | BirchLeaves | SpruceLeaves | AcaciaLeaves | DarkOakLeaves | JungleLeaves
            | PalmLeaves | RedLeaves | OrangeLeaves | YellowLeaves | CactusTop | CactusSide
            | TallGrass | YellowFlower | RedFlower | Fern | DeadBush | WheatStage0
            | WheatStage1 | WheatStage2 | WheatStage3 | WheatStage4 | WheatStage5
            | WheatStage6 | WheatStage7 | Clover | BrownMushroom | RedMushroom | Vine
            | CaveVine | BerryBush | BerryBushRipe | LilyPad | Cornflower | Daisy | Bellflower
            | Tulip => Surface::Foliage,
            Wool | BedHeadTop | BedHeadSide | BedFootTop | BedFootSide | BedHeadEnd
            | BedFootEnd => Surface::Cloth,
            Chain => Surface::Metal,
            Ice | PackedIce | Glass | AmethystBlock | Icicle => Surface::Crystal,
            Snow => Surface::Snow,
            // Вода — свои нормали (water.wgsl); светящееся и трещины — без материала.
            Water | Lava | Torch | FurnaceFrontLit | CampfireFlame | Lantern | GlowMark
            | CaveVineBerries | AmethystCluster | GlowMushroom | Crack0 | Crack1 | Crack2
            | Crack3 | Crack4 | Crack5 | Crack6 | Crack7 | Crack8 | Crack9 => Surface::Plain,
            // Иконки предметов: в мире — только выпавшие и в руке (свой шейдер).
            Stick | Coal | IronIngot | GoldIngot | Diamond | Apple | WoodenPickaxe | WoodenAxe
            | WoodenShovel | WoodenSword | StonePickaxe | StoneAxe | StoneShovel | StoneSword
            | IronPickaxe | IronAxe | IronShovel | IronSword | DiamondPickaxe | DiamondAxe
            | DiamondShovel | DiamondSword | RawPorkchop | CookedPorkchop | RawBeef
            | CookedBeef | BedItem | WoodenHoe | StoneHoe | IronHoe | DiamondHoe | Seeds
            | Wheat | Bread | DoorItem | FenceItem | CampfireItem | Bucket | WaterBucket
            | LavaBucket | Leather | LeatherHelmet | LeatherChestplate | LeatherLeggings
            | LeatherBoots | GoldHelmet | GoldChestplate | GoldLeggings | GoldBoots
            | IronHelmet | IronChestplate | IronLeggings | IronBoots | DiamondHelmet
            | DiamondChestplate | DiamondLeggings | DiamondBoots | RawMutton | CookedMutton
            | RottenFlesh | RawVenison | CookedVenison | Resin | Bedroll | DivingHelmet
            | ObsidianBoots | Glider | BrickItem | ClayBall | Bone | BoneMeal | Blueberries
            | BerryPie | RawDuck | CookedDuck | GlowBerries => Surface::Plain,
        }
    }

    /// Поверхность пикселей накладки (`texture_pack::over`), если он не такой, как у основы:
    /// крупинки руды блестят, камень вокруг — нет.
    pub const fn overlay_surface(self) -> Option<Surface> {
        use TextureId::*;
        match self {
            CoalOre => Some(Surface::Polished),
            IronOre | GoldOre => Some(Surface::Metal),
            DiamondOre => Some(Surface::Crystal),
            _ => None,
        }
    }

    /// Соседние блоки с этой текстурой сливаются: рамки между ними нет (стекло).
    pub const fn connects(self) -> bool {
        matches!(self, TextureId::Glass)
    }

    /// В текстуре блока есть прозрачные пиксели (альфа-вырез): листва, растения, факел,
    /// стекло. Грани с остальными текстурами рисуются в тени и проход глубины без
    /// фрагментного шейдера (`renderer/texture.rs` проверяет список по пикселям).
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
                | RedLeaves
                | OrangeLeaves
                | YellowLeaves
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
                | Icicle
                | GlowMushroom
                | LilyPad
                | Cornflower
                | Daisy
                | Bellflower
                | Tulip
                | BerryBush
                | BerryBushRipe
                | GlowMark
                | Vine
                | CaveVine
                | CaveVineBerries
                | Stalagmite
                | Stalactite
                | AmethystCluster
        )
    }
}

/// Как текстура окрашивается по климату.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint {
    None,
    /// Вся текстура: верх травы, листва, растения.
    Whole,
    /// Только пиксели накладки — бок травы поверх земли. Текстура непрозрачна, а альфа
    /// хранит маску окраски (`texture_pack::masked_over`).
    Masked,
    /// Вся текстура по своей карте листвы (темнее и спокойнее травы).
    Foliage,
    /// Вся текстура по карте воды: в болоте вода мутно-зелёная.
    Water,
}

/// Поверхность текстуры (`TextureId::surface`) для карт материалов; числа —
/// `material_maps::params`. Не путать с `Material` блока (звук, добыча).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    /// Без рельефа и блеска: светящееся, вода, трещины, иконки.
    Plain,
    /// Природный камень: пятна мелкие, рельеф слабый (иначе пиксель-арт рассыпается в шум).
    Stone,
    /// Кладка со швами: булыжник, кирпич — рельеф сильный.
    Masonry,
    /// Гладкий камень: обсидиан, кальцит.
    Polished,
    /// Земля, песок, гравий: матовые и впитывают воду.
    Soil,
    Wood,
    Foliage,
    /// Ткань: шерсть, кровать.
    Cloth,
    Metal,
    /// Лёд, стекло, кристаллы.
    Crystal,
    Snow,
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

crate::registry::named_ids!(BlockId, BLOCK_NAMES {
    AIR = 0,
    STONE = 1,
    DIRT = 2,
    GRASS = 3,
    SAND = 4,
    OAK_LOG = 5,
    OAK_LEAVES = 6,
    GRAVEL = 7,
    SNOW = 8,
    WATER = 9,
    BEDROCK = 10,
    COAL_ORE = 11,
    IRON_ORE = 12,
    GOLD_ORE = 13,
    DIAMOND_ORE = 14,
    SANDSTONE = 15,
    BIRCH_LOG = 16,
    BIRCH_LEAVES = 17,
    SPRUCE_LOG = 18,
    SPRUCE_LEAVES = 19,
    CACTUS = 20,
    TALL_GRASS = 21,
    YELLOW_FLOWER = 22,
    RED_FLOWER = 23,
    LAVA = 24,
    COBBLESTONE = 25,
    PLANKS = 26,
    CRAFTING_TABLE = 27,
    TORCH = 28,
    CHEST = 29,
    FURNACE = 30,
    /// Горящая печь: тот же блок с огнём в топке, светится.
    FURNACE_LIT = 31,
    GLASS = 32,
    WOOL = 33,
    /// Изножье кровати изголовьем на север; остальные половины — `BlockId::bed`.
    BED = 34,
    GRASS_SLAB = 35,
    DIRT_SLAB = 36,
    SAND_SLAB = 37,
    GRAVEL_SLAB = 38,
    SNOW_SLAB = 39,
    STONE_SLAB = 40,
    COBBLESTONE_SLAB = 41,
    PLANKS_SLAB = 42,
    SANDSTONE_SLAB = 43,
    OAK_TRUNK = 44,
    BIRCH_TRUNK = 45,
    SPRUCE_TRUNK = 46,
    OAK_BRANCH = 47,
    BIRCH_BRANCH = 48,
    SPRUCE_BRANCH = 49,
    GRANITE = 50,
    DIORITE = 51,
    ANDESITE = 52,
    /// Глубинный сланец — камень ниже нуля.
    DEEPSLATE = 53,
    CLAY = 54,
    TERRACOTTA = 55,
    WHITE_TERRACOTTA = 56,
    ORANGE_TERRACOTTA = 57,
    YELLOW_TERRACOTTA = 58,
    RED_TERRACOTTA = 59,
    BROWN_TERRACOTTA = 60,
    RED_SAND = 61,
    BASALT = 62,
    /// Лёд на воде: полупрозрачный, твёрдый.
    ICE = 63,
    PACKED_ICE = 64,
    PODZOL = 65,
    MUD = 66,
    /// Трава саванны — выгоревшая.
    DRY_GRASS = 67,
    ACACIA_LOG = 68,
    ACACIA_LEAVES = 69,
    ACACIA_TRUNK = 70,
    ACACIA_BRANCH = 71,
    DARK_OAK_LOG = 72,
    DARK_OAK_LEAVES = 73,
    DARK_OAK_TRUNK = 74,
    DARK_OAK_BRANCH = 75,
    JUNGLE_LOG = 76,
    JUNGLE_LEAVES = 77,
    JUNGLE_TRUNK = 78,
    JUNGLE_BRANCH = 79,
    PALM_LEAVES = 80,
    MOSSY_COBBLESTONE = 81,
    FERN = 82,
    DEAD_BUSH = 83,
    /// Вспаханная земля: сухая и влажная (`Wet`, вода в 4 блоках) — на ней растёт пшеница.
    FARMLAND = 91,
    FARMLAND_WET = 92,
    /// Росток пшеницы — первая из `WHEAT_STAGES` стадий (`Stage`).
    WHEAT_SEEDLING = 93,
    /// Деревянный забор: столб с перекладинами к соседним заборам и стенам.
    FENCE = 101,
    /// Лестница лицом на север (на стене с юга); остальные стороны — `BlockId::ladder`.
    LADDER = 102,
    /// Нижняя половина закрытой двери, поставленной взглядом на север; остальные — `BlockId::door`.
    DOOR = 106,
    /// Низкая трава на открытой траве: пучки вблизи, ломается сразу.
    SHORT_GRASS = 122,
    PEBBLES = 123,
    TWIGS = 124,
    CLOVER = 125,
    BROWN_MUSHROOM = 126,
    RED_MUSHROOM = 127,
    /// Горящий костёр: светит, дымит, обжигает; лопата тушит, факел зажигает.
    CAMPFIRE = 128,
    /// Потухший костёр — тот же костёр с `Lit(false)`.
    CAMPFIRE_OFF = 129,
    /// Тонкий слой снега 2/16 (`Layers(1)`); выше — `BlockId::snow_layer` (до 14/16, дальше — `SNOW`).
    SNOW_LAYER = 130,
    /// Фонарь на полу; `LANTERN_HANGING` (`Hanging(true)`) — под потолком.
    LANTERN = 137,
    LANTERN_HANGING = 138,
    CHAIN = 139,
    /// Закрытый люк, поставленный взглядом на север; остальные — `BlockId::trapdoor`.
    TRAPDOOR = 140,
    BOOKSHELF = 148,
    /// Бочка — хранилище, как сундук.
    BARREL = 149,
    /// Застывшая лава-источник под водой; добывается только алмазной киркой.
    OBSIDIAN = 180,
    BRICKS = 188,
    BRICK_SLAB = 189,
    /// Костяной блок — окаменелости в пустынях и бесплодных землях.
    BONE_BLOCK = 190,
    /// Черничный куст без ягод (`Stage(0)`); `BERRY_BUSH_RIPE` (`Stage(1)`) — с ягодами.
    BERRY_BUSH = 191,
    BERRY_BUSH_RIPE = 192,
    /// Утоптанная лопатой тропа: по ней ходят быстрее, как по дороге.
    DIRT_PATH = 193,
    /// Лужа после ливня: тонкий слой воды на земле, высыхает без дождя.
    PUDDLE = 194,
    /// Светящаяся метка: комочек на полу — отметить путь в шахте.
    GLOW_MARK = 195,
    /// Осенняя листва (осенний лес): не окрашивается по климату.
    RED_LEAVES = 196,
    ORANGE_LEAVES = 197,
    YELLOW_LEAVES = 198,
    /// Мох: подстилка старой тайги и живых пещер.
    MOSS_BLOCK = 202,
    /// Лиана лицом на север (на стене с юга), по ней лазят; остальные стороны — `BlockId::vine`.
    VINE = 203,
    /// Пещерная лиана свисает с потолка; с ягодами — светится.
    CAVE_VINE = 207,
    CAVE_VINE_BERRIES = 208,
    DRIPSTONE_BLOCK = 209,
    /// Сталагмит растёт с пола; `STALACTITE` (`Hanging(true)`) свисает с потолка.
    STALAGMITE = 210,
    STALACTITE = 211,
    CALCITE = 212,
    AMETHYST_BLOCK = 213,
    /// Друза аметиста — кристаллы в жеоде, слабо светятся.
    AMETHYST_CLUSTER = 214,
    /// Сосулька под сводом ледяной пещеры.
    ICICLE = 215,
    /// Светящийся гриб сырых пещер.
    GLOW_MUSHROOM = 216,
    /// Кувшинка на воде болота.
    LILY_PAD = 217,
    CORNFLOWER = 218,
    DAISY = 219,
    BELLFLOWER = 220,
    TULIP = 221,
});

impl BlockId {
    /// Слоёв снега по 2/16: от 1 до `SNOW_LAYERS`, восемь — целый блок снега.
    pub const SNOW_LAYERS: u8 = 7;

    /// Семейство вариантов блока; `None` — у блока нет состояний.
    pub fn family(self) -> Option<&'static BlockFamily> {
        self.def().family
    }

    /// Значение свойства состояния; `None` — у блока такого свойства нет.
    pub fn get<S: State>(self) -> Option<S> {
        let family = self.family()?;
        family.digit(family.index_of(self)?, S::PROP).map(S::from_value)
    }

    /// Тот же блок с другим значением свойства. Нет такого свойства или значение вне его
    /// диапазона — блок не меняется.
    pub fn with<S: State>(self, value: S) -> Self {
        self.family()
            .and_then(|family| family.replace(family.index_of(self)?, S::PROP, value.value()))
            .unwrap_or(self)
    }

    /// Блок, которым ставится этот, — основа его семейства: половины кровати и двери, стороны
    /// лестницы и люка, горящая печь, подвесной фонарь — один предмет (`Loot::Itself`).
    pub fn base(self) -> Self {
        self.family().map_or(self, |family| family.base)
    }

    /// Люк: `facing` — куда смотрел игрок, ставя его, `open` — открыт ли.
    pub fn trapdoor(facing: Facing, open: bool) -> Self {
        Self::TRAPDOOR.with(facing).with(Open(open))
    }

    /// Люк: (направление, открыт ли).
    pub fn trapdoor_part(self) -> Option<(Facing, bool)> {
        (self.base() == Self::TRAPDOOR).then_some((self.get()?, self.get::<Open>()?.0))
    }

    /// Снег высотой `eighths` восьмых блока: 1–7 — слой, 8 и больше — целый `SNOW`.
    pub fn snow_layer(eighths: u8) -> Self {
        match eighths {
            0 => Self::AIR,
            1..=Self::SNOW_LAYERS => Self::SNOW_LAYER.with(Layers(eighths)),
            _ => Self::SNOW,
        }
    }

    /// Высота слоя снега в восьмых; `None` — не слой.
    pub fn snow_layer_eighths(self) -> Option<u8> {
        self.get::<Layers>().map(|layers| layers.0)
    }

    /// Половина кровати с изголовьем в сторону `facing`.
    pub fn bed(head: bool, facing: Facing) -> Self {
        Self::BED.with(Head(head)).with(facing)
    }

    /// Лестница лицом в сторону `facing` (стена — с противоположной стороны).
    pub fn ladder(facing: Facing) -> Self {
        Self::LADDER.with(facing)
    }

    /// Лиана лицом в сторону `facing` (держится за стену с противоположной стороны).
    pub fn vine(facing: Facing) -> Self {
        Self::VINE.with(facing)
    }

    /// Половина двери: `upper` — верхняя, `facing` — куда смотрел игрок, ставя её.
    pub fn door(upper: bool, facing: Facing, open: bool) -> Self {
        Self::DOOR.with(Upper(upper)).with(facing).with(Open(open))
    }

    /// Половина двери: (верхняя ли, направление, открыта ли).
    pub fn door_part(self) -> Option<(bool, Facing, bool)> {
        Some((self.get::<Upper>()?.0, self.get()?, self.get::<Open>()?.0))
    }

    /// Пшеница на стадии роста `stage` (0 — росток, `WHEAT_STAGES - 1` — спелая).
    pub fn wheat(stage: u8) -> Self {
        Self::WHEAT_SEEDLING.with(Stage(stage.min(WHEAT_STAGES - 1)))
    }

    pub fn wheat_stage(self) -> Option<u8> {
        (self.base() == Self::WHEAT_SEEDLING).then_some(self.get::<Stage>()?.0)
    }

    pub fn is_farmland(self) -> bool {
        self.base() == Self::FARMLAND
    }

    /// Жидкость, если блок — она (источник или течение).
    pub fn liquid(self) -> Option<&'static LiquidDef> {
        self.def().liquid
    }

    /// Вода любого уровня.
    pub fn is_water(self) -> bool {
        self.base() == Self::WATER
    }

    /// Лава любого уровня.
    pub fn is_lava(self) -> bool {
        self.base() == Self::LAVA
    }

    /// Источник жидкости (не течение).
    pub fn is_liquid_source(self) -> bool {
        self.liquid().is_some() && self.get::<Level>() == Some(Level(0)) && self.get() == Some(Falling(false))
    }

    /// Половина кровати: изголовье ли это и куда оно смотрит.
    pub fn bed_part(self) -> Option<(bool, Facing)> {
        Some((self.get::<Head>()?.0, self.get()?))
    }

    /// ID из сохранённых данных; `None`, если такого блока нет.
    pub fn from_raw(raw: u16) -> Option<Self> {
        ((raw as usize) < BLOCKS.len()).then_some(Self(raw))
    }

    /// Все блоки по порядку ID.
    pub fn all() -> impl Iterator<Item = BlockId> {
        (0..BLOCKS.len() as u16).map(BlockId)
    }

    /// Устойчивое имя блока в сохранениях и шаблонах (`crate::registry`).
    pub fn key(self) -> &'static str {
        block_keys().name(self.0)
    }

    /// Блок по ключу; `None` — такого больше нет.
    pub fn from_key(key: &str) -> Option<Self> {
        block_keys().id(key).map(Self)
    }

    /// Ключи всех блоков по порядку ID — таблица `registry.json` мира.
    pub fn keys() -> &'static [String] {
        block_keys().names()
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

    /// Установка блока вытесняет этот: воздух, трава, жидкости, тонкий снег.
    pub fn is_replaceable(self) -> bool {
        self.def().replaceable
    }

    /// Вариант блока при установке по грани с нормалью `normal`, взглядом `forward`: фонарь
    /// под потолок — подвесной, люк и ступеньки — повёрнуты по взгляду, листва — неопадающая.
    pub fn placed_variant(self, normal: glam::IVec3, forward: glam::Vec3) -> BlockId {
        // Листва от игрока не опадает.
        if self.get::<Persistent>() == Some(Persistent(false)) {
            return self.with(Persistent(true));
        }
        if let BlockShape::Stairs { .. } = self.def().shape {
            return self.with(Facing::from_direction(forward.x, forward.z));
        }
        match self {
            BlockId::LANTERN | BlockId::STALAGMITE if normal == glam::IVec3::NEG_Y => {
                self.with(Hanging(true))
            }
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

    /// Полный блок, в который превращаются два полублока одного вида.
    pub fn slab_full(self) -> Option<BlockId> {
        if let Some(forms) = BUILDING_FORMS.iter().find(|forms| forms.slab == self) {
            return Some(forms.full);
        }
        Some(match self {
            BlockId::GRASS_SLAB => BlockId::GRASS,
            BlockId::DIRT_SLAB => BlockId::DIRT,
            BlockId::SAND_SLAB => BlockId::SAND,
            BlockId::GRAVEL_SLAB => BlockId::GRAVEL,
            BlockId::SNOW_SLAB => BlockId::SNOW,
            _ => return None,
        })
    }

    /// Формы строительного материала, к которому относится блок (целый, полублок, брус или
    /// ступеньки любой стороны); `None` — не строительный материал.
    pub fn building_forms(self) -> Option<&'static BuildingForms> {
        let base = self.base();
        BUILDING_FORMS
            .iter()
            .find(|forms| [forms.full, forms.slab, forms.post, forms.stairs].contains(&base))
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
    /// Ступеньки: нижняя половина клетки и верхняя ступень у стороны `facing` (куда смотрел
    /// игрок, ставя их, — по ним поднимаются вперёд).
    Stairs { facing: Facing },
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

/// Ключи блоков по ID: имя константы, у состояния семейства без своей константы — ключ
/// основы и значения свойств (`door[facing=2,open=1,upper=0]`).
fn block_keys() -> &'static Keys {
    static KEYS: OnceLock<Keys> = OnceLock::new();
    KEYS.get_or_init(|| {
        let mut named: HashMap<BlockId, String> = BLOCK_NAMES
            .iter()
            .map(|&(block, name)| (block, constant_key(name)))
            .collect();
        // Формы строительных материалов без констант: ключ целого блока с формой
        // (`granite_slab`, `granite_post`, `granite_stairs`).
        for forms in &BUILDING_FORMS {
            let full = named[&forms.full].clone();
            for (block, form) in [(forms.slab, "slab"), (forms.post, "post"), (forms.stairs, "stairs")] {
                named.entry(block).or_insert_with(|| format!("{full}_{form}"));
            }
        }
        let key = |block: BlockId| -> String {
            if let Some(name) = named.get(&block) {
                return name.clone();
            }
            let family = block
                .family()
                .unwrap_or_else(|| panic!("у блока {} нет ни константы, ни семейства", block.0));
            let index = family
                .index_of(block)
                .expect("состояние входит в своё семейство");
            let props: Vec<String> = family
                .props
                .iter()
                .map(|&(prop, _)| {
                    let value = family.digit(index, prop).unwrap_or_default();
                    format!("{}={value}", format!("{prop:?}").to_ascii_lowercase())
                })
                .collect();
            let base = named
                .get(&family.base)
                .unwrap_or_else(|| panic!("у основы семейства {} нет константы", family.base.0));
            format!("{base}[{}]", props.join(","))
        };
        Keys::new(BlockId::all().map(key).collect())
    })
}

/// Свойство состояния: чем различаются варианты одного блока (семейства).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prop {
    Facing,
    Open,
    Upper,
    Head,
    Stage,
    Layers,
    Lit,
    Wet,
    Hanging,
    Level,
    Falling,
    Persistent,
}

/// Значение свойства состояния — типизированный доступ через `BlockId::get` и `BlockId::with`.
pub trait State: Copy {
    const PROP: Prop;
    fn from_value(value: u8) -> Self;
    fn value(self) -> u8;
}

impl State for Facing {
    const PROP: Prop = Prop::Facing;

    fn from_value(value: u8) -> Self {
        [Facing::North, Facing::South, Facing::West, Facing::East][usize::from(value & 3)]
    }

    fn value(self) -> u8 {
        self as u8
    }
}

/// Свойства-флаги: значение 0 — нет, 1 — да.
macro_rules! flag_states {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct $name(pub bool);

        impl State for $name {
            const PROP: Prop = Prop::$name;

            fn from_value(value: u8) -> Self {
                Self(value != 0)
            }

            fn value(self) -> u8 {
                u8::from(self.0)
            }
        }
    )*};
}

flag_states!(
    /// Открыт (дверь, люк).
    Open,
    /// Верхняя половина двери.
    Upper,
    /// Изголовье кровати.
    Head,
    /// Горит (печь, костёр).
    Lit,
    /// Влажная (пашня).
    Wet,
    /// Подвешен под потолком (фонарь).
    Hanging,
    /// Жидкость стекает вниз: столб во всю высоту клетки.
    Falling,
    /// Листва поставлена игроком — не опадает без древесины рядом.
    Persistent,
);

/// Уровень жидкости: 0 — источник, дальше — на сколько клеток течение ушло от него.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Level(pub u8);

impl State for Level {
    const PROP: Prop = Prop::Level;

    fn from_value(value: u8) -> Self {
        Self(value)
    }

    fn value(self) -> u8 {
        self.0
    }
}

/// Стадия роста, от 0 (пшеница).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stage(pub u8);

impl State for Stage {
    const PROP: Prop = Prop::Stage;

    fn from_value(value: u8) -> Self {
        Self(value)
    }

    fn value(self) -> u8 {
        self.0
    }
}

/// Высота слоя в восьмых, от 1 (снег).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layers(pub u8);

impl State for Layers {
    const PROP: Prop = Prop::Layers;

    fn from_value(value: u8) -> Self {
        Self(value + 1)
    }

    /// Ноль слоёв — вне диапазона: `with` оставит блок как есть.
    fn value(self) -> u8 {
        self.0.wrapping_sub(1)
    }
}

/// Семейство — варианты одного блока, различающиеся свойствами состояния (стороны, открыт,
/// стадия роста). ID вариантов перечислены в `states` и могут идти не подряд — сохранённые
/// ID не меняются. Индекс в `states` — число в смешанной системе счисления по `props`:
/// первое свойство — младший разряд.
pub struct BlockFamily {
    /// Блок, которым ставится семейство: его предмет и добыча `Loot::Itself`.
    pub base: BlockId,
    /// Свойства и число их значений.
    pub props: &'static [(Prop, u8)],
    pub states: &'static [BlockId],
}

impl BlockFamily {
    fn index_of(&self, block: BlockId) -> Option<usize> {
        self.states.iter().position(|&state| state == block)
    }

    /// Разряд свойства в индексе: (вес разряда, число значений).
    fn place(&self, prop: Prop) -> Option<(usize, usize)> {
        let mut stride = 1;
        for &(own, count) in self.props {
            if own == prop {
                return Some((stride, usize::from(count)));
            }
            stride *= usize::from(count);
        }
        None
    }

    fn digit(&self, index: usize, prop: Prop) -> Option<u8> {
        let (stride, count) = self.place(prop)?;
        Some((index / stride % count) as u8)
    }

    fn replace(&self, index: usize, prop: Prop, value: u8) -> Option<BlockId> {
        let (stride, count) = self.place(prop)?;
        let value = usize::from(value);
        (value < count)
            .then(|| {
                self.states
                    .get(index - index / stride % count * stride + value * stride)
            })
            .flatten()
            .copied()
    }
}

/// `N` ID подряд с `first` — состояния семейства, добавленного в таблицу одним куском.
const fn consecutive<const N: usize>(first: u16) -> [BlockId; N] {
    let mut ids = [BlockId(0); N];
    let mut index = 0;
    while index < N {
        ids[index] = BlockId(first + index as u16);
        index += 1;
    }
    ids
}

/// Кровать: изножье на север — старый `BED` (34), остальные семь половин добавлены позже (84–90).
const BED_STATES: [BlockId; 8] = {
    let mut states = consecutive::<8>(83);
    states[0] = BlockId::BED;
    states
};
const BED_FAMILY: BlockFamily = BlockFamily {
    base: BlockId::BED,
    props: &[(Prop::Facing, 4), (Prop::Head, 2)],
    states: &BED_STATES,
};
const LADDER_STATES: [BlockId; 4] = consecutive(102);
const LADDER_FAMILY: BlockFamily = BlockFamily {
    base: BlockId::LADDER,
    props: &[(Prop::Facing, 4)],
    states: &LADDER_STATES,
};
const VINE_STATES: [BlockId; 4] = consecutive(203);
const VINE_FAMILY: BlockFamily = BlockFamily {
    base: BlockId::VINE,
    props: &[(Prop::Facing, 4)],
    states: &VINE_STATES,
};
const DOOR_STATES: [BlockId; 16] = consecutive(106);
const DOOR_FAMILY: BlockFamily = BlockFamily {
    base: BlockId::DOOR,
    props: &[(Prop::Facing, 4), (Prop::Open, 2), (Prop::Upper, 2)],
    states: &DOOR_STATES,
};
const TRAPDOOR_STATES: [BlockId; 8] = consecutive(140);
const TRAPDOOR_FAMILY: BlockFamily = BlockFamily {
    base: BlockId::TRAPDOOR,
    props: &[(Prop::Facing, 4), (Prop::Open, 2)],
    states: &TRAPDOOR_STATES,
};
const WHEAT_STATES: [BlockId; WHEAT_STAGES as usize] = consecutive(93);
const WHEAT_FAMILY: BlockFamily = BlockFamily {
    base: BlockId::WHEAT_SEEDLING,
    props: &[(Prop::Stage, WHEAT_STAGES)],
    states: &WHEAT_STATES,
};
const SNOW_LAYER_STATES: [BlockId; BlockId::SNOW_LAYERS as usize] = consecutive(130);
const SNOW_LAYER_FAMILY: BlockFamily = BlockFamily {
    base: BlockId::SNOW_LAYER,
    props: &[(Prop::Layers, BlockId::SNOW_LAYERS)],
    states: &SNOW_LAYER_STATES,
};
const FURNACE_FAMILY: BlockFamily = BlockFamily {
    base: BlockId::FURNACE,
    props: &[(Prop::Lit, 2)],
    states: &[BlockId::FURNACE, BlockId::FURNACE_LIT],
};
const CAMPFIRE_FAMILY: BlockFamily = BlockFamily {
    base: BlockId::CAMPFIRE,
    props: &[(Prop::Lit, 2)],
    states: &[BlockId::CAMPFIRE_OFF, BlockId::CAMPFIRE],
};
const LANTERN_FAMILY: BlockFamily = BlockFamily {
    base: BlockId::LANTERN,
    props: &[(Prop::Hanging, 2)],
    states: &[BlockId::LANTERN, BlockId::LANTERN_HANGING],
};
const DRIPSTONE_FAMILY: BlockFamily = BlockFamily {
    base: BlockId::STALAGMITE,
    props: &[(Prop::Hanging, 2)],
    states: &[BlockId::STALAGMITE, BlockId::STALACTITE],
};
/// Уровней в семействе жидкости — у всех одинаково; лава доходит только до `LiquidDef::reach`.
pub const LIQUID_LEVELS: u8 = 8;

/// Жидкость: источник (старый ID) и 15 состояний течения, добавленных подряд с `first`.
const fn liquid_states(source: BlockId, first: u16) -> [BlockId; 16] {
    let mut states = consecutive::<16>(first - 1);
    states[0] = source;
    states
}
const WATER_STATES: [BlockId; 16] = liquid_states(BlockId::WATER, 150);
const WATER_FAMILY: BlockFamily = BlockFamily {
    base: BlockId::WATER,
    props: &[(Prop::Level, LIQUID_LEVELS), (Prop::Falling, 2)],
    states: &WATER_STATES,
};
const LAVA_STATES: [BlockId; 16] = liquid_states(BlockId::LAVA, 165);
const LAVA_FAMILY: BlockFamily = BlockFamily {
    base: BlockId::LAVA,
    props: &[(Prop::Level, LIQUID_LEVELS), (Prop::Falling, 2)],
    states: &LAVA_STATES,
};

/// Поведение жидкости — одна логика растекания на воду и лаву, различаются параметры
/// (`simulation::liquids`).
#[derive(Debug, PartialEq, Eq)]
pub struct LiquidDef {
    /// Источник — основа семейства.
    pub source: BlockId,
    /// На сколько клеток течение уходит от источника по ровному.
    pub reach: u8,
    /// Тиков сервера между шагами растекания.
    pub tick_delay: u8,
    /// На сколько клеток по ровному течение ищет обрыв: если яма есть, растекается только
    /// к ближайшей (как в Minecraft).
    pub slope_find: u8,
    /// Два источника по бокам над опорой рождают третий (вода).
    pub infinite: bool,
}

impl LiquidDef {
    /// Высота поверхности в 1/16 блока: источник и стекающая — во всю клетку, течение тем
    /// ниже, чем дальше от источника (14/16 … 2/16 у воды).
    pub fn height(&self, block: BlockId) -> u8 {
        // Источник — частый случай (моря): без поиска по семейству.
        if block == self.source {
            return 16;
        }
        match (block.get::<Level>(), block.get::<Falling>()) {
            (Some(Level(level)), Some(Falling(false))) if level > 0 => {
                let reach = u16::from(self.reach);
                let level = u16::from(level.min(self.reach));
                (14 * (reach + 1 - level) / reach) as u8
            }
            _ => 16,
        }
    }
}

pub const WATER_LIQUID: LiquidDef = LiquidDef {
    source: BlockId::WATER,
    reach: 7,
    tick_delay: 5,
    slope_find: 4,
    infinite: true,
};

/// Лава течёт втрое короче и в шесть раз медленнее воды, не размножается.
pub const LAVA_LIQUID: LiquidDef = LiquidDef {
    source: BlockId::LAVA,
    reach: 3,
    tick_delay: 30,
    slope_find: 2,
    infinite: false,
};

/// Строительный материал и его формы: полублок, брус и ступеньки (четыре стороны подряд —
/// семейство по `Facing`, основа смотрит на север). Строки форм строит `with_building_forms`
/// из строки целого блока: те же текстуры, звук и инструмент.
pub struct BuildingForms {
    pub full: BlockId,
    pub slab: BlockId,
    pub post: BlockId,
    pub stairs: BlockId,
    /// Названия полублока, бруса и ступенек.
    pub names: [&'static str; 3],
    family: &'static BlockFamily,
}

/// Первый ID форм строительных материалов (= число строк `BASE_BLOCKS`): новые полублоки,
/// затем брусья, затем ступеньки.
pub const FIRST_FORM: u16 = 222;
/// Полублоков, добавленных вместе с формами (у камня, булыжника, досок, песчаника и
/// кирпича они были раньше).
pub const NEW_SLABS: usize = 7;
pub const BUILDING_MATERIALS: usize = 12;
const FIRST_POST: u16 = FIRST_FORM + NEW_SLABS as u16;
const FIRST_STAIRS: u16 = FIRST_POST + BUILDING_MATERIALS as u16;
const BLOCK_COUNT: usize = FIRST_STAIRS as usize + 4 * BUILDING_MATERIALS;
/// Полутолщина строительного бруса в 1/16: брус 8/16, как тонкий ствол.
const BUILDING_POST_RADIUS: u8 = 4;

macro_rules! building_forms {
    ($($index:literal: $full:ident, $slab:expr, $names:expr;)*) => {
        /// Строительные материалы и их формы. ID форм идут после `BASE_BLOCKS` и могут
        /// сдвигаться: на диск идут ключи (`block_keys`).
        pub const BUILDING_FORMS: [BuildingForms; BUILDING_MATERIALS] = [$(BuildingForms {
            full: BlockId::$full,
            slab: $slab,
            post: BlockId(FIRST_POST + $index),
            stairs: BlockId(FIRST_STAIRS + 4 * $index),
            names: $names,
            family: &BlockFamily {
                base: BlockId(FIRST_STAIRS + 4 * $index),
                props: &[(Prop::Facing, 4)],
                states: &[
                    BlockId(FIRST_STAIRS + 4 * $index),
                    BlockId(FIRST_STAIRS + 4 * $index + 1),
                    BlockId(FIRST_STAIRS + 4 * $index + 2),
                    BlockId(FIRST_STAIRS + 4 * $index + 3),
                ],
            },
        }),*];
    };
}

building_forms! {
    0: STONE, BlockId::STONE_SLAB,
        ["Полублок камня", "Брус из камня", "Ступеньки из камня"];
    1: COBBLESTONE, BlockId::COBBLESTONE_SLAB,
        ["Полублок булыжника", "Брус из булыжника", "Ступеньки из булыжника"];
    2: MOSSY_COBBLESTONE, BlockId(FIRST_FORM),
        ["Полублок замшелого булыжника", "Брус из замшелого булыжника",
         "Ступеньки из замшелого булыжника"];
    3: PLANKS, BlockId::PLANKS_SLAB,
        ["Полублок досок", "Брус из досок", "Ступеньки из досок"];
    4: SANDSTONE, BlockId::SANDSTONE_SLAB,
        ["Полублок песчаника", "Брус из песчаника", "Ступеньки из песчаника"];
    5: GRANITE, BlockId(FIRST_FORM + 1),
        ["Полублок гранита", "Брус из гранита", "Ступеньки из гранита"];
    6: DIORITE, BlockId(FIRST_FORM + 2),
        ["Полублок диорита", "Брус из диорита", "Ступеньки из диорита"];
    7: ANDESITE, BlockId(FIRST_FORM + 3),
        ["Полублок андезита", "Брус из андезита", "Ступеньки из андезита"];
    8: DEEPSLATE, BlockId(FIRST_FORM + 4),
        ["Полублок глубинного сланца", "Брус из глубинного сланца",
         "Ступеньки из глубинного сланца"];
    9: BASALT, BlockId(FIRST_FORM + 5),
        ["Полублок базальта", "Брус из базальта", "Ступеньки из базальта"];
    10: TERRACOTTA, BlockId(FIRST_FORM + 6),
        ["Полублок терракоты", "Брус из терракоты", "Ступеньки из терракоты"];
    11: BRICKS, BlockId::BRICK_SLAB,
        ["Полублок кирпича", "Брус из кирпича", "Ступеньки из кирпича"];
}

/// Все блоки: `BASE_BLOCKS` и за ними формы строительных материалов. Пропущенный или
/// занятый дважды ID — ошибка компиляции.
const fn with_building_forms() -> [BlockDef; BLOCK_COUNT] {
    const fn place(
        all: &mut [BlockDef; BLOCK_COUNT],
        filled: &mut [bool; BLOCK_COUNT],
        id: BlockId,
        def: BlockDef,
    ) {
        let index = id.0 as usize;
        assert!(!filled[index], "ID формы строительного материала занят дважды");
        all[index] = def;
        filled[index] = true;
    }

    let base = BASE_BLOCKS;
    let mut all = [BlockDef::base(""); BLOCK_COUNT];
    let mut filled = [false; BLOCK_COUNT];
    let mut index = 0;
    while index < base.len() {
        all[index] = base[index];
        filled[index] = true;
        index += 1;
    }
    let mut row = 0;
    while row < BUILDING_MATERIALS {
        let forms = &BUILDING_FORMS[row];
        let full = base[forms.full.0 as usize];
        if forms.slab.0 >= FIRST_FORM {
            place(&mut all, &mut filled, forms.slab, full.form(forms.names[0], BlockShape::Slab));
        }
        let post = BlockShape::Post {
            radius: BUILDING_POST_RADIUS,
        };
        place(&mut all, &mut filled, forms.post, full.form(forms.names[1], post));
        let facings = [Facing::North, Facing::South, Facing::West, Facing::East];
        let mut side = 0;
        while side < facings.len() {
            let stairs = BlockShape::Stairs {
                facing: facings[side],
            };
            let def = full.form(forms.names[2], stairs).family(forms.family);
            place(&mut all, &mut filled, BlockId(forms.stairs.0 + side as u16), def);
            side += 1;
        }
        row += 1;
    }
    let mut index = 0;
    while index < BLOCK_COUNT {
        assert!(filled[index], "ID формы строительного материала пропущен");
        index += 1;
    }
    all
}

/// Листва: сгенерированная (старый ID) и поставленная игроком (`Persistent`, добавлена позже).
macro_rules! leaves_families {
    ($($family:ident: $natural:ident = $placed:literal),* $(,)?) => {$(
        const $family: BlockFamily = BlockFamily {
            base: BlockId::$natural,
            props: &[(Prop::Persistent, 2)],
            states: &[BlockId::$natural, BlockId($placed)],
        };
    )*};
}

leaves_families!(
    OAK_LEAVES_FAMILY: OAK_LEAVES = 181,
    BIRCH_LEAVES_FAMILY: BIRCH_LEAVES = 182,
    SPRUCE_LEAVES_FAMILY: SPRUCE_LEAVES = 183,
    ACACIA_LEAVES_FAMILY: ACACIA_LEAVES = 184,
    DARK_OAK_LEAVES_FAMILY: DARK_OAK_LEAVES = 185,
    JUNGLE_LEAVES_FAMILY: JUNGLE_LEAVES = 186,
    PALM_LEAVES_FAMILY: PALM_LEAVES = 187,
    RED_LEAVES_FAMILY: RED_LEAVES = 199,
    ORANGE_LEAVES_FAMILY: ORANGE_LEAVES = 200,
    YELLOW_LEAVES_FAMILY: YELLOW_LEAVES = 201,
);

const BERRY_BUSH_FAMILY: BlockFamily = BlockFamily {
    base: BlockId::BERRY_BUSH,
    props: &[(Prop::Stage, 2)],
    states: &[BlockId::BERRY_BUSH, BlockId::BERRY_BUSH_RIPE],
};

const FARMLAND_FAMILY: BlockFamily = BlockFamily {
    base: BlockId::FARMLAND,
    props: &[(Prop::Wet, 2)],
    states: &[BlockId::FARMLAND, BlockId::FARMLAND_WET],
};

/// Материал блока: каким звуком он отвечает на шаги, удары, установку и поломку.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Material {
    Stone,
    Earth,
    /// Земля с травой сверху: шаги шуршат, а ломается как земля.
    Grass,
    Sand,
    Snow,
    Wood,
    Plant,
    /// Стекло и лёд.
    Glass,
    Wool,
}

/// Как добывается блок.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mining {
    /// Секунд на добычу голыми руками без штрафа (как «прочность» в Minecraft); 0 — сразу.
    pub hardness: f32,
    /// Инструмент, который ускоряет добычу.
    pub tool: Option<ToolKind>,
    /// Без инструмента этого класса и не хуже этого материала блок ничего не роняет
    /// и добывается дольше.
    pub required: Option<ToolTier>,
}

impl Mining {
    /// Полублок добывается вдвое быстрее полного блока.
    const fn half(self) -> Self {
        Self {
            hardness: self.hardness * 0.5,
            ..self
        }
    }
}

/// Добыча киркой не хуже `tier`.
const fn pickaxe(hardness: f32, tier: ToolTier) -> Mining {
    Mining {
        hardness,
        tool: Some(ToolKind::Pickaxe),
        required: Some(tier),
    }
}

/// Кирка ускоряет, но не обязательна (лёд).
const fn pickaxe_optional(hardness: f32) -> Mining {
    Mining {
        hardness,
        tool: Some(ToolKind::Pickaxe),
        required: None,
    }
}

const fn axe(hardness: f32) -> Mining {
    Mining {
        hardness,
        tool: Some(ToolKind::Axe),
        required: None,
    }
}

const fn shovel(hardness: f32) -> Mining {
    Mining {
        hardness,
        tool: Some(ToolKind::Shovel),
        required: None,
    }
}

/// Инструмент не нужен и не помогает.
const fn by_hand(hardness: f32) -> Mining {
    Mining {
        hardness,
        tool: None,
        required: None,
    }
}

/// Ломается сразу (трава, цветы, факел).
const INSTANT: Mining = by_hand(0.0);

// Добыча материалов, у которых есть полублоки, — одна на полный блок и полублок.
const MINE_DIRT: Mining = shovel(0.5);
const MINE_GRASS: Mining = shovel(0.6);
const MINE_SAND: Mining = shovel(0.5);
const MINE_GRAVEL: Mining = shovel(0.6);
const MINE_SNOW: Mining = shovel(0.2);
const MINE_STONE: Mining = pickaxe(1.5, ToolTier::Wood);
const MINE_COBBLESTONE: Mining = pickaxe(2.0, ToolTier::Wood);
const MINE_SANDSTONE: Mining = pickaxe(0.8, ToolTier::Wood);
const MINE_WOOD: Mining = axe(2.0);
const MINE_BRANCH: Mining = axe(0.8);
const MINE_TERRACOTTA: Mining = pickaxe(1.25, ToolTier::Wood);
const MINE_LEAVES: Mining = by_hand(0.2);
const MINE_BRICK: Mining = pickaxe(2.0, ToolTier::Wood);

/// Что выпадает из сломанного блока (в выживании и подходящим инструментом).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loot {
    /// Предмет этого блока (у вариантов — их `BlockId::base`).
    Itself,
    Nothing,
    /// От `min` до `max` предметов.
    Item { item: ItemId, min: u8, max: u8 },
    /// Один предмет с шансом 1 из `one_in`, иначе ничего.
    Rare { item: ItemId, one_in: u8 },
}

impl Loot {
    const fn item(item: ItemId) -> Self {
        Self::items(item, 1, 1)
    }

    const fn items(item: ItemId, min: u8, max: u8) -> Self {
        Self::Item { item, min, max }
    }
}

/// Урон касанием (лава, огонь костра, кактус): `damage` раз в `interval` секунд, первый — сразу.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    pub damage: f32,
    pub interval: f32,
    /// Огонь: животное, погибшее от него, роняет жареное мясо.
    pub fire: bool,
}

impl Contact {
    /// Урон в секунду — из нескольких касаний действует самое сильное.
    pub fn rate(self) -> f32 {
        self.damage / self.interval
    }
}

/// Описание типа блока.
#[derive(Clone, Copy)]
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
    /// Звук; `None` — беззвучен (воздух, жидкости).
    pub material: Option<Material>,
    /// Как добывается; `None` — не ломается (воздух, жидкости, бедрок вне творческого).
    pub mining: Option<Mining>,
    /// Что выпадает: до двух независимых выпадений.
    pub loot: [Loot; 2],
    /// Установка блока вытесняет этот (воздух, трава, жидкости, тонкий снег).
    pub replaceable: bool,
    /// Урон тому, кто его касается.
    pub contact: Option<Contact>,
    /// Семейство вариантов (`BlockId::get`, `with`, `base`).
    pub family: Option<&'static BlockFamily>,
    /// Сыпучий: без опоры снизу падает (`simulation::falling`).
    pub falls: bool,
    /// Жидкость: растекается (`simulation::liquids`), в ней плавают.
    pub liquid: Option<&'static LiquidDef>,
    /// Сцепление с ногами стоящего на блоке: множитель ускорения (лёд — скользкий).
    pub friction: f32,
    /// Множитель скорости ходьбы по блоку (ил вязнет).
    pub walk_speed: f32,
    /// Покров, который разрастается и гибнет (трава, `simulation::random_ticks`).
    pub spread: Option<Spread>,
}

/// Покров (трава): при свете разрастается на соседнюю основу, под непрозрачным блоком или
/// водой гибнет.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spread {
    /// На что разрастается.
    pub onto: BlockId,
    /// Во что превращается, погибнув.
    pub decays_to: BlockId,
}

impl BlockDef {
    /// Пустой куб: все свойства — по умолчанию, шаблоны ниже меняют нужные.
    const fn base(name: &'static str) -> Self {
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
            material: None,
            mining: None,
            loot: [Loot::Itself, Loot::Nothing],
            replaceable: false,
            contact: None,
            family: None,
            falls: false,
            liquid: None,
            friction: 1.0,
            walk_speed: 1.0,
            spread: None,
        }
    }

    const fn invisible(name: &'static str) -> Self {
        Self::base(name)
    }

    /// Одна текстура на всех сторонах.
    const fn uniform(name: &'static str, texture: TextureId) -> Self {
        Self::column(name, texture, texture, texture)
    }

    /// Разные текстуры для верха, боков и низа.
    const fn column(
        name: &'static str,
        top: TextureId,
        side: TextureId,
        bottom: TextureId,
    ) -> Self {
        let mut def = Self::base(name);
        def.opaque = true;
        def.solid = true;
        def.targetable = true;
        def.light_filter = 15;
        def.textures = Some([side, side, top, bottom, side, side]);
        def
    }

    // Свойства поверх шаблона: `BlockDef::uniform(..).sound(..).mined(..)`.

    const fn sound(mut self, material: Material) -> Self {
        self.material = Some(material);
        self
    }

    const fn mined(mut self, mining: Mining) -> Self {
        self.mining = Some(mining);
        self
    }

    /// Звук и добыча вместе — так задано большинство блоков.
    const fn of(self, material: Material, mining: Mining) -> Self {
        self.sound(material).mined(mining)
    }

    const fn drops(mut self, loot: Loot) -> Self {
        self.loot = [loot, Loot::Nothing];
        self
    }

    const fn drops_two(mut self, first: Loot, second: Loot) -> Self {
        self.loot = [first, second];
        self
    }

    const fn replaceable(mut self) -> Self {
        self.replaceable = true;
        self
    }

    const fn contact(mut self, damage: f32, interval: f32, fire: bool) -> Self {
        self.contact = Some(Contact {
            damage,
            interval,
            fire,
        });
        self
    }

    /// Поверхность под ногами: сцепление и множитель скорости ходьбы.
    const fn surface(mut self, friction: f32, walk_speed: f32) -> Self {
        self.friction = friction;
        self.walk_speed = walk_speed;
        self
    }

    /// Трава: разрастается на землю, гибнет в землю.
    const fn spreads_on_dirt(mut self) -> Self {
        self.spread = Some(Spread {
            onto: BlockId::DIRT,
            decays_to: BlockId::DIRT,
        });
        self
    }

    const fn falls(mut self) -> Self {
        self.falls = true;
        self
    }

    const fn family(mut self, family: &'static BlockFamily) -> Self {
        self.family = Some(family);
        self
    }

    /// Полублок: нижняя половина блока. Свет проходит (верхняя половина клетки пуста),
    /// соседей закрывает только снизу. Добыча — как у полного блока `mining`, вдвое быстрее.
    const fn slab(
        name: &'static str,
        [top, side, bottom]: [TextureId; 3],
        material: Material,
        mining: Mining,
    ) -> Self {
        let mut def = Self::column(name, top, side, bottom).of(material, mining.half());
        def.shape = BlockShape::Slab;
        def.opaque = false;
        def.light_filter = 0;
        def
    }

    /// Форма строительного материала из его целого блока: свет проходит, роняет себя;
    /// полублок и брус добываются вдвое быстрее целого блока, ступеньки — как он.
    const fn form(mut self, name: &'static str, shape: BlockShape) -> Self {
        self.name = name;
        self.shape = shape;
        self.opaque = false;
        self.light_filter = 0;
        self.loot = [Loot::Itself, Loot::Nothing];
        self.family = None;
        if let (Some(mining), false) = (self.mining, matches!(shape, BlockShape::Stairs { .. })) {
            self.mining = Some(mining.half());
        }
        self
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
        let mut def = Self::column("Кровать", top, side, TextureId::Planks)
            .of(Material::Wood, by_hand(0.2))
            .family(&BED_FAMILY);
        def.shape = BlockShape::Bed { head, facing };
        def.opaque = false;
        def.light_filter = 0;
        def.textures = Some(textures);
        def
    }

    /// Деревянный забор: свет проходит, соседей не закрывает.
    const fn fence() -> Self {
        let mut def = Self::uniform("Забор", TextureId::Planks).of(Material::Wood, axe(2.0));
        def.shape = BlockShape::Fence;
        def.opaque = false;
        def.light_filter = 0;
        def
    }

    /// Лестница: сквозь неё проходят (и по ней лезут), прицел ловит.
    const fn ladder(facing: Facing) -> Self {
        let mut def = Self::uniform("Лестница", TextureId::Ladder)
            .of(Material::Wood, axe(0.4))
            .family(&LADDER_FAMILY);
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
        let mut def = Self::uniform("Дверь", TextureId::Planks)
            .of(Material::Wood, axe(3.0))
            .family(&DOOR_FAMILY);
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

    /// Тонкий ствол сгенерированного дерева: добывается как бревно и роняет бревно `log`.
    const fn trunk(name: &'static str, side: TextureId, log: ItemId) -> Self {
        Self::post(name, side, TRUNK_RADIUS).drops(Loot::item(log))
    }

    /// Ветвь: тоньше и мягче ствола, роняет две палки.
    const fn branch(name: &'static str, side: TextureId) -> Self {
        Self::post(name, side, BRANCH_RADIUS)
            .mined(MINE_BRANCH)
            .drops(Loot::items(ItemId::STICK, 2, 2))
    }

    /// Бревно: древесина с кольцами на торцах — к нему тянутся ветви.
    const fn log(name: &'static str, side: TextureId) -> Self {
        let mut def = Self::column(name, TextureId::LogTop, side, TextureId::LogTop)
            .of(Material::Wood, MINE_WOOD);
        def.wood = true;
        def
    }

    /// Листва: твёрдая, но с просветами в текстуре — соседей не закрывает (грани между
    /// листьями одного вида всё равно отсекаются) и пропускает ослабленный небесный свет.
    /// Сама не выпадает.
    const fn foliage(name: &'static str, texture: TextureId) -> Self {
        let mut def = Self::uniform(name, texture)
            .of(Material::Plant, MINE_LEAVES)
            .drops(Loot::Nothing);
        def.opaque = false;
        def.light_filter = 1;
        def.waves = true;
        def
    }

    /// Листва дуба: изредка роняет яблоко.
    const fn oak_leaves() -> Self {
        Self::foliage("Листва дуба", TextureId::Leaves)
            .drops(Loot::Rare {
                item: ItemId::APPLE,
                one_in: 20,
            })
            .family(&OAK_LEAVES_FAMILY)
    }

    /// Черничный куст: как листва (твёрдый, с просветами, качается), роняет сам себя;
    /// спелый — ещё и ягоды.
    const fn berry_bush(ripe: bool) -> Self {
        let (name, texture) = if ripe {
            ("Черничный куст с ягодами", TextureId::BerryBushRipe)
        } else {
            ("Черничный куст", TextureId::BerryBush)
        };
        let def = Self::foliage(name, texture).family(&BERRY_BUSH_FAMILY);
        if ripe {
            def.drops_two(Loot::Itself, Loot::items(ItemId::BLUEBERRIES, 1, 2))
        } else {
            def.drops(Loot::Itself)
        }
    }

    /// Светящаяся метка: комочек на полу светит слабее факела, ломается сразу.
    const fn glow_mark() -> Self {
        let mut def = Self::ground_parts("Светящаяся метка", TextureId::GlowMark, &GLOW_MARK_PARTS)
            .sound(Material::Stone);
        def.light_emission = GLOW_MARK_LIGHT;
        def
    }

    /// Лиана на стене: пластина, как лестница (по ней лазят), сквозь неё проходят.
    const fn vine(facing: Facing) -> Self {
        let mut def = Self::uniform("Лиана", TextureId::Vine)
            .of(Material::Plant, by_hand(0.2))
            .family(&VINE_FAMILY);
        def.shape = BlockShape::Ladder { facing };
        def.opaque = false;
        def.solid = false;
        def.light_filter = 0;
        def
    }

    /// Пещерная лиана: свисающий «крестик»; с ягодами — светится и роняет ягоды.
    const fn cave_vine(berries: bool) -> Self {
        let def = if berries {
            Self::plant("Пещерная лиана с ягодами", TextureId::CaveVineBerries)
                .drops(Loot::items(ItemId::GLOW_BERRIES, 1, 2))
        } else {
            Self::plant("Пещерная лиана", TextureId::CaveVine).drops(Loot::Nothing)
        };
        let mut def = def;
        def.waves = false;
        if berries {
            def.light_emission = CAVE_BERRY_LIGHT;
        }
        def
    }

    /// Натёчный шип: сталагмит на полу, сталактит под потолком — один предмет.
    const fn dripstone(hanging: bool) -> Self {
        let (name, texture) = if hanging {
            ("Сталактит", TextureId::Stalactite)
        } else {
            ("Сталагмит", TextureId::Stalagmite)
        };
        let mut def = Self::plant(name, texture)
            .of(Material::Stone, pickaxe_optional(0.8))
            .family(&DRIPSTONE_FAMILY);
        def.waves = false;
        def
    }

    /// Друза аметиста: кристаллы-«крестик», слабо светятся.
    const fn amethyst_cluster() -> Self {
        let mut def = Self::plant("Друза аметиста", TextureId::AmethystCluster)
            .of(Material::Glass, pickaxe_optional(1.0));
        def.waves = false;
        def.light_emission = AMETHYST_LIGHT;
        def
    }

    /// Лужа: слой воды 1/16 на земле — рисуется с водой, сквозь неё ходят, установка блока
    /// её вытесняет; не жидкость (не течёт).
    const fn puddle() -> Self {
        let mut def = Self::base("Лужа")
            .replaceable()
            .of(Material::Earth, INSTANT)
            .drops(Loot::Nothing);
        def.shape = BlockShape::Layer { height: 1 };
        def.layer = RenderLayer::Translucent;
        def.textures = Some([TextureId::Water; 6]);
        def
    }

    /// Растение-«крестик»: не мешает ходить и не задерживает свет, ломается сразу.
    const fn plant(name: &'static str, texture: TextureId) -> Self {
        let mut def = Self::base(name).of(Material::Plant, INSTANT);
        def.shape = BlockShape::Cross;
        def.targetable = true;
        def.textures = Some([texture; 6]);
        def.waves = true;
        def
    }

    /// Трава, которую вытесняет установка блока; семена — из каждой восьмой.
    const fn grass_plant(name: &'static str, texture: TextureId) -> Self {
        Self::plant(name, texture)
            .replaceable()
            .drops(Loot::Rare {
                item: ItemId::SEEDS,
                one_in: 8,
            })
    }

    /// Стадия пшеницы: растение-«крестик». Незрелая роняет семя, спелая — пшеницу и ещё
    /// 1–3 семени.
    const fn crop(texture: TextureId, ripe: bool) -> Self {
        let def = Self::plant("Пшеница", texture).family(&WHEAT_FAMILY);
        if ripe {
            def.drops_two(
                Loot::item(ItemId::WHEAT),
                Loot::items(ItemId::SEEDS, 1, 3),
            )
        } else {
            def.drops(Loot::item(ItemId::SEEDS))
        }
    }

    /// Лава: непрозрачная на вид, но сквозь неё можно провалиться; светится и обжигает.
    /// Течение — `level` клеток от источника, `falling` — стекает вниз.
    const fn lava(level: u8, falling: bool) -> Self {
        let mut def = Self::uniform("Лава", TextureId::Lava)
            .replaceable()
            .contact(4.0, 0.5, true)
            .family(&LAVA_FAMILY);
        def.solid = false;
        def.targetable = false;
        def.light_emission = 15;
        def.liquid = Some(&LAVA_LIQUID);
        // Течение ниже клетки — соседей не закрывает.
        def.opaque = level == 0 && !falling;
        def
    }

    /// Низкая трава: как растение, но рисуется пучками декора у игрока.
    const fn short_grass() -> Self {
        let mut def = Self::grass_plant("Низкая трава", TextureId::TallGrass);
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

    /// Костёр: твёрдые брёвна (на них можно встать), свет проходит; горящий светит и
    /// обжигает. Прогорает в 1–2 угля.
    const fn campfire(lit: bool) -> Self {
        let mut def = Self::base(if lit { "Костёр" } else { "Потухший костёр" })
            .of(Material::Wood, axe(2.0))
            .drops(Loot::items(ItemId::COAL, 1, 2))
            .family(&CAMPFIRE_FAMILY);
        def.shape = BlockShape::Campfire { lit };
        def.solid = true;
        def.targetable = true;
        def.textures = Some([
            TextureId::LogSide,
            TextureId::LogSide,
            TextureId::LogTop,
            TextureId::LogTop,
            TextureId::LogSide,
            TextureId::LogSide,
        ]);
        if lit {
            def.light_emission = 15;
            def.contact(1.0, 1.0, true)
        } else {
            def
        }
    }

    /// Слой снега высотой `height` шестнадцатых: твёрдый (игрок заходит на него, как на
    /// ступеньку), свет не задерживает. Роняет столько «Слоёв снега», сколько в нём восьмых.
    const fn snow_layer(height: u8) -> Self {
        let mut def = Self::uniform("Снег", TextureId::Snow)
            .of(Material::Snow, shovel(0.1))
            .drops(Loot::items(ItemId::SNOW_LAYER, height / 2, height / 2))
            .family(&SNOW_LAYER_FAMILY);
        def.shape = BlockShape::Layer { height };
        def.opaque = false;
        def.light_filter = 0;
        def
    }

    /// Фонарь: светит, держится за пол или потолок.
    const fn lantern(parts: &'static [Cuboid]) -> Self {
        let mut def = Self::plant("Фонарь", TextureId::Lantern)
            .of(Material::Stone, pickaxe(1.0, ToolTier::Wood))
            .family(&LANTERN_FAMILY);
        def.shape = BlockShape::Fixture(parts);
        def.waves = false;
        def.solid = true;
        def.light_emission = 15;
        def
    }

    const fn chain() -> Self {
        let mut def =
            Self::plant("Цепь", TextureId::Chain).of(Material::Stone, pickaxe(1.0, ToolTier::Wood));
        def.shape = BlockShape::Fixture(&CHAIN_PARTS);
        def.waves = false;
        def
    }

    /// Люк: твёрдая пластина, свет проходит.
    const fn trapdoor(facing: Facing, open: bool) -> Self {
        let mut def = Self::plant("Люк", TextureId::Trapdoor)
            .of(Material::Wood, axe(1.0))
            .family(&TRAPDOOR_FAMILY);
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

    /// Светящийся гриб: «крестик» с мягким голубым светом.
    const fn glow_mushroom() -> Self {
        let mut def = Self::mushroom("Светящийся гриб", TextureId::GlowMushroom);
        def.light_emission = 10;
        def
    }

    /// Факел: «крестик», который светится.
    const fn torch(name: &'static str) -> Self {
        let mut def = Self::plant(name, TextureId::Torch).sound(Material::Wood);
        def.light_emission = 14;
        def.waves = false;
        def
    }

    /// Горящая печь — та же печь с огнём в топке (`Lit`): светится, роняет обычную печь.
    const fn furnace_lit(name: &'static str) -> Self {
        let mut def = Self::column(
            name,
            TextureId::Cobblestone,
            TextureId::FurnaceFrontLit,
            TextureId::Cobblestone,
        )
        .of(Material::Stone, pickaxe(3.5, ToolTier::Wood))
        .family(&FURNACE_FAMILY);
        def.light_emission = 13;
        def
    }

    /// Стекло: прозрачные пиксели внутри рамки отбрасываются, как у листвы; свет проходит.
    /// Разбивается без добычи.
    const fn glass(name: &'static str) -> Self {
        let mut def = Self::uniform(name, TextureId::Glass)
            .of(Material::Glass, by_hand(0.3))
            .drops(Loot::Nothing);
        def.opaque = false;
        def.light_filter = 0;
        def
    }

    /// Лёд: твёрдый и полупрозрачный — рисуется вместе с водой, свет слегка гасит.
    const fn ice(name: &'static str) -> Self {
        let mut def = Self::uniform(name, TextureId::Ice)
            .of(Material::Glass, pickaxe_optional(0.5))
            .drops(Loot::Nothing)
            .surface(ICE_FRICTION, 1.0);
        def.opaque = false;
        def.light_filter = 1;
        def.layer = RenderLayer::Translucent;
        def
    }

    /// Вода: полупрозрачная, не закрывает соседей, не ловит прицел, вытесняется блоком.
    /// Течение — `level` клеток от источника, `falling` — стекает вниз.
    const fn water(_level: u8, _falling: bool) -> Self {
        let mut def = Self::base("Вода").replaceable().family(&WATER_FAMILY);
        def.light_filter = 1;
        def.layer = RenderLayer::Translucent;
        def.textures = Some([TextureId::Water; 6]);
        def.liquid = Some(&WATER_LIQUID);
        def
    }
}

/// Таблица блоков; индекс совпадает с `BlockId`.
/// Блоки, записанные строками; за ними — формы строительных материалов (`BUILDING_FORMS`).
/// Читается только при компиляции (`with_building_forms`), в памяти — одна таблица `BLOCKS`.
#[allow(clippy::large_const_arrays)]
const BASE_BLOCKS: [BlockDef; FIRST_FORM as usize] = [
    BlockDef::invisible("Воздух").replaceable(),
    BlockDef::uniform("Камень", TextureId::Stone)
        .of(Material::Stone, MINE_STONE)
        .drops(Loot::item(ItemId::COBBLESTONE)),
    BlockDef::uniform("Земля", TextureId::Dirt).of(Material::Earth, MINE_DIRT),
    BlockDef::column(
        "Трава",
        TextureId::GrassTop,
        TextureId::GrassSide,
        TextureId::Dirt,
    )
    .of(Material::Grass, MINE_GRASS)
    .drops(Loot::item(ItemId::DIRT))
    .spreads_on_dirt(),
    BlockDef::uniform("Песок", TextureId::Sand)
        .of(Material::Sand, MINE_SAND)
        .falls(),
    BlockDef::log("Бревно дуба", TextureId::LogSide),
    BlockDef::oak_leaves(),
    BlockDef::uniform("Гравий", TextureId::Gravel)
        .of(Material::Earth, MINE_GRAVEL)
        .falls()
        .surface(1.0, ROAD_SPEED),
    BlockDef::uniform("Снег", TextureId::Snow).of(Material::Snow, MINE_SNOW),
    BlockDef::water(0, false),
    BlockDef::uniform("Бедрок", TextureId::Bedrock)
        .sound(Material::Stone)
        .drops(Loot::Nothing),
    BlockDef::uniform("Угольная руда", TextureId::CoalOre)
        .of(Material::Stone, pickaxe(3.0, ToolTier::Wood))
        .drops(Loot::item(ItemId::COAL)),
    BlockDef::uniform("Железная руда", TextureId::IronOre)
        .of(Material::Stone, pickaxe(3.0, ToolTier::Stone)),
    BlockDef::uniform("Золотая руда", TextureId::GoldOre)
        .of(Material::Stone, pickaxe(3.0, ToolTier::Iron)),
    BlockDef::uniform("Алмазная руда", TextureId::DiamondOre)
        .of(Material::Stone, pickaxe(3.0, ToolTier::Iron))
        .drops(Loot::item(ItemId::DIAMOND)),
    BlockDef::column(
        "Песчаник",
        TextureId::SandstoneTop,
        TextureId::SandstoneSide,
        TextureId::SandstoneTop,
    )
    .of(Material::Stone, MINE_SANDSTONE),
    BlockDef::log("Бревно берёзы", TextureId::BirchLogSide),
    BlockDef::foliage("Листва берёзы", TextureId::BirchLeaves).family(&BIRCH_LEAVES_FAMILY),
    BlockDef::log("Бревно ели", TextureId::SpruceLogSide),
    BlockDef::foliage("Хвоя ели", TextureId::SpruceLeaves).family(&SPRUCE_LEAVES_FAMILY),
    BlockDef::column(
        "Кактус",
        TextureId::CactusTop,
        TextureId::CactusSide,
        TextureId::CactusTop,
    )
    .of(Material::Plant, by_hand(0.4))
    .contact(1.0, 0.5, false),
    BlockDef::grass_plant("Высокая трава", TextureId::TallGrass),
    BlockDef::plant("Одуванчик", TextureId::YellowFlower),
    BlockDef::plant("Мак", TextureId::RedFlower),
    BlockDef::lava(0, false),
    BlockDef::uniform("Булыжник", TextureId::Cobblestone)
        .of(Material::Stone, MINE_COBBLESTONE)
        .surface(1.0, ROAD_SPEED),
    BlockDef::uniform("Доски", TextureId::Planks).of(Material::Wood, MINE_WOOD),
    BlockDef::column(
        "Верстак",
        TextureId::CraftingTableTop,
        TextureId::CraftingTableSide,
        TextureId::Planks,
    )
    .of(Material::Wood, axe(2.5)),
    BlockDef::torch("Факел"),
    BlockDef::column(
        "Сундук",
        TextureId::ChestTop,
        TextureId::ChestSide,
        TextureId::ChestTop,
    )
    .of(Material::Wood, axe(2.5)),
    BlockDef::column(
        "Печь",
        TextureId::Cobblestone,
        TextureId::FurnaceFront,
        TextureId::Cobblestone,
    )
    .of(Material::Stone, pickaxe(3.5, ToolTier::Wood))
    .family(&FURNACE_FAMILY),
    BlockDef::furnace_lit("Горящая печь"),
    BlockDef::glass("Стекло"),
    BlockDef::uniform("Шерсть", TextureId::Wool).of(Material::Wool, by_hand(0.8)),
    BlockDef::bed(false, Facing::North),
    BlockDef::slab(
        "Полублок травы",
        [TextureId::GrassTop, TextureId::GrassSide, TextureId::Dirt],
        Material::Grass,
        MINE_GRASS,
    )
    .drops(Loot::item(ItemId::DIRT_SLAB)),
    BlockDef::slab(
        "Полублок земли",
        [TextureId::Dirt; 3],
        Material::Earth,
        MINE_DIRT,
    ),
    BlockDef::slab(
        "Полублок песка",
        [TextureId::Sand; 3],
        Material::Sand,
        MINE_SAND,
    ),
    BlockDef::slab(
        "Полублок гравия",
        [TextureId::Gravel; 3],
        Material::Earth,
        MINE_GRAVEL,
    )
    .surface(1.0, ROAD_SPEED),
    BlockDef::slab(
        "Полублок снега",
        [TextureId::Snow; 3],
        Material::Snow,
        MINE_SNOW,
    ),
    BlockDef::slab(
        "Полублок камня",
        [TextureId::Stone; 3],
        Material::Stone,
        MINE_STONE,
    )
    .drops(Loot::item(ItemId::COBBLESTONE_SLAB)),
    BlockDef::slab(
        "Полублок булыжника",
        [TextureId::Cobblestone; 3],
        Material::Stone,
        MINE_COBBLESTONE,
    )
    .surface(1.0, ROAD_SPEED),
    BlockDef::slab(
        "Полублок досок",
        [TextureId::Planks; 3],
        Material::Wood,
        MINE_WOOD,
    ),
    BlockDef::slab(
        "Полублок песчаника",
        [
            TextureId::SandstoneTop,
            TextureId::SandstoneSide,
            TextureId::SandstoneTop,
        ],
        Material::Stone,
        MINE_SANDSTONE,
    ),
    BlockDef::trunk("Ствол дуба", TextureId::LogSide, ItemId::OAK_LOG),
    BlockDef::trunk("Ствол берёзы", TextureId::BirchLogSide, ItemId::BIRCH_LOG),
    BlockDef::trunk("Ствол ели", TextureId::SpruceLogSide, ItemId::SPRUCE_LOG).drops_two(
        Loot::item(ItemId::SPRUCE_LOG),
        Loot::Rare { item: ItemId::RESIN, one_in: RESIN_ONE_IN },
    ),
    BlockDef::branch("Ветвь дуба", TextureId::LogSide),
    BlockDef::branch("Ветвь берёзы", TextureId::BirchLogSide),
    BlockDef::branch("Ветвь ели", TextureId::SpruceLogSide),
    BlockDef::uniform("Гранит", TextureId::Granite).of(Material::Stone, MINE_STONE),
    BlockDef::uniform("Диорит", TextureId::Diorite).of(Material::Stone, MINE_STONE),
    BlockDef::uniform("Андезит", TextureId::Andesite).of(Material::Stone, MINE_STONE),
    BlockDef::uniform("Глубинный сланец", TextureId::Deepslate)
        .of(Material::Stone, pickaxe(3.0, ToolTier::Wood)),
    BlockDef::uniform("Глина", TextureId::Clay)
        .of(Material::Earth, shovel(0.6))
        .drops(Loot::items(ItemId::CLAY_BALL, 4, 4)),
    BlockDef::uniform("Терракота", TextureId::Terracotta).of(Material::Stone, MINE_TERRACOTTA),
    BlockDef::uniform("Белая терракота", TextureId::WhiteTerracotta)
        .of(Material::Stone, MINE_TERRACOTTA),
    BlockDef::uniform("Оранжевая терракота", TextureId::OrangeTerracotta)
        .of(Material::Stone, MINE_TERRACOTTA),
    BlockDef::uniform("Жёлтая терракота", TextureId::YellowTerracotta)
        .of(Material::Stone, MINE_TERRACOTTA),
    BlockDef::uniform("Красная терракота", TextureId::RedTerracotta)
        .of(Material::Stone, MINE_TERRACOTTA),
    BlockDef::uniform("Коричневая терракота", TextureId::BrownTerracotta)
        .of(Material::Stone, MINE_TERRACOTTA),
    BlockDef::uniform("Красный песок", TextureId::RedSand)
        .of(Material::Sand, MINE_SAND)
        .falls(),
    BlockDef::column(
        "Базальт",
        TextureId::BasaltTop,
        TextureId::BasaltSide,
        TextureId::BasaltTop,
    )
    .of(Material::Stone, pickaxe(1.25, ToolTier::Wood)),
    BlockDef::ice("Лёд"),
    BlockDef::uniform("Плотный лёд", TextureId::PackedIce)
        .of(Material::Glass, pickaxe_optional(0.5))
        .surface(ICE_FRICTION, 1.0),
    BlockDef::column(
        "Подзол",
        TextureId::PodzolTop,
        TextureId::Dirt,
        TextureId::Dirt,
    )
    .of(Material::Grass, shovel(0.6))
    .drops(Loot::item(ItemId::DIRT)),
    BlockDef::uniform("Ил", TextureId::Mud)
        .of(Material::Earth, shovel(0.6))
        .surface(1.0, 0.6),
    BlockDef::column(
        "Сухая трава",
        TextureId::DryGrassTop,
        TextureId::DryGrassSide,
        TextureId::Dirt,
    )
    .of(Material::Grass, shovel(0.6))
    .drops(Loot::item(ItemId::DIRT))
    .spreads_on_dirt(),
    BlockDef::log("Бревно акации", TextureId::AcaciaLogSide),
    BlockDef::foliage("Листва акации", TextureId::AcaciaLeaves).family(&ACACIA_LEAVES_FAMILY),
    BlockDef::trunk("Ствол акации", TextureId::AcaciaLogSide, ItemId::ACACIA_LOG),
    BlockDef::branch("Ветвь акации", TextureId::AcaciaLogSide),
    BlockDef::log("Бревно тёмного дуба", TextureId::DarkOakLogSide),
    BlockDef::foliage("Листва тёмного дуба", TextureId::DarkOakLeaves)
        .family(&DARK_OAK_LEAVES_FAMILY),
    BlockDef::trunk(
        "Ствол тёмного дуба",
        TextureId::DarkOakLogSide,
        ItemId::DARK_OAK_LOG,
    ),
    BlockDef::branch("Ветвь тёмного дуба", TextureId::DarkOakLogSide),
    BlockDef::log("Бревно тропического дерева", TextureId::JungleLogSide),
    BlockDef::foliage("Листва тропического дерева", TextureId::JungleLeaves)
        .family(&JUNGLE_LEAVES_FAMILY),
    BlockDef::trunk(
        "Ствол тропического дерева",
        TextureId::JungleLogSide,
        ItemId::JUNGLE_LOG,
    ),
    BlockDef::branch("Ветвь тропического дерева", TextureId::JungleLogSide),
    BlockDef::foliage("Листья пальмы", TextureId::PalmLeaves).family(&PALM_LEAVES_FAMILY),
    BlockDef::uniform("Замшелый булыжник", TextureId::MossyCobblestone)
        .of(Material::Stone, MINE_COBBLESTONE)
        .surface(1.0, ROAD_SPEED),
    BlockDef::grass_plant("Папоротник", TextureId::Fern),
    BlockDef::plant("Сухой куст", TextureId::DeadBush)
        .replaceable()
        .drops(Loot::Nothing),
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
    )
    .of(Material::Earth, shovel(0.6))
    .drops(Loot::item(ItemId::DIRT))
    .family(&FARMLAND_FAMILY),
    BlockDef::column(
        "Влажная пашня",
        TextureId::FarmlandWetTop,
        TextureId::Dirt,
        TextureId::Dirt,
    )
    .of(Material::Earth, shovel(0.6))
    .drops(Loot::item(ItemId::DIRT))
    .family(&FARMLAND_FAMILY),
    BlockDef::crop(TextureId::WheatStage0, false),
    BlockDef::crop(TextureId::WheatStage1, false),
    BlockDef::crop(TextureId::WheatStage2, false),
    BlockDef::crop(TextureId::WheatStage3, false),
    BlockDef::crop(TextureId::WheatStage4, false),
    BlockDef::crop(TextureId::WheatStage5, false),
    BlockDef::crop(TextureId::WheatStage6, false),
    BlockDef::crop(TextureId::WheatStage7, true),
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
    BlockDef::ground_parts("Камешки", TextureId::Stone, &PEBBLE_PARTS)
        .sound(Material::Stone)
        .drops(Loot::item(ItemId::COBBLESTONE)),
    BlockDef::ground_parts("Веточки", TextureId::LogSide, &TWIG_PARTS)
        .sound(Material::Wood)
        .drops(Loot::item(ItemId::STICK)),
    BlockDef::ground_parts("Клевер", TextureId::Clover, &CLOVER_PARTS),
    BlockDef::mushroom("Бурый гриб", TextureId::BrownMushroom),
    BlockDef::mushroom("Красный гриб", TextureId::RedMushroom),
    BlockDef::campfire(true),
    BlockDef::campfire(false),
    BlockDef::snow_layer(2).replaceable(),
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
    )
    .of(Material::Wood, axe(1.5)),
    BlockDef::column(
        "Бочка",
        TextureId::BarrelTop,
        TextureId::BarrelSide,
        TextureId::BarrelTop,
    )
    .of(Material::Wood, axe(2.0)),
    BlockDef::water(1, false),
    BlockDef::water(2, false),
    BlockDef::water(3, false),
    BlockDef::water(4, false),
    BlockDef::water(5, false),
    BlockDef::water(6, false),
    BlockDef::water(7, false),
    BlockDef::water(0, true),
    BlockDef::water(1, true),
    BlockDef::water(2, true),
    BlockDef::water(3, true),
    BlockDef::water(4, true),
    BlockDef::water(5, true),
    BlockDef::water(6, true),
    BlockDef::water(7, true),
    BlockDef::lava(1, false),
    BlockDef::lava(2, false),
    BlockDef::lava(3, false),
    BlockDef::lava(4, false),
    BlockDef::lava(5, false),
    BlockDef::lava(6, false),
    BlockDef::lava(7, false),
    BlockDef::lava(0, true),
    BlockDef::lava(1, true),
    BlockDef::lava(2, true),
    BlockDef::lava(3, true),
    BlockDef::lava(4, true),
    BlockDef::lava(5, true),
    BlockDef::lava(6, true),
    BlockDef::lava(7, true),
    BlockDef::uniform("Обсидиан", TextureId::Obsidian)
        .of(Material::Stone, pickaxe(50.0, ToolTier::Diamond)),
    BlockDef::oak_leaves(),
    BlockDef::foliage("Листва берёзы", TextureId::BirchLeaves).family(&BIRCH_LEAVES_FAMILY),
    BlockDef::foliage("Хвоя ели", TextureId::SpruceLeaves).family(&SPRUCE_LEAVES_FAMILY),
    BlockDef::foliage("Листва акации", TextureId::AcaciaLeaves).family(&ACACIA_LEAVES_FAMILY),
    BlockDef::foliage("Листва тёмного дуба", TextureId::DarkOakLeaves)
        .family(&DARK_OAK_LEAVES_FAMILY),
    BlockDef::foliage("Листва тропического дерева", TextureId::JungleLeaves)
        .family(&JUNGLE_LEAVES_FAMILY),
    BlockDef::foliage("Листья пальмы", TextureId::PalmLeaves).family(&PALM_LEAVES_FAMILY),
    BlockDef::uniform("Кирпичи", TextureId::Bricks).of(Material::Stone, MINE_BRICK),
    BlockDef::slab(
        "Полублок кирпича",
        [TextureId::Bricks; 3],
        Material::Stone,
        MINE_BRICK,
    ),
    BlockDef::column(
        "Костяной блок",
        TextureId::BoneBlockTop,
        TextureId::BoneBlockSide,
        TextureId::BoneBlockTop,
    )
    .of(Material::Stone, MINE_BRICK),
    BlockDef::berry_bush(false),
    BlockDef::berry_bush(true),
    BlockDef::column("Тропа", TextureId::PathTop, TextureId::Dirt, TextureId::Dirt)
        .of(Material::Earth, MINE_DIRT)
        .drops(Loot::item(ItemId::DIRT))
        .surface(1.0, ROAD_SPEED),
    BlockDef::puddle(),
    BlockDef::glow_mark(),
    BlockDef::foliage("Красная листва", TextureId::RedLeaves).family(&RED_LEAVES_FAMILY),
    BlockDef::foliage("Оранжевая листва", TextureId::OrangeLeaves).family(&ORANGE_LEAVES_FAMILY),
    BlockDef::foliage("Жёлтая листва", TextureId::YellowLeaves).family(&YELLOW_LEAVES_FAMILY),
    BlockDef::foliage("Красная листва", TextureId::RedLeaves).family(&RED_LEAVES_FAMILY),
    BlockDef::foliage("Оранжевая листва", TextureId::OrangeLeaves).family(&ORANGE_LEAVES_FAMILY),
    BlockDef::foliage("Жёлтая листва", TextureId::YellowLeaves).family(&YELLOW_LEAVES_FAMILY),
    BlockDef::uniform("Мох", TextureId::MossBlock).of(Material::Grass, MINE_GRASS),
    BlockDef::vine(Facing::North),
    BlockDef::vine(Facing::South),
    BlockDef::vine(Facing::West),
    BlockDef::vine(Facing::East),
    BlockDef::cave_vine(false),
    BlockDef::cave_vine(true),
    BlockDef::uniform("Натёчный камень", TextureId::DripstoneBlock).of(Material::Stone, MINE_STONE),
    BlockDef::dripstone(false),
    BlockDef::dripstone(true),
    BlockDef::uniform("Кальцит", TextureId::Calcite).of(Material::Stone, MINE_STONE),
    BlockDef::uniform("Аметист", TextureId::AmethystBlock).of(Material::Glass, MINE_STONE),
    BlockDef::amethyst_cluster(),
    BlockDef::mushroom("Сосулька", TextureId::Icicle)
        .of(Material::Glass, by_hand(0.1))
        .drops(Loot::Nothing),
    BlockDef::glow_mushroom(),
    BlockDef::ground_parts("Кувшинка", TextureId::LilyPad, &CLOVER_PARTS),
    BlockDef::plant("Василёк", TextureId::Cornflower),
    BlockDef::plant("Ромашка", TextureId::Daisy),
    BlockDef::plant("Колокольчик", TextureId::Bellflower),
    BlockDef::plant("Тюльпан", TextureId::Tulip),
];

static BLOCKS: [BlockDef; BLOCK_COUNT] = with_building_forms();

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
/// Светящаяся метка — комочек посреди клетки; светит так.
const GLOW_MARK_PARTS: [Cuboid; 1] = [part([6, 0, 6], [10, 3, 10])];
const GLOW_MARK_LIGHT: u8 = 10;
/// Ягоды пещерной лианы светят почти как факел — живые пещеры видны без света.
const CAVE_BERRY_LIGHT: u8 = 14;
const AMETHYST_LIGHT: u8 = 5;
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

/// Сцепление льда: разгон и торможение в 8 раз слабее — игрок скользит.
const ICE_FRICTION: f32 = 0.125;
/// Ствол сгенерированной ели роняет смолу с шансом 1 из стольких (поставленное игроком
/// бревно — нет: смолу не добыть по кругу).
const RESIN_ONE_IN: u8 = 4;
/// Дорога (гравий, булыжник и их полублоки): ходьба и бег по ней быстрее.
pub const ROAD_SPEED: f32 = 1.3;

/// Полутолщина тонкого ствола и ветви в 1/16 блока: ствол 8/16, ветвь 4/16.
const TRUNK_RADIUS: u8 = 4;
const BRANCH_RADIUS: u8 = 2;

#[cfg(test)]
mod tests {
    use super::*;

    fn all_blocks() -> impl Iterator<Item = BlockId> {
        (0..BLOCKS.len() as u16).map(BlockId)
    }

    /// Всё в мире добываемо: у каждого видимого блока, кроме бедрока и жидкостей, есть звук,
    /// добыча и что-то, что может выпасть, — забытое свойство нового блока ловится здесь.
    #[test]
    fn every_visible_block_has_sound_mining_and_loot() {
        for block in all_blocks() {
            let def = block.def();
            let liquid = !def.targetable && def.textures.is_some();
            if def.textures.is_none() || liquid || block == BlockId::BEDROCK {
                continue;
            }
            assert!(def.material.is_some(), "нет звука: {}", def.name);
            assert!(def.mining.is_some(), "не добывается: {}", def.name);
            for loot in def.loot {
                match loot {
                    Loot::Itself => assert!(
                        ItemId::for_block(block.base()).is_some(),
                        "нет предмета для добычи: {}",
                        def.name
                    ),
                    Loot::Item { min, max, .. } => {
                        assert!(0 < min && min <= max, "{}", def.name)
                    }
                    Loot::Rare { one_in, .. } => assert!(one_in > 0, "{}", def.name),
                    Loot::Nothing => {}
                }
            }
        }
    }

    /// Каждое состояние семейства принадлежит ему, переходы `with` обратимы и меняют только
    /// своё свойство, а свойства семейства совпадают с формой блока (её строит мешер).
    #[test]
    fn families_round_trip_and_match_shapes() {
        for block in all_blocks() {
            let Some(family) = block.family() else {
                continue;
            };
            let count: usize = family.props.iter().map(|&(_, n)| usize::from(n)).product();
            assert_eq!(family.states.len(), count, "{}", block.def().name);
            assert!(family.states.contains(&family.base));
            let index = family.index_of(block).expect("состояние в своём семействе");
            for &state in family.states {
                assert_eq!(state.family().map(|f| f.base), Some(family.base));
            }
            for &(prop, values) in family.props {
                for value in 0..values {
                    let other = family.replace(index, prop, value).unwrap();
                    assert_eq!(family.digit(family.index_of(other).unwrap(), prop), Some(value));
                    let back = family.digit(index, prop).unwrap();
                    assert_eq!(family.replace(family.index_of(other).unwrap(), prop, back), Some(block));
                }
                assert_eq!(family.replace(index, prop, values), None);
            }
            match block.def().shape {
                BlockShape::Bed { head, facing } => {
                    assert_eq!(block.bed_part(), Some((head, facing)))
                }
                BlockShape::Door {
                    upper,
                    facing,
                    open,
                } => {
                    assert_eq!(block.door_part(), Some((upper, facing, open)))
                }
                BlockShape::Trapdoor { facing, open } => {
                    assert_eq!(block.trapdoor_part(), Some((facing, open)))
                }
                BlockShape::Ladder { facing } => assert_eq!(block, block.base().with(facing)),
                BlockShape::Layer { height } => {
                    assert_eq!(block, BlockId::snow_layer(height / 2))
                }
                BlockShape::Campfire { lit } => assert_eq!(block.get(), Some(Lit(lit))),
                BlockShape::Stairs { facing } => assert_eq!(block.get(), Some(facing)),
                _ => {}
            }
        }
        // Старые ID на диске не меняются.
        assert_eq!(BlockId::bed(false, Facing::North), BlockId::BED);
        assert_eq!(BlockId::bed(true, Facing::East), BlockId(90));
        assert_eq!(BlockId::door(true, Facing::East, true), BlockId(121));
        assert_eq!(BlockId::trapdoor(Facing::East, true), BlockId(147));
        assert_eq!(BlockId::wheat(WHEAT_STAGES - 1), BlockId(100));
        assert_eq!(BlockId::snow_layer(7), BlockId(136));
        assert_eq!(BlockId::FURNACE_LIT.base(), BlockId::FURNACE);
        assert_eq!(BlockId::STONE.with(Open(true)), BlockId::STONE);
        assert_eq!(BlockId::SNOW_LAYER.with(Layers(0)), BlockId::SNOW_LAYER);
    }

    #[test]
    fn building_materials_have_all_forms() {
        for forms in &BUILDING_FORMS {
            let full = forms.full.def();
            assert_eq!(full.shape, BlockShape::Cube, "{}", full.name);
            assert_eq!(forms.slab.slab_full(), Some(forms.full), "{}", full.name);
            assert_eq!(forms.slab.def().shape, BlockShape::Slab);
            assert!(matches!(forms.post.def().shape, BlockShape::Post { .. }));
            for block in [forms.full, forms.slab, forms.post, forms.stairs.with(Facing::West)] {
                assert_eq!(block.building_forms().map(|f| f.full), Some(forms.full));
                let def = block.def();
                assert_eq!(def.textures, full.textures, "{}", def.name);
                assert_eq!(def.material, full.material, "{}", def.name);
                assert_eq!(
                    def.mining.and_then(|m| m.tool),
                    full.mining.and_then(|m| m.tool),
                    "{}",
                    def.name
                );
            }
            // Ступеньки ставятся ступенью от игрока.
            let forward = glam::Vec3::new(1.0, 0.0, 0.2);
            let east = forms.stairs.placed_variant(glam::IVec3::Y, forward);
            assert_eq!(east.def().shape, BlockShape::Stairs { facing: Facing::East });
            assert_eq!(east.base(), forms.stairs);
        }
        // Старые полублоки сохранили ID.
        assert_eq!(BlockId::STONE.building_forms().unwrap().slab, BlockId::STONE_SLAB);
        assert_eq!(BlockId::GRASS_SLAB.slab_full(), Some(BlockId::GRASS));
        assert_eq!(BlockId::DIRT.building_forms().map(|f| f.full), None);
    }

    /// Вытесняемое установкой не мешает ходить, а обжигающее касанием — не твёрдое
    /// (иначе в него не войти), кроме костра, на котором стоят.
    #[test]
    fn replaceable_and_contact_blocks_are_passable() {
        for block in all_blocks() {
            let def = block.def();
            if def.replaceable {
                assert!(!def.solid || def.shape == BlockShape::Layer { height: 2 }, "{}", def.name);
            }
        }
        assert!(BlockId::LAVA.def().contact.is_some());
        assert!(BlockId::CAMPFIRE.def().contact.is_some());
        assert!(BlockId::CAMPFIRE_OFF.def().contact.is_none());
        assert!(!BlockId::TORCH.is_replaceable());
        assert!(BlockId::WATER.is_replaceable());
    }
}
