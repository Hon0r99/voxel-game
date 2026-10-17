//! Регионы отсечения: чанки с мешами сгруппированы в квадраты `CULL_REGION` × `CULL_REGION`
//! столбцов с общей коробкой по высоте. Пирамида видимости и каскады теней сначала проверяют
//! регионы (их десятки), а чанки — только в регионах, которые пирамида пересекает частично:
//! целиком снаружи или целиком внутри региона ответ для всех его чанков тот же, что дала бы
//! поштучная проверка (`Frustum::classify_aabb`). Порядок обхода чанков не меняется.

use std::collections::HashMap;

use glam::{IVec2, Vec3};

use super::camera::{Cull, Frustum};
use crate::world::chunk::{CHUNK_SIZE, ChunkPos};

/// Сторона региона в столбцах чанков.
const CULL_REGION: i32 = 8;

#[derive(Default)]
pub(super) struct CullRegions {
    index: HashMap<IVec2, u32>,
    regions: Vec<Region>,
    /// Номера опустевших регионов для повторного использования.
    free: Vec<u32>,
}

#[derive(Clone, Copy)]
struct Region {
    key: IVec2,
    chunks: u32,
    /// Нижняя и верхняя секции чанков с мешами (включительно). Только растут, пока регион
    /// не опустеет: коробка консервативна.
    min_y: i32,
    max_y: i32,
}

impl CullRegions {
    /// Учитывает меш чанка `pos`; возвращает номер его региона.
    pub(super) fn add(&mut self, pos: ChunkPos) -> u32 {
        let key = pos.column().div_euclid(IVec2::splat(CULL_REGION));
        let y = pos.0.y;
        let id = match self.index.get(&key) {
            Some(&id) => id,
            None => {
                let region = Region {
                    key,
                    chunks: 0,
                    min_y: y,
                    max_y: y,
                };
                let id = match self.free.pop() {
                    Some(id) => {
                        self.regions[id as usize] = region;
                        id
                    }
                    None => {
                        self.regions.push(region);
                        self.regions.len() as u32 - 1
                    }
                };
                self.index.insert(key, id);
                id
            }
        };
        let region = &mut self.regions[id as usize];
        region.chunks += 1;
        region.min_y = region.min_y.min(y);
        region.max_y = region.max_y.max(y);
        id
    }

    /// Меш чанка из региона `id` убран.
    pub(super) fn remove(&mut self, id: u32) {
        let region = &mut self.regions[id as usize];
        region.chunks -= 1;
        if region.chunks == 0 {
            self.index.remove(&region.key);
            self.free.push(id);
        }
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Положение каждого региона относительно пирамиды (по номеру региона) в `out`.
    pub(super) fn classify(&self, frustum: &Frustum, out: &mut Vec<Cull>) {
        let size = CHUNK_SIZE as f32;
        let side = (CULL_REGION * CHUNK_SIZE as i32) as f32;
        out.clear();
        out.extend(self.regions.iter().map(|region| {
            if region.chunks == 0 {
                return Cull::Outside;
            }
            let min = Vec3::new(
                region.key.x as f32 * side,
                region.min_y as f32 * size,
                region.key.y as f32 * side,
            );
            let max = Vec3::new(min.x + side, (region.max_y + 1) as f32 * size, min.z + side);
            frustum.classify_aabb(min, max)
        }));
    }
}

#[cfg(test)]
mod tests {
    use glam::{
        IVec3,
        camera::rh::{proj::directx, view},
    };

    use super::*;

    /// Регионы дают тот же ответ, что и поштучная проверка, — для чанков в разных регионах
    /// и пирамид, пересекающих их по-разному.
    #[test]
    fn regions_match_per_chunk_test() {
        let mut regions = CullRegions::default();
        let chunks: Vec<(ChunkPos, u32)> = (-20..20)
            .flat_map(|x| (-20..20).map(move |z| (x, z)))
            .flat_map(|(x, z)| [(x, -4, z), (x, 3, z), (x, 12, z)])
            .map(|(x, y, z)| ChunkPos(IVec3::new(x, y, z)))
            .map(|pos| (pos, regions.add(pos)))
            .collect();
        let look = |eye: Vec3, forward: Vec3| view::look_to_mat4(eye, forward, Vec3::Z);
        let frustums = [
            directx::perspective(1.2, 1.6, 400.0, 0.1)
                * look(Vec3::new(5.0, 70.0, 3.0), Vec3::new(1.0, -0.3, 0.4)),
            directx::orthographic(-40.0, 40.0, -40.0, 40.0, 0.0, 300.0)
                * look(Vec3::new(0.0, 150.0, 0.0), Vec3::new(0.3, -1.0, 0.2)),
            // Накрывает несколько регионов целиком.
            directx::orthographic(-200.0, 200.0, -200.0, 200.0, 0.0, 1000.0)
                * look(Vec3::new(10.0, 500.0, 0.0), Vec3::NEG_Y),
        ]
        .map(Frustum::from_view_projection);
        let mut classes = Vec::new();
        let mut kinds = [0; 3];
        for frustum in &frustums {
            regions.classify(frustum, &mut classes);
            for &(pos, region) in &chunks {
                let min = pos.origin().as_vec3();
                let exact = frustum.intersects_aabb(min, min + Vec3::splat(CHUNK_SIZE as f32));
                let class = classes[region as usize];
                kinds[class as usize] += 1;
                assert_eq!(class.admits(|| exact), exact, "{pos:?}");
            }
        }
        assert!(kinds.iter().all(|&count| count > 0), "{kinds:?}");
    }

    #[test]
    fn emptied_regions_are_reused() {
        let mut regions = CullRegions::default();
        let a = regions.add(ChunkPos(IVec3::new(0, 0, 0)));
        let b = regions.add(ChunkPos(IVec3::new(100, 0, 0)));
        regions.remove(a);
        let c = regions.add(ChunkPos(IVec3::new(-100, 2, 0)));
        assert_eq!(a, c);
        assert_ne!(b, c);
        assert_eq!(regions.regions.len(), 2);
    }
}
