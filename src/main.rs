mod app;
mod fly_camera;
mod renderer;
mod world;

use winit::event_loop::{ControlFlow, EventLoop};

fn main() {
    tracing_subscriber::fmt::init();

    let event_loop = EventLoop::new().expect("Не удалось создать event loop");
    event_loop.set_control_flow(ControlFlow::Poll);

    let mut app = app::App::default();
    event_loop.run_app(&mut app).expect("Ошибка event loop");
}
