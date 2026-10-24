//! Процедурные пиксельные текстуры-заглушки.
//! Заменятся загрузкой PNG из `assets/textures`, когда появятся настоящие текстуры.

use crate::{items::ArmorTier, world::block::TextureId};

const STONE: [u8; 3] = [125, 125, 125];
const DIRT: [u8; 3] = [134, 96, 67];
const GRASS: [u8; 3] = [93, 155, 52];
const SAND: [u8; 3] = [218, 204, 156];
const SANDSTONE: [u8; 3] = [214, 196, 140];
const BARK: [u8; 3] = [104, 82, 50];
const BIRCH_BARK: [u8; 3] = [222, 220, 212];
const SPRUCE_BARK: [u8; 3] = [72, 52, 32];
const WOOD_LIGHT: [u8; 3] = [176, 143, 88];
const WOOD_DARK: [u8; 3] = [150, 120, 72];
const LEAVES: [u8; 3] = [62, 124, 38];
const BIRCH_LEAVES: [u8; 3] = [104, 150, 60];
const SPRUCE_LEAVES: [u8; 3] = [42, 84, 52];
const GRAVEL: [u8; 3] = [128, 120, 114];
const SNOW: [u8; 3] = [240, 246, 250];
const WATER: [u8; 3] = [52, 98, 196];
const BEDROCK: [u8; 3] = [70, 70, 72];
const CACTUS: [u8; 3] = [60, 130, 50];
const LAVA: [u8; 3] = [230, 100, 20];
const WATER_ALPHA: u8 = 170;

/// RGBA8 sRGB-пиксели текстуры `size × size`.
/// Альфа 0 — дырка (отбрасывается шейдером), промежуточная — полупрозрачность (вода).
pub fn generate(texture: TextureId, size: u32) -> Vec<u8> {
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            data.extend_from_slice(&pixel(texture, x, y, size));
        }
    }
    data
}

fn opaque([r, g, b]: [u8; 3]) -> [u8; 4] {
    [r, g, b, 255]
}

const CLEAR: [u8; 4] = [0, 0, 0, 0];

fn pixel(texture: TextureId, x: u32, y: u32, size: u32) -> [u8; 4] {
    let n = noise(x, y, texture.layer());

    match texture {
        TextureId::Stone => opaque(stone(x, y)),
        TextureId::Dirt => opaque(dirt(x, y)),
        TextureId::GrassTop => opaque(grass(x, y)),
        // Альфа — маска окраски по климату (`Tint::Masked`): трава — 255, земля — 0.
        TextureId::GrassSide => {
            let grass_depth = 2 + hash(x, 0, 200) % 3;
            if y < grass_depth {
                opaque(grass(x, y))
            } else {
                let [r, g, b] = dirt(x, y);
                [r, g, b, 0]
            }
        }
        TextureId::Sand => opaque(tint(SAND, 0.9 + 0.15 * n)),
        TextureId::LogSide => opaque(tint(BARK, 0.7 + 0.25 * noise(x, 0, 300) + 0.15 * n)),
        TextureId::LogTop => opaque(log_top(x, y, size, n)),
        TextureId::Gravel => {
            let pebble = noise(x / 2, y / 2, 500);
            opaque(tint(GRAVEL, 0.7 + 0.45 * pebble + 0.1 * n))
        }
        TextureId::Snow => opaque(tint(SNOW, 0.93 + 0.07 * n)),
        TextureId::Water => {
            let ripple = ((x as f32 * 0.8 + y as f32 * 0.4).sin() * 0.5 + 0.5) * 0.08;
            let [r, g, b] = tint(WATER, 0.9 + ripple + 0.08 * n);
            [r, g, b, WATER_ALPHA]
        }
        TextureId::Leaves => leaves(LEAVES, x, y, n),
        TextureId::BirchLeaves => leaves(BIRCH_LEAVES, x, y, n),
        TextureId::SpruceLeaves => leaves(SPRUCE_LEAVES, x, y, n),
        TextureId::Bedrock => {
            let spot = noise(x / 2, y / 2, 600);
            opaque(tint(BEDROCK, 0.5 + 0.9 * spot))
        }
        TextureId::CoalOre => ore(x, y, [30, 30, 30]),
        TextureId::IronOre => ore(x, y, [216, 175, 147]),
        TextureId::GoldOre => ore(x, y, [252, 222, 62]),
        TextureId::DiamondOre => ore(x, y, [92, 219, 213]),
        TextureId::SandstoneTop => opaque(tint(SANDSTONE, 0.92 + 0.12 * n)),
        TextureId::SandstoneSide => {
            // Горизонтальные слои с тёмной полосой у верхнего края.
            let band = if y < 3 || y.is_multiple_of(5) {
                0.85
            } else {
                1.0
            };
            opaque(tint(SANDSTONE, (0.9 + 0.1 * n) * band))
        }
        TextureId::BirchLogSide => {
            let mark = hash(x / 3, y / 2, 700).is_multiple_of(9);
            let color = if mark { [40, 40, 36] } else { BIRCH_BARK };
            opaque(tint(color, 0.92 + 0.1 * n))
        }
        TextureId::SpruceLogSide => {
            opaque(tint(SPRUCE_BARK, 0.75 + 0.25 * noise(x, 0, 800) + 0.12 * n))
        }
        TextureId::CactusTop => {
            let edge = x == 0 || y == 0 || x == size - 1 || y == size - 1;
            opaque(tint(CACTUS, if edge { 0.7 } else { 1.0 + 0.1 * n }))
        }
        TextureId::CactusSide => {
            let ridge = x % 4 == 1;
            let spine = ridge && hash(x, y, 900).is_multiple_of(4);
            let color = if spine { [230, 230, 200] } else { CACTUS };
            opaque(tint(color, if ridge { 1.1 } else { 0.85 + 0.1 * n }))
        }
        TextureId::TallGrass => plant_stalks(x, y, size, None),
        TextureId::YellowFlower => plant_stalks(x, y, size, Some([250, 220, 40])),
        TextureId::RedFlower => plant_stalks(x, y, size, Some([220, 40, 30])),
        TextureId::Cornflower => plant_stalks(x, y, size, Some([70, 105, 225])),
        TextureId::Daisy => plant_stalks(x, y, size, Some([238, 236, 226])),
        TextureId::Bellflower => plant_stalks(x, y, size, Some([140, 85, 205])),
        TextureId::Tulip => plant_stalks(x, y, size, Some([240, 125, 40])),
        TextureId::Cobblestone => {
            // Неровные камни с тёмными швами.
            let seam = noise(x / 3, y / 3, 1700) > 0.5
                && (x.is_multiple_of(4) || (y + x / 4).is_multiple_of(4));
            opaque(tint(STONE, if seam { 0.55 } else { 0.85 + 0.3 * n }))
        }
        TextureId::Planks => opaque(planks(x, y, n)),
        TextureId::CraftingTableTop => {
            let grid = x == 0 || y == 0 || x == size - 1 || y == size - 1 || x == 8 || y == 8;
            opaque(if grid {
                tint(BARK, 0.8)
            } else {
                planks(x, y, n)
            })
        }
        TextureId::CraftingTableSide => {
            let tools =
                (4..=9).contains(&y) && (x == 4 || x == 11 || (y == 4 && (3..=5).contains(&x)));
            opaque(if y < 3 {
                tint(BARK, 0.85)
            } else if tools {
                tint([160, 160, 160], 1.0)
            } else {
                planks(x, y, n)
            })
        }
        TextureId::Stick
        | TextureId::Coal
        | TextureId::IronIngot
        | TextureId::GoldIngot
        | TextureId::Diamond
        | TextureId::Apple
        | TextureId::RawPorkchop
        | TextureId::CookedPorkchop
        | TextureId::RawBeef
        | TextureId::CookedBeef
        | TextureId::RawMutton
        | TextureId::CookedMutton
        | TextureId::RottenFlesh
        | TextureId::RawVenison
        | TextureId::CookedVenison
        | TextureId::RawDuck
        | TextureId::CookedDuck => item_icon(texture, x, y),
        TextureId::WoodenPickaxe
        | TextureId::WoodenAxe
        | TextureId::WoodenShovel
        | TextureId::WoodenSword
        | TextureId::StonePickaxe
        | TextureId::StoneAxe
        | TextureId::StoneShovel
        | TextureId::StoneSword
        | TextureId::IronPickaxe
        | TextureId::IronAxe
        | TextureId::IronShovel
        | TextureId::IronSword
        | TextureId::DiamondPickaxe
        | TextureId::DiamondAxe
        | TextureId::DiamondShovel
        | TextureId::DiamondSword => tool_icon(texture, x as i32, y as i32),
        TextureId::Torch => {
            // Палочка с пламенем наверху, на прозрачном фоне.
            let stick = (7..=8).contains(&x) && (6..=15).contains(&y);
            let flame = (6..=9).contains(&x) && (2..=5).contains(&y);
            let core = (7..=8).contains(&x) && (3..=5).contains(&y);
            if core {
                opaque([255, 240, 160])
            } else if flame {
                opaque([250, 170, 40])
            } else if stick {
                opaque(HANDLE)
            } else {
                CLEAR
            }
        }
        TextureId::ChestTop => {
            let rim = x == 0 || y == 0 || x == size - 1 || y == size - 1;
            opaque(if rim {
                tint(BARK, 0.7)
            } else {
                planks(x, y, n)
            })
        }
        TextureId::ChestSide => {
            // Доски в тёмной рамке, шов крышки и металлическая защёлка.
            let rim = x == 0 || y == 0 || x == size - 1 || y == size - 1;
            let lid = y == 5;
            let latch = (7..=8).contains(&x) && (4..=7).contains(&y);
            opaque(if latch {
                tint([200, 200, 205], 0.9 + 0.15 * n)
            } else if rim || lid {
                tint(BARK, 0.7)
            } else {
                planks(x, y, n)
            })
        }
        TextureId::FurnaceFront | TextureId::FurnaceFrontLit => {
            // Булыжник с тёмной топкой; у горящей печи в ней огонь.
            let mouth = (4..=11).contains(&x) && (8..=13).contains(&y);
            let lit = texture == TextureId::FurnaceFrontLit;
            if mouth && lit {
                let flame = 0.75 + 0.35 * noise(x, y, 2200) - (13 - y) as f32 * 0.04;
                opaque(tint([250, 150, 40], flame))
            } else if mouth {
                opaque(tint([30, 30, 32], 1.0))
            } else {
                let seam = noise(x / 3, y / 3, 1700) > 0.5
                    && (x.is_multiple_of(4) || (y + x / 4).is_multiple_of(4));
                opaque(tint(STONE, if seam { 0.55 } else { 0.8 + 0.25 * n }))
            }
        }
        TextureId::Glass => {
            // Рамка и пара бликов; остальное прозрачно.
            let rim = x == 0 || y == 0 || x == size - 1 || y == size - 1;
            let glint = (x + y == 6 || x + y == 7) && x > 1 && y > 1;
            if rim || glint {
                [220, 235, 240, 255]
            } else {
                CLEAR
            }
        }
        TextureId::Wool => {
            // Мягкие завитки: светлые и чуть тёмные пятна.
            let curl = noise(x / 2, y / 2, 2300);
            opaque(tint([235, 235, 230], 0.82 + 0.18 * curl + 0.06 * n))
        }
        TextureId::BedHeadTop
        | TextureId::BedHeadSide
        | TextureId::BedFootTop
        | TextureId::BedFootSide
        | TextureId::BedHeadEnd
        | TextureId::BedFootEnd
        | TextureId::BedItem => bed(texture, x * 16 / size, y * 16 / size, n),
        TextureId::WoodenHoe | TextureId::StoneHoe | TextureId::IronHoe | TextureId::DiamondHoe => {
            hoe_icon(texture, x, y)
        }
        TextureId::Seeds
        | TextureId::Wheat
        | TextureId::Bread
        | TextureId::FarmlandTop
        | TextureId::FarmlandWetTop
        | TextureId::WheatStage0
        | TextureId::WheatStage1
        | TextureId::WheatStage2
        | TextureId::WheatStage3
        | TextureId::WheatStage4
        | TextureId::WheatStage5
        | TextureId::WheatStage6
        | TextureId::WheatStage7 => farm(texture, x * 16 / size, y * 16 / size, n),
        TextureId::Ladder
        | TextureId::DoorLower
        | TextureId::DoorUpper
        | TextureId::DoorItem
        | TextureId::FenceItem => woodwork(texture, x * 16 / size, y * 16 / size, n),
        TextureId::Clover => clover(x * 16 / size, y * 16 / size),
        TextureId::CampfireFlame => flame(x * 16 / size, y * 16 / size).unwrap_or(CLEAR),
        TextureId::CampfireItem => campfire_icon(x * 16 / size, y * 16 / size),
        TextureId::Lantern
        | TextureId::Chain
        | TextureId::Trapdoor
        | TextureId::BookshelfSide
        | TextureId::BarrelTop
        | TextureId::BarrelSide => furnishing(texture, x * 16 / size, y * 16 / size, n),
        TextureId::Obsidian => {
            // Чёрное стекло с фиолетовыми бликами.
            let glint = noise(x / 2, y / 2, 900);
            let shine = if glint > 0.82 { 2.2 } else { 1.0 };
            opaque(tint([22, 15, 34], (0.75 + 0.5 * n) * shine))
        }
        TextureId::Bucket => bucket(x * 16 / size, y * 16 / size, None),
        TextureId::WaterBucket => bucket(x * 16 / size, y * 16 / size, Some([50, 95, 210])),
        TextureId::LavaBucket => bucket(x * 16 / size, y * 16 / size, Some([235, 110, 20])),
        TextureId::Leather => leather(x * 16 / size, y * 16 / size),
        TextureId::Resin => resin(x * 16 / size, y * 16 / size),
        TextureId::Bedroll => bedroll(x * 16 / size, y * 16 / size),
        TextureId::DivingHelmet | TextureId::ObsidianBoots => {
            armor_icon(texture, x * 16 / size, y * 16 / size)
        }
        TextureId::Glider => glider(x * 16 / size, y * 16 / size),
        TextureId::Bricks => {
            // Ряды кирпичей со сдвигом и светлыми швами.
            let row = y / 4;
            let seam = y % 4 == 3 || (x + row * 4) % 8 == 7;
            opaque(if seam {
                [175, 165, 155]
            } else {
                tint([150, 70, 55], 0.85 + 0.25 * n)
            })
        }
        TextureId::PathTop => opaque(tint_rgb(dirt(x, y), [1.2, 1.08, 0.8])),
        TextureId::BoneBlockSide | TextureId::BoneBlockTop => {
            opaque(tint([225, 218, 190], 0.88 + 0.12 * n))
        }
        TextureId::BerryBush => leaves([45, 95, 50], x, y, n),
        TextureId::BerryBushRipe => {
            if hash(x / 2, y / 2, 3100).is_multiple_of(5) && x.is_multiple_of(2) && y.is_multiple_of(2) {
                opaque([40, 50, 120])
            } else {
                leaves([45, 95, 50], x, y, n)
            }
        }
        TextureId::MossBlock => opaque(tint_rgb(grass(x, y), [0.95, 1.05, 0.55])),
        TextureId::Vine => leaves([60, 110, 40], x, y, n),
        TextureId::DripstoneBlock => opaque(tint_rgb(stone(x, y), [1.1, 0.9, 0.72])),
        TextureId::Calcite => opaque(tint_rgb(stone(x, y), [1.65, 1.62, 1.55])),
        TextureId::AmethystBlock => opaque(tint_rgb(stone(x, y), [1.15, 0.8, 1.55])),
        TextureId::CaveVine
        | TextureId::CaveVineBerries
        | TextureId::GlowBerries
        | TextureId::Stalagmite
        | TextureId::Stalactite
        | TextureId::AmethystCluster => cave_plant(texture, x * 16 / size, y * 16 / size),
        TextureId::BrickItem
        | TextureId::ClayBall
        | TextureId::Bone
        | TextureId::BoneMeal
        | TextureId::Blueberries
        | TextureId::BerryPie
        | TextureId::GlowMark => biome_item(texture, x * 16 / size, y * 16 / size),
        TextureId::LeatherHelmet
        | TextureId::LeatherChestplate
        | TextureId::LeatherLeggings
        | TextureId::LeatherBoots
        | TextureId::GoldHelmet
        | TextureId::GoldChestplate
        | TextureId::GoldLeggings
        | TextureId::GoldBoots
        | TextureId::IronHelmet
        | TextureId::IronChestplate
        | TextureId::IronLeggings
        | TextureId::IronBoots
        | TextureId::DiamondHelmet
        | TextureId::DiamondChestplate
        | TextureId::DiamondLeggings
        | TextureId::DiamondBoots => armor_icon(texture, x * 16 / size, y * 16 / size),
        TextureId::BrownMushroom => mushroom(x * 16 / size, y * 16 / size, [150, 108, 78], false),
        TextureId::RedMushroom => mushroom(x * 16 / size, y * 16 / size, [200, 40, 35], true),
        TextureId::GlowMushroom => mushroom(x * 16 / size, y * 16 / size, [70, 215, 200], true),
        TextureId::LilyPad => lily_pad(x * 16 / size, y * 16 / size),
        TextureId::Icicle => {
            let (px, py) = (x * 16 / size, y * 16 / size);
            spike(px, py, 15 - py, [185, 215, 245], 2.5)
        }
        TextureId::Crack0
        | TextureId::Crack1
        | TextureId::Crack2
        | TextureId::Crack3
        | TextureId::Crack4
        | TextureId::Crack5
        | TextureId::Crack6
        | TextureId::Crack7
        | TextureId::Crack8
        | TextureId::Crack9 => crack(
            texture.layer() - TextureId::Crack0.layer(),
            x * 16 / size,
            y * 16 / size,
        ),
        TextureId::Granite => opaque(tint_rgb(stone(x, y), [1.25, 0.92, 0.82])),
        TextureId::Diorite => opaque(tint_rgb(stone(x, y), [1.45, 1.45, 1.42])),
        TextureId::Andesite => opaque(tint_rgb(stone(x, y), [0.86, 0.89, 0.95])),
        TextureId::Deepslate | TextureId::BasaltTop => {
            opaque(tint_rgb(stone(x, y), [0.48, 0.5, 0.56]))
        }
        TextureId::BasaltSide => {
            let column = 0.8 + 0.25 * noise(x, 0, 700) + 0.08 * n;
            opaque(tint([70, 70, 76], column))
        }
        TextureId::Clay => opaque(tint([160, 166, 180], 0.94 + 0.08 * n)),
        TextureId::Terracotta => opaque(tint([152, 94, 67], 0.94 + 0.08 * n)),
        TextureId::WhiteTerracotta => opaque(tint([210, 178, 161], 0.94 + 0.08 * n)),
        TextureId::OrangeTerracotta => opaque(tint([162, 84, 38], 0.94 + 0.08 * n)),
        TextureId::YellowTerracotta => opaque(tint([186, 133, 35], 0.94 + 0.08 * n)),
        TextureId::RedTerracotta => opaque(tint([143, 61, 47], 0.94 + 0.08 * n)),
        TextureId::BrownTerracotta => opaque(tint([77, 51, 36], 0.94 + 0.08 * n)),
        TextureId::RedSand => opaque(tint([190, 103, 33], 0.9 + 0.15 * n)),
        TextureId::Ice => [150, 190, 245, 180],
        TextureId::PackedIce => opaque(tint([160, 190, 240], 0.95 + 0.06 * n)),
        TextureId::PodzolTop => opaque(tint([106, 70, 30], 0.85 + 0.25 * n)),
        TextureId::Mud => opaque(tint_rgb(dirt(x, y), [0.55, 0.5, 0.52])),
        TextureId::DryGrassTop => opaque(tint_rgb(grass(x, y), [1.35, 1.1, 0.6])),
        TextureId::DryGrassSide => {
            if y < size / 4 {
                opaque(tint_rgb(grass(x, y), [1.35, 1.1, 0.6]))
            } else {
                opaque(dirt(x, y))
            }
        }
        TextureId::AcaciaLogSide | TextureId::JungleLogSide | TextureId::DarkOakLogSide => {
            let shade = match texture {
                TextureId::AcaciaLogSide => [1.05, 1.0, 0.95],
                TextureId::DarkOakLogSide => [0.6, 0.52, 0.45],
                _ => [1.15, 1.0, 0.7],
            };
            let bark = tint(BARK, 0.7 + 0.25 * noise(x, 0, 300) + 0.15 * n);
            opaque(tint_rgb(bark, shade))
        }
        TextureId::AcaciaLeaves => leaves([150, 140, 60], x, y, n),
        TextureId::DarkOakLeaves => leaves([40, 80, 30], x, y, n),
        TextureId::JungleLeaves => leaves([50, 150, 40], x, y, n),
        TextureId::PalmLeaves => leaves([90, 170, 60], x, y, n),
        TextureId::RedLeaves => leaves([170, 50, 30], x, y, n),
        TextureId::OrangeLeaves => leaves([200, 110, 30], x, y, n),
        TextureId::YellowLeaves => leaves([205, 175, 50], x, y, n),
        TextureId::MossyCobblestone => {
            let stone = tint([120, 120, 120], 0.75 + 0.35 * n);
            opaque(if noise(x, y, 811) > 0.6 {
                [70, 110, 50]
            } else {
                stone
            })
        }
        TextureId::Fern => plant_stalks(x, y, size, None),
        TextureId::DeadBush => {
            let [r, g, b, a] = plant_stalks(x, y, size, None);
            [r.saturating_add(70), g.saturating_add(20), b / 2, a]
        }
        TextureId::Lava => {
            let heat = noise(x / 2, y / 2, 1000);
            opaque(tint(LAVA, 0.8 + 0.4 * heat))
        }
    }
}

/// Иконка железного ведра 16×16; `contents` — цвет жидкости в нём.
fn bucket(x: u32, y: u32, contents: Option<[u8; 3]>) -> [u8; 4] {
    const IRON: [u8; 3] = [175, 175, 185];
    const SHADOW: [u8; 3] = [95, 95, 105];
    if !(3..=14).contains(&y) {
        return CLEAR;
    }
    // Стенки сужаются книзу; дно — строка 14.
    let inset = (y.saturating_sub(4)) / 4;
    let (left, right) = (2 + inset, 13 - inset);
    if x < left || x > right {
        return CLEAR;
    }
    let edge = x == left || x == right || y == 3 || y == 14;
    if edge {
        return opaque(if x == right || y == 14 { SHADOW } else { IRON });
    }
    match (y, contents) {
        (4..=5, Some(liquid)) => opaque(liquid),
        (4..=5, None) => opaque([45, 45, 50]),
        _ => opaque(tint(IRON, 0.85 + 0.03 * (x as f32 - 7.0).abs())),
    }
}

/// Кожа: неровный коричневый лоскут.
fn leather(x: u32, y: u32) -> [u8; 4] {
    const ROWS: [&str; 16] = [
        "................",
        "................",
        "...####...###...",
        "..############..",
        "..#############.",
        "...############.",
        "...###########..",
        "..############..",
        "..############..",
        ".#############..",
        ".############...",
        "..###########...",
        "..####..#####...",
        "...##....###....",
        "................",
        "................",
    ];
    shaded_mask(&ROWS, x, y, ArmorTier::Leather.color(), 2500)
}

/// Планер: кожаное крыло на палках.
fn glider(x: u32, y: u32) -> [u8; 4] {
    const ROWS: [&str; 16] = [
        "................",
        "................",
        ".......##.......",
        "......####......",
        ".....######.....",
        "....########....",
        "...##########...",
        "..############..",
        ".##############.",
        "##############..",
        "................",
        "................",
        "................",
        "................",
        "................",
        "................",
    ];
    // Палка-перекладина под крылом.
    if y == 10 && (3..=12).contains(&x) {
        return opaque([120, 85, 45]);
    }
    shaded_mask(&ROWS, x, y, ArmorTier::Leather.color(), 2800)
}

/// Спальник: скатанный зелёный рулон с ремнями.
fn bedroll(x: u32, y: u32) -> [u8; 4] {
    const ROWS: [&str; 16] = [
        "................",
        "................",
        "................",
        "....########....",
        "..############..",
        ".##############.",
        ".##############.",
        ".##############.",
        ".##############.",
        ".##############.",
        ".##############.",
        "..############..",
        "....########....",
        "................",
        "................",
        "................",
    ];
    // Два кожаных ремня поперёк.
    if (x == 4 || x == 11) && ROWS[y as usize].as_bytes()[x as usize] == b'#' {
        return shaded_mask(&ROWS, x, y, ArmorTier::Leather.color(), 2700);
    }
    shaded_mask(&ROWS, x, y, [70, 115, 60], 2700)
}

/// Смола: янтарная капля.
fn resin(x: u32, y: u32) -> [u8; 4] {
    const ROWS: [&str; 16] = [
        "................",
        "................",
        ".......##.......",
        "......###.......",
        "......####......",
        ".....######.....",
        ".....######.....",
        "....########....",
        "....########....",
        "...##########...",
        "...##########...",
        "...##########...",
        "....########....",
        ".....######.....",
        "................",
        "................",
    ];
    shaded_mask(&ROWS, x, y, [215, 135, 35], 2600)
}

/// Иконка части брони: силуэт по виду (шлем, нагрудник, поножи, ботинки) и цвет материала.
fn armor_icon(texture: TextureId, x: u32, y: u32) -> [u8; 4] {
    const HELMET: [&str; 16] = [
        "................",
        "................",
        "................",
        "....########....",
        "...##########...",
        "..############..",
        "..############..",
        "..####....####..",
        "..##........##..",
        "..##........##..",
        "..##........##..",
        "................",
        "................",
        "................",
        "................",
        "................",
    ];
    const CHESTPLATE: [&str; 16] = [
        "................",
        "..###......###..",
        ".#####....#####.",
        ".##############.",
        ".##############.",
        ".##.########.##.",
        ".##.########.##.",
        "....########....",
        "....########....",
        "....########....",
        "....########....",
        "....########....",
        "....########....",
        "................",
        "................",
        "................",
    ];
    const LEGGINGS: [&str; 16] = [
        "................",
        "................",
        "...##########...",
        "...##########...",
        "...##########...",
        "...####..####...",
        "...###....###...",
        "...###....###...",
        "...###....###...",
        "...###....###...",
        "...###....###...",
        "...###....###...",
        "...###....###...",
        "................",
        "................",
        "................",
    ];
    const BOOTS: [&str; 16] = [
        "................",
        "................",
        "................",
        "................",
        "................",
        "...###....###...",
        "...###....###...",
        "...###....###...",
        "...###....###...",
        "..####...####...",
        ".#####..#####...",
        ".#####..#####...",
        "................",
        "................",
        "................",
        "................",
    ];
    // Особое снаряжение — свой цвет (`ItemId::armor_color`), силуэт обычной части.
    let (index, color) = match texture {
        TextureId::DivingHelmet => (0, crate::items::ItemId::DIVING_HELMET.armor_color()),
        TextureId::ObsidianBoots => (3, crate::items::ItemId::OBSIDIAN_BOOTS.armor_color()),
        _ => {
            let index = texture.layer() - TextureId::LeatherHelmet.layer();
            (index, ArmorTier::ALL[(index / 4) as usize].color())
        }
    };
    let rows = match index % 4 {
        0 => &HELMET,
        1 => &CHESTPLATE,
        2 => &LEGGINGS,
        _ => &BOOTS,
    };
    // У водолазного шлема — стеклянное окошко.
    if texture == TextureId::DivingHelmet && (6..=9).contains(&x) && (6..=8).contains(&y) {
        return opaque([150, 210, 230]);
    }
    shaded_mask(rows, x, y, color, 2600)
}

/// Силуэт по маске 16×16 (`#` — закрашено): блик у верхнего левого края, тень у нижнего
/// правого, лёгкий шум.
fn shaded_mask(rows: &[&str; 16], x: u32, y: u32, color: [u8; 3], seed: u32) -> [u8; 4] {
    let filled = |x: i32, y: i32| {
        (0..16).contains(&x)
            && (0..16).contains(&y)
            && rows[y as usize].as_bytes()[x as usize] == b'#'
    };
    let (xi, yi) = (x as i32, y as i32);
    if !filled(xi, yi) {
        return CLEAR;
    }
    let shade = if !filled(xi + 1, yi) || !filled(xi, yi + 1) {
        0.62
    } else if !filled(xi - 1, yi) || !filled(xi, yi - 1) {
        1.18
    } else {
        0.92 + 0.12 * noise(x, y, seed)
    };
    opaque(tint(color, shade))
}

/// Иконки ресурсов биомов: силуэт по маске и цвет предмета. Черничный пирог в паке не
/// найден — его рисует только эта функция.
fn biome_item(texture: TextureId, x: u32, y: u32) -> [u8; 4] {
    const BRICK: [&str; 16] = [
        "................",
        "................",
        "................",
        "................",
        "................",
        "..############..",
        ".##############.",
        ".##############.",
        ".##############.",
        ".##############.",
        "..############..",
        "................",
        "................",
        "................",
        "................",
        "................",
    ];
    const LUMP: [&str; 16] = [
        "................",
        "................",
        "................",
        "......####......",
        "....########....",
        "...##########...",
        "...##########...",
        "..############..",
        "..############..",
        "..############..",
        "...##########...",
        "....########....",
        "......####......",
        "................",
        "................",
        "................",
    ];
    const BONE: [&str; 16] = [
        "................",
        "............##..",
        "...........####.",
        "..........#####.",
        ".........####...",
        "........###.....",
        ".......###......",
        "......###.......",
        ".....###........",
        "....###.........",
        "...####.........",
        ".#####..........",
        ".####...........",
        "..##............",
        "................",
        "................",
    ];
    const PILE: [&str; 16] = [
        "................",
        "................",
        "................",
        "................",
        "................",
        "................",
        "................",
        ".......##.......",
        "......####......",
        ".....######.....",
        "....########....",
        "...##########...",
        "..############..",
        "................",
        "................",
        "................",
    ];
    const BERRIES: [&str; 16] = [
        "................",
        "................",
        "................",
        "................",
        ".....##..##.....",
        "....####.###....",
        "....####.###....",
        ".....##...#.....",
        "...##..##.......",
        "..####.###......",
        "..####.###......",
        "...##...#.......",
        "................",
        "................",
        "................",
        "................",
    ];
    const PIE: [&str; 16] = [
        "................",
        "................",
        "................",
        "................",
        "................",
        "....########....",
        "..############..",
        ".##############.",
        ".##############.",
        ".##############.",
        "..############..",
        "....########....",
        "................",
        "................",
        "................",
        "................",
    ];
    let (rows, color) = match texture {
        TextureId::BrickItem => (&BRICK, [170, 85, 60]),
        TextureId::ClayBall => (&LUMP, [160, 166, 180]),
        TextureId::Bone => (&BONE, [225, 215, 185]),
        TextureId::BoneMeal => (&PILE, [235, 235, 225]),
        TextureId::Blueberries => (&BERRIES, [55, 65, 150]),
        TextureId::GlowMark => (&LUMP, [250, 200, 80]),
        _ => {
            // Пирог: корка по краю, черничная начинка сверху.
            let crust = shaded_mask(&PIE, x, y, [200, 140, 70], 3200);
            let inside = (3..=12).contains(&x) && (6..=9).contains(&y);
            return if crust[3] > 0 && inside {
                opaque(tint([70, 45, 110], 0.85 + 0.25 * noise(x, y, 3300)))
            } else {
                crust
            };
        }
    };
    shaded_mask(rows, x, y, color, 3000 + texture.layer())
}

fn stone(x: u32, y: u32) -> [u8; 3] {
    let spot = if noise(x, y, 100) > 0.88 { 0.75 } else { 1.0 };
    tint(
        STONE,
        (0.82 + 0.3 * noise(x, y, TextureId::Stone.layer())) * spot,
    )
}

/// Камень с вкраплениями цветных крупинок.
fn ore(x: u32, y: u32, color: [u8; 3]) -> [u8; 4] {
    let cluster = noise(x / 2, y / 2, color[0] as u32 + 1100) > 0.72;
    let speck = noise(x, y, color[1] as u32 + 1200) > 0.35;
    opaque(if cluster && speck {
        tint(color, 0.85 + 0.25 * noise(x, y, 1300))
    } else {
        stone(x, y)
    })
}

fn log_top(x: u32, y: u32, size: u32, n: f32) -> [u8; 3] {
    let edge = x == 0 || y == 0 || x == size - 1 || y == size - 1;
    if edge {
        return tint(BARK, 0.75 + 0.2 * n);
    }
    let center = (size - 1) as f32 / 2.0;
    let distance = (x as f32 - center).hypot(y as f32 - center);
    let ring = if ((distance * 0.9) as u32).is_multiple_of(2) {
        WOOD_LIGHT
    } else {
        WOOD_DARK
    };
    tint(ring, 0.92 + 0.12 * n)
}

/// Листва с просветами: около пятой части пикселей прозрачны.
fn leaves(color: [u8; 3], x: u32, y: u32, n: f32) -> [u8; 4] {
    if noise(x, y, 400 + color[1] as u32) > 0.8 {
        CLEAR
    } else {
        opaque(tint(color, 0.65 + 0.45 * n))
    }
}

/// Пучок стеблей на прозрачном фоне; с цветком — бутон наверху.
fn plant_stalks(x: u32, y: u32, size: u32, flower: Option<[u8; 3]>) -> [u8; 4] {
    if let Some(color) = flower {
        let center = size / 2;
        let in_bloom = (3..=6).contains(&y) && x + 2 >= center && x <= center + 1;
        if in_bloom {
            return opaque(tint(color, 0.9 + 0.15 * noise(x, y, 1400)));
        }
        let stem = x == center && y > 6;
        let leaf = y == 11 && (x + 1 == center || x == center + 1);
        return if stem || leaf {
            opaque(tint(GRASS, 0.8))
        } else {
            CLEAR
        };
    }

    // Стебель столбца `x` растёт снизу до случайной высоты.
    let stalk = hash(x, 0, 1500);
    let has_stalk = !stalk.is_multiple_of(3);
    let top = 3 + stalk % (size / 2);
    if has_stalk && y >= top {
        opaque(tint(GRASS, 0.7 + 0.35 * noise(x, y, 1600)))
    } else {
        CLEAR
    }
}

/// Кровать: красное одеяло, белая простыня с подушкой у изголовья, деревянная рама.
/// Верх: `y` — расстояние от изголовья; бок: `x` — расстояние от изголовья, строки 7–9 —
/// матрас, 10–12 — рама, ниже — ножки (см. `world::shape`, высота 9/16 на ножках 3/16).
fn bed(texture: TextureId, x: u32, y: u32, n: f32) -> [u8; 4] {
    const BLANKET: [u8; 3] = [168, 34, 38];
    const SHEET: [u8; 3] = [230, 230, 222];
    let blanket = |shade: f32| opaque(tint(BLANKET, shade * (0.92 + 0.1 * n)));
    let sheet = |shade: f32| opaque(tint(SHEET, shade * (0.96 + 0.05 * n)));
    let leg = opaque(tint(BARK, 0.65 + 0.1 * n));
    let edge = if x == 0 || x == 15 { 0.85 } else { 1.0 };
    // Бок и торцы: матрас сверху, рама, ножки.
    let side = |mattress: [u8; 4]| match y {
        0..=9 => mattress,
        10..=12 => opaque(planks(x, y, n)),
        _ => leg,
    };
    match texture {
        TextureId::BedHeadTop => {
            let pillow = (1..=6).contains(&y) && (2..=13).contains(&x);
            if pillow {
                let border = y == 6 || x == 2 || x == 13;
                opaque(tint([248, 248, 244], if border { 0.85 } else { 1.0 }))
            } else if y < 9 {
                sheet(edge)
            } else {
                blanket(edge * if y == 9 { 0.7 } else { 1.0 })
            }
        }
        TextureId::BedFootTop => blanket(edge * if y == 15 { 0.75 } else { 1.0 }),
        TextureId::BedHeadSide => side(if x < 9 { sheet(1.0) } else { blanket(1.0) }),
        TextureId::BedFootSide => side(blanket(if y == 9 { 0.75 } else { 1.0 })),
        TextureId::BedHeadEnd => side(sheet(edge)),
        TextureId::BedFootEnd => side(blanket(edge * if y == 9 { 0.75 } else { 1.0 })),
        // Иконка — кровать сбоку: подушка слева, одеяло, рама, ножки по краям.
        _ => match y {
            5..=8 if x < 4 => sheet(1.0),
            5..=8 => blanket(if y == 5 { 1.1 } else { 1.0 }),
            9..=10 => opaque(planks(x, y, n)),
            11..=13 if !(2..=13).contains(&x) => leg,
            _ => CLEAR,
        },
    }
}

/// Лестница, половины двери и иконки двери и забора.
fn woodwork(texture: TextureId, x: u32, y: u32, n: f32) -> [u8; 4] {
    let wood = |shade: f32| opaque(tint(WOOD_LIGHT, shade * (0.85 + 0.12 * n)));
    let frame = |x: u32, y: u32| x <= 1 || x >= 14 || y <= 1 || y >= 14;
    match texture {
        // Две тетивы и ступени через четыре пикселя.
        TextureId::Ladder => match (x, y % 4) {
            (2..=3 | 12..=13, _) => wood(0.8),
            (4..=11, 1..=2) => wood(1.0),
            _ => CLEAR,
        },
        TextureId::DoorLower => {
            if frame(x, y) {
                wood(0.7)
            } else {
                opaque(planks(x, y, n))
            }
        }
        // Окно 4 × 2 стекла в раме.
        TextureId::DoorUpper => {
            let glass = (3..=12).contains(&x)
                && (3..=12).contains(&y)
                && x != 7
                && x != 8
                && y != 7
                && y != 8;
            if glass {
                CLEAR
            } else if frame(x, y) || (3..=12).contains(&x) && (3..=12).contains(&y) {
                wood(0.7)
            } else {
                opaque(planks(x, y, n))
            }
        }
        // Дверь целиком: окно сверху.
        TextureId::DoorItem => match (x, y) {
            (4..=11, 0..=15) => {
                let glass = (6..=9).contains(&x) && (2..=6).contains(&y);
                if glass {
                    opaque([190, 220, 235])
                } else if x == 4 || x == 11 || y == 0 || y == 15 {
                    wood(0.7)
                } else {
                    wood(1.0)
                }
            }
            _ => CLEAR,
        },
        // Забор: два столба и две перекладины.
        _ => match (x, y) {
            (2..=4 | 11..=13, 1..=15) => wood(0.8),
            (0..=15, 4..=5 | 10..=11) => wood(1.0),
            _ => CLEAR,
        },
    }
}

/// Пашня, стадии пшеницы и иконки семян, пшеницы и хлеба.
fn farm(texture: TextureId, x: u32, y: u32, n: f32) -> [u8; 4] {
    let (fx, fy) = (x as f32 - 7.5, y as f32 - 7.5);
    match texture {
        TextureId::FarmlandTop | TextureId::FarmlandWetTop => {
            // Борозды: гребни светлее, канавки темнее; влажная — темнее целиком.
            let furrow = if y % 4 < 2 { 1.08 } else { 0.72 };
            let wet = if texture == TextureId::FarmlandWetTop {
                [0.58, 0.55, 0.52]
            } else {
                [1.0; 3]
            };
            opaque(tint_rgb(tint(dirt(x, y), furrow), wet))
        }
        TextureId::Seeds => sprite(&SEEDS_SPRITE, x, y, &[
            ('l', [150, 186, 84]),
            ('m', [104, 140, 52]),
            ('d', [62, 88, 32]),
        ]),
        TextureId::Wheat => sprite(&WHEAT_SPRITE, x, y, &[
            ('l', [236, 204, 104]),
            ('m', [204, 160, 62]),
            ('d', [140, 98, 36]),
            ('s', [150, 150, 66]),
            ('b', [112, 74, 38]),
        ]),
        TextureId::Bread => {
            // Буханка: вытянутый овал, корка темнее по краю, надрезы сверху.
            let (rx, ry) = (fx + fy * 0.3, fy - fx * 0.15 - 1.0);
            let shape = rx * rx / 40.0 + ry * ry / 12.0;
            if shape >= 1.0 {
                CLEAR
            } else if shape > 0.7 {
                opaque(tint([140, 82, 36], 0.9 + 0.15 * n))
            } else if ry < 0.0 && (rx as i32).rem_euclid(4) == 0 {
                opaque([210, 170, 110])
            } else {
                opaque(tint([185, 120, 55], 0.92 + 0.12 * n))
            }
        }
        _ => {
            // Стадия роста: стебли растут и желтеют, к концу — колосья.
            let stage = texture.layer() - TextureId::WheatStage0.layer();
            let grown = stage as f32 / 7.0;
            let column = x / 3;
            let height = 4 + stage * 11 / 7 - hash(column, 0, 2400) % 3;
            let top = 16u32.saturating_sub(height);
            if x % 3 == 2 || y < top {
                return CLEAR;
            }
            let green = [70.0, 150.0, 40.0];
            let ripe = [205.0, 175.0, 70.0];
            let color: [u8; 3] =
                std::array::from_fn(|i| (green[i] + (ripe[i] - green[i]) * grown) as u8);
            let head = stage >= 5 && y < top + 4;
            if head {
                opaque(tint(color, 0.8 + 0.2 * n))
            } else if x.is_multiple_of(3) {
                opaque(tint(color, 0.95 + 0.1 * n))
            } else {
                CLEAR
            }
        }
    }
}

fn planks(x: u32, y: u32, n: f32) -> [u8; 3] {
    // Четыре доски по высоте со швами и смещёнными стыками.
    let seam_row = y % 4 == 3;
    let seam_column = (x + (y / 4) * 5).is_multiple_of(16);
    let grain = 0.88 + 0.12 * noise(x, y / 4, 1800) + 0.06 * n;
    tint(
        WOOD_LIGHT,
        if seam_row || seam_column { 0.6 } else { grain },
    )
}

const HANDLE: [u8; 3] = [110, 78, 44];

/// Иконки материалов: палка, уголь, слитки, алмаз, яблоко.
fn item_icon(texture: TextureId, x: u32, y: u32) -> [u8; 4] {
    let (fx, fy) = (x as f32 - 7.5, y as f32 - 7.5);
    match texture {
        TextureId::Stick => {
            if x + y == 15 && (3..=12).contains(&x) {
                opaque(HANDLE)
            } else {
                CLEAR
            }
        }
        TextureId::Coal => {
            let inside = fx * fx * 0.9 + fy * fy * 1.2 < 26.0;
            if inside {
                opaque(tint([40, 40, 44], 0.7 + 0.6 * noise(x, y, 1900)))
            } else {
                CLEAR
            }
        }
        TextureId::IronIngot | TextureId::GoldIngot => {
            // Слиток — параллелограмм со светлой верхней гранью.
            let color = if texture == TextureId::IronIngot {
                [214, 214, 214]
            } else {
                [250, 210, 60]
            };
            let row = y as i32 - 5;
            let left = 2 + (5 - row).max(0) / 2;
            let inside = (0..6).contains(&row) && (x as i32) >= left && (x as i32) <= left + 10;
            if inside {
                opaque(tint(color, if row < 2 { 1.1 } else { 0.85 }))
            } else {
                CLEAR
            }
        }
        TextureId::Diamond => {
            let inside = fx.abs() + fy.abs() * 1.2 < 6.5;
            if inside {
                opaque(tint([90, 225, 215], 0.85 + 0.3 * (fx - fy).abs() / 10.0))
            } else {
                CLEAR
            }
        }
        TextureId::RawPorkchop
        | TextureId::CookedPorkchop
        | TextureId::RawBeef
        | TextureId::CookedBeef
        | TextureId::RawMutton
        | TextureId::CookedMutton
        | TextureId::RottenFlesh
        | TextureId::RawVenison
        | TextureId::CookedVenison
        | TextureId::RawDuck
        | TextureId::CookedDuck => {
            // Кусок мяса: овал с полосой жира и косточкой; цвет — по виду и прожарке.
            let (meat_color, fat_color) = match texture {
                TextureId::RawPorkchop => ([230, 120, 125], [250, 220, 215]),
                TextureId::RawBeef => ([190, 40, 40], [240, 200, 190]),
                TextureId::CookedBeef => ([110, 60, 35], [200, 150, 100]),
                TextureId::RawMutton => ([200, 70, 75], [235, 225, 205]),
                TextureId::CookedMutton => ([125, 70, 40], [215, 175, 125]),
                TextureId::RottenFlesh => ([120, 95, 55], [95, 120, 60]),
                TextureId::RawVenison => ([150, 35, 45], [220, 190, 180]),
                TextureId::CookedVenison => ([90, 45, 30], [180, 130, 90]),
                TextureId::RawDuck => ([225, 140, 130], [245, 225, 210]),
                TextureId::CookedDuck => ([170, 100, 50], [225, 185, 130]),
                _ => ([150, 85, 45], [225, 180, 120]),
            };
            let (rx, ry) = (fx + fy * 0.4, fy - fx * 0.3);
            let meat = rx * rx / 40.0 + ry * ry / 18.0 < 1.0;
            let fat = meat && (rx * rx / 40.0 + ry * ry / 18.0) > 0.65;
            let bone = (x == 13 || x == 14) && (10..=12).contains(&y);
            if bone {
                opaque([235, 230, 215])
            } else if fat {
                opaque(tint(fat_color, 0.95 + 0.1 * noise(x, y, 2100)))
            } else if meat {
                opaque(tint(meat_color, 0.85 + 0.25 * noise(x, y, 2100)))
            } else {
                CLEAR
            }
        }
        _ => {
            // Яблоко: красный круг с черенком.
            if (fx * fx + (fy - 1.0) * (fy - 1.0)) < 30.0 {
                opaque(tint([200, 30, 30], 0.85 + 0.2 * noise(x, y, 2000)))
            } else if x == 8 && (1..=3).contains(&y) {
                opaque(HANDLE)
            } else {
                CLEAR
            }
        }
    }
}

/// Пиксель-спрайт 16×16: символ строки — цвет из `palette`, `.` — прозрачно.
fn sprite(rows: &[&str; 16], x: u32, y: u32, palette: &[(char, [u8; 3])]) -> [u8; 4] {
    let c = rows[y as usize].as_bytes()[x as usize] as char;
    palette
        .iter()
        .find(|(key, _)| *key == c)
        .map_or(CLEAR, |(_, color)| opaque(*color))
}

/// Растения и кристаллы пещер: пещерная лиана (с ягодами), светящиеся ягоды, натёчные
/// шипы (сталактит — перевёрнутый сталагмит) и друза аметиста.
fn cave_plant(texture: TextureId, x: u32, y: u32) -> [u8; 4] {
    const VINE_LEAVES: [(char, [u8; 3]); 3] =
        [('g', [96, 150, 58]), ('m', [66, 112, 40]), ('d', [42, 76, 30])];
    const DRIPSTONE: [(char, [u8; 3]); 4] = [
        ('l', [176, 138, 104]),
        ('m', [140, 104, 76]),
        ('d', [104, 76, 56]),
        ('o', [78, 56, 42]),
    ];
    match texture {
        TextureId::CaveVine => sprite(&CAVE_VINE_SPRITE, x, y, &VINE_LEAVES),
        TextureId::CaveVineBerries => {
            // Ягоды 2×2 с бликом поверх стеблей.
            let berry = CAVE_BERRIES
                .iter()
                .find(|&&(bx, by)| (bx..bx + 2).contains(&x) && (by..by + 2).contains(&y));
            match berry {
                Some(&(bx, by)) if x == bx && y == by => opaque([255, 236, 150]),
                Some(_) => opaque([245, 170, 50]),
                None => sprite(&CAVE_VINE_SPRITE, x, y, &VINE_LEAVES),
            }
        }
        TextureId::GlowBerries => sprite(&GLOW_BERRIES_SPRITE, x, y, &[
            ('g', [80, 130, 50]),
            ('h', [255, 236, 150]),
            ('b', [245, 170, 50]),
            ('d', [190, 110, 30]),
        ]),
        TextureId::Stalagmite => sprite(&STALAGMITE_SPRITE, x, y, &DRIPSTONE),
        TextureId::Stalactite => sprite(&STALAGMITE_SPRITE, x, 15 - y, &DRIPSTONE),
        TextureId::AmethystCluster => sprite(&AMETHYST_SPRITE, x, y, &[
            ('l', [230, 190, 255]),
            ('m', [170, 110, 220]),
            ('o', [110, 60, 160]),
            ('d', [80, 45, 110]),
        ]),
        _ => CLEAR,
    }
}

/// Стебли пещерной лианы с листьями: свисают от верха клетки.
const CAVE_VINE_SPRITE: [&str; 16] = [
    "...gm.....mg....",
    "...mg.....gm....",
    "..gmd....dmg....",
    "...mg.....mg..g.",
    "...gm.....gm.gm.",
    "..dmg....gmd.mg.",
    "...mg.....mg.gm.",
    "...gm.....gm..mg",
    "..gmd....dmg..gm",
    "...mg.....mg..mg",
    "...gm.....gm.dmg",
    "..dmg.....mg..gm",
    "...mg....gmd..mg",
    "...gm.....mg..g.",
    "...mg.....gm....",
    "....g......m....",
];

/// Левые верхние углы ягод 2×2 на пещерной лиане.
const CAVE_BERRIES: [(u32, u32); 5] = [(1, 3), (10, 6), (13, 10), (2, 11), (9, 13)];

/// Гроздь светящихся ягод на стебле.
const GLOW_BERRIES_SPRITE: [&str; 16] = [
    "................",
    "................",
    "................",
    ".......gg.......",
    "......g..g......",
    ".....g....g.....",
    "....hb....hb....",
    "...hbbb..hbbb...",
    "...bbbd..bbbd...",
    "....bd....bd....",
    ".......hb.......",
    "......hbbb......",
    "......bbbd......",
    ".......bd.......",
    "................",
    "................",
];

/// Сталагмит: широкий у основания, остриё вверху, рядом — маленький шип.
const STALAGMITE_SPRITE: [&str; 16] = [
    "................",
    "................",
    ".......o........",
    ".......lo.......",
    "......olo.......",
    "......lmo.......",
    "......lmdo......",
    ".....olmdo......",
    ".....lmmdo...o..",
    ".....lmmdd..olo.",
    "....olmmddo.lmo.",
    "....lmmmddo.lmdo",
    "...olmmmdddolmdo",
    "...lmmmmdddolmmd",
    "..olmmmmmdddlmmd",
    "..lmmmmmmdddlmmd",
];

/// Друза аметиста: несколько кристаллов из общего основания.
const AMETHYST_SPRITE: [&str; 16] = [
    "................",
    "................",
    ".......l........",
    "......lmo.......",
    "......lmo...l...",
    "..l...lmo..lmo..",
    "..lm..lmmo.lmo..",
    "..lmo.lmmo.lmmo.",
    "..lmmolmmmolmmo.",
    "...lmolmmmolmo..",
    "...lmmlmmmolmo..",
    "....lmlmmmlmo...",
    "....lmmmmmmmo...",
    ".....lmmmmmo....",
    "......ddddd.....",
    "................",
];

/// Мотыга: лезвие с контуром поперёк верхнего конца рукояти, рукоять в два тона — как
/// инструменты пака. `o` — контур, `l`/`m` — светлая и основная грань навершия, `h`/`d` —
/// рукоять.
const HOE_SPRITE: [&str; 16] = [
    "................",
    "................",
    "...oooooooooo...",
    "..ollllllllllo..",
    "..ommmmmmmmmmo..",
    "..omooooooohdo..",
    "..omo.....hdo...",
    "...o.....hd.....",
    "........hd......",
    ".......hd.......",
    "......hd........",
    ".....hd.........",
    "....hd..........",
    "...hd...........",
    "..hd............",
    ".hd.............",
];

fn hoe_icon(texture: TextureId, x: u32, y: u32) -> [u8; 4] {
    let head = match texture.layer() - TextureId::WoodenHoe.layer() {
        0 => [168, 126, 70],
        1 => [136, 136, 136],
        2 => [222, 222, 222],
        _ => [96, 232, 222],
    };
    sprite(&HOE_SPRITE, x, y, &[
        ('o', tint(head, 0.42)),
        ('l', tint(head, 1.15)),
        ('m', tint(head, 0.85)),
        ('h', [137, 103, 62]),
        ('d', [86, 63, 37]),
    ])
}

/// Горсть семян: зёрна 2×2 со светлым верхом и тёмным низом.
const SEEDS_SPRITE: [&str; 16] = [
    "................",
    "................",
    ".........lm.....",
    "....lm...md.....",
    "....md......lm..",
    "............md..",
    ".......lm.......",
    "..lm...md.......",
    "..md........lm..",
    "............md..",
    ".....lm.........",
    ".....md...lm....",
    "..........md....",
    "...lm...........",
    "...md...........",
    "................",
];

/// Сноп пшеницы: колосья вверху справа, перевязь, стебли к нижнему левому углу.
const WHEAT_SPRITE: [&str; 16] = [
    "................",
    "...........dd...",
    "..........dlmd..",
    "........ddmlld..",
    ".......dlmlmmd..",
    "......dlmlmld...",
    ".....dmlmlmd....",
    "....dlmlmld.....",
    "....dmlmmd......",
    "....bbbdd.......",
    "...sbbs.........",
    "..s.ss..........",
    ".s.s.s..........",
    "s.s.s...........",
    ".s.s............",
    "s.s.............",
];

/// Иконки инструментов: рукоять по диагонали и навершие цвета материала.
fn tool_icon(texture: TextureId, x: i32, y: i32) -> [u8; 4] {
    // Мотыги — в конце таблицы текстур, вид 4.
    let (tier, kind) = if texture.layer() >= TextureId::WoodenHoe.layer() {
        (texture.layer() - TextureId::WoodenHoe.layer(), 4)
    } else {
        let index = texture.layer() - TextureId::WoodenPickaxe.layer();
        (index / 4, index % 4)
    };
    let head = match tier {
        0 => [160, 118, 64],
        1 => [132, 132, 132],
        2 => [225, 225, 225],
        _ => [95, 228, 218],
    };
    // t — вдоль рукояти (от нижнего левого угла −15 к верхнему правому +15),
    // s — поперёк неё (0 на диагонали).
    let t = x - y;
    let s = x + y - 15;

    let is_head = match kind {
        // Кирка: дуга поперёк рукояти у её верхнего конца.
        0 => s.abs() <= 7 && (t - (9 - s * s / 8)).abs() <= 1,
        // Топор: широкое лезвие с одной стороны рукояти.
        1 => (5..=11).contains(&t) && (1..=5).contains(&s),
        // Лопата: овальный ковш на конце.
        2 => {
            let (dx, dy) = (x as f32 - 11.5, y as f32 - 3.5);
            dx * dx + dy * dy < 7.0
        }
        // Мотыга: узкое лезвие поперёк рукояти, в одну сторону.
        4 => (8..=10).contains(&t) && (0..=5).contains(&s),
        // Меч: клинок вдоль рукояти и гарда поперёк.
        _ => ((0..=1).contains(&s) && (-3..=12).contains(&t)) || (t == -4 && s.abs() <= 3),
    };
    let handle_end = if kind == 3 { -4 } else { 6 };
    let is_handle = s == 0 && (-11..handle_end).contains(&t);

    if is_head {
        opaque(tint(head, 0.9 + 0.15 * noise(x as u32, y as u32, 2100)))
    } else if is_handle {
        opaque(HANDLE)
    } else {
        CLEAR
    }
}

fn dirt(x: u32, y: u32) -> [u8; 3] {
    let speck = noise(x, y, 101);
    let speck_factor = if speck > 0.93 {
        1.25
    } else if speck < 0.07 {
        0.7
    } else {
        1.0
    };
    tint(DIRT, (0.8 + 0.3 * noise(x, y, 1)) * speck_factor)
}

fn grass(x: u32, y: u32) -> [u8; 3] {
    tint(GRASS, 0.78 + 0.4 * noise(x, y, 2))
}

/// Покомпонентный множитель цвета.
fn tint_rgb(color: [u8; 3], factors: [f32; 3]) -> [u8; 3] {
    std::array::from_fn(|i| (color[i] as f32 * factors[i]).round().min(255.0) as u8)
}

fn tint(color: [u8; 3], factor: f32) -> [u8; 3] {
    color.map(|c| (c as f32 * factor).round().clamp(0.0, 255.0) as u8)
}

fn hash(x: u32, y: u32, salt: u32) -> u32 {
    let mut h =
        x.wrapping_mul(0x8da6_b343) ^ y.wrapping_mul(0xd816_3841) ^ salt.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^ (h >> 15)
}

/// Детерминированный шум в диапазоне `[0, 1]`.
fn noise(x: u32, y: u32, salt: u32) -> f32 {
    (hash(x, y, salt) & 0xffff) as f32 / 65535.0
}

/// Тёмные пиксели трещины (альфа — сила затемнения), прозрачные — нетронутая грань.
/// Ветви расходятся от центра; у пикселя ветви есть «порядок» (номер шага плюс задержка
/// ветви), стадия показывает пиксели с порядком меньше порога — трещины растут.
fn crack(stage: u32, x: u32, y: u32) -> [u8; 4] {
    let threshold = (stage + 1) as f32 * 1.9;
    match crack_order(x as i32, y as i32) {
        Some(order) if (order as f32) < threshold => {
            let shade = 24 + (hash(x, y, 5100) % 24) as u8;
            [shade, shade, shade, 210]
        }
        _ => CLEAR,
    }
}

/// Наименьший порядок ветви трещины, проходящей через пиксель.
fn crack_order(x: i32, y: i32) -> Option<u32> {
    const BRANCHES: u32 = 8;
    const STEPS: u32 = 10;
    let mut best: Option<u32> = None;
    for branch in 0..BRANCHES {
        let angle = (branch as f32 + 0.35 * (hash(branch, 0, 5200) % 100) as f32 / 100.0)
            * std::f32::consts::TAU
            / BRANCHES as f32;
        let (mut px, mut py) = (7.5f32, 7.5f32);
        // Ветви появляются по очереди: чётные раньше.
        let delay = (branch % 2) * 4 + branch / 2;
        for step in 0..STEPS {
            let wobble = ((hash(branch, step, 5300) % 100) as f32 / 100.0 - 0.5) * 1.4;
            let a = angle + wobble;
            px += a.cos();
            py += a.sin();
            if (px.floor() as i32, py.floor() as i32) == (x, y) {
                let order = delay + step;
                best = Some(best.map_or(order, |b| b.min(order)));
            }
        }
    }
    best
}

/// Клевер: серые листочки (окрашиваются по климату, как трава), между ними просветы.
fn clover(x: u32, y: u32) -> [u8; 4] {
    // Листочки — пятна 2×2 в сетке со сдвигом, примерно две трети клеток.
    let (cx, cy) = (x / 2, (y + (x / 4) % 2) / 2);
    if hash(cx, cy, 5400).is_multiple_of(3) {
        return CLEAR;
    }
    let vein = (x + y).is_multiple_of(5);
    let shade = 0.8 + 0.25 * noise(x, y, 5500) - if vein { 0.15 } else { 0.0 };
    opaque(tint([150, 150, 150], shade))
}

/// Гриб на ножке: шляпка цвета `cap` (у красного — белые точки), светлая ножка.
fn mushroom(x: u32, y: u32, cap: [u8; 3], dots: bool) -> [u8; 4] {
    let stem = (7..=8).contains(&x) && (10..=15).contains(&y);
    let cap_row = match y {
        5 => (6..=9).contains(&x),
        6 => (4..=11).contains(&x),
        7..=9 => (3..=12).contains(&x),
        _ => false,
    };
    if cap_row {
        if dots && hash(x, y, 5600).is_multiple_of(5) {
            return opaque([235, 230, 220]);
        }
        let shade = 0.85 + 0.2 * noise(x, y, 5700) - if y == 9 { 0.2 } else { 0.0 };
        opaque(tint(cap, shade))
    } else if stem {
        opaque(tint([225, 215, 195], 0.9 + 0.1 * noise(x, y, 5800)))
    } else {
        CLEAR
    }
}

/// Кувшинка сверху: круглый лист с вырезом-клином к центру и прожилками.
fn lily_pad(x: u32, y: u32) -> [u8; 4] {
    let (dx, dy) = (x as f32 - 7.5, y as f32 - 7.5);
    let notch = dx > 0.0 && dy.abs() < dx * 0.35;
    if dx * dx + dy * dy > 7.2 * 7.2 || notch {
        return CLEAR;
    }
    let vein = (x == 7 || y == 7 || x == y) && !hash(x, y, 6600).is_multiple_of(3);
    let shade = if vein { 1.15 } else { 0.8 + 0.25 * noise(x, y, 6700) };
    opaque(tint([60, 128, 44], shade))
}

/// Конус острием к краю текстуры: `from_tip` — сколько пикселей до острия (0–15),
/// `half` — полуширина у основания. Чуть неровный край, светлая грань слева.
fn spike(x: u32, y: u32, from_tip: u32, color: [u8; 3], half: f32) -> [u8; 4] {
    let width = 0.5 + half * from_tip as f32 / 15.0;
    let wobble = (noise(0, y / 2, 6100) - 0.5) * 0.8;
    let offset = x as f32 - 7.5 - wobble;
    if offset.abs() > width {
        return CLEAR;
    }
    let light = if offset < -width * 0.3 { 1.15 } else { 0.95 };
    opaque(tint(color, light * (0.85 + 0.2 * noise(x, y, 6200))))
}

/// Язык пламени во весь рост текстуры: широкий у основания, острый вверху; жёлтая
/// сердцевина, оранжевые и красные края. `None` — вне пламени.
fn flame(x: u32, y: u32) -> Option<[u8; 4]> {
    let height = 1.0 - y as f32 / 15.0;
    let width = 6.5 * (1.0 - height).powf(0.7) + 0.6;
    let jitter = (noise(x / 2, y / 3, 5900) - 0.5) * 2.5;
    let away = (x as f32 - 7.5).abs() + jitter * height;
    if away > width || y < 1 {
        return None;
    }
    let core = 1.0 - away / width;
    let color = if core > 0.55 && height < 0.75 {
        [255, 236, 140]
    } else if core > 0.25 {
        [250, 160, 40]
    } else {
        [215, 70, 25]
    };
    Some(opaque(color))
}

/// Иконка костра: два бревна накрест и пламя над ними.
fn campfire_icon(x: u32, y: u32) -> [u8; 4] {
    let (fx, fy) = (x as i32, y as i32);
    let log = (11..=14).contains(&fy) && ((fx - fy + 9).abs() <= 1 || (fx + fy - 24).abs() <= 1);
    if log && (1..=14).contains(&fx) {
        return opaque(tint(BARK, 0.8 + 0.25 * noise(x, y, 6000)));
    }
    // Пламя — вдвое уже, в верхних 12 рядах.
    if (4..12).contains(&x)
        && y <= 11
        && let Some(color) = flame((x - 4) * 2, y * 15 / 11)
    {
        return color;
    }
    CLEAR
}

const IRON: [u8; 3] = [62, 62, 68];

/// Декоративные блоки: фонарь, цепь, люк, книжная полка, бочка.
fn furnishing(texture: TextureId, x: u32, y: u32, n: f32) -> [u8; 4] {
    match texture {
        // Корпус фонаря — в столбцах 5–10 (как его параллелепипеды): железные рёбра по краям
        // и поперёк, между ними светящееся стекло; остальное прозрачно (иконка — сам фонарь).
        TextureId::Lantern => {
            if !(5..=10).contains(&x) || y < 2 {
                CLEAR
            } else if x == 5 || x == 10 || y == 2 || y == 8 || y == 15 {
                opaque(tint(IRON, 0.9 + 0.2 * n))
            } else {
                opaque(tint([255, 196, 92], 0.9 + 0.15 * noise(x, y, 6100)))
            }
        }
        // Звенья цепи в столбцах 7–8: светлее и темнее через ряд.
        TextureId::Chain => {
            if !(7..=8).contains(&x) {
                CLEAR
            } else {
                let link = (y / 2).is_multiple_of(2);
                opaque(tint([92, 92, 104], if link { 1.0 } else { 0.6 } + 0.1 * n))
            }
        }
        // Доски с двумя окошками.
        TextureId::Trapdoor => {
            let window = |c: u32| (3..=6).contains(&c) || (9..=12).contains(&c);
            if window(x) && window(y) {
                CLEAR
            } else {
                opaque(planks(x, y, n))
            }
        }
        // Полки — доски сверху, снизу и посередине, между ними корешки книг.
        TextureId::BookshelfSide => {
            if matches!(y, 0 | 1 | 7 | 8 | 14 | 15) {
                return opaque(planks(x, y, n));
            }
            let shelf = u32::from(y > 8);
            let color = match hash(x, shelf, 6200) % 6 {
                0 => [150, 40, 35],
                1 => [40, 80, 140],
                2 => [50, 110, 55],
                3 => [140, 110, 50],
                4 => [90, 50, 110],
                _ => [120, 85, 60],
            };
            let gap = hash(x, shelf, 6300).is_multiple_of(7);
            let top = if shelf == 0 { 2 } else { 9 } + hash(x, shelf, 6400) % 2;
            if gap || y < top {
                opaque(tint([45, 30, 20], 1.0))
            } else {
                opaque(tint(color, 0.85 + 0.2 * n))
            }
        }
        // Бочка: вертикальные доски с железными обручами.
        TextureId::BarrelSide => {
            if matches!(y, 2 | 3 | 12 | 13) {
                opaque(tint(IRON, 0.9 + 0.2 * n))
            } else {
                let seam = x.is_multiple_of(4);
                opaque(tint(WOOD_DARK, if seam { 0.7 } else { 0.85 + 0.25 * noise(x, y / 4, 6500) }))
            }
        }
        // Крышка: обод, доски и тёмная середина.
        TextureId::BarrelTop => {
            let (dx, dy) = (x as f32 - 7.5, y as f32 - 7.5);
            let radius = (dx * dx + dy * dy).sqrt();
            if radius > 6.5 {
                opaque(tint(IRON, 0.9 + 0.2 * n))
            } else if radius < 2.0 {
                opaque(tint([60, 42, 25], 1.0))
            } else {
                opaque(planks(x, y, n))
            }
        }
        _ => CLEAR,
    }
}
