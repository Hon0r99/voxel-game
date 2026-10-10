mod app;
mod input;
mod renderer;
mod simulation;
mod streaming;
mod tasks;
mod world;

use winit::event_loop::{ControlFlow, EventLoop};

/// Seed по умолчанию: один и тот же мир при каждом запуске, удобно сравнивать производительность.
const DEFAULT_SEED: u64 = 42;

fn main() {
    tracing_subscriber::fmt::init();

    let seed = parse_seed().unwrap_or(DEFAULT_SEED);

    let event_loop = EventLoop::new().expect("Не удалось создать event loop");
    event_loop.set_control_flow(ControlFlow::Poll);

    let mut app = app::App::new(seed);
    event_loop.run_app(&mut app).expect("Ошибка event loop");
}

/// `--seed <число>` из аргументов командной строки.
fn parse_seed() -> Option<u64> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--seed" {
            let value = args.next().expect("После --seed нужно число");
            return Some(
                value
                    .parse()
                    .expect("Seed должен быть неотрицательным целым числом"),
            );
        }
    }
    None
}
