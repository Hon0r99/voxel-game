//! Карты материалов: рельеф, гладкость и высота пикселя для каждого слоя массива текстур.
//! Считаются из пикселей текстуры и поверхности `TextureId::surface` — своих файлов нет.
//! Формат тексела (`Rgba8Unorm`, линейный): R, G — наклон нормали по u и v (0.5 — плоско;
//! v растёт вниз по картинке), B — гладкость, A — высота. Пористость — на весь слой, в
//! `layer_flags` (`texture::LAYER_POROSITY_SHIFT`).

use crate::world::block::{Surface, TextureId, Tint};

/// Числа поверхности.
#[derive(Clone, Copy, Debug)]
pub struct Params {
    /// Во сколько раз наклон нормали больше перепада высоты между соседними текселями.
    pub relief: f32,
    /// Гладкость (0 — матовая, 1 — зеркальная) на средней высоте пикселя.
    pub smoothness: f32,
    /// Сколько воды впитывает (0 — нисколько: под дождём блестит; 1 — темнеет и матовая).
    pub porosity: f32,
}

pub const fn params(surface: Surface) -> Params {
    let (relief, smoothness, porosity) = match surface {
        Surface::Plain => (0.0, 0.0, 0.0),
        // Рельеф — только у текстур со швами и щелями: у природного камня, почвы, снега и
        // ткани пятна мелкие, и наклон каждого пикселя рассыпал пиксель-арт в шум.
        Surface::Stone => (0.0, 0.25, 0.2),
        Surface::Masonry => (1.2, 0.25, 0.3),
        Surface::Polished => (0.0, 0.6, 0.05),
        Surface::Soil => (0.0, 0.05, 0.9),
        Surface::Wood => (1.0, 0.15, 0.6),
        Surface::Foliage => (0.0, 0.2, 0.3),
        Surface::Cloth => (0.0, 0.02, 1.0),
        Surface::Metal => (0.5, 0.7, 0.0),
        Surface::Crystal => (0.4, 0.85, 0.0),
        Surface::Snow => (0.0, 0.3, 0.5),
    };
    Params {
        relief,
        smoothness,
        porosity,
    }
}

/// В слое с `LAYER_METAL` металл — пиксели глаже этого (камень вокруг крупинок — ≤ 0.31).
/// Порог живёт в block.wgsl; здесь — для тестов, которые его сверяют.
#[cfg(test)]
pub const METAL_MIN_SMOOTHNESS: f32 = 0.45;

/// Высота пикселя = 0.5 + разница его яркости со средней по слою × это число.
const HEIGHT_CONTRAST: f32 = 2.0;
/// Насколько пиксели накладки другой поверхности (крупинки руды) выше основы.
const OVERLAY_LIFT: f32 = 0.15;

/// Тексел карты во время расчёта мипов.
#[derive(Clone, Copy)]
struct Texel {
    /// Среднее единичных нормалей (в мипах короче 1 — по разбросу).
    normal: [f32; 3],
    height: f32,
    /// Квадрат параметра шероховатости GGX: α² = (1 − гладкость)⁴.
    alpha2: f32,
    /// Есть ли под текселем непрозрачные пиксели.
    solid: bool,
}

const FLAT: Texel = Texel {
    normal: [0.0, 0.0, 1.0],
    height: 0.5,
    alpha2: 1.0,
    solid: false,
};

/// Все мип-уровни слоя подряд (от `size` до 1), как уровни цветной текстуры. `color` —
/// RGBA8 слоя, `overlay` — альфа накладки (`texture_pack::Layer::overlay`).
pub fn layer_levels(texture: TextureId, color: &[u8], overlay: Option<&[u8]>, size: u32) -> Vec<u8> {
    let mut level = first_level(texture, color, overlay, size);
    let mut data = Vec::new();
    let mut size = size;
    loop {
        encode(&level, &mut data);
        if size == 1 {
            return data;
        }
        level = downsample(&level, size);
        size /= 2;
    }
}

/// Есть ли у слоя рельеф — у основы или у крупинок накладки (флаг `LAYER_RELIEF`).
pub fn has_relief(texture: TextureId) -> bool {
    params(texture.surface()).relief > 0.0
        || texture.overlay_surface().is_some_and(|surface| params(surface).relief > 0.0)
}

/// Есть ли в слое металл (флаг `LAYER_METAL`): в шейдере металл — гладкие пиксели такого
/// слоя (гладкость выше `METAL_MIN_SMOOTHNESS`).
pub fn has_metal(texture: TextureId) -> bool {
    texture.surface() == Surface::Metal || texture.overlay_surface() == Some(Surface::Metal)
}

/// Гладкость слоя на средней высоте — для слоёв без рельефа (`layer_flags`).
pub fn smoothness(texture: TextureId) -> f32 {
    params(texture.surface()).smoothness
}

/// Пористость слоя для `layer_flags`.
pub fn porosity(texture: TextureId) -> f32 {
    params(texture.surface()).porosity
}

fn first_level(texture: TextureId, color: &[u8], overlay: Option<&[u8]>, size: u32) -> Vec<Texel> {
    let count = (size * size) as usize;
    let base = texture.surface();
    if base == Surface::Plain {
        return vec![FLAT; count];
    }
    // У маски окраски (бок травы) альфа — не прозрачность.
    let masked = texture.tint() == Tint::Masked;
    let pixels = color.as_chunks::<4>().0;
    let solid: Vec<bool> = pixels.iter().map(|p| masked || p[3] >= 128).collect();
    let luma: Vec<f32> = pixels
        .iter()
        .map(|p| (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32) / 255.0)
        .collect();
    let solid_count = solid.iter().filter(|&&s| s).count().max(1);
    // В f64: у ровной текстуры разница со средним — ровно 0, высота — ровно середина.
    let mean = (luma.iter().zip(&solid).filter(|(_, s)| **s).map(|(l, _)| *l as f64).sum::<f64>()
        / solid_count as f64) as f32;
    // Пиксель накладки другой поверхности (крупинка руды).
    let grain_surface = texture.overlay_surface();
    let grain = |i: usize| grain_surface.is_some() && overlay.is_some_and(|alpha| alpha[i] >= 128);
    let surface = |i: usize| match grain_surface {
        Some(other) if grain(i) => other,
        _ => base,
    };

    let height: Vec<f32> = (0..count)
        .map(|i| {
            // Без рельефа (листва) — и без щелей: высота ровная.
            if params(surface(i)).relief == 0.0 {
                return 0.5;
            }
            let lift = if grain(i) { OVERLAY_LIFT } else { 0.0 };
            (0.5 + (luma[i] - mean) * HEIGHT_CONTRAST + lift).clamp(0.0, 1.0)
        })
        .collect();
    let size = size as i32;
    // Соседи по модулю: текстура повторяется. У прозрачного соседа высота своя — у края
    // листвы нет ложного обрыва.
    let at = |x: i32, y: i32, own: usize| {
        let i = (y.rem_euclid(size) * size + x.rem_euclid(size)) as usize;
        if solid[i] { height[i] } else { height[own] }
    };
    (0..count)
        .map(|i| {
            if !solid[i] {
                return FLAT;
            }
            let (x, y) = (i as i32 % size, i as i32 / size);
            let params = params(surface(i));
            // Собель: разность соседей, сглаженная поперёк — одиночный пиксель не дёргает
            // нормаль, а пятна и швы читаются как выпуклости.
            let du = (at(x + 1, y - 1, i) + 2.0 * at(x + 1, y, i) + at(x + 1, y + 1, i)
                - at(x - 1, y - 1, i) - 2.0 * at(x - 1, y, i) - at(x - 1, y + 1, i))
                / 8.0;
            let dv = (at(x - 1, y + 1, i) + 2.0 * at(x, y + 1, i) + at(x + 1, y + 1, i)
                - at(x - 1, y - 1, i) - 2.0 * at(x, y - 1, i) - at(x + 1, y - 1, i))
                / 8.0;
            let normal = normalize([-params.relief * du, -params.relief * dv, 1.0]);
            // Впадины чуть шероховатее выступов.
            let smoothness = (params.smoothness * (0.75 + 0.5 * height[i])).clamp(0.0, 1.0);
            Texel {
                normal,
                height: height[i],
                alpha2: (1.0 - smoothness).powi(4),
                solid: true,
            }
        })
        .collect()
}

/// Уменьшение вдвое: среднее по непрозрачным текселям (как цвет в `texture::downsample`).
/// Нормали складываются без нормировки — длина среднего хранит разброс для гладкости.
fn downsample(src: &[Texel], size: u32) -> Vec<Texel> {
    let half = size / 2;
    let mut dst = Vec::with_capacity((half * half) as usize);
    for y in 0..half {
        for x in 0..half {
            let texels = [(0, 0), (1, 0), (0, 1), (1, 1)]
                .map(|(dx, dy)| src[((y * 2 + dy) * size + x * 2 + dx) as usize]);
            let solid: Vec<Texel> = texels.into_iter().filter(|t| t.solid).collect();
            if solid.is_empty() {
                dst.push(FLAT);
                continue;
            }
            let n = solid.len() as f32;
            let mut normal = [0.0; 3];
            for texel in &solid {
                for (sum, value) in normal.iter_mut().zip(texel.normal) {
                    *sum += value / n;
                }
            }
            dst.push(Texel {
                normal,
                height: solid.iter().map(|t| t.height).sum::<f32>() / n,
                alpha2: solid.iter().map(|t| t.alpha2).sum::<f32>() / n,
                solid: true,
            });
        }
    }
    dst
}

fn encode(level: &[Texel], data: &mut Vec<u8>) {
    let unorm = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    for texel in level {
        let [x, y, z] = texel.normal;
        let length = (x * x + y * y + z * z).sqrt().max(1e-4);
        // Разброс нормалей под текселем делает блик шире (Toksvig): иначе вдали рельеф
        // мерцал бы искрами.
        let alpha2 = (texel.alpha2 + (1.0 - length) / length).min(1.0);
        let smoothness = if texel.solid { 1.0 - alpha2.powf(0.25) } else { 0.0 };
        data.extend_from_slice(&[
            unorm(0.5 + 0.5 * x),
            unorm(0.5 + 0.5 * y),
            unorm(smoothness),
            unorm(texel.height),
        ]);
    }
}

fn normalize([x, y, z]: [f32; 3]) -> [f32; 3] {
    let length = (x * x + y * y + z * z).sqrt();
    [x / length, y / length, z / length]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer::{placeholder_textures, texture_pack};

    const SIZE: u32 = 16;

    fn uniform(rgb: [u8; 3]) -> Vec<u8> {
        (0..SIZE * SIZE).flat_map(|_| [rgb[0], rgb[1], rgb[2], 255]).collect()
    }

    /// Первый уровень: (R, G, B, A) пикселя (x, y).
    fn texel(levels: &[u8], x: u32, y: u32) -> [u8; 4] {
        let i = ((y * SIZE + x) * 4) as usize;
        [levels[i], levels[i + 1], levels[i + 2], levels[i + 3]]
    }

    fn with_dark_column(column: u32) -> Vec<u8> {
        let mut pixels = uniform([130, 130, 130]);
        for y in 0..SIZE {
            let i = ((y * SIZE + column) * 4) as usize;
            pixels[i..i + 3].copy_from_slice(&[60, 60, 60]);
        }
        pixels
    }

    #[test]
    fn flat_texture_has_flat_normals() {
        let levels = layer_levels(TextureId::Stone, &uniform([120, 120, 120]), None, SIZE);
        for chunk in levels.as_chunks::<4>().0 {
            assert_eq!([chunk[0], chunk[1], chunk[3]], [128, 128, 128]);
        }
    }

    #[test]
    fn dark_seam_is_lower_and_slopes_toward_it() {
        let levels = layer_levels(TextureId::Cobblestone, &with_dark_column(8), None, SIZE);
        let seam = texel(&levels, 8, 4);
        let left = texel(&levels, 7, 4);
        let right = texel(&levels, 9, 4);
        assert!(seam[3] < left[3] && seam[3] < right[3]);
        // Нормаль наклонена под уклон — к шву.
        assert!(left[0] > 128 && right[0] < 128, "{left:?} {right:?}");
        assert_eq!(left[1], 128);
        assert!(seam[2] < left[2], "во впадине шероховатее");
    }

    #[test]
    fn relief_wraps_across_the_edge() {
        let levels = layer_levels(TextureId::Cobblestone, &with_dark_column(0), None, SIZE);
        assert!(texel(&levels, SIZE - 1, 3)[0] > 128);
        assert!(texel(&levels, 1, 3)[0] < 128);
    }

    #[test]
    fn plain_surfaces_are_flat_and_matte() {
        let levels = layer_levels(TextureId::Lava, &with_dark_column(5), None, SIZE);
        for chunk in levels.as_chunks::<4>().0 {
            assert_eq!(chunk, &[128, 128, 0, 128]);
        }
    }

    /// Уровни слоя по порядку: тексели (R, G, B, A) и сторона.
    fn levels_of(data: &[u8]) -> Vec<(Vec<[u8; 4]>, u32)> {
        let mut result = Vec::new();
        let (mut offset, mut size) = (0, SIZE);
        while size >= 1 {
            let bytes = (size * size * 4) as usize;
            result.push((data[offset..offset + bytes].as_chunks::<4>().0.to_vec(), size));
            offset += bytes;
            size /= 2;
        }
        assert_eq!(offset, data.len());
        result
    }

    fn pack_layer(texture: TextureId) -> (Vec<u8>, Option<Vec<u8>>) {
        let pack = std::path::Path::new(texture_pack::TEXTURES_DIR);
        match texture_pack::load_layer(pack, texture, SIZE) {
            Some(layer) => (layer.pixels, layer.overlay),
            None => (placeholder_textures::generate(texture, SIZE), None),
        }
    }

    /// Вдали наклон не круче, чем вблизи, и поверхность не глаже: усреднение не рождает
    /// новых бликов.
    #[test]
    fn mips_are_never_steeper_or_smoother() {
        let slope = |t: &[u8; 4]| {
            let (x, y) = (t[0] as f32 / 255.0 - 0.5, t[1] as f32 / 255.0 - 0.5);
            (x * x + y * y).sqrt()
        };
        for texture in [TextureId::Stone, TextureId::Cobblestone, TextureId::Planks, TextureId::IronOre] {
            let (color, overlay) = pack_layer(texture);
            let data = layer_levels(texture, &color, overlay.as_deref(), SIZE);
            let levels = levels_of(&data);
            for pair in levels.windows(2) {
                let (near, far) = (&pair[0].0, &pair[1].0);
                let max_slope = |level: &[[u8; 4]]| level.iter().map(slope).fold(0.0, f32::max);
                assert!(max_slope(far) <= max_slope(near) + 2.0 / 255.0, "{texture:?}");
                let mean_smooth = |level: &[[u8; 4]]| {
                    level.iter().map(|t| t[2] as f32).sum::<f32>() / level.len() as f32
                };
                assert!(mean_smooth(far) <= mean_smooth(near) + 1.0, "{texture:?}");
            }
        }
    }

    /// Шейдер отличает металл от камня в одном слое по порогу гладкости.
    #[test]
    fn metal_pixels_pass_the_threshold_and_stone_does_not() {
        let threshold = (METAL_MIN_SMOOTHNESS * 255.0) as u8;
        for texture in [TextureId::IronOre, TextureId::GoldOre] {
            let (color, overlay) = pack_layer(texture);
            let overlay = overlay.unwrap();
            let data = layer_levels(texture, &color, Some(&overlay), SIZE);
            for (i, alpha) in overlay.iter().enumerate() {
                let smoothness = data[i * 4 + 2];
                assert_eq!(*alpha >= 128, smoothness > threshold, "{texture:?} пиксель {i}");
            }
        }
        let (color, _) = pack_layer(TextureId::Chain);
        let data = layer_levels(TextureId::Chain, &color, None, SIZE);
        for (i, pixel) in color.as_chunks::<4>().0.iter().enumerate() {
            if pixel[3] >= 128 {
                assert!(data[i * 4 + 2] > threshold, "цепь, пиксель {i}");
            }
        }
    }

    #[test]
    fn ore_grains_are_smoother_than_stone() {
        for texture in [TextureId::IronOre, TextureId::GoldOre, TextureId::DiamondOre] {
            let (color, overlay) = pack_layer(texture);
            let overlay = overlay.expect("руда — накладка на камень");
            let data = layer_levels(texture, &color, Some(&overlay), SIZE);
            let (mut grain, mut stone) = (Vec::new(), Vec::new());
            for (i, alpha) in overlay.iter().enumerate() {
                let smoothness = data[i * 4 + 2] as f32;
                if *alpha >= 128 { grain.push(smoothness) } else { stone.push(smoothness) }
            }
            let mean = |values: &[f32]| values.iter().sum::<f32>() / values.len() as f32;
            assert!(mean(&grain) > mean(&stone) + 50.0, "{texture:?}");
        }
    }

    #[test]
    fn every_layer_has_full_mip_chain() {
        let expected: usize = (0..=SIZE.ilog2()).map(|level| ((SIZE >> level).pow(2) * 4) as usize).sum();
        for texture in TextureId::ALL {
            let (color, overlay) = pack_layer(texture);
            assert_eq!(layer_levels(texture, &color, overlay.as_deref(), SIZE).len(), expected);
            assert!((0.0..=1.0).contains(&porosity(texture)), "{texture:?}");
        }
    }
}
