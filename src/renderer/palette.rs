//! Единая палитра: текстуры не из основного пака (файлы других наборов и процедурные)
//! подтягиваются к контрасту, насыщенности и оттенкам основного пака. Один проход при
//! загрузке, до карт материалов и мипов.

use std::collections::HashSet;

use super::texture_pack::{self, Origin};
use crate::world::block::{Surface, TextureId, Tint};

/// Во сколько раз самое большее меняются контраст и насыщенность слоя.
const MAX_GAIN: f32 = 2.5;
/// Доля, на которую угол оттенка пикселя поворачивается к оттенку ближайшего цвета пака
/// своей группы (насыщенность при этом не меняется).
const HUE_PULL: f32 = 0.5;
/// Насыщенность, ниже которой у цвета нет оттенка.
const MIN_HUE_CHROMA: f32 = 0.02;
/// Квантование палитры пака (шаг по светлоте и по осям оттенка Oklab).
const PALETTE_STEP: [f32; 2] = [0.02, 0.01];
/// Меньше стольких текстур пака в группе — сравнение с общей группой блоков.
const MIN_GROUP: usize = 4;

/// Цвет в Oklab: `l` — светлота, `a`, `b` — оттеночные оси.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lab {
    l: f32,
    a: f32,
    b: f32,
}

impl Lab {
    fn chroma(self) -> f32 {
        self.a.hypot(self.b)
    }
}

fn srgb_to_linear(value: u8) -> f32 {
    let c = value as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(value: f32) -> u8 {
    let c = value.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

fn to_lab(rgb: [u8; 3]) -> Lab {
    let [r, g, b] = rgb.map(srgb_to_linear);
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_99 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    Lab {
        l: 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        a: 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        b: 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    }
}

fn to_rgb(lab: Lab) -> [u8; 3] {
    let l = (lab.l + 0.396_337_78 * lab.a + 0.215_803_76 * lab.b).powi(3);
    let m = (lab.l - 0.105_561_346 * lab.a - 0.063_854_17 * lab.b).powi(3);
    let s = (lab.l - 0.089_484_18 * lab.a - 1.291_485_5 * lab.b).powi(3);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
    .map(linear_to_srgb)
}

/// Непрозрачные пиксели слоя в Oklab.
fn opaque_labs(pixels: &[u8]) -> Vec<Lab> {
    pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[3] >= 128)
        .map(|p| to_lab([p[0], p[1], p[2]]))
        .collect()
}

/// Статистика слоя: средняя светлота, её разброс (контраст) и средняя насыщенность.
#[derive(Clone, Copy, Debug)]
struct Stats {
    mean_l: f32,
    contrast: f32,
    chroma: f32,
}

fn stats(labs: &[Lab]) -> Option<Stats> {
    if labs.is_empty() {
        return None;
    }
    let n = labs.len() as f32;
    let mean_l = labs.iter().map(|c| c.l).sum::<f32>() / n;
    let contrast = (labs.iter().map(|c| (c.l - mean_l).powi(2)).sum::<f32>() / n).sqrt();
    let chroma = labs.iter().map(|c| c.chroma()).sum::<f32>() / n;
    Some(Stats {
        mean_l,
        contrast,
        chroma,
    })
}

/// С какими текстурами пака сравнивается слой: контраст и насыщенность камня и листвы
/// разные, общий диапазон ничего не говорит.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Stone,
    Masonry,
    Soil,
    Wood,
    Foliage,
    Items,
    /// Остальные блоки (ткань, кристаллы, снег, полированное) — и запасная группа.
    Blocks,
}

const GROUPS: usize = 7;

/// Группа слоя; `None` — слой не трогается и не служит образцом: окраска по климату в
/// шейдере (в текстуре — серое), светящееся, вода, трещины, слитное стекло.
fn group(texture: TextureId) -> Option<Group> {
    use TextureId::*;
    if texture.tint() != Tint::None
        || super::EMISSIVE_TEXTURES.contains(&texture)
        || texture.connects()
        || (0..10).any(|stage| TextureId::crack(stage) == texture)
        || matches!(texture, Water | Lava)
    {
        return None;
    }
    Some(match texture.surface() {
        Surface::Stone => Group::Stone,
        Surface::Masonry => Group::Masonry,
        Surface::Soil => Group::Soil,
        Surface::Wood => Group::Wood,
        Surface::Foliage => Group::Foliage,
        Surface::Plain => Group::Items,
        Surface::Polished | Surface::Cloth | Surface::Metal | Surface::Crystal | Surface::Snow => {
            Group::Blocks
        }
    })
}

/// Диапазон пака в группе: 5-й и 95-й перцентили контраста и насыщенности, палитра.
struct Reference {
    contrast: [f32; 2],
    chroma: [f32; 2],
    /// Пусто — оттенок не трогается.
    palette: Vec<Lab>,
}

fn percentiles(mut values: Vec<f32>) -> [f32; 2] {
    values.sort_by(f32::total_cmp);
    let at = |q: f32| {
        let x = q * (values.len() - 1) as f32;
        let (i, t) = (x.floor() as usize, x.fract());
        values[i] + (values[(i + 1).min(values.len() - 1)] - values[i]) * t
    };
    [at(0.05), at(0.95)]
}

fn reference(samples: &[(Stats, &[Lab])]) -> Reference {
    let mut seen = HashSet::new();
    let mut palette = Vec::new();
    for color in samples.iter().flat_map(|(_, labs)| labs.iter()) {
        let key = (
            (color.l / PALETTE_STEP[0]).round() as i32,
            (color.a / PALETTE_STEP[1]).round() as i32,
            (color.b / PALETTE_STEP[1]).round() as i32,
        );
        if seen.insert(key) {
            palette.push(*color);
        }
    }
    Reference {
        contrast: percentiles(samples.iter().map(|(s, _)| s.contrast).collect()),
        chroma: percentiles(samples.iter().map(|(s, _)| s.chroma).collect()),
        palette,
    }
}

/// Множитель, приводящий `value` в диапазон `range` (внутри диапазона — 1).
fn gain(value: f32, range: [f32; 2]) -> f32 {
    if value <= 0.0 {
        return 1.0;
    }
    (value.clamp(range[0], range[1]) / value).clamp(1.0 / MAX_GAIN, MAX_GAIN)
}

/// Подтягивает пиксели слоя к паку: светлота вокруг средней — к контрасту группы,
/// насыщенность — к её насыщенности, затем угол оттенка — к ближайшему цвету пака группы.
/// Альфа и средняя светлота не меняются.
fn harmonize(pixels: &mut [u8], reference: &Reference) {
    let Some(stats) = stats(&opaque_labs(pixels)) else {
        return;
    };
    let contrast = gain(stats.contrast, reference.contrast);
    let saturation = gain(stats.chroma, reference.chroma);
    for pixel in pixels.as_chunks_mut::<4>().0 {
        if pixel[3] == 0 {
            continue;
        }
        let mut color = to_lab([pixel[0], pixel[1], pixel[2]]);
        color.l = stats.mean_l + (color.l - stats.mean_l) * contrast;
        color.a *= saturation;
        color.b *= saturation;
        let chroma = color.chroma();
        // У почти серого пикселя оттенка нет — нечего и поворачивать.
        if chroma > MIN_HUE_CHROMA
            && let Some(nearest) = reference
                .palette
                .iter()
                .filter(|c| c.chroma() > MIN_HUE_CHROMA)
                .min_by(|x, y| distance(**x, color).total_cmp(&distance(**y, color)))
        {
            let from = color.b.atan2(color.a);
            let to = nearest.b.atan2(nearest.a);
            let turn = (to - from + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            let angle = from + turn * HUE_PULL;
            color.a = chroma * angle.cos();
            color.b = chroma * angle.sin();
        }
        let [r, g, b] = to_rgb(color);
        pixel[..3].copy_from_slice(&[r, g, b]);
    }
}

fn distance(x: Lab, y: Lab) -> f32 {
    (x.l - y.l).powi(2) + (x.a - y.a).powi(2) + (x.b - y.b).powi(2)
}

/// Единая палитра для всех слоёв (`layers[i]` — RGBA8 слоя `TextureId::ALL[i]`): образцы —
/// слои основного пака, подтягиваются слои других наборов и процедурные.
pub fn unify(layers: &mut [Vec<u8>]) {
    let labs: Vec<Vec<Lab>> = layers.iter().map(|pixels| opaque_labs(pixels)).collect();
    let mut samples: [Vec<(Stats, &[Lab])>; GROUPS] = Default::default();
    for (index, texture) in TextureId::ALL.into_iter().enumerate() {
        if texture_pack::origin(texture) != Origin::Pack {
            continue;
        }
        let (Some(group), Some(stats)) = (group(texture), stats(&labs[index])) else {
            continue;
        };
        samples[group as usize].push((stats, &labs[index]));
        if !matches!(group, Group::Foliage | Group::Items) {
            samples[Group::Blocks as usize].push((stats, &labs[index]));
        }
    }
    // Общая группа блоков разнородна, своего оттенка у неё нет: у красной ткани кровати
    // (в паке ткань только белая) оттенок чужих блоков увёл бы её в терракоту. Её слоям и
    // слоям малых групп — только контраст и насыщенность.
    let mut blocks = reference(&samples[Group::Blocks as usize]);
    blocks.palette.clear();
    let references: Vec<Option<Reference>> = samples
        .iter()
        .enumerate()
        .map(|(group, layers)| {
            (group != Group::Blocks as usize && layers.len() >= MIN_GROUP)
                .then(|| reference(layers))
        })
        .collect();
    for (index, texture) in TextureId::ALL.into_iter().enumerate() {
        if texture_pack::origin(texture) == Origin::Pack {
            continue;
        }
        let Some(group) = group(texture) else {
            continue;
        };
        let reference = references[group as usize].as_ref().unwrap_or(&blocks);
        harmonize(&mut layers[index], reference);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lab_round_trip_keeps_colors() {
        for rgb in [[0, 0, 0], [255, 255, 255], [200, 30, 40], [12, 140, 220], [90, 90, 10]] {
            let back = to_rgb(to_lab(rgb));
            for (a, b) in rgb.iter().zip(back) {
                assert!(a.abs_diff(b) <= 1, "{rgb:?} → {back:?}");
            }
        }
    }

    fn layer(colors: &[[u8; 3]]) -> Vec<u8> {
        (0..256)
            .flat_map(|i| {
                let [r, g, b] = colors[i % colors.len()];
                [r, g, b, 255]
            })
            .collect()
    }

    fn reference_of(layers: &[Vec<u8>]) -> Reference {
        let labs: Vec<Vec<Lab>> = layers.iter().map(|p| opaque_labs(p)).collect();
        let samples: Vec<(Stats, &[Lab])> = labs
            .iter()
            .map(|l| (stats(l).unwrap(), l.as_slice()))
            .collect();
        reference(&samples)
    }

    #[test]
    fn flat_layer_gains_contrast_of_the_pack() {
        let pack = reference_of(&[
            layer(&[[100, 80, 60], [150, 120, 90]]),
            layer(&[[90, 70, 50], [160, 130, 100]]),
        ]);
        let mut flat = layer(&[[120, 96, 72], [126, 101, 76]]);
        let before = stats(&opaque_labs(&flat)).unwrap();
        harmonize(&mut flat, &pack);
        let after = stats(&opaque_labs(&flat)).unwrap();
        assert!(after.contrast > before.contrast * 2.0, "{before:?} → {after:?}");
        assert!((after.mean_l - before.mean_l).abs() < 0.01);
    }

    #[test]
    fn layer_inside_the_pack_range_keeps_its_pixels_close() {
        let pixels = layer(&[[100, 80, 60], [150, 120, 90]]);
        let pack = reference_of(&[pixels.clone(), layer(&[[90, 70, 50], [160, 130, 100]])]);
        let mut same = pixels.clone();
        harmonize(&mut same, &pack);
        for (a, b) in pixels.iter().zip(&same) {
            assert!(a.abs_diff(*b) <= 2);
        }
    }

    #[test]
    fn transparent_pixels_stay_untouched() {
        let pack = reference_of(&[layer(&[[100, 80, 60], [150, 120, 90]])]);
        let mut pixels = layer(&[[10, 200, 240], [20, 180, 250]]);
        for p in pixels.as_chunks_mut::<4>().0.iter_mut().step_by(3) {
            *p = [1, 2, 3, 0];
        }
        harmonize(&mut pixels, &pack);
        for p in pixels.as_chunks::<4>().0.iter().step_by(3) {
            assert_eq!(*p, [1, 2, 3, 0]);
        }
    }

    #[test]
    fn foreign_and_procedural_layers_have_a_reference_group() {
        // Слои не из пака, которые трогает `unify`, сравниваются с непустой группой.
        let mut counts = [0usize; GROUPS];
        for texture in TextureId::ALL {
            if texture_pack::origin(texture) == Origin::Pack
                && let Some(group) = group(texture)
            {
                counts[group as usize] += 1;
            }
        }
        assert!(counts[Group::Blocks as usize] + counts[Group::Stone as usize] >= MIN_GROUP);
        for group in [Group::Stone, Group::Soil, Group::Wood, Group::Foliage, Group::Items] {
            assert!(counts[group as usize] >= MIN_GROUP, "{group:?}");
        }
    }

    #[test]
    fn foreign_files_are_listed_in_the_license() {
        let license = std::fs::read_to_string("assets/textures/LICENSE.md").unwrap();
        let others = license.split("## Другие источники").nth(1).unwrap();
        for file in texture_pack::FOREIGN_FILES {
            assert!(others.contains(&format!("| `{file}` |")), "{file}");
        }
        let listed = others.lines().filter(|line| line.starts_with("| `")).count();
        assert_eq!(listed, texture_pack::FOREIGN_FILES.len());
    }
}
