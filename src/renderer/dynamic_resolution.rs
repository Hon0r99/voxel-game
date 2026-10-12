//! Динамическое разрешение 3D («Разрешение 3D: авто»): доля разрешения кадра мира
//! подбирается по времени GPU, чтобы кадр укладывался в период монитора.
//!
//! Время усредняется окнами по `WINDOW` кадров. Перегруз (среднее выше `HIGH` бюджета) —
//! сразу вниз, сколько нужно ступеней (время кадра считается пропорциональным числу
//! пикселей). Вверх — на одну ступень и только после `CALM_WINDOWS` окон подряд, в которых
//! и на следующей ступени остаётся запас (`LOW`); после спуска — не раньше `HOLD_WINDOWS`
//! окон. Смена доли пересоздаёт цели кадра, поэтому ступени редкие и крупные.

/// Кадров в окне усреднения (~0.5 с при 60 Гц).
const WINDOW: u32 = 30;
/// Доля бюджета, выше которой разрешение снижается.
const HIGH: f64 = 0.92;
/// К какой доле бюджета ведёт спуск.
const DROP_TARGET: f64 = 0.85;
/// Доля бюджета, ниже которой (с учётом следующей ступени) разрешение можно поднять.
const LOW: f64 = 0.75;
/// Окон подряд с запасом перед подъёмом.
const CALM_WINDOWS: u32 = 3;
/// Окон после спуска, когда подниматься нельзя: не качаться между ступенями.
const HOLD_WINDOWS: u32 = 10;

/// Диапазон и шаг в процентах — как у настройки (`Settings::RENDER_SCALE_RANGE`).
const MIN_PERCENT: i32 = 50;
const MAX_PERCENT: i32 = 100;
const STEP: i32 = 10;

pub struct DynamicResolution {
    percent: i32,
    sum_ms: f64,
    frames: u32,
    /// Окон подряд, в которых есть запас на ступень вверх.
    calm: u32,
    /// Окон до разрешения подъёма.
    hold: u32,
    /// Первое окно после смены — смешанные кадры до и после, не считается.
    skip: bool,
}

impl DynamicResolution {
    pub fn new(percent: i32) -> Self {
        Self {
            percent: percent.clamp(MIN_PERCENT, MAX_PERCENT),
            sum_ms: 0.0,
            frames: 0,
            calm: 0,
            hold: 0,
            skip: false,
        }
    }

    #[cfg(test)]
    fn percent(&self) -> i32 {
        self.percent
    }

    /// Время GPU очередного кадра и бюджет кадра (мс); возвращает новую долю в процентах,
    /// если её пора сменить.
    pub fn record(&mut self, gpu_ms: f64, budget_ms: f64) -> Option<i32> {
        self.sum_ms += gpu_ms;
        self.frames += 1;
        if self.frames < WINDOW {
            return None;
        }
        let average = self.sum_ms / f64::from(self.frames);
        self.sum_ms = 0.0;
        self.frames = 0;
        if std::mem::take(&mut self.skip) {
            return None;
        }

        if average > HIGH * budget_ms && self.percent > MIN_PERCENT {
            // Время ∝ пикселям ∝ доле²: доля, при которой кадр займёт `DROP_TARGET` бюджета.
            let fit = f64::from(self.percent) * (DROP_TARGET * budget_ms / average).sqrt();
            let percent = (fit as i32 / STEP * STEP).min(self.percent - STEP);
            return Some(self.change(percent.max(MIN_PERCENT), HOLD_WINDOWS));
        }

        let next = self.percent + STEP;
        let predicted = average * (f64::from(next) / f64::from(self.percent)).powi(2);
        if next <= MAX_PERCENT && predicted < LOW * budget_ms {
            self.calm += 1;
        } else {
            self.calm = 0;
        }
        if self.hold > 0 {
            self.hold -= 1;
            return None;
        }
        (self.calm >= CALM_WINDOWS).then(|| self.change(next, 0))
    }

    fn change(&mut self, percent: i32, hold: u32) -> i32 {
        self.percent = percent;
        self.calm = 0;
        self.hold = hold;
        self.skip = true;
        percent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Кадры с временем GPU, пропорциональным пикселям: `full_ms` при 100 %.
    fn run(control: &mut DynamicResolution, full_ms: f64, frames: u32) -> Vec<i32> {
        let mut changes = Vec::new();
        for _ in 0..frames {
            let share = f64::from(control.percent()) / 100.0;
            if let Some(percent) = control.record(full_ms * share * share, 16.6) {
                changes.push(percent);
            }
        }
        changes
    }

    #[test]
    fn drops_at_once_and_climbs_back_slowly_without_swinging() {
        let mut control = DynamicResolution::new(100);
        // Укладывается — без изменений.
        assert!(run(&mut control, 14.0, 600).is_empty());
        // Перегруз вдвое — сразу на несколько ступеней вниз, в бюджет.
        let changes = run(&mut control, 32.0, 300);
        assert_eq!(changes.len(), 1, "{changes:?}");
        let low = control.percent();
        assert!((60..=70).contains(&low), "{low}");
        assert!(32.0 * (f64::from(low) / 100.0).powi(2) < 0.92 * 16.6);
        // Нагрузка спала — подъём по ступени, не выше 100 %, без качелей вниз.
        let changes = run(&mut control, 10.0, 3000);
        assert!(
            changes.windows(2).all(|pair| pair[1] == pair[0] + STEP),
            "{changes:?}"
        );
        assert_eq!(control.percent(), 100);
        // На грани бюджета на следующей ступени — не поднимается.
        let mut control = DynamicResolution::new(80);
        assert!(run(&mut control, 16.0, 3000).is_empty());
        assert_eq!(control.percent(), 80);
        // Не ниже 50 %.
        run(&mut control, 200.0, 600);
        assert_eq!(control.percent(), MIN_PERCENT);
    }
}
