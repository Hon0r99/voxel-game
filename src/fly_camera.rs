//! Отладочное свободное перемещение камеры. Заменится управлением игроком на этапе 8.

use glam::{Vec2, Vec3};
use winit::keyboard::KeyCode;

use crate::renderer::Camera;

const MOVE_SPEED: f32 = 10.0;
const BOOST_MULTIPLIER: f32 = 4.0;
const MOUSE_SENSITIVITY: f32 = 0.0025;

/// WASD — движение, Space / Shift — вверх / вниз, Control — ускорение.
#[derive(Default)]
pub struct FlyCamera {
    forward: bool,
    backward: bool,
    left: bool,
    right: bool,
    up: bool,
    down: bool,
    boost: bool,
    mouse_delta: Vec2,
}

impl FlyCamera {
    pub fn process_key(&mut self, code: KeyCode, pressed: bool) {
        match code {
            KeyCode::KeyW => self.forward = pressed,
            KeyCode::KeyS => self.backward = pressed,
            KeyCode::KeyA => self.left = pressed,
            KeyCode::KeyD => self.right = pressed,
            KeyCode::Space => self.up = pressed,
            KeyCode::ShiftLeft => self.down = pressed,
            KeyCode::ControlLeft => self.boost = pressed,
            _ => {}
        }
    }

    pub fn process_mouse(&mut self, dx: f64, dy: f64) {
        self.mouse_delta += Vec2::new(dx as f32, dy as f32);
    }

    /// Сбрасывает нажатые клавиши, например при потере фокуса, когда события отпускания не придут.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn update(&mut self, camera: &mut Camera, dt: f32) {
        camera.yaw =
            (camera.yaw + self.mouse_delta.x * MOUSE_SENSITIVITY).rem_euclid(std::f32::consts::TAU);
        camera.pitch = (camera.pitch - self.mouse_delta.y * MOUSE_SENSITIVITY)
            .clamp(-Camera::MAX_PITCH, Camera::MAX_PITCH);
        self.mouse_delta = Vec2::ZERO;

        let (sin_yaw, cos_yaw) = camera.yaw.sin_cos();
        let forward = Vec3::new(sin_yaw, 0.0, -cos_yaw);
        let right = Vec3::new(cos_yaw, 0.0, sin_yaw);
        let axis = |positive: bool, negative: bool| positive as i32 as f32 - negative as i32 as f32;

        let direction = forward * axis(self.forward, self.backward)
            + right * axis(self.right, self.left)
            + Vec3::Y * axis(self.up, self.down);

        if let Some(direction) = direction.try_normalize() {
            let speed = if self.boost {
                MOVE_SPEED * BOOST_MULTIPLIER
            } else {
                MOVE_SPEED
            };
            camera.position += direction * speed * dt;
        }
    }
}
