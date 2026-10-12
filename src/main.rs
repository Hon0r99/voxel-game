mod app;
mod audio;
#[cfg(test)]
mod bench;
mod containers;
mod crafting;
mod frame_stats;
mod gameplay;
mod hud;
mod input;
mod items;
mod menu;
mod mob_models;
mod net;
mod renderer;
mod server;
mod settings;
mod simulation;
mod storage;
mod streaming;
mod tasks;
mod weather_view;
mod world;

use std::path::PathBuf;

use winit::event_loop::{ControlFlow, EventLoop};

/// Seed для `--world` без `--seed`: один и тот же мир при каждом запуске, удобно сравнивать
/// производительность.
const DEFAULT_SEED: u64 = 42;

/// Каталог сохранений относительно рабочего каталога.
const SAVES_DIR: &str = "saves";

fn main() {
    tracing_subscriber::fmt::init();

    let seed = arg_value("--seed").map(|value| {
        value
            .parse()
            .expect("Seed должен быть неотрицательным целым числом")
    });
    let world_name = arg_value("--world");
    let creative = std::env::args().any(|arg| arg == "--creative");
    // `--world` или `--seed` открывают мир сразу; без них игра начинается с главного меню.
    // Без явного имени у каждого seed свой мир.
    let world = (world_name.is_some() || seed.is_some()).then(|| app::WorldLaunch {
        dir: PathBuf::from(SAVES_DIR)
            .join(world_name.unwrap_or_else(|| format!("seed-{}", seed.unwrap_or(DEFAULT_SEED)))),
        seed: seed.unwrap_or(DEFAULT_SEED),
        seed_explicit: seed.is_some(),
        creative,
    });

    let options = app::AppOptions {
        saves_dir: PathBuf::from(SAVES_DIR),
        world,
        vsync: match arg_value("--vsync").as_deref() {
            None => None,
            Some("on") => Some(true),
            Some("off") => Some(false),
            Some(other) => panic!("--vsync принимает on или off, а не {other}"),
        },
        log_frames: std::env::args().any(|arg| arg == "--log-frames"),
        exit_after: arg_value("--exit-after").map(|value| {
            std::time::Duration::from_secs_f64(
                value.parse().expect("--exit-after принимает число секунд"),
            )
        }),
    };

    // Кадры запрашиваются через request_redraw; между ними цикл событий спит.
    let event_loop = EventLoop::new().expect("Не удалось создать event loop");
    event_loop.set_control_flow(ControlFlow::Wait);

    let mut app = app::App::new(options);
    event_loop.run_app(&mut app).expect("Ошибка event loop");
}

/// Значение аргумента вида `--name <значение>`.
fn arg_value(name: &str) -> Option<String> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == name {
            return Some(
                args.next()
                    .unwrap_or_else(|| panic!("После {name} нужно значение")),
            );
        }
    }
    None
}
