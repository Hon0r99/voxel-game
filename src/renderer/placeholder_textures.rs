//! Процедурные пиксельные текстуры-заглушки.
//! Заменятся загрузкой PNG из `assets/textures`, когда появятся настоящие текстуры.

use crate::world::block::TextureId;

const STONE: [u8; 3] = [125, 125, 125];
const DIRT: [u8; 3] = [134, 96, 67];
const GRASS: [u8; 3] = [93, 155, 52];
const SAND: [u8; 3] = [218, 204, 156];
const BARK: [u8; 3] = [104, 82, 50];
const WOOD_LIGHT: [u8; 3] = [176, 143, 88];
const WOOD_DARK: [u8; 3] = [150, 120, 72];
const LEAVES: [u8; 3] = [62, 124, 38];
const GRAVEL: [u8; 3] = [128, 120, 114];
const SNOW: [u8; 3] = [240, 246, 250];
const WATER: [u8; 3] = [52, 98, 196];
const WATER_ALPHA: u8 = 170;

/// RGBA8 sRGB-пиксели текстуры `size × size`.
pub fn generate(texture: TextureId, size: u32) -> Vec<u8> {
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let [r, g, b] = pixel(texture, x, y, size);
            let alpha = if texture == TextureId::Water {
                WATER_ALPHA
            } else {
                255
            };
            data.extend_from_slice(&[r, g, b, alpha]);
        }
    }
    data
}

fn pixel(texture: TextureId, x: u32, y: u32, size: u32) -> [u8; 3] {
    let n = noise(x, y, texture.layer());

    match texture {
        TextureId::Stone => {
            let spot = if noise(x, y, 100) > 0.88 { 0.75 } else { 1.0 };
            tint(STONE, (0.82 + 0.3 * n) * spot)
        }
        TextureId::Dirt => dirt(x, y),
        TextureId::GrassTop => grass(x, y),
        TextureId::GrassSide => {
            let grass_depth = 2 + hash(x, 0, 200) % 3;
            if y < grass_depth {
                grass(x, y)
            } else {
                dirt(x, y)
            }
        }
        TextureId::Sand => tint(SAND, 0.9 + 0.15 * n),
        TextureId::LogSide => tint(BARK, 0.7 + 0.25 * noise(x, 0, 300) + 0.15 * n),
        TextureId::LogTop => {
            let edge = x == 0 || y == 0 || x == size - 1 || y == size - 1;
            if edge {
                tint(BARK, 0.75 + 0.2 * n)
            } else {
                let center = (size - 1) as f32 / 2.0;
                let distance = (x as f32 - center).hypot(y as f32 - center);
                let ring = if ((distance * 0.9) as u32).is_multiple_of(2) {
                    WOOD_LIGHT
                } else {
                    WOOD_DARK
                };
                tint(ring, 0.92 + 0.12 * n)
            }
        }
        TextureId::Gravel => {
            let pebble = noise(x / 2, y / 2, 500);
            tint(GRAVEL, 0.7 + 0.45 * pebble + 0.1 * n)
        }
        TextureId::Snow => tint(SNOW, 0.93 + 0.07 * n),
        TextureId::Water => {
            let ripple = ((x as f32 * 0.8 + y as f32 * 0.4).sin() * 0.5 + 0.5) * 0.08;
            tint(WATER, 0.9 + ripple + 0.08 * n)
        }
        TextureId::Leaves => {
            let hole = if noise(x, y, 400) > 0.8 { 0.55 } else { 1.0 };
            tint(LEAVES, (0.65 + 0.45 * n) * hole)
        }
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
