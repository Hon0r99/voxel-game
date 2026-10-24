//! Текстуры блоков и предметов из PNG в `assets/textures` (Pixel Perfection и отдельные файлы
//! других наборов, см. `assets/textures/LICENSE.md`). У каждой текстуры игры своё имя файла: пак меняется
//! заменой файлов. Чего нет на диске, рисует `placeholder_textures`.

use std::{io::Cursor, path::Path};

use crate::world::block::TextureId;

/// Каталог текстур относительно рабочего каталога игры.
pub const TEXTURES_DIR: &str = "assets/textures";

/// Откуда берётся текстура: файл и, для накладок с прозрачностью (руды, бок травы), —
/// текстура под ним; `tint` — множитель цвета (листва берёзы — осветлённая обычная).
struct Source {
    file: &'static str,
    under: Option<&'static str>,
    tint: [f32; 3],
    /// Не прозрачнее этого (вода пака почти прозрачна и сереет над песком).
    min_alpha: u8,
    /// Альфа результата — альфа накладки: маска окраски по климату (`Tint::Masked`).
    mask: bool,
    /// Лепестки (пиксели, где красного больше зелёного) перекрашиваются в этот цвет с
    /// сохранением светотени; стебель остаётся как есть.
    petals: Option<[u8; 3]>,
}

const fn file(file: &'static str) -> Option<Source> {
    Some(Source {
        file,
        under: None,
        tint: [1.0; 3],
        min_alpha: 0,
        mask: false,
        petals: None,
    })
}

const fn over(file: &'static str, under: &'static str) -> Option<Source> {
    Some(Source {
        file,
        under: Some(under),
        tint: [1.0; 3],
        min_alpha: 0,
        mask: false,
        petals: None,
    })
}

/// Накладка поверх `under`, окрашиваемая по климату: цвет — смесь, альфа — маска накладки.
const fn masked_over(file: &'static str, under: &'static str) -> Option<Source> {
    Some(Source {
        file,
        under: Some(under),
        tint: [1.0; 3],
        min_alpha: 0,
        mask: true,
        petals: None,
    })
}

const fn tinted(file: &'static str, tint: [f32; 3]) -> Option<Source> {
    Some(Source {
        file,
        under: None,
        tint,
        min_alpha: 0,
        mask: false,
        petals: None,
    })
}

/// Накладка с прозрачностью поверх `under`, сама накладка тонирована.
const fn tinted_over(file: &'static str, under: &'static str, tint: [f32; 3]) -> Option<Source> {
    Some(Source {
        file,
        under: Some(under),
        tint,
        min_alpha: 0,
        mask: false,
        petals: None,
    })
}

const fn tinted_at_least(file: &'static str, tint: [f32; 3], min_alpha: u8) -> Option<Source> {
    Some(Source {
        file,
        under: None,
        tint,
        min_alpha,
        mask: false,
        petals: None,
    })
}

const fn opaque_at_least(file: &'static str, min_alpha: u8) -> Option<Source> {
    Some(Source {
        file,
        under: None,
        tint: [1.0; 3],
        min_alpha,
        mask: false,
        petals: None,
    })
}

/// Цветок пака с лепестками другого цвета.
const fn recolored(file: &'static str, petals: [u8; 3]) -> Option<Source> {
    Some(Source {
        file,
        under: None,
        tint: [1.0; 3],
        min_alpha: 0,
        mask: false,
        petals: Some(petals),
    })
}

fn source(texture: TextureId) -> Option<Source> {
    use TextureId::*;
    match texture {
        GrassTop => file("grass_top.png"),
        GrassSide => masked_over("grass_side.png", "dirt.png"),
        Dirt => file("dirt.png"),
        Stone => file("stone.png"),
        Sand => file("sand.png"),
        LogTop => file("log_top.png"),
        LogSide => file("log_side.png"),
        Leaves => file("leaves.png"),
        Gravel => file("gravel.png"),
        Snow => file("snow.png"),
        Water => opaque_at_least("water.png", 190),
        Bedrock => file("bedrock.png"),
        CoalOre => over("ore_coal.png", "stone.png"),
        IronOre => over("ore_iron.png", "stone.png"),
        GoldOre => over("ore_gold.png", "stone.png"),
        DiamondOre => over("ore_diamond.png", "stone.png"),
        SandstoneTop | SandstoneSide => file("sandstone.png"),
        BirchLogSide => file("birch_log.png"),
        // Своей листвы берёзы в паке нет (осина — осенняя): светлее и желтее дуба.
        BirchLeaves => tinted("leaves.png", [1.35, 1.3, 0.8]),
        SpruceLogSide => file("spruce_log.png"),
        SpruceLeaves => file("spruce_leaves.png"),
        CactusTop => file("cactus_top.png"),
        CactusSide => file("cactus_side.png"),
        TallGrass => file("tall_grass.png"),
        YellowFlower => file("dandelion.png"),
        RedFlower => file("rose.png"),
        Lava => file("lava.png"),
        Cobblestone => file("cobblestone.png"),
        Planks => file("planks.png"),
        CraftingTableTop => file("crafting_table_top.png"),
        CraftingTableSide => file("crafting_table_side.png"),
        Stick => file("stick.png"),
        Coal => file("coal.png"),
        IronIngot => file("iron_ingot.png"),
        GoldIngot => file("gold_ingot.png"),
        Diamond => file("diamond.png"),
        Apple => file("apple.png"),
        WoodenPickaxe => file("wooden_pickaxe.png"),
        WoodenAxe => file("wooden_axe.png"),
        WoodenShovel => file("wooden_shovel.png"),
        WoodenSword => file("wooden_sword.png"),
        StonePickaxe => file("stone_pickaxe.png"),
        StoneAxe => file("stone_axe.png"),
        StoneShovel => file("stone_shovel.png"),
        StoneSword => file("stone_sword.png"),
        IronPickaxe => file("iron_pickaxe.png"),
        IronAxe => file("iron_axe.png"),
        IronShovel => file("iron_shovel.png"),
        IronSword => file("iron_sword.png"),
        DiamondPickaxe => file("diamond_pickaxe.png"),
        DiamondAxe => file("diamond_axe.png"),
        DiamondShovel => file("diamond_shovel.png"),
        DiamondSword => file("diamond_sword.png"),
        Torch => file("torch.png"),
        ChestTop => file("chest_top.png"),
        ChestSide => file("chest_side.png"),
        FurnaceFront => file("furnace_front.png"),
        FurnaceFrontLit => file("furnace_front_lit.png"),
        Wool => file("wool.png"),
        // Кровать в паке — одна половина в цельном стиле Luanti; две половины с ножками
        // рисуются процедурно.
        BedHeadTop | BedHeadSide | BedFootTop | BedFootSide | BedHeadEnd | BedFootEnd | BedItem => {
            None
        }
        // Мотыг, пшеницы и пашни в паке нет — процедурные.
        WoodenHoe | StoneHoe | IronHoe | DiamondHoe | Seeds | Wheat | Bread | FarmlandTop
        | FarmlandWetTop | WheatStage0 | WheatStage1 | WheatStage2 | WheatStage3 | WheatStage4
        | WheatStage5 | WheatStage6 | WheatStage7 => None,
        // Мяса в паке нет — из unused-textures (Malcolm Riley, CC BY 4.0).
        RawPorkchop => file("raw_porkchop.png"),
        CookedPorkchop => file("cooked_porkchop.png"),
        RawBeef => file("raw_beef.png"),
        CookedBeef => file("cooked_beef.png"),
        // Баранины и гнилой плоти нет и там — тонированная говядина.
        RawMutton => tinted("raw_beef.png", [1.05, 1.25, 1.2]),
        CookedMutton => tinted("cooked_beef.png", [1.12, 1.05, 0.95]),
        RottenFlesh => tinted("raw_beef.png", [0.75, 1.35, 0.55]),
        // Оленина темнее говядины.
        RawVenison => tinted("raw_beef.png", [0.82, 0.72, 0.75]),
        CookedVenison => tinted("cooked_beef.png", [0.8, 0.72, 0.68]),
        // Смолы в пакете нет — процедурная капля.
        Resin => None,
        // Ресурсы биомов — файлы пака; пирог — тонированный хлеб, тропа — светлая земля.
        Bricks => file("bricks.png"),
        BrickItem => file("brick.png"),
        ClayBall => file("clay_ball.png"),
        Bone => file("bone.png"),
        BoneMeal => file("bone_meal.png"),
        BoneBlockSide => file("bone_block_side.png"),
        BoneBlockTop => file("bone_block_top.png"),
        BerryBush => file("berry_bush.png"),
        BerryBushRipe => over("berry_overlay.png", "berry_bush.png"),
        Blueberries => file("blueberries.png"),
        PathTop => tinted("dirt.png", [1.2, 1.08, 0.8]),
        BerryPie => None,
        // Утятина светлее свинины.
        RawDuck => tinted("raw_porkchop.png", [1.05, 0.95, 0.85]),
        CookedDuck => tinted("cooked_porkchop.png", [1.1, 1.0, 0.85]),
        // Метка — комок глины, тонированный в янтарный свет.
        GlowMark => tinted("clay_ball.png", [1.8, 1.3, 0.35]),
        // Спальника тоже — процедурный скатанный рулон.
        Bedroll => None,
        // Особое снаряжение — процедурные силуэты.
        DivingHelmet | ObsidianBoots | Glider => None,
        // Стекло пака — окно в деревянной раме; процедурное ближе к классике.
        Glass => None,
        // Пород и поверхностей биомов в паке нет — они взяты из других CC-наборов
        // (см. `assets/textures/LICENSE.md`) или получены тонированием близких текстур пака (гладкий снег — основа для глины и терракоты, кора ели — для
        // столбчатого базальта).
        Granite => tinted("stone.png", [1.25, 0.92, 0.82]),
        Diorite => tinted("stone.png", [1.45, 1.45, 1.42]),
        Andesite => tinted("stone.png", [0.86, 0.89, 0.95]),
        Deepslate => file("deepslate.png"),
        Clay => tinted("snow.png", [0.62, 0.66, 0.74]),
        Terracotta => tinted("snow.png", [0.63, 0.39, 0.27]),
        WhiteTerracotta => tinted("snow.png", [0.87, 0.73, 0.65]),
        OrangeTerracotta => tinted("snow.png", [0.67, 0.35, 0.15]),
        YellowTerracotta => tinted("snow.png", [0.77, 0.55, 0.14]),
        RedTerracotta => tinted("snow.png", [0.59, 0.25, 0.19]),
        BrownTerracotta => tinted("snow.png", [0.32, 0.21, 0.15]),
        RedSand => tinted("sand.png", [1.1, 0.65, 0.4]),
        BasaltTop => tinted("stone.png", [0.42, 0.42, 0.46]),
        BasaltSide => tinted("spruce_log.png", [0.75, 1.1, 1.55]),
        Ice => tinted_at_least("water.png", [3.0, 1.9, 1.6], 170),
        PackedIce => tinted("snow.png", [0.72, 0.85, 1.0]),
        PodzolTop => tinted("dirt.png", [0.72, 0.56, 0.42]),
        Mud => file("mud.png"),
        DryGrassTop => tinted("grass_top.png", [2.2, 1.15, 1.3]),
        DryGrassSide => tinted_over("grass_side.png", "dirt.png", [2.2, 1.15, 1.3]),
        AcaciaLogSide => file("acacia_log.png"),
        AcaciaLeaves => tinted("leaves.png", [1.6, 1.2, 0.45]),
        DarkOakLogSide => tinted("log_side.png", [0.6, 0.52, 0.45]),
        DarkOakLeaves => tinted("leaves.png", [0.7, 0.85, 0.65]),
        JungleLogSide => tinted("log_side.png", [1.15, 1.0, 0.7]),
        JungleLeaves => tinted("leaves.png", [0.85, 1.25, 0.7]),
        PalmLeaves => tinted("leaves.png", [1.1, 1.35, 0.8]),
        // Осенней листвы в паке нет — сильно тонированная зелёная.
        RedLeaves => tinted("leaves.png", [3.5, 0.5, 0.6]),
        OrangeLeaves => tinted("leaves.png", [4.1, 1.08, 0.6]),
        YellowLeaves => tinted("leaves.png", [4.2, 1.75, 1.0]),
        MossyCobblestone => tinted("cobblestone.png", [0.85, 1.12, 0.78]),
        Fern => tinted("tall_grass.png", [0.75, 1.0, 0.8]),
        DeadBush => file("dead_bush.png"),
        // Дверь пака — развёртка модели Luanti; лицевые половины вырезаны в 16×16.
        Ladder => file("ladder.png"),
        DoorLower => file("door_lower.png"),
        DoorUpper => file("door_upper.png"),
        DoorItem => file("door_item.png"),
        // Иконки забора в паке нет (у Luanti она рисуется из модели) — процедурная.
        FenceItem => None,
        // Трещины — процедурные: в наборе файлов пака их нет.
        Crack0 | Crack1 | Crack2 | Crack3 | Crack4 | Crack5 | Crack6 | Crack7 | Crack8 | Crack9 => {
            None
        }
        // Мелочи на земле в наборе файлов пака нет — процедурные.
        Clover | BrownMushroom | RedMushroom => None,
        // Пламени и иконки костра в наборе файлов пака нет.
        CampfireFlame | CampfireItem => None,
        // Декоративных блоков в наборе файлов пака нет — процедурные.
        Lantern | Chain | Trapdoor | BookshelfSide | BarrelTop | BarrelSide => None,
        Obsidian | Bucket | WaterBucket | LavaBucket => None,
        // Сосульки, светящегося гриба и кувшинки в паке нет — процедурные.
        Icicle | GlowMushroom | LilyPad => None,
        // Новые цветы — цветы пака с перекрашенными лепестками.
        Cornflower => recolored("dandelion.png", [70, 105, 225]),
        Daisy => recolored("dandelion.png", [238, 236, 226]),
        Bellflower => recolored("rose.png", [140, 85, 205]),
        Tulip => recolored("rose.png", [240, 125, 40]),
        // Кожи и брони в наборе файлов пака нет — процедурные.
        Leather | LeatherHelmet | LeatherChestplate | LeatherLeggings | LeatherBoots
        | GoldHelmet | GoldChestplate | GoldLeggings | GoldBoots | IronHelmet | IronChestplate
        | IronLeggings | IronBoots | DiamondHelmet | DiamondChestplate | DiamondLeggings
        | DiamondBoots => None,
        // Мха, лиан, натёчного камня и аметиста в паке нет: блоки — тонированные текстуры
        // пака, лианы с ягодами, шипы и друзы — процедурные спрайты.
        MossBlock => tinted("grass_top.png", [0.95, 1.05, 0.55]),
        Vine => tinted("leaves.png", [0.85, 1.1, 0.75]),
        DripstoneBlock => tinted("stone.png", [1.1, 0.9, 0.72]),
        Calcite => tinted("stone.png", [1.65, 1.62, 1.55]),
        AmethystBlock => tinted("stone.png", [1.15, 0.8, 1.55]),
        CaveVine | CaveVineBerries | GlowBerries | Stalagmite | Stalactite | AmethystCluster => {
            None
        }
    }
}

/// Файлы не из основного пака — из других наборов (`assets/textures/LICENSE.md`, «Другие
/// источники»): их и процедурные текстуры подтягивает к паку `palette`.
pub const FOREIGN_FILES: [&str; 8] = [
    "raw_porkchop.png",
    "cooked_porkchop.png",
    "raw_beef.png",
    "cooked_beef.png",
    "deepslate.png",
    "mud.png",
    "dead_bush.png",
    "acacia_log.png",
];

/// Откуда пиксели слоя.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Основной пак (и тонированные текстуры из него).
    Pack,
    /// Файл другого набора (`FOREIGN_FILES`).
    Foreign,
    /// Нарисован кодом (`placeholder_textures`).
    Procedural,
}

pub fn origin(texture: TextureId) -> Origin {
    match source(texture) {
        None => Origin::Procedural,
        Some(source) if FOREIGN_FILES.contains(&source.file) => Origin::Foreign,
        Some(_) => Origin::Pack,
    }
}

/// RGBA8 sRGB-пиксели текстуры `size × size` из каталога `dir`; `None` — у текстуры нет
/// файла или он не читается (тогда берётся процедурная).
#[cfg(test)]
pub fn load(dir: &Path, texture: TextureId, size: u32) -> Option<Vec<u8>> {
    load_layer(dir, texture, size).map(|layer| layer.pixels)
}

/// Слой текстуры из пака.
pub struct Layer {
    /// RGBA8 `size × size`.
    pub pixels: Vec<u8>,
    /// Альфа накладки по пикселю — у накладок поверх другой текстуры (руды); для карт
    /// материалов (`material_maps`).
    pub overlay: Option<Vec<u8>>,
}

/// Все слои по порядку `TextureId::ALL`: из пака, иначе процедурные
/// (`placeholder_textures`); `unify` — единая палитра (`palette::unify`). Второе — сколько
/// слоёв нашлось в паке.
pub fn load_all(dir: &Path, size: u32, unify: bool) -> (Vec<Layer>, usize) {
    let mut loaded = 0;
    let mut layers: Vec<Layer> = TextureId::ALL
        .into_iter()
        .map(|texture| match load_layer(dir, texture, size) {
            Some(layer) => {
                loaded += 1;
                layer
            }
            None => Layer {
                pixels: super::placeholder_textures::generate(texture, size),
                overlay: None,
            },
        })
        .collect();
    if unify {
        let mut pixels: Vec<Vec<u8>> =
            layers.iter_mut().map(|layer| std::mem::take(&mut layer.pixels)).collect();
        super::palette::unify(&mut pixels);
        for (layer, pixels) in layers.iter_mut().zip(pixels) {
            layer.pixels = pixels;
        }
    }
    (layers, loaded)
}

/// Как `load`, но с маской накладки.
pub fn load_layer(dir: &Path, texture: TextureId, size: u32) -> Option<Layer> {
    let source = source(texture)?;
    let read = |name: &str| match read_png(&dir.join(name), size) {
        Ok(pixels) => Some(pixels),
        Err(err) => {
            tracing::warn!("Текстура {name} не загружена: {err}");
            None
        }
    };
    let mut pixels = read(source.file)?;
    if let Some(color) = source.petals {
        recolor_petals(&mut pixels, color);
    }
    let overlay_alpha: Vec<u8> = pixels.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
    // Тонируется сам файл, а не основа под ним (бок сухой травы — на обычной земле).
    if source.tint != [1.0; 3] {
        for pixel in pixels.as_chunks_mut::<4>().0 {
            for (channel, factor) in pixel.iter_mut().zip(source.tint) {
                *channel = (*channel as f32 * factor).round().min(255.0) as u8;
            }
        }
    }
    if let Some(under) = source.under {
        let base = read(under)?;
        blend_over(&mut pixels, &base);
    }
    let overlay = source.under.map(|_| overlay_alpha);
    if source.mask {
        if let Some(alpha) = &overlay {
            for (pixel, alpha) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(alpha) {
                pixel[3] = *alpha;
            }
        }
        return Some(Layer { pixels, overlay });
    }
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel[3] = pixel[3].max(source.min_alpha);
    }
    Some(Layer { pixels, overlay })
}

/// Лепестки — непрозрачные пиксели, где красного больше зелёного, — в цвет `color`:
/// яркость пикселя относительно самого яркого лепестка сохраняется.
fn recolor_petals(pixels: &mut [u8], color: [u8; 3]) {
    let petal = |p: &[u8; 4]| p[3] > 0 && p[0] > p[1];
    let brightest = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| petal(p))
        .map(|p| p[0].max(p[1]).max(p[2]))
        .max()
        .unwrap_or(255)
        .max(1);
    for pixel in pixels.as_chunks_mut::<4>().0 {
        if petal(pixel) {
            let shade = pixel[0].max(pixel[1]).max(pixel[2]) as f32 / brightest as f32;
            for (channel, target) in pixel.iter_mut().zip(color) {
                *channel = (target as f32 * shade).round() as u8;
            }
        }
    }
}

/// Накладывает `top` поверх `base` по альфе (обе — RGBA8 одного размера).
fn blend_over(top: &mut [u8], base: &[u8]) {
    for (pixel, under) in top
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(base.as_chunks::<4>().0)
    {
        let alpha = pixel[3] as u32;
        for channel in 0..3 {
            pixel[channel] = ((pixel[channel] as u32 * alpha
                + under[channel] as u32 * (255 - alpha))
                / 255) as u8;
        }
        pixel[3] = pixel[3].max(under[3]);
    }
}

/// Читает PNG и приводит к RGBA8 `size × size`. Вертикальная полоса кадров анимации
/// (вода, лава) даёт первый кадр; другой размер масштабируется по ближайшему пикселю.
fn read_png(path: &Path, size: u32) -> Result<Vec<u8>, String> {
    let bytes = std::fs::read(path).map_err(|err| err.to_string())?;
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|err| err.to_string())?;
    let mut buffer =
        vec![0; reader.output_buffer_size().ok_or("слишком большой PNG")?];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|err| err.to_string())?;

    let channels = match info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Grayscale => 1,
        png::ColorType::Indexed => return Err("палитра не развернулась".into()),
    };
    let rgba = |x: u32, y: u32| -> [u8; 4] {
        let i = y as usize * info.line_size + x as usize * channels;
        match channels {
            4 => [buffer[i], buffer[i + 1], buffer[i + 2], buffer[i + 3]],
            3 => [buffer[i], buffer[i + 1], buffer[i + 2], 255],
            2 => [buffer[i], buffer[i], buffer[i], buffer[i + 1]],
            _ => [buffer[i], buffer[i], buffer[i], 255],
        }
    };

    // Квадратный кадр сверху: у полосы анимации ширина — сторона кадра.
    let frame = info.width.min(info.height);
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            pixels.extend_from_slice(&rgba(x * frame / size, y * frame / size));
        }
    }
    Ok(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_texture_file_loads() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(TEXTURES_DIR);
        for texture in TextureId::ALL {
            if source(texture).is_some() {
                let pixels =
                    load(&dir, texture, 16).unwrap_or_else(|| panic!("{texture:?} не загрузилась"));
                assert_eq!(pixels.len(), 16 * 16 * 4);
            }
        }
    }

    /// Василёк — одуванчик пака с синими лепестками: стебель зелёный, жёлтого не осталось.
    #[test]
    fn recolored_flower_keeps_stem_and_shading() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(TEXTURES_DIR);
        let pixels = load(&dir, TextureId::Cornflower, 16).expect("василёк");
        let opaque: Vec<&[u8; 4]> =
            pixels.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).collect();
        assert!(opaque.iter().any(|p| p[2] > p[0] && p[2] > p[1]), "нет синих лепестков");
        assert!(opaque.iter().any(|p| p[1] > p[0] && p[1] > p[2]), "нет зелёного стебля");
        let yellow: Vec<_> = opaque
            .iter()
            .filter(|p| u16::from(p[0]) > u16::from(p[2]) + 40)
            .collect();
        assert!(yellow.is_empty(), "остались жёлтые лепестки: {yellow:?}");
    }

    #[test]
    fn overlay_keeps_opaque_pixels_and_fills_holes() {
        let mut top = vec![10, 20, 30, 255, 0, 0, 0, 0];
        let base = [200, 200, 200, 255, 50, 60, 70, 255];
        blend_over(&mut top, &base);
        assert_eq!(top, vec![10, 20, 30, 255, 50, 60, 70, 255]);
    }
}
