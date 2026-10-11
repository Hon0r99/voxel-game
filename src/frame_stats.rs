//! Статистика кадров: раз в секунду — FPS, время кадра, работа главного потока, GPU.

use std::time::{Duration, Instant};

use crate::renderer::{GPU_SECTIONS, GpuFrameTime};

#[derive(Clone, Copy)]
pub struct FrameSummary {
    pub fps: f64,
    pub frame_ms: f64,
    pub worst_frame_ms: f64,
    pub cpu_ms: f64,
    pub worst_cpu_ms: f64,
    /// Среднее ожидание свободного кадра поверхности (vsync или занятый GPU).
    pub wait_ms: f64,
    /// Среднее время кадра на GPU, если оно измеряется.
    pub gpu_ms: Option<f64>,
    /// Среднее время участков кадра на GPU (`renderer::SECTION_NAMES`).
    pub gpu_sections_ms: Option<[f64; GPU_SECTIONS]>,
}

impl FrameSummary {
    /// Сколько кадров в секунду дал бы этот темп без vsync и ограничения окна: кадр упирается
    /// в более занятый из главного потока и GPU.
    pub fn potential_fps(&self) -> f64 {
        1000.0 / self.cpu_ms.max(self.gpu_ms.unwrap_or(0.0)).max(1e-3)
    }
}

/// Раз в секунду считает FPS, среднее и худшее время кадра и время работы главного потока.
pub struct FrameStats {
    period_start: Instant,
    frames: u32,
    frame_total: Duration,
    frame_worst: Duration,
    cpu_total: Duration,
    cpu_worst: Duration,
    wait_total: Duration,
    gpu_total: Duration,
    gpu_sections: [Duration; GPU_SECTIONS],
    gpu_samples: u32,
}

impl FrameStats {
    const PERIOD: Duration = Duration::from_secs(1);

    pub fn new() -> Self {
        Self {
            period_start: Instant::now(),
            frames: 0,
            frame_total: Duration::ZERO,
            frame_worst: Duration::ZERO,
            cpu_total: Duration::ZERO,
            cpu_worst: Duration::ZERO,
            wait_total: Duration::ZERO,
            gpu_total: Duration::ZERO,
            gpu_sections: [Duration::ZERO; GPU_SECTIONS],
            gpu_samples: 0,
        }
    }

    pub fn record(
        &mut self,
        frame_time: Duration,
        cpu_time: Duration,
        wait_time: Duration,
        gpu_time: Option<GpuFrameTime>,
    ) -> Option<FrameSummary> {
        self.frames += 1;
        self.wait_total += wait_time;
        if let Some(gpu_time) = gpu_time {
            self.gpu_total += gpu_time.total;
            for (total, section) in self.gpu_sections.iter_mut().zip(gpu_time.sections) {
                *total += section;
            }
            self.gpu_samples += 1;
        }
        self.frame_total += frame_time;
        self.frame_worst = self.frame_worst.max(frame_time);
        self.cpu_total += cpu_time;
        self.cpu_worst = self.cpu_worst.max(cpu_time);

        let elapsed = self.period_start.elapsed();
        if elapsed < Self::PERIOD {
            return None;
        }

        let ms = |duration: Duration| duration.as_secs_f64() * 1000.0;
        let frames = self.frames as f64;
        let summary = FrameSummary {
            fps: frames / elapsed.as_secs_f64(),
            frame_ms: ms(self.frame_total) / frames,
            worst_frame_ms: ms(self.frame_worst),
            cpu_ms: ms(self.cpu_total) / frames,
            worst_cpu_ms: ms(self.cpu_worst),
            wait_ms: ms(self.wait_total) / frames,
            gpu_ms: (self.gpu_samples > 0).then(|| ms(self.gpu_total) / self.gpu_samples as f64),
            gpu_sections_ms: (self.gpu_samples > 0).then(|| {
                self.gpu_sections
                    .map(|section| ms(section) / self.gpu_samples as f64)
            }),
        };
        *self = Self::new();
        Some(summary)
    }
}
