//! Карта мира сверху прямо из генератора (без загрузки чанков): цвет поверхности, глубина воды
//! и светотень рельефа. В творческом режиме видно всё, в выживании — только разведанное
//! (`Exploration`) со значками построек.

use std::collections::HashMap;

use glam::{IVec2, Vec3};

use super::{
    block::BlockId,
    generation::{STRUCTURE_KINDS, SurfaceSample, TerrainGenerator},
    noise::hash2,
};

/// Сторона клетки разведки в блоках (столбец чанков).
pub const EXPLORE_CELL: i32 = 16;
/// Сторона области `ExploredRegion` в клетках: 16² = 256 бит.
const REGION_CELLS: i32 = 16;
/// Радиус разведки вокруг игрока на земле, блоков.
pub const EXPLORE_RADIUS: f32 = 56.0;
/// Сколько блоков радиуса добавляет каждый блок высоты над рельефом.
pub const EXPLORE_HEIGHT_GAIN: f32 = 2.0;
/// Больше этого радиуса не бывает (вершина горы, высокая башня).
pub const EXPLORE_MAX_RADIUS: f32 = 224.0;
/// Глубже стольких блоков под рельефом (пещера) игрок поверхность не видит.
pub const EXPLORE_UNDERGROUND: f32 = 6.0;

/// Область 16×16 клеток разведки: бит `z * 16 + x` — клетка разведана.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ExploredRegion {
    pub region: IVec2,
    pub bits: [u64; 4],
}

/// Разведанная часть мира — общая для всех игроков; клетки только добавляются.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Exploration {
    regions: HashMap<IVec2, [u64; 4]>,
}

impl Exploration {
    /// Клетка разведки блока `(x, z)`.
    pub fn cell_of(x: i32, z: i32) -> IVec2 {
        IVec2::new(x.div_euclid(EXPLORE_CELL), z.div_euclid(EXPLORE_CELL))
    }

    fn locate(cell: IVec2) -> (IVec2, usize) {
        let region = cell.div_euclid(IVec2::splat(REGION_CELLS));
        let local = cell - region * REGION_CELLS;
        (region, (local.y * REGION_CELLS + local.x) as usize)
    }

    pub fn is_explored(&self, cell: IVec2) -> bool {
        let (region, bit) = Self::locate(cell);
        self.regions
            .get(&region)
            .is_some_and(|bits| bits[bit / 64] & (1 << (bit % 64)) != 0)
    }

    /// Блок `(x, z)` разведан.
    pub fn block_explored(&self, x: i32, z: i32) -> bool {
        self.is_explored(Self::cell_of(x, z))
    }

    /// Отмечает клетку; `true` — она была новой.
    pub fn mark(&mut self, cell: IVec2) -> bool {
        let (region, bit) = Self::locate(cell);
        let word = &mut self.regions.entry(region).or_default()[bit / 64];
        let mask = 1 << (bit % 64);
        let new = *word & mask == 0;
        *word |= mask;
        new
    }

    /// Отмечает клетки, чья середина ближе `radius` к точке `(x, z)`; возвращает области, в
    /// которых появились новые клетки (целиком — для рассылки).
    pub fn reveal(&mut self, x: f32, z: f32, radius: f32) -> Vec<ExploredRegion> {
        let min = Self::cell_of((x - radius).floor() as i32, (z - radius).floor() as i32);
        let max = Self::cell_of((x + radius).ceil() as i32, (z + radius).ceil() as i32);
        let half = EXPLORE_CELL as f32 / 2.0;
        let mut changed = Vec::new();
        for cz in min.y..=max.y {
            for cx in min.x..=max.x {
                let middle_x = (cx * EXPLORE_CELL) as f32 + half;
                let middle_z = (cz * EXPLORE_CELL) as f32 + half;
                // Клетка, где стоит игрок, — всегда.
                let distance = (middle_x - x).hypot(middle_z - z);
                if distance > radius.max(half * std::f32::consts::SQRT_2) {
                    continue;
                }
                let cell = IVec2::new(cx, cz);
                if self.mark(cell) {
                    let (region, _) = Self::locate(cell);
                    if !changed.contains(&region) {
                        changed.push(region);
                    }
                }
            }
        }
        changed
            .into_iter()
            .map(|region| ExploredRegion {
                region,
                bits: self.regions[&region],
            })
            .collect()
    }

    /// Все области — новому игроку.
    pub fn regions(&self) -> Vec<ExploredRegion> {
        self.regions
            .iter()
            .map(|(&region, &bits)| ExploredRegion { region, bits })
            .collect()
    }

    /// Добавляет области с сервера (объединение).
    pub fn merge(&mut self, regions: &[ExploredRegion]) {
        for region in regions {
            let bits = self.regions.entry(region.region).or_default();
            for (word, new) in bits.iter_mut().zip(region.bits) {
                *word |= new;
            }
        }
    }

    /// Строки `rx rz w0 w1 w2 w3` (слова — шестнадцатеричные).
    pub fn serialize(&self) -> String {
        let mut regions: Vec<_> = self.regions.iter().collect();
        regions.sort_by_key(|(region, _)| (region.y, region.x));
        regions
            .into_iter()
            .map(|(region, bits)| {
                format!(
                    "{} {} {:x} {:x} {:x} {:x}\n",
                    region.x, region.y, bits[0], bits[1], bits[2], bits[3]
                )
            })
            .collect()
    }

    /// Разбор `serialize`; испорченные строки пропускаются.
    pub fn parse(text: &str) -> Self {
        let mut exploration = Self::default();
        for line in text.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let [x, z, words @ ..] = fields.as_slice() else {
                continue;
            };
            let (Ok(x), Ok(z)) = (x.parse(), z.parse()) else {
                continue;
            };
            let words: Vec<u64> = words
                .iter()
                .filter_map(|word| u64::from_str_radix(word, 16).ok())
                .collect();
            let Ok(bits) = <[u64; 4]>::try_from(words) else {
                continue;
            };
            exploration.merge(&[ExploredRegion {
                region: IVec2::new(x, z),
                bits,
            }]);
        }
        exploration
    }
}

/// Радиус разведки игрока, стоящего ногами в `feet` над рельефом высоты `ground`: выше — дальше
/// видно; в пещере — ничего.
pub fn explore_radius(feet: Vec3, ground: i32) -> Option<f32> {
    let above = feet.y - (ground + 1) as f32;
    if above < -EXPLORE_UNDERGROUND {
        return None;
    }
    Some((EXPLORE_RADIUS + above.max(0.0) * EXPLORE_HEIGHT_GAIN).min(EXPLORE_MAX_RADIUS))
}

/// Что показать: центр в блоках, блоков на пиксель и сторона картинки в пикселях.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapView {
    pub center: IVec2,
    pub scale: i32,
    pub size: u32,
}

impl MapView {
    /// Блок под пикселем `(px, py)`.
    pub fn block_at(&self, px: f32, py: f32) -> IVec2 {
        let half = self.size as f32 / 2.0;
        IVec2::new(
            self.center.x + ((px - half) * self.scale as f32).floor() as i32,
            self.center.y + ((py - half) * self.scale as f32).floor() as i32,
        )
    }

    /// Пиксель (дробный) блока `(x, z)` — обратное к `block_at`.
    pub fn pixel_of(&self, x: f32, z: f32) -> (f32, f32) {
        let half = self.size as f32 / 2.0;
        (
            (x - self.center.x as f32) / self.scale as f32 + half,
            (z - self.center.y as f32) / self.scale as f32 + half,
        )
    }
}

/// Цвет неразведанного: тёмная бумага с крупным зерном по клеткам разведки.
fn fog_color(block: IVec2) -> [f32; 3] {
    let cell = Exploration::cell_of(block.x, block.y);
    let grain = (hash2(0x006d_6170, cell.x, cell.y) % 9) as f32;
    [46.0 + grain, 41.0 + grain, 34.0 + grain]
}

fn base_color(sample: &SurfaceSample) -> [f32; 3] {
    if let Some(leaves) = sample.canopy {
        return match leaves {
            BlockId::SPRUCE_LEAVES => [40.0, 78.0, 55.0],
            BlockId::RED_LEAVES | BlockId::ORANGE_LEAVES => [150.0, 58.0, 38.0],
            BlockId::YELLOW_LEAVES => [186.0, 156.0, 48.0],
            _ => [48.0, 100.0, 38.0],
        };
    }
    match sample.top {
        BlockId::GRASS => [92.0, 145.0, 62.0],
        BlockId::SAND => [222.0, 206.0, 150.0],
        BlockId::SNOW => [238.0, 244.0, 250.0],
        BlockId::STONE | BlockId::ANDESITE => [128.0, 128.0, 128.0],
        BlockId::GRANITE => [150.0, 112.0, 98.0],
        BlockId::DIORITE => [190.0, 190.0, 186.0],
        BlockId::SANDSTONE => [214.0, 196.0, 140.0],
        BlockId::DRY_GRASS => [160.0, 150.0, 80.0],
        BlockId::PODZOL => [110.0, 80.0, 45.0],
        BlockId::MOSS_BLOCK => [88.0, 120.0, 50.0],
        BlockId::RED_SAND => [190.0, 103.0, 33.0],
        BlockId::TERRACOTTA | BlockId::ORANGE_TERRACOTTA => [160.0, 90.0, 55.0],
        BlockId::GRAVEL => [130.0, 122.0, 118.0],
        BlockId::PACKED_ICE | BlockId::ICE => [170.0, 200.0, 245.0],
        BlockId::BASALT => [70.0, 70.0, 76.0],
        BlockId::LAVA => [230.0, 100.0, 20.0],
        BlockId::OBSIDIAN => [30.0, 22.0, 42.0],
        BlockId::MUD => [80.0, 72.0, 64.0],
        BlockId::CLAY => [160.0, 166.0, 180.0],
        _ => [120.0, 110.0, 90.0],
    }
}

/// RGBA8 картинка `view.size²`. Строки считаются параллельно на всех ядрах. `fog` — видно
/// только разведанное (неразведанное генератор не считает).
pub fn render(generator: &TerrainGenerator, view: MapView, fog: Option<&Exploration>) -> Vec<u8> {
    let visible = |block: IVec2| fog.is_none_or(|fog| fog.block_explored(block.x, block.y));
    let size = view.size as usize;
    // Высоты с рамкой в пиксель — для светотени по соседям.
    let side = size + 1;
    let samples: Vec<SurfaceSample> = {
        let mut samples = Vec::with_capacity(side * side);
        let rows: Vec<Vec<SurfaceSample>> = std::thread::scope(|scope| {
            let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
            let chunk = side.div_ceil(threads);
            let handles: Vec<_> = (0..threads)
                .map(|thread| {
                    scope.spawn(move || {
                        let rows = (thread * chunk)..((thread + 1) * chunk).min(side);
                        rows.flat_map(|row| {
                            (0..side).map(move |column| {
                                let block = view.block_at(column as f32 - 1.0, row as f32 - 1.0);
                                if visible(block) {
                                    generator.surface_sample(block.x, block.y)
                                } else {
                                    HIDDEN
                                }
                            })
                        })
                        .collect::<Vec<_>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("поток карты"))
                .collect()
        });
        for row in rows {
            samples.extend(row);
        }
        samples
    };

    let mut pixels = Vec::with_capacity(size * size * 4);
    for row in 0..size {
        for column in 0..size {
            let here = &samples[(row + 1) * side + column + 1];
            let northwest = &samples[row * side + column];
            let block = view.block_at(column as f32, row as f32);
            let color = if !visible(block) {
                fog_color(block)
            } else if here.height < here.water {
                // Вода: чем глубже, тем темнее.
                let depth = (here.water - here.height) as f32;
                let t = (depth / 24.0).min(1.0);
                [60.0 - 30.0 * t, 110.0 - 55.0 * t, 200.0 - 60.0 * t]
            } else {
                // Светотень от света с северо-запада; на крупном масштабе мягче.
                // Сосед в тумане — без светотени.
                let slope = if northwest.top == HIDDEN.top {
                    0.0
                } else {
                    (here.height - northwest.height) as f32 / view.scale as f32
                };
                let shade = (1.0 + slope * 0.12).clamp(0.6, 1.35);
                base_color(here).map(|c| c * shade)
            };
            pixels.extend(color.map(|c| c.clamp(0.0, 255.0) as u8));
            pixels.push(255);
        }
    }
    draw_structure_marks(generator, view, &visible, &mut pixels);
    pixels
}

/// Отсчёт неразведанной точки: генератор её не считает.
const HIDDEN: SurfaceSample = SurfaceSample {
    height: 0,
    slab: false,
    top: BlockId::AIR,
    below: BlockId::AIR,
    deep: BlockId::AIR,
    canopy: None,
    water: 0,
};

/// Значок постройки 5×5: домик (крыша и стены), подземные постройки не видны.
const MARK: [&str; 5] = ["..#..", ".###.", "#####", ".#.#.", ".###."];

/// Значки разведанных построек на поверхности поверх картинки.
fn draw_structure_marks(
    generator: &TerrainGenerator,
    view: MapView,
    visible: &dyn Fn(IVec2) -> bool,
    pixels: &mut [u8],
) {
    let min = view.block_at(0.0, 0.0);
    let max = view.block_at(view.size as f32, view.size as f32);
    let size = view.size as i32;
    for (kind, center) in generator.structure_marks(min, max) {
        if !visible(center) {
            continue;
        }
        let tint = mark_color(STRUCTURE_KINDS[kind].name);
        let (px, py) = view.pixel_of(center.x as f32 + 0.5, center.y as f32 + 0.5);
        let (px, py) = (px.floor() as i32 - 2, py.floor() as i32 - 2);
        // Тёмная обводка на клетку вокруг значка, потом сам значок.
        for (dy, line) in MARK.iter().enumerate() {
            for (dx, mark) in line.bytes().enumerate() {
                if mark != b'#' {
                    continue;
                }
                for (ox, oy, color) in [
                    (-1, 0, [20, 16, 12]),
                    (1, 0, [20, 16, 12]),
                    (0, -1, [20, 16, 12]),
                    (0, 1, [20, 16, 12]),
                ] {
                    put(pixels, size, px + dx as i32 + ox, py + dy as i32 + oy, color, false);
                }
            }
        }
        for (dy, line) in MARK.iter().enumerate() {
            for (dx, mark) in line.bytes().enumerate() {
                if mark == b'#' {
                    put(pixels, size, px + dx as i32, py + dy as i32, tint, true);
                }
            }
        }
    }
}

/// Цвет значка по виду постройки.
fn mark_color(name: &str) -> [u8; 3] {
    match name {
        "watchtower" => [235, 200, 90],
        "ruins" => [170, 190, 150],
        "well" | "desert_well" => [120, 180, 235],
        "desert_temple" | "jungle_temple" => [240, 160, 70],
        "ruined_portal" => [170, 110, 230],
        "farm" => [200, 220, 90],
        _ => [235, 225, 205],
    }
}

/// Пиксель картинки; обводка (`over = false`) не закрашивает уже нарисованный значок.
fn put(pixels: &mut [u8], size: i32, x: i32, y: i32, color: [u8; 3], over: bool) {
    if !(0..size).contains(&x) || !(0..size).contains(&y) {
        return;
    }
    let at = ((y * size + x) * 4) as usize;
    if !over && pixels[at + 3] == 254 {
        return;
    }
    pixels[at..at + 3].copy_from_slice(&color);
    // Альфа 254 — метка «значок» (на экране не видна).
    pixels[at + 3] = if over { 254 } else { 255 };
}

/// Сохраняет RGBA8 картинку `size²` в PNG.
pub fn save_png(path: &std::path::Path, size: u32, pixels: &[u8]) -> std::io::Result<()> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, size, size);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(std::io::Error::other)?;
    writer
        .write_image_data(pixels)
        .map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_maps_back_to_block_around_center() {
        let view = MapView {
            center: IVec2::new(100, -50),
            scale: 4,
            size: 256,
        };
        assert_eq!(view.block_at(128.0, 128.0), IVec2::new(100, -50));
        assert_eq!(view.block_at(129.0, 128.0), IVec2::new(104, -50));
        let pixels = render(&TerrainGenerator::new(1), MapView { size: 8, ..view }, None);
        assert_eq!(pixels.len(), 8 * 8 * 4);
        let (px, py) = view.pixel_of(104.0, -50.0);
        assert_eq!(view.block_at(px, py), IVec2::new(104, -50));
    }

    #[test]
    fn reveal_marks_cells_in_radius_once() {
        let mut exploration = Exploration::default();
        let changed = exploration.reveal(8.0, 8.0, 40.0);
        assert_eq!(changed.len(), 4, "круг задевает четыре области вокруг нуля");
        assert!(exploration.block_explored(0, 0));
        assert!(exploration.block_explored(-30, 10));
        assert!(!exploration.block_explored(60, 0));
        assert!(!exploration.block_explored(-40, -40), "угол квадрата вне круга");
        assert!(exploration.reveal(8.0, 8.0, 40.0).is_empty(), "повторно — ничего нового");
        // Нулевой радиус — хотя бы клетка под ногами.
        let mut single = Exploration::default();
        single.reveal(-100.0, 300.0, 0.0);
        assert!(single.block_explored(-100, 300));
    }

    #[test]
    fn exploration_survives_text_and_merge() {
        let mut exploration = Exploration::default();
        exploration.reveal(-500.0, 1200.0, 100.0);
        let parsed = Exploration::parse(&exploration.serialize());
        assert_eq!(parsed, exploration);
        let mut client = Exploration::default();
        client.merge(&exploration.regions());
        assert_eq!(client, exploration);
        assert_eq!(Exploration::parse("мусор\n1 2 zz"), Exploration::default());
    }

    #[test]
    fn explore_radius_grows_with_height_and_stops_underground() {
        let ground = 70;
        let on_ground = explore_radius(Vec3::new(0.0, 71.0, 0.0), ground).unwrap();
        let on_tower = explore_radius(Vec3::new(0.0, 91.0, 0.0), ground).unwrap();
        assert_eq!(on_ground, EXPLORE_RADIUS);
        assert_eq!(on_tower, EXPLORE_RADIUS + 20.0 * EXPLORE_HEIGHT_GAIN);
        assert_eq!(
            explore_radius(Vec3::new(0.0, 400.0, 0.0), ground),
            Some(EXPLORE_MAX_RADIUS)
        );
        assert_eq!(explore_radius(Vec3::new(0.0, 50.0, 0.0), ground), None);
    }

    #[test]
    fn fogged_map_hides_unexplored_and_shows_explored() {
        let generator = TerrainGenerator::new(5);
        let view = MapView {
            center: IVec2::ZERO,
            scale: 1,
            size: 64,
        };
        let mut fog = Exploration::default();
        fog.mark(IVec2::ZERO);
        let fogged = render(&generator, view, Some(&fog));
        let open = render(&generator, view, None);
        let at = |pixels: &[u8], x: f32, y: f32| {
            let (px, py) = view.pixel_of(x, y);
            let index = ((py as usize) * 64 + px as usize) * 4;
            pixels[index..index + 3].to_vec()
        };
        // Разведанная клетка совпадает с открытой картой (кроме значков), чужая — туман.
        assert_eq!(at(&fogged, 8.0, 8.0), at(&open, 8.0, 8.0));
        let hidden = fog_color(IVec2::new(-20, -20)).map(|c| c as u8).to_vec();
        assert_eq!(at(&fogged, -20.0, -20.0), hidden);
    }

    /// Карта мира 1024×1024 по 4 блока на пиксель:
    /// `cargo test --release world_map -- --ignored` → `target/world-map.png`;
    /// `MAP_CENTER=x,z` и `MAP_SCALE=n` (блоков на пиксель) — другой участок.
    #[test]
    #[ignore]
    fn world_map() {
        let center = std::env::var("MAP_CENTER")
            .ok()
            .and_then(|value| {
                let (x, z) = value.split_once(',')?;
                Some(IVec2::new(x.trim().parse().ok()?, z.trim().parse().ok()?))
            })
            .unwrap_or(IVec2::ZERO);
        let scale = std::env::var("MAP_SCALE")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(4);
        let view = MapView {
            center,
            scale,
            size: 1024,
        };
        let started = std::time::Instant::now();
        let pixels = render(&TerrainGenerator::new(42), view, None);
        println!("карта за {:?}", started.elapsed());
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/world-map.png");
        save_png(&path, view.size, &pixels).unwrap();
        println!("карта: {}", path.display());
    }
}
