//! Отсечение невидимого под землёй: какие чанки вообще могут быть видны из чанка камеры.
//!
//! У каждого чанка известно, какие пары его сторон соединены проходимыми клетками
//! (`ChunkVisibility`, считается при мешинге). Обход в ширину от чанка камеры переходит
//! в соседа, только если сторона, через которую пришли, соединена со стороной выхода,
//! и никогда не поворачивает назад по оси, по которой уже шёл: луч зрения проходит
//! чанки монотонно. Чанки, до которых обход не дошёл, точно не видны (пещеры за толщей
//! камня). Результат не зависит от направления взгляда и пересчитывается, только когда
//! камера переходит в другой чанк или меняется связность чанков.
//!
//! Большая часть ячеек — небо: открытые чанки над самым высоким не открытым чанком столбца.
//! Обход не идёт по нему ячейка за ячейкой: дойдя до неба, он помечает его целиком
//! и продолжает от всех его границ с рельефом, без ограничения направлений, — это
//! надмножество точного обхода, видимое не теряется.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use crate::world::{
    MAX_CHUNK_Y, MIN_CHUNK_Y, WORLD_HEIGHT_CHUNKS, block::Face, chunk::ChunkPos,
    visibility::ChunkVisibility,
};

/// Сторона кольцевой сетки в чанках (степень двойки). Загруженные чанки лежат не дальше
/// `VIEW_DISTANCE_RANGE.1 + UNLOAD_MARGIN` = 34 столбцов от камеры, поэтому две позиции
/// с одной ячейкой никогда не загружены одновременно.
const GRID_SIDE: i32 = 128;
const GRID_CELLS: usize = (GRID_SIDE * GRID_SIDE * WORLD_HEIGHT_CHUNKS) as usize;

/// Если изменилась только связность (подгрузились меши), обход повторяется не чаще этого:
/// при загрузке мира новые меши приходят каждый кадр. Смена чанка камеры — сразу.
const REFRESH_INTERVAL: Duration = Duration::from_millis(50);

pub struct OcclusionCuller {
    /// Связность сторон по ячейкам кольцевой сетки; неизвестные чанки открыты.
    visibility: Box<[u16]>,
    /// Чанки, до которых дошёл последний обход (бит на ячейку).
    reachable: Box<[u64]>,
    /// По столбцам сетки: нижний уровень (от `MIN_CHUNK_Y`) неба — открытых чанков,
    /// над которыми нет не открытых.
    sky: Box<[u8]>,
    /// Чанк камеры последнего обхода; `None` — отсечение выключено (всё достижимо).
    center: Option<ChunkPos>,
    /// Связность изменилась после последнего обхода.
    dirty: bool,
    last_traversal: Option<Instant>,
    /// Радиус обхода в столбцах.
    radius: i32,
}

impl OcclusionCuller {
    pub fn new(radius: i32) -> Self {
        Self {
            visibility: vec![ChunkVisibility::ALL.0; GRID_CELLS].into_boxed_slice(),
            reachable: vec![0; GRID_CELLS.div_ceil(64)].into_boxed_slice(),
            sky: vec![0; (GRID_SIDE * GRID_SIDE) as usize].into_boxed_slice(),
            center: None,
            dirty: true,
            last_traversal: None,
            radius,
        }
    }

    pub fn set_radius(&mut self, radius: i32) {
        self.radius = radius;
        self.dirty = true;
    }

    fn cell(pos: ChunkPos) -> Option<usize> {
        let y = pos.0.y - MIN_CHUNK_Y;
        if !(0..WORLD_HEIGHT_CHUNKS).contains(&y) {
            return None;
        }
        Some((((pos.0.z & MASK) * WORLD_HEIGHT_CHUNKS + y) * GRID_SIDE + (pos.0.x & MASK)) as usize)
    }

    /// Связность сторон чанка; выгруженный чанк — `ChunkVisibility::ALL`.
    pub fn set(&mut self, pos: ChunkPos, visibility: ChunkVisibility) {
        if let Some(cell) = Self::cell(pos)
            && self.visibility[cell] != visibility.0
        {
            self.visibility[cell] = visibility.0;
            self.dirty = true;
            let column = column_of(cell);
            let base = (column / SIDE * HEIGHT) * SIDE + column % SIDE;
            self.sky[column] = (0..HEIGHT)
                .rev()
                .find(|y| self.visibility[base + y * SIDE] != ChunkVisibility::ALL.0)
                .map_or(0, |y| y as u8 + 1);
        }
    }

    /// Пересчитывает достижимые чанки, если камера перешла в другой чанк или связность
    /// изменилась (не чаще `REFRESH_INTERVAL`). `enabled = false` (камера внутри непрозрачного блока, вне мира по
    /// высоте) — отсечение выключается. Возвращает, был ли обход.
    pub fn update(&mut self, camera: ChunkPos, enabled: bool) -> bool {
        let inside = (MIN_CHUNK_Y..MAX_CHUNK_Y).contains(&camera.0.y);
        if !enabled || !inside {
            self.center = None;
            self.dirty = true;
            return false;
        }
        let recent = self
            .last_traversal
            .is_some_and(|last| last.elapsed() < REFRESH_INTERVAL);
        if self.center == Some(camera) && (!self.dirty || recent) {
            return false;
        }
        self.center = Some(camera);
        self.dirty = false;
        self.last_traversal = Some(Instant::now());
        self.traverse(camera);
        true
    }

    /// Может ли чанк быть виден из чанка камеры.
    pub fn is_reachable(&self, pos: ChunkPos) -> bool {
        if self.center.is_none() {
            return true;
        }
        Self::cell(pos).is_some_and(|cell| self.reachable[cell / 64] & 1 << (cell % 64) != 0)
    }

    /// Обход в ширину по ячейкам сетки. Элемент очереди упакован в `u32`: ячейка
    /// (19 бит), сторона, через которую вошли (3 бита), и направления, по которым путь
    /// уже шёл (6 бит, по биту на `Face`).
    fn traverse(&mut self, camera: ChunkPos) {
        self.reachable.fill(0);
        let mut walk = Walk {
            culler: self,
            camera_x: camera.0.x & MASK,
            camera_z: camera.0.z & MASK,
            radius_sq: 0,
            sky_reached: false,
            queue: VecDeque::new(),
        };
        walk.radius_sq = (walk.culler.radius + 1) * (walk.culler.radius + 1);

        let start = Self::cell(camera).expect("камера внутри мира по высоте");
        if walk.is_sky(start) {
            walk.reach_sky();
        }
        walk.mark(start);
        for face in Face::ALL {
            walk.enter(start, face, 0);
        }
        while let Some(item) = walk.queue.pop_front() {
            let cell = (item & ((1 << 19) - 1)) as usize;
            let entered = Face::ALL[(item >> 19 & 7) as usize];
            let directions = item >> 22;
            let visibility = ChunkVisibility(walk.culler.visibility[cell]);
            for face in Face::ALL {
                // Не возвращаться назад по уже пройденному направлению.
                if directions & 1 << face.opposite().index() != 0
                    || !visibility.connects(entered, face)
                {
                    continue;
                }
                walk.enter(cell, face, directions);
            }
        }
    }
}

const SIDE: usize = GRID_SIDE as usize;
const HEIGHT: usize = WORLD_HEIGHT_CHUNKS as usize;
const MASK: i32 = GRID_SIDE - 1;
const _: () = assert!(GRID_CELLS < 1 << 19);

/// Столбец сетки ячейки (`z * SIDE + x`).
fn column_of(cell: usize) -> usize {
    cell / (SIDE * HEIGHT) * SIDE + cell % SIDE
}

/// Состояние одного обхода.
struct Walk<'a> {
    culler: &'a mut OcclusionCuller,
    camera_x: i32,
    camera_z: i32,
    radius_sq: i32,
    sky_reached: bool,
    queue: VecDeque<u32>,
}

impl Walk<'_> {
    fn is_sky(&self, cell: usize) -> bool {
        cell / SIDE % HEIGHT >= self.culler.sky[column_of(cell)] as usize
    }

    /// Помечает ячейку; `false`, если она уже была помечена.
    fn mark(&mut self, cell: usize) -> bool {
        let bit = 1 << (cell % 64);
        let word = &mut self.culler.reachable[cell / 64];
        let fresh = *word & bit == 0;
        *word |= bit;
        fresh
    }

    /// Соседняя ячейка через сторону `face`, если она в мире по высоте и в радиусе.
    fn neighbor(&self, cell: usize, face: Face) -> Option<usize> {
        let (x, rest) = ((cell % SIDE) as i32, cell / SIDE);
        let (y, z) = ((rest % HEIGHT) as i32, (rest / HEIGHT) as i32);
        let [nx, ny, nz] = face.normal();
        let (x, y, z) = ((x + nx) & MASK, y + ny, (z + nz) & MASK);
        if !(0..HEIGHT as i32).contains(&y) {
            return None;
        }
        // Смещение от камеры по кольцевой сетке — в диапазоне `-SIDE/2..SIDE/2`.
        let wrap = |delta: i32| ((delta + GRID_SIDE / 2) & MASK) - GRID_SIDE / 2;
        let (dx, dz) = (wrap(x - self.camera_x), wrap(z - self.camera_z));
        (dx * dx + dz * dz <= self.radius_sq)
            .then(|| (z as usize * HEIGHT + y as usize) * SIDE + x as usize)
    }

    /// Переход из `cell` через сторону `face` в непосещённого соседа.
    fn enter(&mut self, cell: usize, face: Face, directions: u32) {
        let Some(next) = self.neighbor(cell, face) else {
            return;
        };
        if self.is_sky(next) {
            self.reach_sky();
            return;
        }
        if self.mark(next) {
            let entered = face.opposite().index() as u32;
            let directions = directions | 1 << face.index();
            self.queue
                .push_back(next as u32 | entered << 19 | directions << 22);
        }
    }

    /// Обход дошёл до неба: оно помечается целиком в радиусе, а обход продолжается
    /// от каждой его границы с рельефом — вниз и вбок, с одним направлением в истории.
    fn reach_sky(&mut self) {
        if self.sky_reached {
            return;
        }
        self.sky_reached = true;
        let radius = self.culler.radius + 1;
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                if dx * dx + dz * dz > self.radius_sq {
                    continue;
                }
                let x = (self.camera_x + dx) & MASK;
                let z = (self.camera_z + dz) & MASK;
                let column = z as usize * SIDE + x as usize;
                let base = z as usize * HEIGHT * SIDE + x as usize;
                for y in self.culler.sky[column] as usize..HEIGHT {
                    self.mark(base + y * SIDE);
                }
            }
        }
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                if dx * dx + dz * dz > self.radius_sq {
                    continue;
                }
                let x = (self.camera_x + dx) & MASK;
                let z = (self.camera_z + dz) & MASK;
                let column = z as usize * SIDE + x as usize;
                let sky = self.culler.sky[column] as usize;
                let base = z as usize * HEIGHT * SIDE + x as usize;
                // Граница снизу и с боков: соседи ниже неба своего столбца.
                if sky > 0 {
                    self.enter_from_sky(base + sky * SIDE, Face::NegY);
                }
                for face in [Face::PosX, Face::NegX, Face::PosZ, Face::NegZ] {
                    for y in sky..HEIGHT {
                        let cell = base + y * SIDE;
                        let Some(next) = self.neighbor(cell, face) else {
                            break;
                        };
                        if self.is_sky(next) {
                            break;
                        }
                        self.enter_from_sky(cell, face);
                    }
                }
            }
        }
    }

    /// Шаг из ячейки неба в соседнюю не небесную ячейку.
    fn enter_from_sky(&mut self, sky_cell: usize, face: Face) {
        let Some(next) = self.neighbor(sky_cell, face) else {
            return;
        };
        if self.mark(next) {
            let entered = face.opposite().index() as u32;
            self.queue
                .push_back(next as u32 | entered << 19 | (1 << face.index()) << 22);
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::IVec3;

    use super::*;

    fn pos(x: i32, y: i32, z: i32) -> ChunkPos {
        ChunkPos(IVec3::new(x, y, z))
    }

    /// Земля из сплошного камня до чанка y = 2 с замкнутой полостью в (3, 0, 0).
    fn ground_with_pocket() -> OcclusionCuller {
        let mut culler = OcclusionCuller::new(8);
        for y in MIN_CHUNK_Y..=2 {
            for z in -10..=10 {
                for x in -10..=10 {
                    culler.set(pos(x, y, z), ChunkVisibility::NONE);
                }
            }
        }
        culler.set(pos(3, 0, 0), ChunkVisibility::ALL);
        culler
    }

    #[test]
    fn closed_cave_under_stone_is_hidden() {
        let mut culler = ground_with_pocket();
        assert!(culler.update(pos(0, 4, 0), true));
        // Верхний слой камня виден (его грани), глубже и полость — нет.
        assert!(culler.is_reachable(pos(3, 2, 0)));
        assert!(culler.is_reachable(pos(-7, 2, 4)));
        assert!(!culler.is_reachable(pos(3, 1, 0)));
        assert!(!culler.is_reachable(pos(3, 0, 0)));
        // Повтор без изменений — без обхода.
        assert!(!culler.update(pos(0, 4, 0), true));
    }

    #[test]
    fn shaft_from_surface_opens_the_cave() {
        let mut culler = ground_with_pocket();
        let shaft = ChunkVisibility(pair_mask(Face::PosY, Face::NegY));
        culler.set(pos(3, 2, 0), shaft);
        culler.set(pos(3, 1, 0), shaft);
        culler.update(pos(0, 4, 0), true);
        assert!(culler.is_reachable(pos(3, 0, 0)));
        // Из пещеры через шахту видно небо и поверхность, но не толщу камня.
        culler.update(pos(3, 0, 0), true);
        assert!(culler.is_reachable(pos(3, 2, 0)));
        assert!(culler.is_reachable(pos(2, 0, 0)));
        assert!(culler.is_reachable(pos(0, 2, 1)));
        assert!(!culler.is_reachable(pos(0, 0, 0)));
        assert!(!culler.is_reachable(pos(0, 1, 1)));
    }

    fn pair_mask(a: Face, b: Face) -> u16 {
        (0..16)
            .map(|bit| 1u16 << bit)
            .find(|&bit| ChunkVisibility(bit).connects(a, b))
            .unwrap()
    }

    #[test]
    fn disabled_culling_reaches_everything() {
        let mut culler = OcclusionCuller::new(4);
        culler.set(pos(1, 0, 0), ChunkVisibility::NONE);
        culler.update(pos(0, 0, 0), false);
        assert!(culler.is_reachable(pos(30, 0, 0)));
        culler.update(pos(0, MAX_CHUNK_Y + 3, 0), true);
        assert!(culler.is_reachable(pos(30, 0, 0)));
    }

    #[test]
    fn traversal_stays_within_radius() {
        let mut culler = OcclusionCuller::new(4);
        culler.update(pos(0, 0, 0), true);
        assert!(culler.is_reachable(pos(5, 0, 0)));
        assert!(!culler.is_reachable(pos(6, 0, 0)));
    }
}

#[cfg(test)]
mod bench {
    use std::{collections::HashMap, time::Instant};

    use glam::IVec3;

    use super::*;
    use crate::world::{block::BlockId, chunk::Chunk, generation::TerrainGenerator};

    /// Обход на настоящем рельефе с дальностью 32: время и доля отсечённых чанков
    /// с поверхности и из пещеры. `cargo test --release bench_occlusion -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_occlusion() {
        const RADIUS: i32 = 32;
        let generator = TerrainGenerator::new(42);
        let columns: Vec<(i32, i32)> = (-RADIUS..=RADIUS)
            .flat_map(|z| (-RADIUS..=RADIUS).map(move |x| (x, z)))
            .filter(|(x, z)| x * x + z * z <= RADIUS * RADIUS)
            .collect();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let chunks: HashMap<ChunkPos, Chunk> = std::thread::scope(|scope| {
            let handles: Vec<_> = columns
                .chunks(columns.len().div_ceil(threads))
                .map(|part| {
                    let generator = &generator;
                    scope.spawn(move || {
                        part.iter()
                            .flat_map(|&(x, z)| generator.generate_column(x, z))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .flat_map(|handle| handle.join().unwrap())
                .collect()
        });

        let mut culler = OcclusionCuller::new(RADIUS);
        for (pos, chunk) in &chunks {
            culler.set(*pos, ChunkVisibility::of(chunk));
        }
        let block = |pos: IVec3| {
            let (chunk, local) = ChunkPos::split(pos);
            chunks
                .get(&chunk)
                .map_or(BlockId::AIR, |chunk| chunk.get_local(local))
        };
        let surface = IVec3::new(8, generator.height(8, 8) + 2, 8);
        // Пещера: воздух глубоко под поверхностью ближе всего к центру.
        let cave = (WORLD_MIN_Y_FOR_BENCH..0)
            .flat_map(|y| (0..64).map(move |i| IVec3::new(i % 8 * 16 + 8, y, i / 8 * 16 + 8)))
            .find(|&pos| block(pos) == BlockId::AIR)
            .expect("пещера под центром");

        for (name, camera) in [("с поверхности", surface), ("из пещеры", cave)]
        {
            let camera_chunk = ChunkPos::split(camera).0;
            culler.dirty = true;
            let started = Instant::now();
            culler.update(camera_chunk, true);
            let elapsed = started.elapsed();
            let with_faces = chunks
                .iter()
                .filter(|(_, chunk)| ChunkVisibility::of(chunk) != ChunkVisibility::NONE)
                .count();
            let reachable = chunks
                .iter()
                .filter(|(pos, chunk)| {
                    ChunkVisibility::of(chunk) != ChunkVisibility::NONE
                        && culler.is_reachable(**pos)
                })
                .count();
            let marked: u32 = culler.reachable.iter().map(|w| w.count_ones()).sum();
            println!(
                "{name} ({camera}): ячеек {marked}, обход {elapsed:?}, достижимо {reachable} из {with_faces} чанков с проходами"
            );
            crate::bench::report_time(
                &format!("обход отсечения {name}"),
                elapsed,
                std::time::Duration::from_micros(500),
            );
        }
    }

    const WORLD_MIN_Y_FOR_BENCH: i32 = crate::world::WORLD_MIN_Y + 8;
}
