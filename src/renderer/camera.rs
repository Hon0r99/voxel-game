use glam::{
    Mat4, Vec3, Vec4,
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

    /// Обратная глубина (reversed-Z): ближняя плоскость — 1, дальняя — 0. Вместе с float-буфером
    /// глубины даёт почти равномерную точность до дальнего рельефа; все пайплайны сравнивают
    /// глубину через `Greater`, буфер очищается нулём.
    fn projection(&self, aspect: f32) -> Mat4 {
        // directx: глубина в NDC [0, 1], Y вверх — соглашение WebGPU. Перестановка плоскостей
        // переворачивает глубину.
        directx::perspective(self.fov_y, aspect, self.z_far, self.z_near)
    }

    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        let view = view::look_to_mat4(self.position, self.forward(), Vec3::Y);
        let projection = self.projection(aspect);
        projection * view
    }

    /// Матрица только с поворотом камеры — для неба, которое не приближается при движении.
    pub fn sky_view_projection(&self, aspect: f32) -> Mat4 {
        let view = view::look_to_mat4(Vec3::ZERO, self.forward(), Vec3::Y);
        let projection = self.projection(aspect);
        projection * view
    }
}

/// Шесть плоскостей пирамиды видимости в мировых координатах. Нормали смотрят внутрь.
pub struct Frustum {
    planes: [Vec4; 6],
}

impl Frustum {
    /// Плоскости из матрицы view-projection (метод Gribb–Hartmann) для клипа WebGPU,
    /// где глубина лежит в `[0, w]`.
    pub fn from_view_projection(m: Mat4) -> Self {
        let (r0, r1, r2, r3) = (m.row(0), m.row(1), m.row(2), m.row(3));
        let planes = [r3 + r0, r3 - r0, r3 + r1, r3 - r1, r2, r3 - r2].map(|plane| {
            let length = plane.truncate().length();
            plane / length
        });
        Self { planes }
    }

    /// Без ближней плоскости: всё, что перед пирамидой, тоже «внутри». Для каскадов теней,
    /// где затеняющее ближе к светилу, чем коробка, прижимается к её ближней плоскости
    /// (`shadows::primitive`).
    pub fn without_near_plane(mut self) -> Self {
        self.planes[4] = glam::Vec4::W;
        self
    }

    /// Пересекает ли AABB пирамиду (консервативно: на углах возможны ложные «да»).
    pub fn intersects_aabb(&self, min: Vec3, max: Vec3) -> bool {
        self.planes.iter().all(|plane| {
            let normal = plane.truncate();
            // Вершина AABB, дальше всех продвинутая вдоль нормали.
            let farthest = Vec3::select(normal.cmpge(Vec3::ZERO), max, min);
            normal.dot(farthest) + plane.w >= 0.0
        })
    }

    /// Положение AABB относительно пирамиды по тем же плоскостям, что `intersects_aabb`.
    /// `Outside` и `Inside` верны и для любой коробки внутри этой: у вложенной коробки
    /// вершины вдоль нормали не дальше и не ближе, чем у объемлющей.
    pub fn classify_aabb(&self, min: Vec3, max: Vec3) -> Cull {
        let mut cull = Cull::Inside;
        for plane in &self.planes {
            let normal = plane.truncate();
            let positive = normal.cmpge(Vec3::ZERO);
            // Сравнение как в `intersects_aabb` (а не `< 0`): при NaN в плоскостях ответ тот же.
            let in_front = |point: Vec3| normal.dot(point) + plane.w >= 0.0;
            if !in_front(Vec3::select(positive, max, min)) {
                return Cull::Outside;
            }
            if !in_front(Vec3::select(positive, min, max)) {
                cull = Cull::Partial;
            }
        }
        cull
    }
}

/// Положение коробки относительно пирамиды (`Frustum::classify_aabb`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cull {
    Outside,
    /// Пересекает границу: вложенные коробки нужно проверять самих.
    Partial,
    Inside,
}

impl Cull {
    /// Видна ли вложенная коробка; `exact` — её собственная проверка, нужна только у `Partial`.
    #[inline]
    pub fn admits(self, exact: impl FnOnce() -> bool) -> bool {
        match self {
            Cull::Outside => false,
            Cull::Partial => exact(),
            Cull::Inside => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frustum() -> Frustum {
        let camera = Camera::looking_at(Vec3::ZERO, Vec3::NEG_Z);
        Frustum::from_view_projection(camera.view_projection(16.0 / 9.0))
    }

    fn unit_box_at(center: Vec3) -> (Vec3, Vec3) {
        (center - Vec3::splat(0.5), center + Vec3::splat(0.5))
    }

    #[test]
    fn without_near_plane_keeps_boxes_before_it() {
        // Ортогональная коробка, как у каскада теней: смотрит вдоль −Z от z = 0 до z = −20.
        let shadow =
            glam::camera::rh::proj::directx::orthographic(-10.0, 10.0, -10.0, 10.0, 0.0, 20.0);
        let frustum = Frustum::from_view_projection(shadow);
        let (min, max) = unit_box_at(Vec3::new(0.0, 0.0, 30.0));
        assert!(!frustum.intersects_aabb(min, max));
        let open = frustum.without_near_plane();
        assert!(open.intersects_aabb(min, max));
        // Остальные плоскости на месте: сбоку и за дальней — снаружи.
        let (min, max) = unit_box_at(Vec3::new(30.0, 0.0, 0.0));
        assert!(!open.intersects_aabb(min, max));
        let (min, max) = unit_box_at(Vec3::new(0.0, 0.0, -30.0));
        assert!(!open.intersects_aabb(min, max));
    }

    #[test]
    fn box_in_front_is_visible() {
        let (min, max) = unit_box_at(Vec3::new(0.0, 0.0, -10.0));
        assert!(frustum().intersects_aabb(min, max));
    }

    #[test]
    fn box_behind_is_culled() {
        let (min, max) = unit_box_at(Vec3::new(0.0, 0.0, 10.0));
        assert!(!frustum().intersects_aabb(min, max));
    }

    #[test]
    fn box_far_to_the_side_is_culled() {
        let (min, max) = unit_box_at(Vec3::new(100.0, 0.0, -10.0));
        assert!(!frustum().intersects_aabb(min, max));
    }

    #[test]
    fn box_beyond_far_plane_is_culled() {
        let (min, max) = unit_box_at(Vec3::new(0.0, 0.0, -2000.0));
        assert!(!frustum().intersects_aabb(min, max));
    }

    #[test]
    fn large_box_around_camera_is_visible() {
        assert!(frustum().intersects_aabb(Vec3::splat(-8.0), Vec3::splat(8.0)));
    }
}
