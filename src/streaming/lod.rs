//! Какие плитки дальнего рельефа нужны вокруг центра загрузки: кольцо между краем
//! загруженных чанков и дальним радиусом.

use std::collections::HashSet;

use glam::{IVec2, Vec2};

use super::{
    ColumnPos,
    jobs::{WorldJob, WorldTasks, job_priority},
};
use crate::world::{chunk::CHUNK_SIZE, lod};

pub struct LodStreamer {
    /// Внутри этого радиуса (в столбцах) мир нарисован чанками — плитки там не нужны.
    inner: i32,
    /// Дальний радиус рельефа в столбцах.
    outer: i32,
    center: Option<ColumnPos>,
    needed: HashSet<IVec2>,
    requested: HashSet<IVec2>,
    loaded: HashSet<IVec2>,
}

impl LodStreamer {
    pub fn new(inner: i32, outer: i32) -> Self {
        Self {
            inner,
            outer,
            center: None,
            needed: HashSet::new(),
            requested: HashSet::new(),
            loaded: HashSet::new(),
        }
    }

    pub fn set_radii(&mut self, inner: i32, outer: i32) {
        self.inner = inner;
        self.outer = outer;
        // Сброс центра заставит `update` пересчитать нужные плитки.
        self.center = None;
    }

    pub fn loaded_tiles(&self) -> usize {
        self.loaded.len()
    }

    /// Заказывает недостающие плитки при смене центра. Возвращает плитки, которые
    /// больше не нужны: их пора убрать с GPU.
    pub fn update(&mut self, center: Option<ColumnPos>, tasks: &WorldTasks) -> Vec<IVec2> {
        let Some(center) = center else {
            return Vec::new();
        };
        if self.center == Some(center) {
            return Vec::new();
        }
        self.center = Some(center);
        self.needed = needed_tiles(center, self.inner, self.outer);

        for &tile in &self.needed {
            if !self.loaded.contains(&tile) && self.requested.insert(tile) {
                let job = WorldJob::Lod(tile);
                let priority = job_priority(&job, center);
                tasks.submit(job, priority);
            }
        }
        let needed = &self.needed;
        self.requested.retain(|tile| needed.contains(tile));
        let removed: Vec<IVec2> = self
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
    pub fn accept(&mut self, tile: IVec2) -> bool {
        if self.requested.remove(&tile) && self.needed.contains(&tile) {
            self.loaded.insert(tile);
            true
        } else {
            false
        }
    }
}

/// Плитки, которые хоть частью лежат в кольце `inner..outer` столбцов от центра.
fn needed_tiles(center: ColumnPos, inner: i32, outer: i32) -> HashSet<IVec2> {
    let block = CHUNK_SIZE as f32;
    let middle = (center.as_vec2() + 0.5) * block;
    let (inner, outer) = (inner as f32 * block, outer as f32 * block);
    let size = lod::TILE_BLOCKS as f32;

    let reach = IVec2::splat(outer as i32 / CHUNK_SIZE as i32 + 1);
    let (first, last) = (lod::tile_of(center - reach), lod::tile_of(center + reach));
    let mut tiles = HashSet::new();
    for z in first.y..=last.y {
        for x in first.x..=last.x {
            let min = IVec2::new(x, z).as_vec2() * size;
            let max = min + Vec2::splat(size);
            let nearest = middle.clamp(min, max).distance(middle);
            let farthest = (middle - min).abs().max((middle - max).abs()).length();
            if nearest < outer && farthest > inner {
                tiles.insert(IVec2::new(x, z));
            }
        }
    }
    tiles
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_excludes_loaded_area_and_far_corners() {
        let tiles = needed_tiles(IVec2::ZERO, 8, 40);
        // Плитка у центра целиком внутри загруженных чанков.
        assert!(!tiles.contains(&IVec2::ZERO));
        // На краю кольца — нужна, далеко по диагонали — уже нет.
        assert!(tiles.contains(&IVec2::new(9, 0)));
        assert!(!tiles.contains(&IVec2::new(9, 9)));
    }
}
