//! Состояние клавиатуры и мыши, переведённое в игровые намерения.

use glam::Vec2;
use winit::keyboard::KeyCode;

use crate::{renderer::Camera, simulation::player::MovementInput};

const MOUSE_SENSITIVITY: f32 = 0.0025;

/// WASD — движение, Space — прыжок / вверх, Shift — вниз в полёте, Control — бег.
pub struct InputState {
    forward: bool,
    backward: bool,
    left: bool,
    right: bool,
    jump: bool,
    descend: bool,
    sprint: bool,
    mouse_delta: Vec2,
    /// Множитель чувствительности из настроек.
    pub sensitivity: f32,
}

impl Default for InputState {
    fn default() -> Self {
        Self {
            forward: false,
            backward: false,
            left: false,
            right: false,
            jump: false,
            descend: false,
            sprint: false,
            mouse_delta: Vec2::ZERO,
            sensitivity: 1.0,
        }
    }
}

impl InputState {
    pub fn process_key(&mut self, code: KeyCode, pressed: bool) {
        match code {
            KeyCode::KeyW => self.forward = pressed,
            KeyCode::KeyS => self.backward = pressed,
            KeyCode::KeyA => self.left = pressed,
            KeyCode::KeyD => self.right = pressed,
            KeyCode::Space => self.jump = pressed,
            KeyCode::ShiftLeft => self.descend = pressed,
            KeyCode::ControlLeft => self.sprint = pressed,
            _ => {}
        }
    }

    /// Зажат бег (Control) — с колесом мыши в полёте меняет скорость.
    pub fn sprinting(&self) -> bool {
        self.sprint
    }

    pub fn process_mouse(&mut self, dx: f64, dy: f64) {
        self.mouse_delta += Vec2::new(dx as f32, dy as f32);
    }

    /// Сбрасывает нажатые клавиши, например при потере фокуса, когда события отпускания не придут.
    pub fn reset(&mut self) {
        *self = Self {
            sensitivity: self.sensitivity,
            ..Self::default()
        };
    }

    /// Поворачивает камеру на накопленное движение мыши.
    pub fn apply_mouse_look(&mut self, camera: &mut Camera) {
        camera.yaw = (camera.yaw + self.mouse_delta.x * MOUSE_SENSITIVITY * self.sensitivity)
            .rem_euclid(std::f32::consts::TAU);
        camera.pitch = (camera.pitch - self.mouse_delta.y * MOUSE_SENSITIVITY * self.sensitivity)
            .clamp(-Camera::MAX_PITCH, Camera::MAX_PITCH);
        self.mouse_delta = Vec2::ZERO;
    }

    pub fn movement(&self) -> MovementInput {
        let axis = |positive: bool, negative: bool| positive as i32 as f32 - negative as i32 as f32;
        MovementInput {
            forward: axis(self.forward, self.backward),
            strafe: axis(self.right, self.left),
            jump: self.jump,
            descend: self.descend,
            sprint: self.sprint,
        }
    }
}
