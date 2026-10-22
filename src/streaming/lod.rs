//! Какие плитки дальнего рельефа нужны вокруг центра загрузки: у каждого уровня детализации
//! своё кольцо (`lod::LodRings`) — от края загруженных чанков (или прошлого уровня) до горизонта.

use std::collections::HashSet;

use glam::Vec2;

use super::{
    ColumnPos,
    jobs::{WorldJob, WorldTasks, job_priority},
};
use crate::world::{
    chunk::CHUNK_SIZE,
    lod::{self, LodRings, LodTile},
};

/// Где нужны плитки, в блоках от середины центрального столбца.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LodReach {
    /// Ближе этого радиуса плиток нет: там чанки (и их тени).
    pub inner: f32,
    /// Плитки, задевающие круг этого радиуса, — только нулевого уровня. Под чанками плитки
    /// нужны лишь дальнему каскаду теней (`shadows::SHADOW_TILES_FROM`) и должны совпадать с
    /// чанками столбец в столбец, иначе неровности рельефа затеняют сами себя; 0 — нет.
    pub fine: f32,
}

impl LodReach {
    /// Плитки от начала полосы перехода `edge − blend` (с запасом в полчанка). С плитками для
    /// теней (`shadow_tiles` — радиус, дальше которого дальний каскад берёт рельеф плитками)
    /// — и под чанками от него, всё ближе края чанков — нулевого уровня.
    pub fn new(edge: f32, blend: f32, shadow_tiles: Option<f32>) -> Self {
        let chunks = (edge - blend - CHUNK_SIZE as f32 / 2.0).max(0.0);
        match shadow_tiles {
            None => Self {
                inner: chunks,
                fine: 0.0,
            },
            Some(from) => Self {
                inner: from.clamp(0.0, chunks),
                fine: (edge - blend).max(0.0),
            },
        }
    }
}

pub struct LodStreamer {
    /// Где нужны плитки.
    reach: LodReach,
    /// Кольца уровней; `None` — дальний рельеф выключен.
    rings: Option<LodRings>,
    center: Option<ColumnPos>,
    needed: HashSet<LodTile>,
    requested: HashSet<LodTile>,
    loaded: HashSet<LodTile>,
    /// Ставшие ненужными плитки, которые ещё на GPU: их убирают, только когда место
    /// закроют новые плитки, — иначе при движении вдали мелькают дыры.
    retiring: HashSet<LodTile>,
}

impl LodStreamer {
    pub fn new() -> Self {
        Self {
            reach: LodReach::default(),
            rings: None,
            center: None,
            needed: HashSet::new(),
            requested: HashSet::new(),
            loaded: HashSet::new(),
            retiring: HashSet::new(),
        }
    }

    /// Где нужны плитки и кольца уровней (`None` — без дальнего рельефа).
    pub fn configure(&mut self, reach: LodReach, rings: Option<LodRings>) {
        if (self.reach, self.rings) == (reach, rings) {
            return;
        }
        self.reach = reach;
        self.rings = rings;
        // Сброс центра заставит `update` пересчитать нужные плитки.
        self.center = None;
    }

    pub fn loaded_tiles(&self) -> usize {
        self.loaded.len() + self.retiring.len()
    }

    /// Заказывает недостающие плитки при смене центра. Возвращает плитки, которые пора
    /// убрать с GPU.
    pub fn update(&mut self, center: Option<ColumnPos>, tasks: &WorldTasks) -> Vec<LodTile> {
        let Some(center) = center else {
            return Vec::new();
        };
        if self.center != Some(center) {
            self.center = Some(center);
            self.retarget(center, tasks);
        }
        if self.retiring.is_empty() {
            return Vec::new();
        }
        let removed: Vec<LodTile> = self
            .retiring
            .iter()
            .copied()
            .filter(|&tile| self.rings.is_none() || self.replaced(tile))
            .collect();
        for tile in &removed {
            self.retiring.remove(tile);
        }
        removed
    }

    fn retarget(&mut self, center: ColumnPos, tasks: &WorldTasks) {
        self.needed = match self.rings {
            Some(rings) => tiles_around(center, self.reach, rings)
                .into_iter()
                .collect(),
            None => HashSet::new(),
        };
        let needed = &self.needed;
        // Вернувшиеся в нужные плитки ещё на GPU — заказывать их не надо.
        let back: Vec<LodTile> = self
            .retiring
            .iter()
            .copied()
            .filter(|tile| needed.contains(tile))
            .collect();
        for tile in back {
            self.retiring.remove(&tile);
            self.loaded.insert(tile);
        }
        let middle = column_middle(center);
        // Плитки только для теней под чанками — после всего, что видно.
        let shadow_only = (self.reach.fine / CHUNK_SIZE as f32).powi(2) as u32 * 3;
        for &tile in needed {
            if !self.loaded.contains(&tile) && self.requested.insert(tile) {
                let job = WorldJob::Lod(tile);
                let mut priority = job_priority(&job, center);
                if distances(middle, tile).1 <= self.reach.fine {
                    priority += shadow_only;
                }
                tasks.submit(job, priority);
            }
        }
        self.requested.retain(|tile| needed.contains(tile));
        let stale: Vec<LodTile> = self
            .loaded
            .iter()
            .copied()
            .filter(|tile| !needed.contains(tile))
            .collect();
        for tile in stale {
            self.loaded.remove(&tile);
            self.retiring.insert(tile);
        }
    }

    /// Место ненужной плитки закрыто: нужные плитки на её площади загружены (или их там
    /// нет — там чанки).
    fn replaced(&self, tile: LodTile) -> bool {
        for level in tile.level + 1..lod::MAX_LEVELS as u8 {
            let ancestor = LodTile::containing(level, tile.origin());
            if self.needed.contains(&ancestor) {
                return self.loaded.contains(&ancestor);
            }
        }
        self.covered(tile)
    }

    fn covered(&self, tile: LodTile) -> bool {
        if self.needed.contains(&tile) {
            return self.loaded.contains(&tile);
        }
        tile.level == 0 || tile.children().into_iter().all(|child| self.covered(child))
    }

    /// Принимает готовую плитку, если она всё ещё нужна.
    pub fn accept(&mut self, tile: LodTile) -> bool {
        if self.requested.remove(&tile) && self.needed.contains(&tile) {
            self.loaded.insert(tile);
            true
        } else {
            false
        }
    }
}

/// Середина столбца `center` в блоках — центр колец плиток.
fn column_middle(center: ColumnPos) -> Vec2 {
    (center.as_vec2() + 0.5) * CHUNK_SIZE as f32
}

/// Расстояния по горизонтали от `middle` до ближней и дальней точек плитки.
fn distances(middle: Vec2, tile: LodTile) -> (f32, f32) {
    let size = tile.blocks() as f32;
    let min = tile.origin().as_vec2();
    let max = min + Vec2::splat(size);
    let nearest = middle.clamp(min, max).distance(middle);
    let farthest = (middle - min).abs().max((middle - max).abs()).length();
    (nearest, farthest)
}

/// Плитки вокруг центра `center` — квадродерево: плитка самого грубого уровня в круге
/// горизонта делится на четыре более подробные, если заходит в кольцо следующего уровня
/// (или в круг `reach.fine`); плитки целиком ближе `reach.inner` не нужны. Плитки не
/// перекрываются и покрывают весь круг.
pub fn tiles_around(center: ColumnPos, reach: LodReach, rings: LodRings) -> Vec<LodTile> {
    let block = CHUNK_SIZE as f32;
    let middle = column_middle(center);
    let radius = |columns: i32| columns as f32 * block;
    let distances = |tile: LodTile| distances(middle, tile);

    let top = rings.levels() - 1;
    let outer = radius(rings.horizon);
    let span = outer as i32 + LodTile::blocks_at(top);
    let first = LodTile::containing(top, middle.as_ivec2() - span).pos;
    let last = LodTile::containing(top, middle.as_ivec2() + span).pos;
    let mut pending = Vec::new();
    for z in first.y..=last.y {
        for x in first.x..=last.x {
            let tile = LodTile {
                level: top,
                pos: glam::IVec2::new(x, z),
            };
            if distances(tile).0 < outer {
                pending.push(tile);
            }
        }
    }

    let mut tiles = Vec::new();
    while let Some(tile) = pending.pop() {
        let (nearest, farthest) = distances(tile);
        if farthest <= reach.inner {
            continue;
        }
        let split_within = radius(rings.radius(tile.level.saturating_sub(1))).max(reach.fine);
        if tile.level > 0 && nearest < split_within {
            pending.extend(tile.children());
        } else {
            tiles.push(tile);
        }
    }
    tiles
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use glam::IVec2;

    use super::*;

    #[test]
    fn tiles_cover_the_disk_once_and_get_coarser_outward() {
        let rings = LodRings {
            first: 16,
            horizon: 256,
        };
        let reach = |inner| LodReach { inner, fine: 0.0 };
        let tiles = tiles_around(IVec2::ZERO, reach(128.0), rings);
        // Каждая точка круга покрыта ровно одной плиткой (кроме области чанков).
        let mut cover: HashMap<IVec2, u32> = HashMap::new();
        let step = LodTile::blocks_at(0);
        assert_eq!(step, CHUNK_SIZE as i32);
        for tile in &tiles {
            let cells = tile.blocks() / step;
            for z in 0..cells {
                for x in 0..cells {
                    *cover
                        .entry(tile.origin() / step + IVec2::new(x, z))
                        .or_default() += 1;
                }
            }
        }
        assert!(cover.values().all(|&count| count == 1));
        let covered = |x: i32, z: i32| cover.contains_key(&(IVec2::new(x, z) / step));
        assert!(!covered(8, 8), "в области чанков плиток нет");
        assert!(covered(600, 0) && covered(0, -2000) && covered(-3000, 2500));
        assert!(!covered(5000, 0));

        let level_at = |x: i32, z: i32| {
            tiles
                .iter()
                .find(|tile| {
                    let (min, size) = (tile.origin(), tile.blocks());
                    (min.x..min.x + size).contains(&x) && (min.y..min.y + size).contains(&z)
                })
                .map(|tile| tile.level)
        };
        assert_eq!(level_at(200, 0), Some(0));
        assert_eq!(level_at(400, 0), Some(1));
        assert_eq!(level_at(600, 0), Some(2));
        assert_eq!(level_at(1600, 0), Some(3));
        assert_eq!(level_at(3500, 0), Some(4));
        // Чанки дальше ближнего кольца — плиток нулевого уровня нет.
        assert!(
            tiles_around(IVec2::ZERO, reach(600.0), rings)
                .iter()
                .all(|tile| tile.level > 0)
        );
    }

    /// Плитки для теней под чанками: до `fine` — только нулевого уровня, покрытие то же.
    #[test]
    fn tiles_under_chunks_are_finest() {
        let rings = LodRings {
            first: 16,
            horizon: 64,
        };
        let reach = LodReach {
            inner: 120.0,
            fine: 420.0,
        };
        let tiles = tiles_around(IVec2::ZERO, reach, rings);
        let middle = column_middle(IVec2::ZERO);
        let mut area = 0;
        for &tile in &tiles {
            let (nearest, farthest) = distances(middle, tile);
            assert!(farthest > reach.inner);
            if nearest < reach.fine {
                assert_eq!(tile.level, 0, "{tile:?}");
            }
            area += tile.blocks() * tile.blocks();
        }
        let coarse = tiles_around(
            IVec2::ZERO,
            LodReach {
                inner: 120.0,
                fine: 0.0,
            },
            rings,
        );
        assert_eq!(
            area,
            coarse
                .iter()
                .map(|tile| tile.blocks() * tile.blocks())
                .sum::<i32>()
        );
        assert!(tiles.len() > coarse.len());
    }
}
