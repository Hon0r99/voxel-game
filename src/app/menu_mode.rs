//! Главное меню поверх окна: список миров, настройки, подключение к серверу.

use super::*;

/// Главное меню поверх неба: камера медленно поворачивается, облака плывут.
pub(super) struct MenuMode {
    pub(super) shell: Shell,
    pub(super) menu: Menu,
    camera: Camera,
    /// Часы неба: время суток стоит (предзакатное солнце), идёт только время анимаций.
    clock: WorldClock,
    opened: Instant,
    last_frame: Instant,
    pub(super) retry_at: Option<Instant>,
    /// Идёт вход на чужой сервер в фоне (экран «Подключение…»).
    pub(super) pending: Option<remote::PendingJoin>,
}

impl MenuMode {
    pub(super) fn new(mut shell: Shell, saves: PathBuf) -> Self {
        shell.renderer.clear_world();
        shell.renderer.set_crosshair_visible(false);
        shell.window.set_title(WINDOW_TITLE);
        let mut camera = Camera::looking_at(Vec3::new(0.0, 90.0, 0.0), Vec3::new(-1.0, 90.15, 0.3));
        camera.fov_y = (shell.settings.fov as f32).to_radians();
        let mut menu = Menu::new(saves);
        menu.set_network(&shell.settings);
        Self {
            shell,
            menu,
            camera,
            clock: WorldClock {
                seconds: crate::simulation::time::DAY_LENGTH * 0.43,
            },
            opened: Instant::now(),
            last_frame: Instant::now(),
            retry_at: None,
            pending: None,
        }
    }

    pub(super) fn ui_size(&self) -> (f32, f32) {
        self.shell.renderer.ui_begin().size()
    }

    pub(super) fn window_event(&mut self, event: WindowEvent) -> MenuRequest {
        let request = match event {
            WindowEvent::CloseRequested => MenuRequest::Quit,
            WindowEvent::Resized(size) => {
                self.shell.renderer.resize(size.width, size.height);
                MenuRequest::None
            }
            WindowEvent::Occluded(occluded) => {
                self.shell.occluded = occluded;
                if !occluded {
                    self.last_frame = Instant::now();
                    self.shell.window.request_redraw();
                }
                MenuRequest::None
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.shell.cursor_position = Some((position.x, position.y));
                MenuRequest::None
            }
            WindowEvent::CursorLeft { .. } => {
                self.shell.cursor_position = None;
                MenuRequest::None
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let ui = self.shell.renderer.ui_begin();
                match self.shell.cursor_position {
                    Some((x, y)) => {
                        let point = ui.physical_to_ui(x, y);
                        if self.menu.is_button(ui.size(), &self.shell.settings, point) {
                            self.shell.audio.play(Sound::Click);
                        }
                        self.menu.click(ui.size(), &self.shell.settings, point)
                    }
                    None => MenuRequest::None,
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let steps = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y.signum() as i32,
                    MouseScrollDelta::PixelDelta(position) => -position.y.signum() as i32,
                };
                let size = self.ui_size();
                self.menu.scroll(size, steps);
                MenuRequest::None
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        physical_key: PhysicalKey::Code(code),
                        state: ElementState::Pressed,
                        text,
                        ..
                    },
                ..
            } => {
                let size = self.ui_size();
                self.menu.key(size, code, text.as_deref())
            }
            WindowEvent::RedrawRequested => {
                self.redraw();
                MenuRequest::None
            }
            _ => MenuRequest::None,
        };
        match request {
            MenuRequest::Setting(change) => {
                self.shell.settings.change(change);
                self.shell.settings.save(SETTINGS_FILE.as_ref());
                match change {
                    SettingChange::ToggleVsync => {
                        self.shell.renderer.set_vsync(self.shell.settings.vsync);
                    }
                    SettingChange::ToggleSsao => {
                        self.shell.renderer.set_ssao(self.shell.settings.ssao);
                    }
                    SettingChange::ToggleClouds => {
                        let volumetric = self.shell.settings.volumetric_clouds;
                        self.shell.renderer.set_volumetric_clouds(volumetric);
                    }
                    SettingChange::ToggleGrading => {
                        let grading = self.shell.settings.color_grading;
                        self.shell.renderer.set_color_grading(grading);
                    }
                    SettingChange::Effects(_) => {
                        let wind = self.shell.settings.wind();
                        self.shell.renderer.set_wind(wind);
                    }
                    SettingChange::ToggleAntialiasing => {
                        let antialiasing = self.shell.settings.antialiasing;
                        self.shell.renderer.set_antialiasing(antialiasing);
                    }
                    SettingChange::RenderScale(_) => {
                        let settings = &self.shell.settings;
                        self.shell.renderer.apply_render_scale(settings);
                    }
                    SettingChange::Fov(_) => {
                        self.camera.fov_y = (self.shell.settings.fov as f32).to_radians();
                    }
                    _ => {}
                }
                MenuRequest::None
            }
            request => request,
        }
    }

    /// Кадры меню всегда идут по `RedrawRequested` — с частотой монитора, без холостого цикла.
    pub(super) fn redraw(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().min(MAX_FRAME_DT);
        self.last_frame = now;
        self.retry_at = None;
        self.camera.yaw += dt * 0.02;

        let renderer = &mut self.shell.renderer;
        renderer.set_atmosphere(Atmosphere {
            sky_color: self.clock.sky_color(),
            daylight: self.clock.daylight(),
            time: self.clock.seconds + self.opened.elapsed().as_secs_f64(),
            sun_angle: self.clock.sun_angle(),
            underwater: false,
            haze_density: 1.0,
            held_light: 0,
            ..Atmosphere::default()
        });
        let mut ui = renderer.ui_begin();
        let mouse = self
            .shell
            .cursor_position
            .map(|(x, y)| ui.physical_to_ui(x, y));
        self.menu.draw(&mut ui, &self.shell.settings, mouse);
        renderer.set_ui(&ui);
        match renderer.render(&self.camera).outcome {
            FrameOutcome::Presented | FrameOutcome::Retry => {
                if !self.shell.occluded {
                    self.shell.window.request_redraw();
                }
            }
            FrameOutcome::Unavailable => {
                self.retry_at = Some(Instant::now() + UNAVAILABLE_RETRY);
            }
        }
    }
}
