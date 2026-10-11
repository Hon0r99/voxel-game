//! Какие плитки дальнего рельефа нужны вокруг центра загрузки: у каждого уровня детализации
//! своё кольцо — от края загруженных чанков (или прошлого уровня) до `lod::LEVEL_RADII`.

use std::collections::HashSet;

use glam::Vec2;

use super::{
    ColumnPos,
    jobs::{WorldJob, WorldTasks, job_priority},
};
use crate::world::{
    chunk::CHUNK_SIZE,
    lod::{self, LodTile},
};

pub struct LodStreamer {
    /// Внутри этого радиуса (в столбцах) мир нарисован чанками — плитки там не нужны.
    inner: i32,
    center: Option<ColumnPos>,
    needed: HashSet<LodTile>,
    requested: HashSet<LodTile>,
    loaded: HashSet<LodTile>,
}

impl LodStreamer {
    pub fn new(inner: i32) -> Self {
        Self {
            inner,
            center: None,
            needed: HashSet::new(),
            requested: HashSet::new(),
            loaded: HashSet::new(),
        }
    }

    pub fn set_inner_radius(&mut self, inner: i32) {
        self.inner = inner;
        // Сброс центра заставит `update` пересчитать нужные плитки.
        self.center = None;
    }

    pub fn loaded_tiles(&self) -> usize {
        self.loaded.len()
    }

    /// Заказывает недостающие плитки при смене центра. Возвращает плитки, которые
    /// больше не нужны: их пора убрать с GPU.
    pub fn update(&mut self, center: Option<ColumnPos>, tasks: &WorldTasks) -> Vec<LodTile> {
        let Some(center) = center else {
            return Vec::new();
        };
        if self.center == Some(center) {
            return Vec::new();
        }
        self.center = Some(center);
        self.needed = tiles_around(center, self.inner).into_iter().collect();

        for &tile in &self.needed {
            if !self.loaded.contains(&tile) && self.requested.insert(tile) {
                let job = WorldJob::Lod(tile);
                let priority = job_priority(&job, center);
                tasks.submit(job, priority);
            }
        }
        let needed = &self.needed;
        self.requested.retain(|tile| needed.contains(tile));
        let removed: Vec<LodTile> = self
            .loaded
            .iter()
            .copied()
            .filter(|tile| !needed.contains(tile))
            .collect();
        for tile in &removed {
            self.loaded.remove(tile);
        }
        removed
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

/// Плитки вокруг центра `center` (`inner` — радиус чанков в столбцах) — квадродерево:
/// плитка самого грубого уровня в круге `lod::LEVEL_RADII` делится на четыре более подробные,
/// если заходит в кольцо следующего уровня; плитки нулевого уровня целиком внутри чанков
/// не нужны. Плитки не перекрываются и покрывают весь круг.
pub fn tiles_around(center: ColumnPos, inner: i32) -> Vec<LodTile> {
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

    let top = (lod::LEVELS - 1) as u8;
    let outer = radius(lod::LEVEL_RADII[top as usize]);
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
        if tile.level == 0 {
            if farthest > radius(inner) {
                tiles.push(tile);
            }
        } else if nearest < radius(lod::LEVEL_RADII[tile.level as usize - 1]) {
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
        let tiles = tiles_around(IVec2::ZERO, 8);
        // Каждая точка круга покрыта ровно одной плиткой (кроме области чанков).
        let mut cover: HashMap<IVec2, u32> = HashMap::new();
        let step = LodTile::blocks_at(0);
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
        assert_eq!(level_at(600, 0), Some(0));
        assert_eq!(level_at(1600, 0), Some(1));
        assert_eq!(level_at(3500, 0), Some(2));
        // Чанки дальше ближнего кольца — плиток нулевого уровня нет.
        assert!(
            tiles_around(IVec2::ZERO, 200)
                .iter()
                .all(|tile| tile.level > 0)
        );
    }
}
