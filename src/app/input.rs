//! Ввод в мире: события окна, клавиши, кнопки мыши, пауза и творческие клавиши.

use super::*;

impl State {
    pub(super) fn select_slot(&mut self, code: KeyCode) -> bool {
        let slot = match code {
            KeyCode::Digit1 => 0,
            KeyCode::Digit2 => 1,
            KeyCode::Digit3 => 2,
            KeyCode::Digit4 => 3,
            KeyCode::Digit5 => 4,
            KeyCode::Digit6 => 5,
            KeyCode::Digit7 => 6,
            KeyCode::Digit8 => 7,
            KeyCode::Digit9 => 8,
            _ => return false,
        };
        if self.gameplay.inventory.selected != slot {
            self.audio.play(Sound::SlotSwitch);
            self.gameplay.inventory.selected = slot;
            self.act(Action::SelectSlot(slot as u8));
        }
        self.selection_changed = Instant::now();
        true
    }

    /// Курсор в пикселях интерфейса.
    pub(super) fn ui_cursor(&self) -> Option<(f32, f32)> {
        let ui = self.renderer.ui_begin();
        self.cursor_position.map(|(x, y)| ui.physical_to_ui(x, y))
    }

    pub(super) fn on_mouse_button(&mut self, button: MouseButton) -> Request {
        match self.screen {
            Screen::Playing => {
                if !self.cursor_grabbed {
                    self.set_cursor_grab(true);
                    return Request::None;
                }
                if matches!(button, MouseButton::Left | MouseButton::Right) {
                    self.hand.swing();
                }
                match button {
                    MouseButton::Left if self.attack_mob() => {}
                    MouseButton::Left if self.gameplay.is_creative() => self.break_block(),
                    MouseButton::Left => self.attack_held = true,
                    MouseButton::Right => self.use_item(),
                    MouseButton::Middle => self.pick_block(),
                    _ => {}
                }
            }
            Screen::Inventory => {
                let Some(point) = self.ui_cursor() else {
                    return Request::None;
                };
                let button = match button {
                    MouseButton::Left => ClickButton::Primary,
                    MouseButton::Right => ClickButton::Secondary,
                    _ => return Request::None,
                };
                let size = self.renderer.ui_begin().size();
                let target = hud::inventory_target(size, self.station(), point);
                match (target, self.open_container) {
                    (InventoryTarget::Outside, _) if self.gameplay.cursor_stack.is_none() => {
                        self.set_screen(Screen::Playing);
                    }
                    (InventoryTarget::Container(slot), Some(_)) => {
                        if let Some(container) = &mut self.container {
                            container.click(slot, &mut self.gameplay.cursor_stack, button);
                        }
                        self.act(Action::InventoryClick { target, button });
                    }
                    (InventoryTarget::Panel | InventoryTarget::Outside, _) => {}
                    _ => {
                        self.gameplay.inventory_click(target, button);
                        self.act(Action::InventoryClick { target, button });
                    }
                }
            }
            Screen::Dead => {
                let Some(point) = self.ui_cursor() else {
                    return Request::None;
                };
                let size = self.renderer.ui_begin().size();
                if button == MouseButton::Left && hud::respawn_clicked(size, point) {
                    self.audio.play(Sound::Click);
                    self.respawn();
                }
            }
            Screen::Map => {
                if let Some(point) = self.ui_cursor() {
                    match button {
                        MouseButton::Left if self.gameplay.is_creative() => {
                            self.teleport_on_map(point);
                        }
                        MouseButton::Right => self.toggle_map_flag(point),
                        _ => {}
                    }
                }
            }
            Screen::Chat => {}
            Screen::Paused => {
                if button != MouseButton::Left {
                    return Request::None;
                }
                let Some(point) = self.ui_cursor() else {
                    return Request::None;
                };
                let size = self.renderer.ui_begin().size();
                let weather = self.weather_hud();
                let network = self.network_hud();
                if let Some(action) = hud::pause_action(
                    size,
                    self.pause_page,
                    &self.settings,
                    weather.as_ref(),
                    network.as_deref(),
                    point,
                ) {
                    self.audio.play(Sound::Click);
                    return self.apply_pause_action(action);
                }
            }
        }
        Request::None
    }

    pub(super) fn apply_pause_action(&mut self, action: PauseAction) -> Request {
        match action {
            PauseAction::Resume => self.set_screen(Screen::Playing),
            PauseAction::ToMenu => return Request::ToMenu,
            PauseAction::OpenToNetwork => self.open_to_network(),
            PauseAction::Open(page) => self.pause_page = page,
            PauseAction::Weather(change) => self.change_weather(change),
            PauseAction::Setting(change) => {
                self.settings.change(change);
                self.settings.save(SETTINGS_FILE.as_ref());
                match change {
                    SettingChange::ViewDistance(_) => self.apply_view_distance(),
                    SettingChange::LodHorizon(_)
                    | SettingChange::LodDetail(_)
                    | SettingChange::LodBlend(_) => self.apply_lod(),
                    SettingChange::Fov(_) => {
                        self.camera.fov_y = (self.settings.fov as f32).to_radians();
                    }
                    SettingChange::Sensitivity(_) => {
                        self.input.sensitivity = self.settings.sensitivity;
                    }
                    SettingChange::Shadows(_) => {
                        // С дальним каскадом нужны и плитки под чанками.
                        self.renderer.set_quality(self.settings.render_quality());
                        self.apply_lod();
                    }
                    SettingChange::ToggleSsao
                    | SettingChange::Gi(_)
                    | SettingChange::WaterReflections(_)
                    | SettingChange::VolumetricLight(_)
                    | SettingChange::LocalShadows(_)
                    | SettingChange::ToggleHardwareRays
                    | SettingChange::ToggleMetalFx
                    | SettingChange::ToggleClouds
                    | SettingChange::ToggleGrading
                    | SettingChange::Effects(_)
                    | SettingChange::ToggleAntialiasing
                    | SettingChange::ToggleMaterials
                    | SettingChange::RenderScale(_) => {
                        self.renderer.set_quality(self.settings.render_quality());
                    }
                    SettingChange::ToggleVsync => {
                        self.vsync = self.settings.vsync;
                        self.renderer.set_vsync(self.vsync);
                        self.window.request_redraw();
                    }
                }
            }
        }
        Request::None
    }

    /// Клавиши творческого режима для тестов: полёт, сквозь стены, время, телепорт.
    pub(super) fn creative_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Space => {
                let now = Instant::now();
                let double = self
                    .last_jump_press
                    .is_some_and(|last| now - last < DOUBLE_TAP);
                self.last_jump_press = (!double).then_some(now);
                if double {
                    self.player.toggle_flying();
                    let text = if self.player.flying {
                        "Полёт"
                    } else {
                        "Ходьба"
                    };
                    self.notify(text);
                }
            }
            KeyCode::KeyN => {
                if !self.player.flying {
                    self.player.toggle_flying();
                }
                self.player.noclip = !self.player.noclip;
                let text = if self.player.noclip {
                    "Сквозь стены: вкл"
                } else {
                    "Сквозь стены: выкл"
                };
                self.notify(text);
            }
            // Время и погода — общие для всех игроков: меняет сервер, подсказку присылает он же.
            KeyCode::KeyT => {
                self.act(Action::Creative(CreativeCommand::NextDayPhase));
            }
            KeyCode::KeyG => {
                self.act(Action::Creative(CreativeCommand::ToggleTimeFrozen));
            }
            KeyCode::KeyH => self.teleport_to_surface(),
            KeyCode::KeyR => {
                self.act(Action::Creative(CreativeCommand::CycleWeather));
            }
            KeyCode::KeyL => {
                self.debug.lod_highlight = !self.debug.lod_highlight;
                self.renderer.set_lod_highlight(self.debug.lod_highlight);
                let text = if self.debug.lod_highlight {
                    "Уровни дальнего рельефа: подсветка"
                } else {
                    "Уровни дальнего рельефа: обычный вид"
                };
                self.notify(text);
            }
            _ => {}
        }
    }

    pub(super) fn on_key(&mut self, code: KeyCode, pressed: bool, repeat: bool) {
        let fresh_press = pressed && !repeat;
        if fresh_press {
            match (code, self.screen) {
                (KeyCode::Escape, Screen::Dead) => return,
                // Со страницы настроек или погоды Esc возвращает на главную страницу паузы.
                (KeyCode::Escape, Screen::Paused) if self.pause_page != hud::PausePage::Main => {
                    self.pause_page = hud::PausePage::Main;
                    return;
                }
                (KeyCode::Escape, Screen::Playing) => return self.set_screen(Screen::Paused),
                (KeyCode::Escape, _) => return self.set_screen(Screen::Playing),
                (KeyCode::KeyE, Screen::Playing) => return self.set_screen(Screen::Inventory),
                (KeyCode::Enter | KeyCode::NumpadEnter, Screen::Playing) => {
                    self.chat.input.clear();
                    return self.set_screen(Screen::Chat);
                }
                (KeyCode::KeyE, Screen::Inventory) => return self.set_screen(Screen::Playing),
                (KeyCode::F1, _) => {
                    self.debug.interface_hidden = !self.debug.interface_hidden;
                    self.renderer
                        .set_crosshair_visible(!self.debug.interface_hidden);
                }
                (KeyCode::F3, _) => self.debug.overlay_visible = !self.debug.overlay_visible,
                (KeyCode::F5, _) => {
                    self.debug.view = self.debug.view.next();
                    self.renderer.set_debug_view(self.debug.view);
                }
                (KeyCode::F6, _) => {
                    self.debug.wireframe = !self.debug.wireframe;
                    if !self.renderer.set_wireframe(self.debug.wireframe) {
                        tracing::warn!("Каркас недоступен: GPU не рисует линиями");
                        self.debug.wireframe = false;
                    }
                }
                (KeyCode::F7, _) => self.debug.chunk_borders = !self.debug.chunk_borders,
                (KeyCode::F8, _) => self.debug.streaming_paused = !self.debug.streaming_paused,
                (KeyCode::KeyM, Screen::Map) => return self.set_screen(Screen::Playing),
                (KeyCode::KeyP, Screen::Map) => return self.save_map(),
                (KeyCode::Enter | KeyCode::NumpadEnter, Screen::Map) => {
                    return self.edit_hovered_flag();
                }
                (KeyCode::KeyM, Screen::Playing) => return self.open_map(),
                _ => {}
            }
        }
        if self.screen != Screen::Playing {
            return;
        }
        if fresh_press {
            if self.select_slot(code) {
                return;
            }
            if code == KeyCode::KeyF && self.gameplay.is_creative() {
                self.player.toggle_flying();
            }
            if code == KeyCode::KeyQ {
                self.throw_selected();
            }
            if code == KeyCode::F4 {
                self.toggle_mode();
            }
            if self.gameplay.is_creative() {
                self.creative_key(code);
            }
        }
        self.input.process_key(code, pressed);
    }

    /// События окна в мире.
    pub(super) fn window_event(&mut self, event: WindowEvent) -> Request {
        match event {
            WindowEvent::CloseRequested => return Request::Exit,

            WindowEvent::Resized(size) => {
                self.renderer.resize(size.width, size.height);
            }

            WindowEvent::Occluded(occluded) => self.set_occluded(occluded),

            WindowEvent::Focused(false) => {
                if self.screen == Screen::Playing {
                    self.set_screen(Screen::Paused);
                } else {
                    self.input.reset();
                }
            }

            WindowEvent::CursorMoved { position, .. } => {
                self.cursor_position = Some((position.x, position.y));
            }

            WindowEvent::CursorLeft { .. } => self.cursor_position = None,

            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } => return self.on_mouse_button(button),

            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                self.attack_held = false;
                self.mining = None;
            }

            WindowEvent::MouseWheel { delta, .. } if self.screen == Screen::Map => {
                let steps = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y.signum() as i32,
                    MouseScrollDelta::PixelDelta(position) => -position.y.signum() as i32,
                };
                if steps != 0 {
                    self.zoom_map(steps);
                }
            }

            WindowEvent::MouseWheel { delta, .. } if self.screen == Screen::Playing => {
                let steps = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y.signum() as i32,
                    MouseScrollDelta::PixelDelta(position) => -position.y.signum() as i32,
                };
                if steps != 0 && self.player.flying && self.input.sprinting() {
                    // Control + колесо в полёте — скорость полёта.
                    let speed = self.player.fly_speed * 1.25f32.powi(-steps);
                    self.player.fly_speed = speed.clamp(2.0, 200.0);
                    let text = format!("Скорость полёта: {:.0}", self.player.fly_speed);
                    self.notify(text);
                } else if steps != 0 {
                    self.gameplay.scroll_hotbar(steps);
                    let slot = self.gameplay.inventory.selected as u8;
                    self.act(Action::SelectSlot(slot));
                    self.selection_changed = Instant::now();
                    self.audio.play(Sound::SlotSwitch);
                }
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
            } if self.screen == Screen::Chat && code != KeyCode::Escape => {
                self.chat_key(code, text.as_deref());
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
            } if self.screen == Screen::Map && self.map.editing.is_some() => {
                self.map_label_key(code, text.as_deref());
            }

            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        physical_key: PhysicalKey::Code(code),
                        state: key_state,
                        repeat,
                        ..
                    },
                ..
            } => self.on_key(code, key_state == ElementState::Pressed, repeat),

            WindowEvent::RedrawRequested => self.redraw(),

            _ => {}
        }
        Request::None
    }
}
