//! Отладочный оверлей F3.

use super::*;

impl State {
    /// Строки отладочного оверлея. Статистика кадра обновляется раз в секунду,
    /// остальное — каждый кадр.
    pub(super) fn overlay_lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "{WINDOW_TITLE}  мир {}  seed {}  игроков {}",
            self.name,
            self.seed,
            self.others.len() + 1
        )];
        let feet = self.player.position.floor().as_ivec3();
        lines.push(self.generator.describe(feet.x, feet.z));

        match self.frame_summary {
            Some(
                summary @ FrameSummary {
                    fps,
                    frame_ms,
                    worst_frame_ms,
                    cpu_ms,
                    worst_cpu_ms,
                    wait_ms,
                    gpu_ms,
                    gpu_sections_ms,
                },
            ) => {
                let gpu = gpu_ms.map_or(String::from("-"), |gpu| format!("{gpu:.2} мс"));
                let potential = summary.potential_fps();
                lines.push(format!(
                    "{fps:.0} FPS (запас ~{potential:.0})  кадр {frame_ms:.2} мс (макс. {worst_frame_ms:.2})"
                ));
                lines.push(format!(
                    "CPU {cpu_ms:.2} мс (макс. {worst_cpu_ms:.2})  GPU {gpu}  ожидание {wait_ms:.2} мс  3D {}%",
                    self.renderer.render_scale_percent()
                ));
                if let Some(sections) = gpu_sections_ms {
                    lines.push(format!("GPU: {}", gpu_sections_text(&sections)));
                }
            }
            None => lines.push(String::from("FPS -")),
        }

        let RenderStats {
            visible_chunks,
            total_chunks,
            occluded_chunks,
            triangles,
            ..
        } = self.render_stats;
        lines.push(format!(
            "чанки {visible_chunks}/{total_chunks}  скрыто пещер {occluded_chunks} (обход {:.2} мс)  треуг. {:.1}k",
            self.occlusion_time.as_secs_f32() * 1000.0,
            triangles as f32 / 1000.0
        ));
        lines.push(format!(
            "столбцы {}  в очереди {}  дальний рельеф {}",
            self.streamer.loaded_columns(),
            self.streamer.pending_columns(),
            self.lod.loaded_tiles()
        ));
        let megabytes = |bytes: usize| bytes as f32 / (1024.0 * 1024.0);
        lines.push(format!(
            "память: блоки {:.0} МБ ({} чанков), свет {:.0} МБ",
            megabytes(self.world_memory.blocks),
            self.world.chunk_count(),
            megabytes(self.world_memory.light),
        ));
        let mesh = self.render_stats.mesh_memory;
        lines.push(format!(
            "меши GPU {:.0}/{:.0} МБ  дыр {}  фрагментация {:.0}%",
            megabytes(mesh.used_bytes as usize),
            megabytes(mesh.capacity_bytes as usize),
            mesh.holes,
            mesh.fragmentation * 100.0
        ));

        if self.debug_view != DebugView::Normal
            || self.wireframe
            || self.chunk_borders
            || self.streaming_paused
        {
            let on = |flag: bool| if flag { "вкл" } else { "выкл" };
            lines.push(format!(
                "отладка: F5 вид {}  F6 каркас {}  F7 чанки {}  F8 пауза загрузки {}",
                self.debug_view.name(),
                on(self.wireframe),
                on(self.chunk_borders),
                on(self.streaming_paused)
            ));
        }

        let position = self.player.position;
        let movement = if self.player.flying {
            "полёт"
        } else {
            "ходьба"
        };
        let mode = if self.gameplay.is_creative() {
            "творческий"
        } else {
            "выживание"
        };
        lines.push(format!(
            "XYZ {:.1} {:.1} {:.1}  {movement}, {mode}",
            position.x, position.y, position.z
        ));
        lines.push(format!(
            "погода: {} (смена через {:.0} с), {}",
            self.weather.sky.name(),
            self.weather.remaining.max(0.0),
            self.weather_view.describe()
        ));
        if let Some(hit) = &self.target {
            let block = self.world.block(hit.block);
            lines.push(format!(
                "цель: {} ({} {} {})",
                block.def().name,
                hit.block.x,
                hit.block.y,
                hit.block.z
            ));
        }
        lines
    }
}
