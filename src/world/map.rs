//! Карта мира сверху прямо из генератора (без загрузки чанков): цвет поверхности, глубина воды
//! и светотень рельефа. Инструмент для настройки генерации и телепортов в творческом режиме.

use glam::IVec2;

use super::{
    block::BlockId,
    generation::{SurfaceSample, TerrainGenerator},
};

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
}

fn base_color(sample: &SurfaceSample) -> [f32; 3] {
    if let Some(leaves) = sample.canopy {
        return match leaves {
            BlockId::SPRUCE_LEAVES => [40.0, 78.0, 55.0],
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

/// RGBA8 картинка `view.size²`. Строки считаются параллельно на всех ядрах.
pub fn render(generator: &TerrainGenerator, view: MapView) -> Vec<u8> {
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
                                generator.surface_sample(block.x, block.y)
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
            let color = if here.height < here.water {
                // Вода: чем глубже, тем темнее.
                let depth = (here.water - here.height) as f32;
                let t = (depth / 24.0).min(1.0);
                [60.0 - 30.0 * t, 110.0 - 55.0 * t, 200.0 - 60.0 * t]
            } else {
                // Светотень от света с северо-запада; на крупном масштабе мягче.
                let slope = (here.height - northwest.height) as f32 / view.scale as f32;
                let shade = (1.0 + slope * 0.12).clamp(0.6, 1.35);
                base_color(here).map(|c| c * shade)
            };
            pixels.extend(color.map(|c| c.clamp(0.0, 255.0) as u8));
            pixels.push(255);
        }
    }
    pixels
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
        let pixels = render(&TerrainGenerator::new(1), MapView { size: 8, ..view });
        assert_eq!(pixels.len(), 8 * 8 * 4);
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
        let pixels = render(&TerrainGenerator::new(42), view);
        println!("карта за {:?}", started.elapsed());
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/world-map.png");
        save_png(&path, view.size, &pixels).unwrap();
        println!("карта: {}", path.display());
    }
}
