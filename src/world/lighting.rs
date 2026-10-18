//! Освещение: два канала по 0–15, как в Minecraft.
//!
//! Небесный свет падает сверху вниз без ослабления в воздухе, затем растекается во все
//! стороны, теряя 1 за шаг (и ещё `light_filter` блока, через который проходит). Свет
//! от блоков (факелы, лава) растекается по тем же правилам от светящихся блоков.
//! Раз свет уходит не дальше 15 блоков, свет столбца зависит только от блоков его самого
//! и соседних столбцов — расчёт по региону 3×3 столбца точен и выполняется в рабочем потоке.
//! Насколько небесный свет ярок сейчас (день или ночь), решает шейдер.

use std::{collections::VecDeque, sync::Arc};

use glam::{IVec2, IVec3};

use super::{
    MAX_CHUNK_Y, MIN_CHUNK_Y, WORLD_HEIGHT, WORLD_HEIGHT_CHUNKS, WORLD_MIN_Y, World,
    chunk::{CHUNK_SIZE, CHUNK_VOLUME, Chunk, ChunkPos},
};

pub const MAX_LIGHT: u8 = 15;

/// Столбец с рамкой в один блок по X и Z: этого достаточно для мешей его секций.
const PADDED: usize = CHUNK_SIZE + 2;

/// Свет одного столбца вместе с рамкой в один блок из соседних столбцов.
/// Каждый байт — оба канала: младшие 4 бита — небо, старшие — свет от блоков.
/// Хранится по секциям высотой в чанк: однородная секция (открытое небо над рельефом,
/// темнота в толще камня) — один байт.
#[derive(Clone, PartialEq, Eq)]
pub struct ColumnLight {
    sections: Box<[SectionLight]>,
}

#[derive(Clone, PartialEq, Eq)]
enum SectionLight {
    Uniform(u8),
    /// `CHUNK_SIZE` слоёв `PADDED × PADDED` в порядке `y, z, x`.
    Data(Box<[u8]>),
}

const LAYER_LEN: usize = PADDED * PADDED;
const SECTION_LEN: usize = LAYER_LEN * CHUNK_SIZE;

/// Слой столбца для сравнения: однородный или данные.
enum Layer<'a> {
    Uniform(u8),
    Data(&'a [u8]),
}

impl Layer<'_> {
    fn equals(&self, other: &Layer) -> bool {
        match (self, other) {
            (Layer::Uniform(a), Layer::Uniform(b)) => a == b,
            (Layer::Uniform(value), Layer::Data(data))
            | (Layer::Data(data), Layer::Uniform(value)) => data.iter().all(|v| v == value),
            (Layer::Data(a), Layer::Data(b)) => a == b,
        }
    }
}

/// Упаковка двух каналов в байт.
pub fn pack(sky: u8, block: u8) -> u8 {
    sky | block << 4
}

pub fn sky_of(packed: u8) -> u8 {
    packed & 15
}

pub fn block_of(packed: u8) -> u8 {
    packed >> 4
}

impl ColumnLight {
    /// Из слоёв `PADDED × PADDED` (порядок `y, z, x`) от низа мира (`WORLD_MIN_Y`);
    /// длина кратна секции.
    /// Выше переданных слоёв — открытое небо.
    fn from_layers(values: &[u8]) -> Self {
        debug_assert!(values.len().is_multiple_of(SECTION_LEN));
        let sections = (0..WORLD_HEIGHT_CHUNKS as usize)
            .map(
                |cy| match values.get(cy * SECTION_LEN..(cy + 1) * SECTION_LEN) {
                    None => SectionLight::Uniform(pack(MAX_LIGHT, 0)),
                    Some(data) if data.iter().all(|&v| v == data[0]) => {
                        SectionLight::Uniform(data[0])
                    }
                    Some(data) => SectionLight::Data(data.into()),
                },
            )
            .collect();
        Self { sections }
    }

    /// Оба канала по координатам внутри столбца: `x`, `z` от `-1` до `CHUNK_SIZE` включительно,
    /// `y` — мировой, любой (выше мира — полный свет неба, ниже — темнота).
    #[inline]
    pub fn packed(&self, x: i32, y: i32, z: i32) -> u8 {
        let y = y - WORLD_MIN_Y;
        if y >= WORLD_HEIGHT {
            return pack(MAX_LIGHT, 0);
        }
        if y < 0 {
            return 0;
        }
        let y = y as usize;
        match &self.sections[y / CHUNK_SIZE] {
            SectionLight::Uniform(value) => *value,
            SectionLight::Data(data) => {
                data[((y % CHUNK_SIZE) * PADDED + (z + 1) as usize) * PADDED + (x + 1) as usize]
            }
        }
    }

    /// Меняет свет клетки (координаты как у `packed`, `y` — в пределах мира); однородная
    /// секция становится данными.
    pub(super) fn set(&mut self, x: i32, y: i32, z: i32, value: u8) {
        let y = (y - WORLD_MIN_Y) as usize;
        let section = &mut self.sections[y / CHUNK_SIZE];
        if let SectionLight::Uniform(uniform) = *section {
            if uniform == value {
                return;
            }
            *section = SectionLight::Data(vec![uniform; SECTION_LEN].into());
        }
        if let SectionLight::Data(data) = section {
            data[((y % CHUNK_SIZE) * PADDED + (z + 1) as usize) * PADDED + (x + 1) as usize] = value;
        }
    }

    /// Секции с одинаковым светом в мировых высотах `ys` снова хранятся одним байтом — как
    /// после `from_layers`.
    pub(super) fn compact(&mut self, ys: std::ops::RangeInclusive<i32>) {
        let first = (*ys.start() - WORLD_MIN_Y) as usize / CHUNK_SIZE;
        let last = (*ys.end() - WORLD_MIN_Y) as usize / CHUNK_SIZE;
        for section in &mut self.sections[first..=last] {
            if let SectionLight::Data(data) = section
                && data.iter().all(|&v| v == data[0])
            {
                *section = SectionLight::Uniform(data[0]);
            }
        }
    }

    /// Байты в куче — для замеров памяти.
    pub fn heap_bytes(&self) -> usize {
        self.sections.len() * size_of::<SectionLight>()
            + self
                .sections
                .iter()
                .map(|section| match section {
                    SectionLight::Uniform(_) => 0,
                    SectionLight::Data(data) => data.len(),
                })
                .sum::<usize>()
    }

    #[cfg(test)]
    pub fn sky(&self, x: i32, y: i32, z: i32) -> u8 {
        sky_of(self.packed(x, y, z))
    }

    #[cfg(test)]
    pub fn block(&self, x: i32, y: i32, z: i32) -> u8 {
        block_of(self.packed(x, y, z))
    }

    fn layer(&self, y: usize) -> Layer<'_> {
        match &self.sections[y / CHUNK_SIZE] {
            SectionLight::Uniform(value) => Layer::Uniform(*value),
            SectionLight::Data(data) => {
                let start = (y % CHUNK_SIZE) * LAYER_LEN;
                Layer::Data(&data[start..start + LAYER_LEN])
            }
        }
    }

    /// Совпадает ли свет, который видит меш секции `cy`: её слои и по слою сверху и снизу.
    pub fn section_equals(&self, other: &ColumnLight, cy: i32) -> bool {
        let cy = cy - MIN_CHUNK_Y;
        let first = (cy * CHUNK_SIZE as i32 - 1).max(0) as usize;
        let last = ((cy + 1) * CHUNK_SIZE as i32 + 1).min(WORLD_HEIGHT) as usize;
        (first..last).all(|y| self.layer(y).equals(&other.layer(y)))
    }
}

/// Блоки столбца и соседних столбцов в радиусе `radius` — всё, от чего зависит его свет.
/// Держит ссылки на чанки, а не копии: сбор на главном потоке почти бесплатный.
pub struct LightRegion {
    radius: i32,
    /// `(2r + 1)² × WORLD_HEIGHT_CHUNKS` секций; отсутствующая секция — воздух.
    chunks: Vec<Option<Arc<Chunk>>>,
}

impl LightRegion {
    pub fn gather(world: &World, column: IVec2) -> Self {
        Self::gather_with_radius(world, column, 1)
    }

    fn gather_with_radius(world: &World, column: IVec2, radius: i32) -> Self {
        let mut chunks = Vec::new();
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                for cy in MIN_CHUNK_Y..MAX_CHUNK_Y {
                    let pos = ChunkPos(IVec3::new(column.x + dx, cy, column.y + dz));
                    chunks.push(world.chunk_arc(pos));
                }
            }
        }
        Self { radius, chunks }
    }

    fn side(&self) -> usize {
        (2 * self.radius + 1) as usize
    }

    /// Самая высокая секция, где в регионе есть хоть один не воздух.
    fn highest_section(&self) -> Option<usize> {
        self.chunks
            .iter()
            .enumerate()
            .filter(|(_, chunk)| chunk.as_ref().is_some_and(|chunk| !chunk.is_empty()))
            .map(|(section, _)| section % WORLD_HEIGHT_CHUNKS as usize)
            .max()
    }

    fn width(&self) -> usize {
        self.side() * CHUNK_SIZE
    }

    /// Блок по координатам региона (от его минимального угла, `y` — от `WORLD_MIN_Y`)
    /// — для эталонного расчёта.
    #[cfg(test)]
    fn block(&self, x: usize, y: usize, z: usize) -> super::block::BlockId {
        let section = ((z / CHUNK_SIZE) * self.side() + x / CHUNK_SIZE)
            * WORLD_HEIGHT_CHUNKS as usize
            + y / CHUNK_SIZE;
        self.chunks[section]
            .as_ref()
            .map_or(super::block::BlockId::AIR, |chunk| {
                chunk.get(x % CHUNK_SIZE, y % CHUNK_SIZE, z % CHUNK_SIZE)
            })
    }
}

/// Считает небесный свет центрального столбца региона.
///
/// Считается только до секции над самой высокой непустой секцией региона: выше всё —
/// воздух под открытым небом (полный свет неба), а свет от блоков, поднимаясь не больше
/// чем на 14 блоков, остаётся в этой секции.
pub fn compute_column_light(region: &LightRegion) -> ColumnLight {
    let Some(highest) = region.highest_section() else {
        return ColumnLight::from_layers(&[]);
    };
    let height = (highest + 2).min(WORLD_HEIGHT_CHUNKS as usize) * CHUNK_SIZE;
    let width = region.width();
    let layer = width * width;
    let volume = layer * height;
    let index = |x: usize, y: usize, z: usize| y * layer + z * width + x;

    // Фильтры и свечение — посекционно в порядке хранения блоков; пустая секция — воздух.
    let mut filter = vec![0u8; volume];
    let mut glow = vec![0u8; volume];
    let mut emitters = VecDeque::new();
    let side = region.side();
    for (section, chunk) in region.chunks.iter().enumerate() {
        let Some(chunk) = chunk else {
            continue;
        };
        let column = section / WORLD_HEIGHT_CHUNKS as usize;
        let base_x = column % side * CHUNK_SIZE;
        let base_z = column / side * CHUNK_SIZE;
        let base_y = section % WORLD_HEIGHT_CHUNKS as usize * CHUNK_SIZE;
        if base_y >= height {
            continue;
        }
        // Свойства считаются один раз на запись палитры.
        let props: Vec<(u8, u8)> = chunk
            .palette()
            .iter()
            .map(|block| (block.def().light_filter, block.def().light_emission))
            .collect();
        if props
            .iter()
            .all(|&(filter, emission)| filter == 0 && emission == 0)
        {
            continue;
        }
        // Фильтры секции распаковываются подряд, затем копируются строками по X: запись
        // поблочно с пересчётом индекса региона стоила большую часть расчёта.
        // Секция из блоков с одним фильтром (камень с рудами) — без распаковки.
        let mut section_filter = [0u8; CHUNK_VOLUME];
        let filters: Vec<u8> = props.iter().map(|&(filter, _)| filter).collect();
        if filters.iter().all(|&filter| filter == filters[0]) {
            section_filter.fill(filters[0]);
        } else {
            chunk.map_palette(&filters, &mut section_filter);
        }
        for ly in 0..CHUNK_SIZE {
            for lz in 0..CHUNK_SIZE {
                let row = index(base_x, base_y + ly, base_z + lz);
                let local = (ly * CHUNK_SIZE + lz) * CHUNK_SIZE;
                filter[row..row + CHUNK_SIZE]
                    .copy_from_slice(&section_filter[local..local + CHUNK_SIZE]);
            }
        }
        if props.iter().any(|&(_, emission)| emission > 0) {
            chunk.for_each_index(|local, palette_index| {
                let emission = props[palette_index].1;
                if emission == 0 {
                    return;
                }
                let (lx, rest) = (local % CHUNK_SIZE, local / CHUNK_SIZE);
                let (lz, ly) = (rest % CHUNK_SIZE, rest / CHUNK_SIZE);
                let i = index(base_x + lx, base_y + ly, base_z + lz);
                glow[i] = emission;
                emitters.push_back(i as u32);
            });
        }
    }

    // Прямой свет неба: сверху вниз, в воздухе без потерь. `top` — нижняя клетка столбца,
    // до которой небо светит в полную силу: выше неё растекаться нечему. `lit` — нижняя
    // клетка, куда дошёл прямой свет: ниже до растекания всё тёмное.
    let mut light = vec![0u8; volume];
    let mut top = vec![0usize; layer];
    let mut lit = vec![0usize; layer];
    for z in 0..width {
        for x in 0..width {
            let mut level = MAX_LIGHT;
            let mut full = height;
            let mut lowest = 0;
            for y in (0..height).rev() {
                let i = index(x, y, z);
                level = level.saturating_sub(filter[i]);
                if level == MAX_LIGHT {
                    full = y;
                } else if level == 0 {
                    // Ниже свет неба уже не пройдёт; массив и так нулевой.
                    lowest = y + 1;
                    break;
                }
                light[i] = level;
            }
            top[z * width + x] = full;
            lit[z * width + x] = lowest;
        }
    }

    // Источники растекания — освещённые клетки с более тёмным проницаемым соседом сбоку
    // или снизу (сверху свет прямого неба никогда не темнее). Над `top` своего столбца и
    // соседних клеток все соседи светлые — там источников нет.
    let mut queue = VecDeque::new();
    for z in 0..width {
        for x in 0..width {
            let mut highest = top[z * width + x];
            for (nx, nz) in [
                (x.wrapping_sub(1), z),
                (x + 1, z),
                (x, z.wrapping_sub(1)),
                (x, z + 1),
            ] {
                if nx < width && nz < width {
                    highest = highest.max(top[nz * width + nx]);
                }
            }
            // Источник светлее 1, а ниже `lit` всё тёмное.
            for y in lit[z * width + x]..=highest.min(height - 1) {
                let i = index(x, y, z);
                let level = light[i];
                if level <= 1 {
                    continue;
                }
                let darker_neighbor = neighbors(i, width, height).any(|n| {
                    // Сосед сверху (`n > i` на целый слой) не темнее прямого света.
                    n < i + layer && filter[n] < MAX_LIGHT && light[n] + 1 < level
                });
                if darker_neighbor {
                    queue.push_back(i as u32);
                }
            }
        }
    }

    propagate(&mut light, &filter, queue, width, height);
    // Свет от блоков растекается от светящихся блоков по тем же правилам.
    propagate(&mut glow, &filter, emitters, width, height);

    // Центральный столбец с рамкой в один блок.
    let offset = region.radius as usize * CHUNK_SIZE - 1;
    let mut values = vec![0u8; LAYER_LEN * height];
    for y in 0..height {
        for z in 0..PADDED {
            let row = index(offset, y, offset + z);
            let out = (y * PADDED + z) * PADDED;
            for x in 0..PADDED {
                values[out + x] = pack(light[row + x], glow[row + x]);
            }
        }
    }
    ColumnLight::from_layers(&values)
}

/// Заливка в ширину: каждый шаг теряет 1 и `light_filter` клетки, куда приходит свет;
/// непрозрачные клетки свет не пропускают (но светящийся непрозрачный блок сам светит).
fn propagate(
    light: &mut [u8],
    filter: &[u8],
    mut queue: VecDeque<u32>,
    width: usize,
    height: usize,
) {
    while let Some(i) = queue.pop_front() {
        let level = light[i as usize];
        if level <= 1 {
            continue;
        }
        for n in neighbors(i as usize, width, height) {
            if filter[n] >= MAX_LIGHT {
                continue;
            }
            let spread = level.saturating_sub(1 + filter[n]);
            if spread > light[n] {
                light[n] = spread;
                queue.push_back(n as u32);
            }
        }
    }
}

/// Индексы шести соседей клетки `i` в пределах региона высотой `height` (раскладка `y, z, x`).
fn neighbors(i: usize, width: usize, height: usize) -> impl Iterator<Item = usize> {
    let layer = width * width;
    let (x, z, y) = (i % width, i / width % width, i / layer);
    [
        (x > 0).then(|| i - 1),
        (x + 1 < width).then_some(i + 1),
        (z > 0).then(|| i - width),
        (z + 1 < width).then_some(i + width),
        (y > 0).then(|| i - layer),
        (y + 1 < height).then_some(i + layer),
    ]
    .into_iter()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::block::BlockId;

    const HEIGHT: usize = WORLD_HEIGHT as usize;

    /// Прежний прямолинейный расчёт — эталон для сравнения с оптимизированным.
    fn reference_light(region: &LightRegion) -> ColumnLight {
        let width = region.width();
        let index = |x: usize, y: usize, z: usize| (y * width + z) * width + x;
        let volume = width * width * HEIGHT;

        let mut filter = vec![0u8; volume];
        let mut glow = vec![0u8; volume];
        let mut emitters = VecDeque::new();
        for y in 0..HEIGHT {
            for z in 0..width {
                for x in 0..width {
                    let def = region.block(x, y, z).def();
                    let i = index(x, y, z);
                    filter[i] = def.light_filter;
                    if def.light_emission > 0 {
                        glow[i] = def.light_emission;
                        emitters.push_back((x, y, z));
                    }
                }
            }
        }

        // Прямой свет неба: сверху вниз, в воздухе без потерь.
        let mut light = vec![0u8; volume];
        for z in 0..width {
            for x in 0..width {
                let mut level = MAX_LIGHT;
                for y in (0..HEIGHT).rev() {
                    let i = index(x, y, z);
                    level = level.saturating_sub(filter[i]);
                    light[i] = level;
                }
            }
        }

        // Источники растекания — освещённые клетки с более тёмным проницаемым соседом сбоку
        // или снизу (сверху свет прямого неба никогда не темнее).
        let mut queue = VecDeque::new();
        for y in 0..HEIGHT {
            for z in 0..width {
                for x in 0..width {
                    let level = light[index(x, y, z)];
                    if level <= 1 {
                        continue;
                    }
                    let darker_neighbor = reference_neighbors(x, y, z, width)
                        .filter(|&(nx, ny, _)| ny <= y || nx != x)
                        .any(|(nx, ny, nz)| {
                            let n = index(nx, ny, nz);
                            filter[n] < MAX_LIGHT && light[n] + 1 < level
                        });
                    if darker_neighbor {
                        queue.push_back((x, y, z));
                    }
                }
            }
        }

        reference_propagate(&mut light, &filter, queue, width);
        // Свет от блоков растекается от светящихся блоков по тем же правилам.
        reference_propagate(&mut glow, &filter, emitters, width);

        // Центральный столбец с рамкой в один блок.
        let offset = region.radius as usize * CHUNK_SIZE - 1;
        let mut values = vec![0u8; PADDED * PADDED * HEIGHT];
        for y in 0..HEIGHT {
            for z in 0..PADDED {
                for x in 0..PADDED {
                    let i = index(offset + x, y, offset + z);
                    values[(y * PADDED + z) * PADDED + x] = pack(light[i], glow[i]);
                }
            }
        }
        ColumnLight::from_layers(&values)
    }

    /// Заливка в ширину: каждый шаг теряет 1 и `light_filter` клетки, куда приходит свет;
    /// непрозрачные клетки свет не пропускают (но светящийся непрозрачный блок сам светит).
    fn reference_propagate(
        light: &mut [u8],
        filter: &[u8],
        mut queue: VecDeque<(usize, usize, usize)>,
        width: usize,
    ) {
        let index = |x: usize, y: usize, z: usize| (y * width + z) * width + x;
        while let Some((x, y, z)) = queue.pop_front() {
            let level = light[index(x, y, z)];
            for (nx, ny, nz) in reference_neighbors(x, y, z, width) {
                let n = index(nx, ny, nz);
                if filter[n] >= MAX_LIGHT {
                    continue;
                }
                let spread = level.saturating_sub(1 + filter[n]);
                if spread > light[n] {
                    light[n] = spread;
                    queue.push_back((nx, ny, nz));
                }
            }
        }
    }

    /// Шесть соседей клетки в пределах региона.
    fn reference_neighbors(
        x: usize,
        y: usize,
        z: usize,
        width: usize,
    ) -> impl Iterator<Item = (usize, usize, usize)> {
        let candidates = [
            (x.wrapping_sub(1), y, z),
            (x + 1, y, z),
            (x, y.wrapping_sub(1), z),
            (x, y + 1, z),
            (x, y, z.wrapping_sub(1)),
            (x, y, z + 1),
        ];
        candidates
            .into_iter()
            .filter(move |&(nx, ny, nz)| nx < width && ny < HEIGHT && nz < width)
    }

    fn light_of(world: &World, column: IVec2) -> ColumnLight {
        compute_column_light(&LightRegion::gather(world, column))
    }

    fn fill(world: &mut World, min: IVec3, max: IVec3, block: BlockId) {
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                for x in min.x..=max.x {
                    world.set_block(IVec3::new(x, y, z), block);
                }
            }
        }
    }

    /// Оптимизации расчёта не меняют результат на настоящем рельефе с пещерами и лавой.
    #[test]
    fn matches_reference_on_generated_terrain() {
        use crate::world::generation::TerrainGenerator;

        let generator = TerrainGenerator::new(7);
        for (cx, cz) in [(0, 0), (13, -4), (-20, 31)] {
            let mut world = World::default();
            for dz in -1..=1 {
                for dx in -1..=1 {
                    for (pos, chunk) in generator.generate_column(cx + dx, cz + dz) {
                        world.insert_chunk(pos, chunk);
                    }
                }
            }
            // Факел в воздухе над поверхностью — проверка второго канала.
            world.set_block(IVec3::new(cx * 16 + 5, 120, cz * 16 + 5), BlockId::TORCH);
            let region = LightRegion::gather(&world, IVec2::new(cx, cz));
            assert!(compute_column_light(&region) == reference_light(&region));
        }
    }

    /// Расчёт обрезан над самой высокой непустой секцией: свет факела у её верха
    /// уходит в следующую секцию так же, как при полном расчёте.
    #[test]
    fn bounded_height_matches_reference() {
        let mut world = World::default();
        fill(
            &mut world,
            IVec3::new(-4, 0, -4),
            IVec3::new(20, 40, 20),
            BlockId::STONE,
        );
        fill(
            &mut world,
            IVec3::new(6, 41, 6),
            IVec3::new(6, 46, 6),
            BlockId::STONE,
        );
        world.set_block(IVec3::new(6, 47, 6), BlockId::TORCH);
        let region = LightRegion::gather(&world, IVec2::ZERO);
        let light = compute_column_light(&region);
        assert!(light == reference_light(&region));
        assert_eq!(light.block(6, 47 + 13, 6), 1);
    }

    #[test]
    fn open_sky_is_fully_lit() {
        let light = light_of(&World::default(), IVec2::ZERO);
        assert_eq!(light.sky(0, 0, 0), MAX_LIGHT);
        assert_eq!(light.sky(15, 100, -1), MAX_LIGHT);
    }

    #[test]
    fn light_spreads_under_roof_losing_one_per_block() {
        let mut world = World::default();
        // Крыша 5×5 на высоте 20; под центром до открытого неба 3 шага.
        fill(
            &mut world,
            IVec3::new(0, 20, 0),
            IVec3::new(4, 20, 4),
            BlockId::STONE,
        );
        let light = light_of(&world, IVec2::ZERO);

        assert_eq!(light.sky(2, 21, 2), MAX_LIGHT);
        assert_eq!(light.sky(0, 19, 2), MAX_LIGHT - 1);
        assert_eq!(light.sky(2, 19, 2), MAX_LIGHT - 3);
    }

    #[test]
    fn closed_cave_is_dark() {
        let mut world = World::default();
        fill(
            &mut world,
            IVec3::new(0, 0, 0),
            IVec3::new(15, 40, 15),
            BlockId::STONE,
        );
        fill(
            &mut world,
            IVec3::new(5, 10, 5),
            IVec3::new(8, 12, 8),
            BlockId::AIR,
        );
        let light = light_of(&world, IVec2::ZERO);
        assert_eq!(light.sky(6, 11, 6), 0);
    }

    #[test]
    fn leaves_and_water_dim_light() {
        let mut world = World::default();
        fill(
            &mut world,
            IVec3::new(-8, 30, -8),
            IVec3::new(24, 30, 24),
            BlockId::OAK_LEAVES,
        );
        fill(
            &mut world,
            IVec3::new(-8, 10, -8),
            IVec3::new(24, 12, 24),
            BlockId::WATER,
        );
        let light = light_of(&world, IVec2::ZERO);

        assert_eq!(light.sky(8, 29, 8), MAX_LIGHT - 1);
        // Под тремя слоями воды и одним листвы.
        assert_eq!(light.sky(8, 9, 8), MAX_LIGHT - 4);
    }

    #[test]
    fn torch_lights_closed_cave() {
        let mut world = World::default();
        fill(
            &mut world,
            IVec3::new(0, 0, 0),
            IVec3::new(15, 40, 15),
            BlockId::STONE,
        );
        fill(
            &mut world,
            IVec3::new(2, 10, 2),
            IVec3::new(12, 12, 12),
            BlockId::AIR,
        );
        world.set_block(IVec3::new(7, 10, 7), BlockId::TORCH);
        let light = light_of(&world, IVec2::ZERO);

        assert_eq!(light.sky(7, 11, 7), 0);
        assert_eq!(light.block(7, 10, 7), 14);
        assert_eq!(light.block(10, 10, 7), 11);
        // За стеной пещеры света нет.
        assert_eq!(light.block(7, 10, 14), 0);
    }

    #[test]
    fn region_of_three_columns_is_exact() {
        // Неровный рельеф с навесами через границы столбцов; результат по региону 3×3
        // должен совпасть с расчётом по региону 5×5, где влияние дальних столбцов учтено.
        let mut world = World::default();
        let mut state = 0x1234_5678_u32;
        for z in -40..56 {
            for x in -40..56 {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                let height = 20 + (state % 12) as i32;
                fill(
                    &mut world,
                    IVec3::new(x, 0, z),
                    IVec3::new(x, height, z),
                    BlockId::STONE,
                );
                if state.is_multiple_of(9) {
                    // Навес на высоте 40 с пустотой под ним.
                    fill(
                        &mut world,
                        IVec3::new(x, 40, z),
                        IVec3::new(x + 6, 40, z + 6),
                        BlockId::STONE,
                    );
                }
            }
        }

        let column = IVec2::ZERO;
        let exact = compute_column_light(&LightRegion::gather_with_radius(&world, column, 2));
        let local = light_of(&world, column);
        assert!(local == exact);
    }

    /// Замер на настоящем рельефе: `cargo test --release bench_generated -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_generated_column_light() {
        use crate::world::generation::TerrainGenerator;

        let generator = TerrainGenerator::new(42);
        let mut world = World::default();
        for cz in -1..=1 {
            for cx in -1..=1 {
                for (pos, chunk) in generator.generate_column(cx, cz) {
                    world.insert_chunk(pos, chunk);
                }
            }
        }

        let region = LightRegion::gather(&world, IVec2::ZERO);
        let runs = 20;
        let started = std::time::Instant::now();
        for _ in 0..runs {
            std::hint::black_box(compute_column_light(&region));
        }
        crate::bench::report_time(
            "свет столбца",
            started.elapsed() / runs,
            std::time::Duration::from_micros(800),
        );
    }

    #[test]
    fn section_comparison_sees_only_nearby_layers() {
        let mut world = World::default();
        let before = light_of(&world, IVec2::ZERO);
        world.set_block(IVec3::new(3, 100, 3), BlockId::STONE);
        let after = light_of(&world, IVec2::ZERO);

        // Тень от блока на y = 100 тянется вниз через все секции ниже.
        assert!(!before.section_equals(&after, 0));
        assert!(!before.section_equals(&after, 6));
        assert!(before.section_equals(&after, 7));
    }
}
