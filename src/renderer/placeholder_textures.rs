//! Процедурные пиксельные текстуры-заглушки.
//! Заменятся загрузкой PNG из `assets/textures`, когда появятся настоящие текстуры.

use crate::world::block::TextureId;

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
        TextureId::GrassSide => {
            let grass_depth = 2 + hash(x, 0, 200) % 3;
            opaque(if y < grass_depth {
                grass(x, y)
            } else {
                dirt(x, y)
            })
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
        TextureId::Lava => {
            let heat = noise(x / 2, y / 2, 1000);
            opaque(tint(LAVA, 0.8 + 0.4 * heat))
        }
    }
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
