use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use glam::IVec3;

use super::{
    ChunkStreamer, column_of,
    jobs::{WorldJob, WorldTasks, job_priority},
};
use crate::world::{
    CoordMap, World,
    chunk::ChunkPos,
    meshing::{self, DECOR_RADIUS, NeighborhoodSnapshot},
    pixel_plate::PixelMasks,
    visibility::ChunkVisibility,
};

/// Больше чанков за кадр в бюджет отправки не помещается.
const DISPATCH_LIMIT: usize = 2048;

/// Отправляет изменённые чанки на мешинг в рабочие потоки и отбрасывает устаревшие результаты.
#[derive(Default)]
pub struct MeshScheduler {
    /// Последняя отправленная ревизия для каждого чанка, чей меш ещё строится.
    in_flight: CoordMap<ChunkPos, u64>,
    next_revision: u64,
    /// Маски пикселей текстур: чанки рядом с игроком строятся с пиксельными растениями.
    pixel_masks: Arc<PixelMasks>,
}

impl MeshScheduler {
    pub fn new(pixel_masks: PixelMasks) -> Self {
        Self {
            pixel_masks: Arc::new(pixel_masks),
            ..Self::default()
        }
    }

    pub fn in_flight(&self) -> usize {
        self.in_flight.len()
    }

    /// Разбирает грязные чанки, ближние первыми, в пределах бюджета. Отрисовываемые уходят
    /// на мешинг; для остальных (выгруженных, без загруженных соседей, без граней)
    /// возвращаются позиции, чьи меши нужно убрать, и связность их сторон для отсечения.
    pub fn dispatch(
        &mut self,
        world: &mut World,
        streamer: &ChunkStreamer,
        tasks: &WorldTasks,
        budget: Duration,
    ) -> Vec<(ChunkPos, ChunkVisibility)> {
        let started = Instant::now();
        let center = streamer.center().unwrap_or_default();
        let mut removed = Vec::new();

        let center_chunk = ChunkPos(IVec3::new(center.x, 0, center.y));
        for pos in world.dirty_chunks_by_distance(center_chunk, DISPATCH_LIMIT) {
            if started.elapsed() >= budget {
                break;
            }
            world.mark_clean(pos);

            // Выгруженный чанк, чанк без загруженных соседей и чанк, у которого заведомо
            // нет граней (воздух, толща камня), — без меша.
            let renderable = streamer.is_renderable(column_of(pos));
            if !renderable || meshing::has_no_faces(world, pos) {
                self.in_flight.remove(&pos);
                // Выгруженный или неотрисовываемый чанк считается открытым, толща камня — нет.
                let visibility = match world.chunk(pos) {
                    Some(chunk) if renderable => ChunkVisibility::of(chunk),
                    _ => ChunkVisibility::ALL,
                };
                removed.push((pos, visibility));
                continue;
            }
            // Свет столбца ещё не посчитан: когда он придёт, чанк будет помечен заново.
            let Some(light) = world.column_light(column_of(pos)).cloned() else {
                continue;
            };

            let revision = self.next_revision;
            self.next_revision += 1;
            self.in_flight.insert(pos, revision);

            let job = WorldJob::Mesh {
                pos,
                revision,
                neighborhood: Box::new(NeighborhoodSnapshot::gather(world, pos, light)),
                decor: ((column_of(pos) - center).length_squared() <= DECOR_RADIUS * DECOR_RADIUS)
                    .then(|| self.pixel_masks.clone()),
            };
            let priority = job_priority(&job, center);
            tasks.submit(job, priority);
        }

        removed
    }

    /// Принимает результат, только если это последняя отправленная ревизия чанка.
    pub fn accept(&mut self, pos: ChunkPos, revision: u64) -> bool {
        if self.in_flight.get(&pos) == Some(&revision) {
            self.in_flight.remove(&pos);
            true
        } else {
            false
        }
    }
}
