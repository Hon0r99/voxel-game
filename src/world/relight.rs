//! Пошаговое обновление света после правок блоков, без пересчёта столбцов целиком.
//!
//! Свет правки меняется не дальше 15 блоков от её клетки, а небесный — ещё и во всей
//! вертикали под ней, куда прямой свет неба теперь доходит иначе («шахта»). Поэтому
//! обновление идёт в ограниченном объёме: снятие света (BFS по убывающим уровням от
//! изменившихся клеток), затем заливка от уцелевших соседей и источников (прямое небо,
//! светящиеся блоки) по тем же правилам, что и в `compute_column_light`. Внешний слой объёма
//! только читается: дальше правка влиять не может.
//!
//! Обновление идёт на главном потоке перед отправкой мешей, поэтому меш правки сразу
//! получает новый свет. Если свет соседних столбцов ещё не посчитан или устарел, правка
//! уходит в прежний путь — пересчёт 3×3 столбцов в рабочих потоках.

use std::{
    collections::{HashSet, VecDeque},
    time::{Duration, Instant},
};

use glam::{IVec2, IVec3};

use super::{
    WORLD_MAX_Y, WORLD_MIN_Y, World,
    block::BlockId,
    chunk::{CHUNK_SIZE, Chunk, ChunkPos},
    lighting::{self, ColumnLight, MAX_LIGHT},
};

/// Правка блока, ждущая обновления света: клетка и блок в ней до первой правки.
#[derive(Clone, Copy, Debug)]
pub struct LightEdit {
    pub pos: IVec3,
    pub before: BlockId,
}

/// Дальше этого от клетки правки (и от её шахты) свет не меняется; клетки на этом
/// расстоянии — неизменная рамка объёма.
const REACH: i32 = MAX_LIGHT as i32 + 1;

/// Больше клеток в одном объёме — дешевле пересчитать столбцы в рабочих потоках.
const MAX_VOLUME: usize = 1 << 20;

/// Границы объёма в мировых координатах, включительно.
#[derive(Clone, Copy, Debug)]
struct Bounds {
    min: IVec3,
    max: IVec3,
}

impl Bounds {
    fn intersects(&self, other: &Bounds) -> bool {
        self.min.cmple(other.max).all() && other.min.cmple(self.max).all()
    }

    fn union(&self, other: &Bounds) -> Bounds {
        Bounds {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    fn volume(&self) -> usize {
        let size = self.max - self.min + IVec3::ONE;
        size.x as usize * size.y as usize * size.z as usize
    }

    /// Столбцы, в которые заходит объём.
    fn columns(&self) -> impl Iterator<Item = IVec2> {
        let (min, max) = (column_of(self.min), column_of(self.max));
        (min.y..=max.y).flat_map(move |cz| (min.x..=max.x).map(move |cx| IVec2::new(cx, cz)))
    }
}

fn column_of(pos: IVec3) -> IVec2 {
    ChunkPos::split(pos).0.column()
}

/// Правки одного объёма: изменения света в нём не задевают другие объёмы.
struct Cluster {
    bounds: Bounds,
    edits: Vec<Shaft>,
}

/// Правка и её шахта: клетки `bottom..=pos.y` вертикали, где прямой свет неба мог
/// измениться (`bottom > pos.y` — небесный канал правка не трогает).
#[derive(Clone, Copy)]
struct Shaft {
    pos: IVec3,
    bottom: i32,
}

/// Применяет накопленные правки. `busy` — столбец, свет которого сейчас считается в
/// рабочем потоке: результат расчёта перезапишет правку, поэтому такие правки, как и правки
/// у столбцов без готового света, уходят на полный пересчёт. Туда же — всё, что не
/// уложилось в `budget`: главный поток не должен зависать на массовых правках.
pub(super) fn apply(
    world: &mut World,
    edits: Vec<LightEdit>,
    busy: impl Fn(IVec2) -> bool,
    budget: Duration,
) {
    let started = Instant::now();
    let mut seen = HashSet::new();
    let mut shafts = Vec::new();
    for edit in edits {
        // Блок до правки — из первой правки клетки.
        if !seen.insert(edit.pos) {
            continue;
        }
        let ready = |world: &World, column: IVec2| {
            world.light.contains_key(&column)
                && !world.light_dirty.contains(&column)
                && !busy(column)
        };
        let column = column_of(edit.pos);
        let all_ready = (-1..=1)
            .flat_map(|dz| (-1..=1).map(move |dx| column + IVec2::new(dx, dz)))
            .all(|neighbor| ready(world, neighbor));
        if !all_ready {
            world.mark_light_dirty_around(column);
            continue;
        }
        let (before, after) = (edit.before.def(), world.block(edit.pos).def());
        let filter_changed =
            before.light_filter.min(MAX_LIGHT) != after.light_filter.min(MAX_LIGHT);
        if !filter_changed && before.light_emission == after.light_emission {
            continue;
        }
        let bottom = if filter_changed {
            shaft_bottom(world, edit.pos)
        } else {
            edit.pos.y + 1
        };
        shafts.push(Shaft {
            pos: edit.pos,
            bottom,
        });
    }

    for cluster in clusters(shafts) {
        if started.elapsed() >= budget
            || cluster.bounds.volume() > MAX_VOLUME
            || cluster
                .bounds
                .columns()
                .any(|column| !world.light.contains_key(&column))
        {
            for shaft in &cluster.edits {
                world.mark_light_dirty_around(column_of(shaft.pos));
            }
            continue;
        }
        for (column, light) in relight(world, &cluster) {
            world.set_column_light(column, light);
        }
    }
}

/// Нижняя клетка шахты под правкой: ниже и прямой свет неба по новым блокам, и
/// посчитанный свет — нули (посчитанный не меньше прямого старого, а прямой свет вниз
/// не растёт), значит, прямой свет там не изменился.
fn shaft_bottom(world: &World, pos: IVec3) -> i32 {
    let mut level = direct_above(world, pos);
    let mut y = pos.y;
    while y >= WORLD_MIN_Y {
        let cell = IVec3::new(pos.x, y, pos.z);
        level = level.saturating_sub(world.block(cell).def().light_filter);
        if level == 0 && lighting::sky_of(world.light_at(cell)) == 0 {
            break;
        }
        y -= 1;
    }
    y.max(WORLD_MIN_Y)
}

/// Прямой свет неба, приходящий в клетку `pos` сверху (в клетке над ней), по новым блокам.
/// Клетки выше правок не менялись, а посчитанный небесный свет 15 бывает только от прямого:
/// растекание теряет хотя бы 1. Поэтому подъём идёт только до первой такой клетки.
fn direct_above(world: &World, pos: IVec3) -> u8 {
    let mut y = pos.y + 1;
    while y < WORLD_MAX_Y
        && lighting::sky_of(world.light_at(IVec3::new(pos.x, y, pos.z))) != MAX_LIGHT
    {
        y += 1;
    }
    let mut level = MAX_LIGHT;
    for y in (pos.y + 1..y).rev() {
        level = level.saturating_sub(world.block(IVec3::new(pos.x, y, pos.z)).def().light_filter);
    }
    level
}

/// Объединяет правки с пересекающимися объёмами.
fn clusters(shafts: Vec<Shaft>) -> Vec<Cluster> {
    let mut clusters: Vec<Cluster> = Vec::new();
    for shaft in shafts {
        let mut cluster = Cluster {
            bounds: Bounds {
                min: IVec3::new(
                    shaft.pos.x - REACH,
                    (shaft.bottom.min(shaft.pos.y) - REACH).max(WORLD_MIN_Y),
                    shaft.pos.z - REACH,
                ),
                max: IVec3::new(
                    shaft.pos.x + REACH,
                    (shaft.pos.y + REACH).min(WORLD_MAX_Y - 1),
                    shaft.pos.z + REACH,
                ),
            },
            edits: vec![shaft],
        };
        // Слияние может сделать объём пересекающимся с уже пройденными — повторять.
        while let Some(index) = clusters
            .iter()
            .position(|other| other.bounds.intersects(&cluster.bounds))
        {
            let other = clusters.swap_remove(index);
            cluster.bounds = cluster.bounds.union(&other.bounds);
            cluster.edits.extend(other.edits);
        }
        clusters.push(cluster);
    }
    clusters
}

/// Свет объёма: копия посчитанного света, свойства блоков и прямой свет неба по вертикалям.
struct Volume {
    min: IVec3,
    size: IVec3,
    filter: Vec<u8>,
    emission: Vec<u8>,
    sky: Vec<u8>,
    block: Vec<u8>,
    /// Прямой свет неба по новым блокам для каждой вертикали; считается по требованию.
    direct: Vec<Option<Box<[u8]>>>,
}

impl Volume {
    fn gather(world: &World, bounds: Bounds) -> Self {
        let size = bounds.max - bounds.min + IVec3::ONE;
        let len = size.x as usize * size.y as usize * size.z as usize;
        let columns = (size.x * size.z) as usize;
        let mut volume = Self {
            min: bounds.min,
            size,
            filter: vec![0; len],
            emission: vec![0; len],
            sky: vec![0; len],
            block: vec![0; len],
            direct: vec![None; columns],
        };

        // Блоки — по чанкам: одна выборка из карты на секцию.
        let (min_chunk, max_chunk) = (ChunkPos::split(bounds.min).0, ChunkPos::split(bounds.max).0);
        for cz in min_chunk.0.z..=max_chunk.0.z {
            for cy in min_chunk.0.y..=max_chunk.0.y {
                for cx in min_chunk.0.x..=max_chunk.0.x {
                    let pos = ChunkPos(IVec3::new(cx, cy, cz));
                    let Some(chunk) = world.chunks.get(&pos) else {
                        continue;
                    };
                    volume.fill_blocks(chunk, pos.origin());
                }
            }
        }

        // Свет — из внутренней части своего столбца.
        for column in bounds.columns() {
            let light = &world.light[&column];
            let origin = column * CHUNK_SIZE as i32;
            let min = IVec2::new(bounds.min.x, bounds.min.z).max(origin);
            let max = IVec2::new(bounds.max.x, bounds.max.z)
                .min(origin + IVec2::splat(CHUNK_SIZE as i32 - 1));
            for y in bounds.min.y..=bounds.max.y {
                for z in min.y..=max.y {
                    for x in min.x..=max.x {
                        let packed = light.packed(x - origin.x, y, z - origin.y);
                        let i = volume.index(IVec3::new(x, y, z) - bounds.min);
                        volume.sky[i] = lighting::sky_of(packed);
                        volume.block[i] = lighting::block_of(packed);
                    }
                }
            }
        }
        volume
    }

    fn fill_blocks(&mut self, chunk: &Chunk, origin: IVec3) {
        let max = self.min + self.size - IVec3::ONE;
        let lo = self.min.max(origin);
        let hi = max.min(origin + IVec3::splat(CHUNK_SIZE as i32 - 1));
        let props: Vec<(u8, u8)> = chunk
            .palette()
            .iter()
            .map(|block| {
                (
                    block.def().light_filter.min(MAX_LIGHT),
                    block.def().light_emission,
                )
            })
            .collect();
        if props.iter().all(|&props| props == (0, 0)) {
            return;
        }
        if let [(filter, emission)] = props[..] {
            // Однородная секция (камень под землёй): строками.
            for y in lo.y..=hi.y {
                for z in lo.z..=hi.z {
                    let row = self.index(IVec3::new(lo.x, y, z) - self.min);
                    let len = (hi.x - lo.x + 1) as usize;
                    self.filter[row..row + len].fill(filter);
                    self.emission[row..row + len].fill(emission);
                }
            }
            return;
        }
        for y in lo.y..=hi.y {
            for z in lo.z..=hi.z {
                for x in lo.x..=hi.x {
                    let pos = IVec3::new(x, y, z);
                    let block = chunk.get_local(pos - origin);
                    let i = self.index(pos - self.min);
                    self.filter[i] = block.def().light_filter.min(MAX_LIGHT);
                    self.emission[i] = block.def().light_emission;
                }
            }
        }
    }

    #[inline]
    fn index(&self, local: IVec3) -> usize {
        ((local.y * self.size.z + local.z) * self.size.x + local.x) as usize
    }

    #[inline]
    fn local(&self, i: usize) -> IVec3 {
        let i = i as i32;
        let layer = self.size.x * self.size.z;
        IVec3::new(i % self.size.x, i / layer, i / self.size.x % self.size.z)
    }

    /// Клетка рамки: её свет правки не меняют, она только отдаёт свет внутрь.
    fn is_frame(&self, local: IVec3) -> bool {
        local.x == 0
            || local.z == 0
            || local.x == self.size.x - 1
            || local.z == self.size.z - 1
            || (local.y == 0 && self.min.y > WORLD_MIN_Y)
            || (local.y == self.size.y - 1 && self.min.y + self.size.y < WORLD_MAX_Y)
    }

    /// Соседи клетки внутри объёма.
    fn neighbors(&self, i: usize) -> impl Iterator<Item = usize> + use<> {
        let local = self.local(i);
        let (sx, layer) = (self.size.x as usize, (self.size.x * self.size.z) as usize);
        [
            (local.x > 0).then(|| i - 1),
            (local.x + 1 < self.size.x).then_some(i + 1),
            (local.z > 0).then(|| i - sx),
            (local.z + 1 < self.size.z).then_some(i + sx),
            (local.y > 0).then(|| i - layer),
            (local.y + 1 < self.size.y).then_some(i + layer),
        ]
        .into_iter()
        .flatten()
    }

    /// Прямой свет неба в клетке по новым блокам.
    fn direct(&mut self, world: &World, i: usize) -> u8 {
        let local = self.local(i);
        let vertical = (local.z * self.size.x + local.x) as usize;
        if self.direct[vertical].is_none() {
            let top = self.min + IVec3::new(local.x, self.size.y - 1, local.z);
            let mut level = direct_above(world, top);
            let mut values = vec![0u8; self.size.y as usize];
            for y in (0..self.size.y).rev() {
                let i = self.index(IVec3::new(local.x, y, local.z));
                level = level.saturating_sub(self.filter[i]);
                values[y as usize] = level;
            }
            self.direct[vertical] = Some(values.into());
        }
        self.direct[vertical].as_ref().unwrap()[local.y as usize]
    }
}

/// Канал света: `Sky` — источник в клетке её прямой свет неба, `Block` — свечение блока.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Channel {
    Sky,
    Block,
}

fn relight(world: &World, cluster: &Cluster) -> Vec<(IVec2, ColumnLight)> {
    let mut volume = Volume::gather(world, cluster.bounds);
    let original: Vec<u8> = volume
        .sky
        .iter()
        .zip(&volume.block)
        .map(|(&sky, &block)| lighting::pack(sky, block))
        .collect();

    let mut sky_seeds = Vec::new();
    let mut block_seeds = Vec::new();
    for shaft in &cluster.edits {
        let local = shaft.pos - volume.min;
        block_seeds.push(volume.index(local));
        for y in shaft.bottom..=shaft.pos.y {
            let local = IVec3::new(local.x, y - volume.min.y, local.z);
            sky_seeds.push(volume.index(local));
        }
    }
    update_channel(world, &mut volume, Channel::Sky, &sky_seeds);
    update_channel(world, &mut volume, Channel::Block, &block_seeds);

    // Изменившиеся клетки — в свои столбцы и в рамки соседних столбцов. Столбцов — единицы:
    // линейный поиск дешевле хэширования на каждую клетку.
    let mut changed: Vec<Changed> = Vec::new();
    for (i, &before) in original.iter().enumerate() {
        let packed = lighting::pack(volume.sky[i], volume.block[i]);
        if packed == before {
            continue;
        }
        let pos = volume.min + volume.local(i);
        let column = column_of(pos);
        let local = IVec2::new(pos.x, pos.z) - column * CHUNK_SIZE as i32;
        let side = |coordinate: i32| match coordinate {
            0 => [0, -1],
            c if c == CHUNK_SIZE as i32 - 1 => [0, 1],
            _ => [0, 0],
        };
        for dz in side(local.y) {
            for dx in side(local.x) {
                let target = column + IVec2::new(dx, dz);
                let index = match changed.iter().position(|entry| entry.column == target) {
                    Some(index) => index,
                    None => {
                        let Some(light) = world.light.get(&target) else {
                            continue;
                        };
                        changed.push(Changed {
                            column: target,
                            light: ColumnLight::clone(light),
                            low: pos.y,
                            high: pos.y,
                        });
                        changed.len() - 1
                    }
                };
                let entry = &mut changed[index];
                let origin = target * CHUNK_SIZE as i32;
                entry
                    .light
                    .set(pos.x - origin.x, pos.y, pos.z - origin.y, packed);
                (entry.low, entry.high) = (entry.low.min(pos.y), entry.high.max(pos.y));
            }
        }
    }

    changed
        .into_iter()
        .map(|mut entry| {
            entry.light.compact(entry.low..=entry.high);
            (entry.column, entry.light)
        })
        .collect()
}

/// Новый свет столбца и высоты, где он менялся.
struct Changed {
    column: IVec2,
    light: ColumnLight,
    low: i32,
    high: i32,
}

/// Снятие света от изменившихся клеток и заливка заново.
fn update_channel(world: &World, volume: &mut Volume, channel: Channel, seeds: &[usize]) {
    let light = |volume: &mut Volume| match channel {
        Channel::Sky => std::mem::take(&mut volume.sky),
        Channel::Block => std::mem::take(&mut volume.block),
    };
    let mut values = light(volume);

    // Снятие: клетки, чей свет мог прийти от снятой, темнее её — их свет снимается дальше;
    // не темнее — источники для заливки.
    let mut removal = VecDeque::new();
    let mut cleared = Vec::new();
    for &seed in seeds {
        if volume.is_frame(volume.local(seed)) {
            continue;
        }
        let level = values[seed];
        values[seed] = 0;
        cleared.push(seed);
        if level > 0 {
            removal.push_back((seed, level));
        }
    }
    let mut fill = VecDeque::new();
    while let Some((i, level)) = removal.pop_front() {
        for n in volume.neighbors(i) {
            let neighbor = values[n];
            if neighbor == 0 {
                continue;
            }
            if neighbor < level && !volume.is_frame(volume.local(n)) {
                values[n] = 0;
                cleared.push(n);
                removal.push_back((n, neighbor));
            } else {
                fill.push_back(n);
            }
        }
    }

    // Соседи изменившихся клеток могут теперь светить в них (блок убран, стал прозрачнее).
    for &seed in seeds {
        fill.extend(volume.neighbors(seed).filter(|&n| values[n] > 0));
    }

    // Источники в снятых клетках: прямое небо или свечение блока.
    for i in cleared {
        let source = match channel {
            Channel::Sky => volume.direct(world, i),
            Channel::Block => volume.emission[i],
        };
        if source > values[i] {
            values[i] = source;
        }
        if values[i] > 0 {
            fill.push_back(i);
        }
    }

    // Заливка — как `propagate` полного расчёта.
    while let Some(i) = fill.pop_front() {
        let level = values[i];
        if level <= 1 {
            continue;
        }
        for n in volume.neighbors(i) {
            if volume.filter[n] >= MAX_LIGHT || volume.is_frame(volume.local(n)) {
                continue;
            }
            let spread = level.saturating_sub(1 + volume.filter[n]);
            if spread > values[n] {
                values[n] = spread;
                fill.push_back(n);
            }
        }
    }

    match channel {
        Channel::Sky => volume.sky = values,
        Channel::Block => volume.block = values,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{
        generation::TerrainGenerator,
        lighting::{LightRegion, compute_column_light},
        noise::SplitMix64,
    };

    /// Столбцы вокруг `center` (5×5) с посчитанным светом, без пометок о пересчёте.
    fn lit_world(seed: u64, center: IVec2) -> World {
        let generator = TerrainGenerator::new(seed);
        let mut world = World::default();
        for column in columns_around(center, 2) {
            for (pos, chunk) in generator.generate_column(column.x, column.y) {
                world.insert_chunk(pos, chunk);
            }
        }
        relight_fully(&mut world, center);
        world
    }

    fn columns_around(center: IVec2, radius: i32) -> impl Iterator<Item = IVec2> {
        (-radius..=radius)
            .flat_map(move |dz| (-radius..=radius).map(move |dx| center + IVec2::new(dx, dz)))
    }

    fn relight_fully(world: &mut World, center: IVec2) {
        let lights: Vec<_> = columns_around(center, 2)
            .map(|column| {
                (
                    column,
                    compute_column_light(&LightRegion::gather(world, column)),
                )
            })
            .collect();
        for (column, light) in lights {
            world.set_column_light(column, light);
        }
        // Внешнее кольцо помечено вставкой чанков, но света у него нет: правки рядом с ним
        // и так уйдут в полный пересчёт.
        world.light_dirty.clear();
    }

    /// Свет всех столбцов совпадает с полным пересчётом.
    fn assert_matches_full(world: &World, center: IVec2, context: &str) {
        for column in columns_around(center, 2) {
            let expected = compute_column_light(&LightRegion::gather(world, column));
            let actual = world.column_light(column).expect("свет столбца");
            if **actual == expected {
                continue;
            }
            for y in WORLD_MIN_Y..WORLD_MAX_Y {
                for z in -1..=CHUNK_SIZE as i32 {
                    for x in -1..=CHUNK_SIZE as i32 {
                        let (a, e) = (actual.packed(x, y, z), expected.packed(x, y, z));
                        assert_eq!(
                            a,
                            e,
                            "{context}: столбец {column}, клетка ({x}, {y}, {z}): \
                             небо {} вместо {}, блоки {} вместо {}",
                            lighting::sky_of(a),
                            lighting::sky_of(e),
                            lighting::block_of(a),
                            lighting::block_of(e),
                        );
                    }
                }
            }
            panic!("{context}: столбец {column} совпадает по значениям, но не по хранению");
        }
    }

    fn surface(world: &World, x: i32, z: i32) -> i32 {
        (WORLD_MIN_Y..WORLD_MAX_Y)
            .rev()
            .find(|&y| world.block(IVec3::new(x, y, z)) != BlockId::AIR)
            .unwrap_or(WORLD_MIN_Y)
    }

    /// Случайные правки на настоящем рельефе — пачками, в том числе на границах столбцов и в
    /// одной вертикали — дают тот же свет, что полный пересчёт.
    #[test]
    fn random_edits_match_full_recompute() {
        const BLOCKS: [BlockId; 7] = [
            BlockId::AIR,
            BlockId::AIR,
            BlockId::STONE,
            BlockId::TORCH,
            BlockId::GLASS,
            BlockId::WATER,
            BlockId::OAK_LEAVES,
        ];
        for (seed, center) in [(7, IVec2::ZERO), (42, IVec2::new(13, -4))] {
            let mut world = lit_world(seed, center);
            let mut random = SplitMix64(seed);
            let mut fallbacks = 0;
            let origin = center * CHUNK_SIZE as i32;
            for step in 0..60 {
                let batch = 1 + random.next() % 4;
                let mut edits = Vec::new();
                let column = random.next();
                for _ in 0..batch {
                    // Вся пачка рядом: часть правок — в одной вертикали.
                    let (x, z) = if random.next().is_multiple_of(3) {
                        ((column % 40) as i32 - 12, (column / 40 % 40) as i32 - 12)
                    } else {
                        (
                            (random.next() % 40) as i32 - 12,
                            (random.next() % 40) as i32 - 12,
                        )
                    };
                    let (x, z) = (origin.x + x, origin.y + z);
                    let y = surface(&world, x, z) - 6 + (random.next() % 14) as i32;
                    let block = BLOCKS[(random.next() % BLOCKS.len() as u64) as usize];
                    world.set_block(IVec3::new(x, y, z), block);
                    edits.push((IVec3::new(x, y, z), block));
                }
                world.apply_light_edits(|_| false, Duration::MAX);
                if world.light_dirty_count() > 0 {
                    // Слишком большой объём — столбцы пересчитаны бы в потоках.
                    fallbacks += 1;
                    relight_fully(&mut world, center);
                }
                assert_matches_full(
                    &world,
                    center,
                    &format!("seed {seed}, шаг {step}: {edits:?}"),
                );
            }
            assert!(fallbacks <= 6, "полный пересчёт в {fallbacks} пачках из 60");
        }
    }

    /// Блок над шахтой в пещеру гасит прямой свет неба по всей её высоте; снятый — возвращает.
    #[test]
    fn covering_a_shaft_darkens_the_cave_below() {
        let mut world = World::default();
        for y in 0..60 {
            for z in -20..36 {
                for x in -20..36 {
                    let shaft = (x, z) == (8, 8) && y >= 9;
                    let cave = (2..14).contains(&x) && (2..14).contains(&z) && (4..10).contains(&y);
                    if !shaft && !cave {
                        world.set_block(IVec3::new(x, y, z), BlockId::STONE);
                    }
                }
            }
        }
        world.light_edits.clear();
        world.light_dirty.clear();
        relight_fully(&mut world, IVec2::ZERO);
        assert_eq!(
            lighting::sky_of(world.light_at(IVec3::new(8, 5, 8))),
            MAX_LIGHT
        );

        world.set_block(IVec3::new(8, 59, 8), BlockId::STONE);
        world.apply_light_edits(|_| false, Duration::MAX);
        assert_eq!(lighting::sky_of(world.light_at(IVec3::new(8, 5, 8))), 0);
        assert_matches_full(&world, IVec2::ZERO, "крышка");

        world.set_block(IVec3::new(8, 59, 8), BlockId::AIR);
        world.apply_light_edits(|_| false, Duration::MAX);
        assert_eq!(
            lighting::sky_of(world.light_at(IVec3::new(8, 5, 8))),
            MAX_LIGHT
        );
        assert_matches_full(&world, IVec2::ZERO, "без крышки");
    }

    /// Без готового света соседей или пока свет столбца считается в потоке — прежний путь:
    /// пересчёт 3×3 столбцов.
    #[test]
    fn edits_without_ready_light_fall_back_to_columns() {
        let mut world = lit_world(7, IVec2::ZERO);
        let pos = IVec3::new(3, surface(&world, 3, 3) + 1, 3);
        world.set_block(pos, BlockId::TORCH);
        world.apply_light_edits(|column| column == IVec2::new(1, 0), Duration::MAX);
        assert_eq!(world.light_dirty_count(), 9);

        let mut world = lit_world(7, IVec2::ZERO);
        world.remove_column_light(IVec2::new(-1, -1));
        world.set_block(pos, BlockId::TORCH);
        world.apply_light_edits(|_| false, Duration::MAX);
        assert_eq!(world.light_dirty_count(), 9);
    }

    /// Замер: `cargo test --release bench_relight -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_relight() {
        let world = lit_world(42, IVec2::ZERO);
        let x = 5;
        let ground = surface(&world, x, 5);
        let cases = [
            ("выкопать блок", IVec3::new(x, ground, 5), BlockId::AIR),
            (
                "блок в воздухе",
                IVec3::new(x, ground + 4, 5),
                BlockId::STONE,
            ),
            ("факел", IVec3::new(x, ground + 1, 5), BlockId::TORCH),
        ];
        for (name, pos, block) in cases {
            let runs = 50;
            let mut total = std::time::Duration::ZERO;
            for _ in 0..runs {
                let mut world = World {
                    chunks: world.chunks.clone(),
                    light: world.light.clone(),
                    ..World::default()
                };
                world.set_block(pos, block);
                let started = std::time::Instant::now();
                world.apply_light_edits(|_| false, Duration::MAX);
                total += started.elapsed();
                assert_eq!(world.light_dirty_count(), 0);
            }
            crate::bench::report_time(
                &format!("свет правки: {name}"),
                total / runs,
                std::time::Duration::from_micros(500),
            );
        }
    }
}
