//! Цели производительности для замеров (`cargo test --release bench_ -- --ignored --nocapture`).
//! Замеры не падают при превышении — на занятой машине они шумят, — а печатают сравнение
//! с целью. Таблица целей и последних значений — в docs/testing-and-tools.md.

use std::time::Duration;

/// Печатает замер рядом с целью: `✓` — уложились, `✗` — выше цели.
pub fn report(name: &str, measured: f64, target: f64, unit: &str) {
    let mark = if measured <= target { "✓" } else { "✗" };
    println!("{mark} {name}: {measured:.3} {unit} (цель ≤ {target} {unit})");
}

pub fn report_time(name: &str, measured: Duration, target: Duration) {
    report(
        name,
        measured.as_secs_f64() * 1000.0,
        target.as_secs_f64() * 1000.0,
        "мс",
    );
}
