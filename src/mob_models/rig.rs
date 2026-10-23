//! Скелет модели: кости с опорами и родителями, коробки на костях. Поза — поворот, сдвиг и
//! масштаб каждой кости; мировая матрица кости = родитель × сдвиг к опоре × поворот × обратно.

use glam::{Mat4, Vec3};

use crate::renderer::ModelBox;

/// Больше костей в одном риге не бывает: поза — массив этой длины.
pub const MAX_BONES: usize = 16;

/// Кости всех ригов: тело — корень, голова — на теле.
pub const BODY: usize = 0;
pub const HEAD: usize = 1;

/// Кости четвероногих (свинья, овца, корова, олень, коза): ноги на теле, хвост на теле.
pub const FRONT_LEFT: usize = 2;
pub const FRONT_RIGHT: usize = 3;
pub const BACK_LEFT: usize = 4;
pub const BACK_RIGHT: usize = 5;
pub const TAIL: usize = 6;

/// Кости человечков (игрок, зомби) и утки: ноги и руки (крылья) на теле.
pub const LEFT_LEG: usize = 2;
pub const RIGHT_LEG: usize = 3;
pub const LEFT_ARM: usize = 4;
pub const RIGHT_ARM: usize = 5;
/// Хвост утки — после крыльев.
pub const DUCK_TAIL: usize = 6;

/// Что кость делает в анимации: по роли поза ставит ей поворот.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Role {
    /// Корень модели.
    Body,
    /// Голова: поворачивается и наклоняется вокруг опоры-шеи.
    Head,
    /// Нога; знак — фаза шага (у четвероногих по диагонали).
    Leg(f32),
    /// Рука, вытянутая вперёд (зомби); знак — фаза покачивания.
    ReachArm(f32),
    /// Рука качается навстречу ногам; множитель — доля и фаза качания.
    SwingArm(f32),
    /// Правая рука игрока: качание, предмет в руке и замах.
    RightArm,
    /// Без своей анимации (хвост, крылья).
    Fixed,
}

/// Кость: опора (центр поворота) в координатах модели (блоки, перед — по −Z), родитель —
/// кость раньше по списку.
#[derive(Clone, Copy, Debug)]
pub struct Bone {
    pub pivot: [f32; 3],
    pub parent: Option<usize>,
    pub role: Role,
}

pub const fn bone(pivot: [f32; 3], parent: usize, role: Role) -> Bone {
    Bone {
        pivot,
        parent: Some(parent),
        role,
    }
}

pub const fn root(pivot: [f32; 3]) -> Bone {
    Bone {
        pivot,
        parent: None,
        role: Role::Body,
    }
}

/// Коробка на кости: центр и размер в координатах модели в позе покоя, цвет в sRGB.
#[derive(Clone, Copy, Debug)]
pub struct BoneBox {
    pub bone: usize,
    pub center: [f32; 3],
    pub size: [f32; 3],
    pub color: [u8; 3],
}

pub const fn part(bone: usize, center: [f32; 3], size: [f32; 3], color: [u8; 3]) -> BoneBox {
    BoneBox {
        bone,
        center,
        size,
        color,
    }
}

/// Поза одной кости относительно покоя: повороты вокруг X (кивок, шаг), Y (поворот), Z (крен)
/// в этом порядке применения — сначала Z, потом X, потом Y; сдвиг опоры; масштаб у опоры.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoneTransform {
    pub rotation: Vec3,
    pub offset: Vec3,
    pub scale: Vec3,
}

impl BoneTransform {
    pub const REST: Self = Self {
        rotation: Vec3::ZERO,
        offset: Vec3::ZERO,
        scale: Vec3::ONE,
    };
}

pub type Pose = [BoneTransform; MAX_BONES];

/// Мировые матрицы костей; `root` ставит модель в мир (позиция, разворот, масштаб).
pub fn bone_matrices(bones: &[Bone], pose: &Pose, root: Mat4) -> [Mat4; MAX_BONES] {
    let mut matrices = [Mat4::IDENTITY; MAX_BONES];
    for (index, bone) in bones.iter().enumerate() {
        let BoneTransform {
            rotation,
            offset,
            scale,
        } = pose[index];
        let pivot = Vec3::from_array(bone.pivot);
        let local = Mat4::from_translation(pivot + offset)
            * Mat4::from_rotation_y(rotation.y)
            * Mat4::from_rotation_x(rotation.x)
            * Mat4::from_rotation_z(rotation.z)
            * Mat4::from_scale(scale)
            * Mat4::from_translation(-pivot);
        let parent = bone.parent.map_or(root, |parent| matrices[parent]);
        matrices[index] = parent * local;
    }
    matrices
}

/// Коробки на костях в мир.
pub fn emit_boxes(
    boxes: &[BoneBox],
    matrices: &[Mat4; MAX_BONES],
    brightness: f32,
    hurt: f32,
    out: &mut Vec<ModelBox>,
) {
    out.extend(boxes.iter().map(|part| ModelBox {
        transform: matrices[part.bone]
            * Mat4::from_translation(Vec3::from_array(part.center))
            * Mat4::from_scale(Vec3::from_array(part.size)),
        color: part.color,
        brightness,
        hurt,
    }));
}
