mod app;
mod audio;
#[cfg(test)]
mod bench;
mod containers;
mod crafting;
#[cfg(test)]
mod docs_check;
mod frame_stats;
mod gameplay;
mod hand;
mod hud;
mod input;
mod items;
mod menu;
mod mob_models;
mod net;
mod registry;
mod renderer;
mod server;
mod settings;
mod simulation;
mod sound;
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
/// Плоский мир, который открывает `--dev` без `--world`.
const WORKSHOP_WORLD: &str = "workshop";

fn main() {
    tracing_subscriber::fmt::init();

    if std::env::args().any(|arg| arg == "--server") {
        run_dedicated_server();
        return;
    }

    let seed = arg_value("--seed").map(|value| {
        value
            .parse()
            .expect("Seed должен быть неотрицательным целым числом")
    });
    let world_name = arg_value("--world");
    let creative = std::env::args().any(|arg| arg == "--creative");
    let dev = std::env::args().any(|arg| arg == "--dev");
    // `--world` или `--seed` открывают мир сразу; без них игра начинается с главного меню,
    // а в дев-режиме — с плоской мастерской. Без явного имени у каждого seed свой мир.
    let world = if world_name.is_some() || seed.is_some() {
        Some(app::WorldLaunch {
            dir: PathBuf::from(SAVES_DIR).join(
                world_name.unwrap_or_else(|| format!("seed-{}", seed.unwrap_or(DEFAULT_SEED))),
            ),
            seed: seed.unwrap_or(DEFAULT_SEED),
            seed_explicit: seed.is_some(),
            creative,
            flat: false,
        })
    } else {
        dev.then(|| app::WorldLaunch {
            dir: PathBuf::from(SAVES_DIR).join(WORKSHOP_WORLD),
            seed: DEFAULT_SEED,
            seed_explicit: false,
            creative: true,
            flat: true,
        })
    };

    let options = app::AppOptions {
        saves_dir: PathBuf::from(SAVES_DIR),
        world,
        vsync: match arg_value("--vsync").as_deref() {
            None => None,
            Some("on") => Some(true),
            Some("off") => Some(false),
            Some(other) => panic!("--vsync принимает on или off, а не {other}"),
        },
        connect: arg_value("--connect"),
        player_name: arg_value("--name"),
        log_frames: std::env::args().any(|arg| arg == "--log-frames"),
        dev,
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

/// Выделенный сервер без окна: `--server [--world <имя>] [--seed <u64>] [--port <порт>]`.
/// Мир — в `saves/<имя>`; остановка — `stop` в консоли или Ctrl-C (мир сохраняется).
fn run_dedicated_server() {
    let seed = arg_value("--seed").map_or(DEFAULT_SEED, |value| {
        value
            .parse()
            .expect("Seed должен быть неотрицательным целым числом")
    });
    let port = arg_value("--port").map_or(net::tcp::DEFAULT_PORT, |value| {
        value.parse().expect("--port принимает номер порта")
    });
    let name = arg_value("--world").unwrap_or_else(|| "server".into());
    let threads = std::thread::available_parallelism()
        .map_or(2, |count| count.get())
        .saturating_sub(1)
        .max(1);
    let mut server = server::ServerHandle::start(server::ServerConfig {
        dir: PathBuf::from(SAVES_DIR).join(&name),
        seed,
        creative: std::env::args().any(|arg| arg == "--creative"),
        owner: None,
        world_threads: threads,
        dev: false,
        flat: false,
    })
    .unwrap_or_else(|err| panic!("Не удалось открыть мир {name}: {err}"));
    let address = server
        .open_to_network(port)
        .unwrap_or_else(|err| panic!("Не удалось открыть порт {port}: {err}"));
    let local = net::tcp::local_address().map_or_else(String::new, |ip| {
        format!(", в локальной сети — {ip}:{}", address.port())
    });
    tracing::info!(
        "Сервер мира {name} запущен на порту {}{local}. Остановка — stop или Ctrl-C",
        address.port()
    );

    let (stop, stopped) = std::sync::mpsc::channel();
    let interrupt = stop.clone();
    ctrlc::set_handler(move || {
        let _ = interrupt.send(());
    })
    .expect("Не удалось перехватить Ctrl-C");
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            match line.as_deref().map(str::trim) {
                Ok("stop") => {
                    let _ = stop.send(());
                    return;
                }
                Ok("") => {}
                Ok(other) => tracing::info!("Неизвестная команда: {other} (есть только stop)"),
                Err(_) => return,
            }
        }
        // Конец ввода (сервер запущен в фоне) — работать до Ctrl-C.
    });
    let _ = stopped.recv();
    server.stop();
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
