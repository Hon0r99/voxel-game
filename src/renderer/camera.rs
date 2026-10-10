use glam::{
    Mat4, Vec3,
    camera::rh::{proj::directx, view},
};

/// Камера от первого лица. `yaw = 0` смотрит вдоль -Z, положительный yaw поворачивает вправо.
pub struct Camera {
    pub position: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_y: f32,
    pub z_near: f32,
    pub z_far: f32,
}

impl Camera {
    pub const MAX_PITCH: f32 = std::f32::consts::FRAC_PI_2 - 0.01;

    pub fn looking_at(position: Vec3, target: Vec3) -> Self {
        let direction = (target - position).normalize();
        Self {
            position,
            yaw: direction.x.atan2(-direction.z),
            pitch: direction.y.asin(),
            fov_y: 70.0_f32.to_radians(),
            z_near: 0.1,
            z_far: 1000.0,
        }
    }

    pub fn forward(&self) -> Vec3 {
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch.sin_cos();
        Vec3::new(cos_pitch * sin_yaw, sin_pitch, -cos_pitch * cos_yaw)
    }

    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        let view = view::look_to_mat4(self.position, self.forward(), Vec3::Y);
        // directx: глубина в NDC [0, 1], Y вверх — соглашение WebGPU.
        let projection = directx::perspective(self.fov_y, aspect, self.z_near, self.z_far);
        projection * view
    }
}
