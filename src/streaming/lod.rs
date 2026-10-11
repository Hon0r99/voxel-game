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

pub struct LodStreamer {
    /// Внутри этого радиуса (в блоках от середины центрального столбца) мир нарисован
    /// чанками — плитки там не нужны.
    inner: f32,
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
            inner: 0.0,
            rings: None,
            center: None,
            needed: HashSet::new(),
            requested: HashSet::new(),
            loaded: HashSet::new(),
            retiring: HashSet::new(),
        }
    }

    /// Радиус чанков (в блоках) и кольца уровней (`None` — без дальнего рельефа).
    pub fn configure(&mut self, inner: f32, rings: Option<LodRings>) {
        if (self.inner, self.rings) == (inner, rings) {
            return;
        }
        self.inner = inner;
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
            Some(rings) => tiles_around(center, self.inner, rings)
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
        for &tile in needed {
            if !self.loaded.contains(&tile) && self.requested.insert(tile) {
                let job = WorldJob::Lod(tile);
                let priority = job_priority(&job, center);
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

/// Плитки вокруг центра `center` (`inner` — радиус чанков в блоках) — квадродерево:
/// плитка самого грубого уровня в круге горизонта делится на четыре более подробные,
/// если заходит в кольцо следующего уровня; плитки целиком внутри чанков не нужны.
/// Плитки не перекрываются и покрывают весь круг.
pub fn tiles_around(center: ColumnPos, inner: f32, rings: LodRings) -> Vec<LodTile> {
    let block = CHUNK_SIZE as f32;
    let middle = (center.as_vec2() + 0.5) * block;
    let radius = |columns: i32| columns as f32 * block;
    let distances = |tile: LodTile| {
        let size = tile.blocks() as f32;
        let min = tile.origin().as_vec2();
        let max = min + Vec2::splat(size);
        let nearest = middle.clamp(min, max).distance(middle);
        let farthest = (middle - min).abs().max((middle - max).abs()).length();
        (nearest, farthest)
    };

    let top = rings.levels() - 1;
    let outer = radius(rings.horizon);
    let reach = outer as i32 + LodTile::blocks_at(top);
    let first = LodTile::containing(top, middle.as_ivec2() - reach).pos;
    let last = LodTile::containing(top, middle.as_ivec2() + reach).pos;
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
        if farthest <= inner {
            continue;
        }
        if tile.level > 0 && nearest < radius(rings.radius(tile.level - 1)) {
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
        let tiles = tiles_around(IVec2::ZERO, 128.0, rings);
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
            tiles_around(IVec2::ZERO, 600.0, rings)
                .iter()
                .all(|tile| tile.level > 0)
        );
    }
}
