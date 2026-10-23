//! Предмет в руке: как выглядит предмет (`item_shape`) и рука от первого лица — поза,
//! покачивание при ходьбе и дыхании, отставание при повороте камеры, просадка при
//! приземлении, замах, смена слота (`Hand`). Только для вида.

use glam::{Mat4, Vec3};

use crate::{
    items::{ItemId, ItemKind},
    mob_models::Spring,
    net::protocol::{FallingView, ItemView},
    renderer::{ItemDraw, ItemShape},
    world::block::{BlockId, BlockShape},
};

/// Длительность замаха, с.
pub const SWING_TIME: f32 = 0.3;
/// Скорость смены предмета: доля опускания-подъёма в секунду.
const EQUIP_SPEED: f32 = 6.0;
/// Шаг покачивания: радиан на блок пройденного пути.
const BOB_PER_BLOCK: f32 = 2.2;
/// Размах покачивания камеры, блоков: вбок и вниз на шаге.
const VIEW_BOB_SIDE: f32 = 0.025;
const VIEW_BOB_DOWN: f32 = 0.04;

const SKIN: [u8; 3] = [222, 170, 130];

/// Модель предмета: блок-куб (полублок, брус, ступеньки) своими текстурами, остальное — объёмная иконка.
pub fn item_shape(item: ItemId) -> ItemShape {
    let flat = ItemShape::Flat {
        layer: item.icon_layer(),
    };
    match item.def().kind {
        ItemKind::Block(block) => block_shape(block).unwrap_or(flat),
        _ => flat,
    }
}

/// Блок параллелепипедом своих текстур в `[-0.5, 0.5]³` (ступеньки — двумя); `None` — форма
/// не куб, полублок, брус или ступеньки.
fn block_shape(block: BlockId) -> Option<ItemShape> {
    let def = block.def();
    let layers = def.textures?.map(|texture| texture.layer());
    let (min, max) = match def.shape {
        BlockShape::Cube => (Vec3::splat(-0.5), Vec3::splat(0.5)),
        BlockShape::Slab => (Vec3::splat(-0.5), Vec3::new(0.5, 0.0, 0.5)),
        BlockShape::Post { radius } => {
            let r = f32::from(radius) / 16.0;
            (Vec3::new(-r, -0.5, -r), Vec3::new(r, 0.5, r))
        }
        BlockShape::Stairs { .. } => return Some(ItemShape::Stairs { layers }),
        _ => return None,
    };
    Some(ItemShape::Block { min, max, layers })
}

/// Падающий сыпучий блок — блок в натуральную величину.
pub fn falling_block(view: &FallingView, brightness: f32) -> Option<ItemDraw> {
    Some(ItemDraw {
        shape: block_shape(view.block)?,
        transform: Mat4::from_translation(view.position + Vec3::Y * 0.5),
        brightness,
    })
}

/// Как иконка держится в руке.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grip {
    /// Инструмент или палка: рукоять идёт из нижнего левого угла иконки к навершию в
    /// верхнем правом — хват у нижнего конца рукояти.
    Handle,
    /// Остальное (еда, материалы, факел): меньше, хват под серединой иконки.
    Item,
}

fn grip(item: ItemId) -> Grip {
    match item.def().kind {
        ItemKind::Tool(..) => Grip::Handle,
        _ if item == ItemId::STICK => Grip::Handle,
        _ => Grip::Item,
    }
}

/// Точка хвата на иконке предмета (в её единичном квадрате).
pub fn icon_grip(item: ItemId) -> Vec3 {
    grip_point(grip(item))
}

fn grip_point(grip: Grip) -> Vec3 {
    match grip {
        Grip::Handle => Vec3::new(-0.3, -0.3, 0.0),
        Grip::Item => Vec3::new(0.0, -0.3, 0.0),
    }
}

/// Где в пространстве вида держится предмет: правый нижний угол экрана.
const HAND_POINT: Vec3 = Vec3::new(0.5, -0.46, -0.62);

/// Иконка в своей руке: хват у правого нижнего края экрана, навершие — вперёд, вверх и
/// к центру; плоскость иконки повёрнута наискось к взгляду (видна под углом), поэтому
/// инструмент не заслоняет экран. Начало координат позы — точка хвата: вокруг неё идёт
/// замах.
fn held_icon_pose(grip: Grip) -> Mat4 {
    let (lift, yaw, scale) = match grip {
        Grip::Handle => (Vec3::new(0.02, -0.02, 0.0), 2.25, 0.5),
        Grip::Item => (Vec3::new(-0.08, 0.14, 0.0), 2.6, 0.4),
    };
    Mat4::from_translation(lift)
        * Mat4::from_rotation_y(yaw)
        * Mat4::from_rotation_x(-0.15)
        * Mat4::from_rotation_z(0.12)
        * Mat4::from_scale(Vec3::splat(scale))
        * Mat4::from_translation(-grip_point(grip))
}

/// Блок держится кубиком, остальное — иконкой.
fn is_block(shape: ItemShape) -> bool {
    matches!(shape, ItemShape::Block { .. } | ItemShape::Stairs { .. })
}

/// Рука от первого лица.
#[derive(Clone, Debug, Default)]
pub struct Hand {
    /// Предмет, который сейчас поднят (меняется, когда рука опущена).
    shown: Option<ItemId>,
    /// 1 — рука поднята, 0 — опущена (смена слота).
    equip: f32,
    /// Доля замаха 0..1; `None` — не машет.
    swing: Option<f32>,
    /// Фаза шага и сила покачивания (0 — стоит или в воздухе).
    bob_phase: f32,
    bob: f32,
    /// Сколько замахов начато — для других игроков.
    pub swings: u16,
    /// Взгляд в прошлом кадре: рука отстаёт пружиной при повороте камеры (сдвиг в
    /// пространстве вида по X и Y).
    view: Option<(f32, f32)>,
    sway_x: Spring,
    sway_y: Spring,
    /// Просадка после приземления и фаза дыхания на месте.
    dip: Spring,
    breath: f32,
}

impl Hand {
    /// Начать замах (если не машет уже).
    pub fn swing(&mut self) {
        if self.swing.is_none() {
            self.swing = Some(0.0);
            self.swings = self.swings.wrapping_add(1);
        }
    }

    /// `held` — предмет в выбранном слоте, `speed` — горизонтальная скорость на земле
    /// (0 в воздухе), `busy` — игрок добывает блок: замахи идут без перерыва.
    pub fn update(&mut self, dt: f32, held: Option<ItemId>, speed: f32, busy: bool) {
        if held != self.shown {
            self.equip = (self.equip - dt * EQUIP_SPEED).max(0.0);
            if self.equip == 0.0 {
                self.shown = held;
            }
        } else {
            self.equip = (self.equip + dt * EQUIP_SPEED).min(1.0);
        }
        if let Some(t) = &mut self.swing {
            *t += dt / SWING_TIME;
            if *t >= 1.0 {
                self.swing = None;
            }
        }
        if busy {
            self.swing();
        }
        self.bob_phase += speed * dt * BOB_PER_BLOCK;
        let target = (speed / 4.3).min(1.0);
        self.bob += (target - self.bob) * (dt * 8.0).min(1.0);
        self.breath += dt * 1.6;
        self.dip.step(0.0, 3.0, 0.45, dt);
    }

    /// Рука отстаёт от поворота камеры (`yaw`, `pitch` этого кадра) и догоняет пружиной.
    pub fn follow_view(&mut self, yaw: f32, pitch: f32, dt: f32) {
        let (last_yaw, last_pitch) = self.view.unwrap_or((yaw, pitch));
        self.view = Some((yaw, pitch));
        let (yaw_rate, pitch_rate) = if dt > 0.0 {
            let turn = (yaw - last_yaw + std::f32::consts::PI)
                .rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            (turn / dt, (pitch - last_pitch) / dt)
        } else {
            (0.0, 0.0)
        };
        self.sway_x
            .step((-yaw_rate * 0.012).clamp(-0.08, 0.08), 4.0, 0.5, dt);
        self.sway_y
            .step((-pitch_rate * 0.012).clamp(-0.08, 0.08), 4.0, 0.5, dt);
    }

    /// Приземление с высоты `fall` блоков: рука проседает и пружинит обратно.
    pub fn land(&mut self, fall: f32) {
        self.dip.velocity -= fall.min(6.0) * 0.5;
    }

    /// Покачивание камеры при ходьбе — смещение глаза в мире: шаг вниз на каждую ногу и лёгкий
    /// сдвиг вбок в такт руке. В воздухе и на месте затухает вместе с покачиванием руки.
    pub fn view_bob(&self, forward: Vec3) -> Vec3 {
        let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
        let side = self.bob_phase.sin() * VIEW_BOB_SIDE * self.bob;
        let down = self.bob_phase.cos().abs() * VIEW_BOB_DOWN * self.bob;
        right * side - Vec3::Y * down
    }

    /// Модели руки в мире: `eye` — глаз, `forward` — взгляд камеры.
    pub fn draws(&self, eye: Vec3, forward: Vec3, brightness: f32) -> Vec<ItemDraw> {
        let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
        let up = right.cross(forward);
        // Пространство вида: +X вправо, +Y вверх, −Z вперёд.
        let camera = Mat4::from_cols(
            right.extend(0.0),
            up.extend(0.0),
            (-forward).extend(0.0),
            eye.extend(1.0),
        );
        let t = self.swing.unwrap_or(0.0);
        let root = t.sqrt();
        let pi = std::f32::consts::PI;
        // Замах: рука уходит к центру и вниз, рубящий поворот вокруг запястья.
        let swing_offset = Vec3::new(
            -0.35 * (root * pi).sin(),
            0.18 * (root * 2.0 * pi).sin(),
            -0.2 * (t * pi).sin(),
        );
        let chop = -1.1 * (t * pi).sin();
        let twist = -0.5 * (t * t * pi).sin();
        let bob = Vec3::new(
            self.bob_phase.sin() * 0.03 * self.bob,
            -self.bob_phase.cos().abs() * 0.035 * self.bob,
            0.0,
        );
        // Смена предмета: опускается и поднимается с плавным разгоном.
        let equip = self.equip * self.equip * (3.0 - 2.0 * self.equip);
        let lower = Vec3::new(0.0, -0.6 * (1.0 - equip), 0.0);
        // Отставание при повороте, просадка, дыхание на месте.
        let sway = Vec3::new(
            self.sway_x.value,
            self.sway_y.value + self.dip.value.clamp(-0.12, 0.06)
                + 0.006 * self.breath.sin() * (1.0 - self.bob),
            0.0,
        );
        // Поворот замаха — вокруг точки хвата.
        let motion = Mat4::from_translation(swing_offset + bob + lower + sway)
            * Mat4::from_translation(HAND_POINT)
            * Mat4::from_rotation_y(twist)
            * Mat4::from_rotation_x(chop)
            * Mat4::from_translation(-HAND_POINT);

        let (shape, pose) = match self.shown {
            None => (
                ItemShape::Solid { color: SKIN },
                Mat4::from_translation(Vec3::new(0.42, -0.42, -0.42))
                    * Mat4::from_rotation_x(0.25)
                    * Mat4::from_rotation_y(-0.15)
                    * Mat4::from_scale(Vec3::new(0.16, 0.16, 0.6)),
            ),
            Some(item) => {
                let shape = item_shape(item);
                let pose = if is_block(shape) {
                    // Кубик справа внизу, повёрнут углом к центру экрана.
                    Mat4::from_translation(HAND_POINT + Vec3::new(-0.06, 0.12, 0.0))
                        * Mat4::from_rotation_x(0.12)
                        * Mat4::from_rotation_y(0.78)
                        * Mat4::from_scale(Vec3::splat(0.22))
                } else {
                    Mat4::from_translation(HAND_POINT) * held_icon_pose(grip(item))
                };
                (shape, pose)
            }
        };
        vec![ItemDraw {
            shape,
            transform: camera * motion * pose,
            brightness,
        }]
    }
}

/// Выпавший предмет: блок — кубиком 0.25, остальное — стоячей иконкой 0.4; вращается
/// (фаза — от `id`) и покачивается; стопка больше одного — две копии, от 16 — три.
pub fn dropped_item(item: &ItemView, brightness: f32) -> Vec<ItemDraw> {
    let shape = item_shape(item.item);
    let phase = (item.id % 64) as f32 * 0.7;
    let spin = item.age * 1.4 + phase;
    let bob = (item.age * 2.5 + phase).sin() * 0.05;
    let (lift, size) = if is_block(shape) { (0.08, 0.25) } else { (0.12, 0.4) };
    let copies = match item.count {
        0..=1 => 1,
        2..=15 => 2,
        _ => 3,
    };
    let base = Mat4::from_translation(item.position + Vec3::Y * (lift + bob))
        * Mat4::from_rotation_y(spin);
    (0..copies)
        .map(|copy| {
            let offset = Vec3::new(0.06, 0.04, -0.05) * copy as f32;
            ItemDraw {
                shape,
                transform: base
                    * Mat4::from_translation(offset)
                    * Mat4::from_scale(Vec3::splat(size)),
                brightness,
            }
        })
        .collect()
}

/// Доля замаха другого игрока: начат `elapsed` секунд назад; `None` — закончен.
pub fn swing_progress(elapsed: f32) -> Option<f32> {
    let t = elapsed / SWING_TIME;
    (t < 1.0).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// При повороте камеры вправо рука отстаёт влево, после остановки возвращается;
    /// приземление опускает её и она пружинит обратно.
    #[test]
    fn hand_lags_behind_turns_and_dips_on_landing() {
        let dt = 1.0 / 60.0;
        let mut hand = Hand::default();
        hand.follow_view(0.0, 0.0, dt);
        for frame in 1..=20 {
            hand.follow_view(frame as f32 * 0.05, 0.0, dt);
        }
        assert!(hand.sway_x.value < -0.03, "{}", hand.sway_x.value);
        for _ in 0..120 {
            hand.follow_view(1.0, 0.0, dt);
        }
        assert!(hand.sway_x.value.abs() < 0.005);

        hand.land(3.0);
        let mut lowest = 0.0f32;
        for _ in 0..60 {
            hand.update(dt, None, 0.0, false);
            lowest = lowest.min(hand.dip.value);
        }
        assert!(lowest < -0.03);
        assert!(hand.dip.value.abs() < 0.01);
    }

    #[test]
    fn blocks_are_cubes_and_tools_are_flat() {
        assert!(is_block(item_shape(ItemId::DIRT)));
        assert!(matches!(
            item_shape(ItemId::TORCH),
            ItemShape::Flat { .. }
        ));
        assert!(matches!(
            item_shape(ItemId::STICK),
            ItemShape::Flat { .. }
        ));
    }

    #[test]
    fn switching_items_lowers_hand_first() {
        let mut hand = Hand::default();
        hand.update(1.0, Some(ItemId::DIRT), 0.0, false);
        assert_eq!(hand.shown, Some(ItemId::DIRT));
        hand.update(1.0, Some(ItemId::DIRT), 0.0, false);
        assert_eq!(hand.equip, 1.0);
        hand.update(0.05, Some(ItemId::STICK), 0.0, false);
        assert_eq!(hand.shown, Some(ItemId::DIRT));
        assert!(hand.equip < 1.0);
        hand.update(1.0, Some(ItemId::STICK), 0.0, false);
        assert_eq!(hand.shown, Some(ItemId::STICK));
    }

    #[test]
    fn mining_keeps_swinging() {
        let mut hand = Hand::default();
        hand.update(0.0, None, 0.0, true);
        assert_eq!(hand.swings, 1);
        for _ in 0..20 {
            hand.update(0.05, None, 0.0, true);
        }
        assert!(hand.swings >= 3, "{}", hand.swings);
    }
}
