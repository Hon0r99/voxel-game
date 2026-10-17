use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use super::{
    ChunkStreamer, ColumnPos,
    jobs::{WorldJob, WorldTasks, job_priority},
};
use crate::world::{World, lighting::LightRegion};

/// Больше столбцов за кадр в бюджет отправки не помещается.
const DISPATCH_LIMIT: usize = 1024;

/// Отправляет столбцы с устаревшим светом на пересчёт и отбрасывает устаревшие результаты.
#[derive(Default)]
pub struct LightScheduler {
    /// Последняя отправленная ревизия для каждого столбца, чей свет ещё считается.
    in_flight: HashMap<ColumnPos, u64>,
    next_revision: u64,
}

impl LightScheduler {
    pub fn in_flight(&self) -> usize {
        self.in_flight.len()
    }

    /// Сначала обновляет свет правок блоков пошагово (`World::apply_light_edits`), затем
    /// разбирает столбцы с устаревшим светом, ближние первыми, в пределах бюджета.
    /// Свет считается, только когда загружены все 8 соседей: иначе расчёт был бы неверным;
    /// загрузка недостающего соседа сама пометит столбец заново.
    pub fn dispatch(
        &mut self,
        world: &mut World,
        streamer: &ChunkStreamer,
        tasks: &WorldTasks,
        budget: Duration,
    ) {
        let started = Instant::now();
        world.apply_light_edits(|column| self.in_flight.contains_key(&column), budget);
        let center = streamer.center().unwrap_or_default();

        for column in world.light_dirty_by_distance(center, DISPATCH_LIMIT) {
            if started.elapsed() >= budget {
                break;
            }
            world.mark_light_clean(column);
            if !streamer.is_renderable(column) {
                continue;
            }

            let revision = self.next_revision;
            self.next_revision += 1;
            self.in_flight.insert(column, revision);

            let job = WorldJob::Light {
                column,
                revision,
                region: Box::new(LightRegion::gather(world, column)),
            };
            let priority = job_priority(&job, center);
            tasks.submit(job, priority);
        }
    }

    /// Принимает результат, только если это последняя отправленная ревизия столбца.
    pub fn accept(&mut self, column: ColumnPos, revision: u64) -> bool {
        if self.in_flight.get(&column) == Some(&revision) {
            self.in_flight.remove(&column);
            true
        } else {
            false
        }
    }
}
