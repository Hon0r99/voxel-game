use glam::{IVec3, Vec2, Vec3};

use super::liquids::{CURRENT_SPEED, current};
use crate::world::{
    World,
    block::{BlockId, BlockShape, Contact},
    shape,
};

/// Размеры игрока в блоках, как в Minecraft.
const HALF_WIDTH: f32 = 0.3;
const HEIGHT: f32 = 1.8;
const EYE_HEIGHT: f32 = 1.62;

const WALK_SPEED: f32 = 4.3;
const SPRINT_SPEED: f32 = 5.6;
pub const FLY_SPEED: f32 = 10.0;
const FLY_SPRINT_FACTOR: f32 = 4.0;
const GROUND_ACCELERATION: f32 = 60.0;
const AIR_ACCELERATION: f32 = 12.0;

const GRAVITY: f32 = 32.0;
/// Прыжок примерно на 1,25 блока: v² / 2g.
const JUMP_VELOCITY: f32 = 9.0;
/// Ступенька, на которую игрок заходит без прыжка: полублок с запасом.
const STEP_HEIGHT: f32 = 0.6;
const TERMINAL_VELOCITY: f32 = 60.0;

const WATER_GRAVITY: f32 = 6.0;
const WATER_SINK_SPEED: f32 = 2.0;
const SWIM_UP_SPEED: f32 = 4.0;
const WATER_SPEED_FACTOR: f32 = 0.6;

/// Планер: скорость по взгляду, предел снижения и разгон, блоков в секунду. Скольжение
/// примерно 1 к 3.5 — с горы или башни далеко.
pub const GLIDE_SPEED: f32 = 9.0;
pub const GLIDE_SINK: f32 = 2.5;
const GLIDE_ACCELERATION: f32 = 8.0;

/// Скорость подъёма по лестнице и предел скольжения вниз, блоков в секунду.
const CLIMB_SPEED: f32 = 2.4;

/// Шаг интегрирования. При предельной скорости за шаг пройдено меньше блока,
/// поэтому проверки пересечения в конечной точке достаточно, чтобы не пролететь сквозь блок.
const MAX_STEP: f32 = 1.0 / 120.0;
/// Зазор между игроком и блоком после разрешения столкновения.
const SKIN: f32 = 1e-3;
/// На сколько шире тела проверяется касание обжигающих и колючих блоков.
const CONTACT_MARGIN: f32 = 0.02;

/// Намерение игрока на этот кадр, независимо от устройства ввода.
#[derive(Clone, Copy, Debug, Default)]
pub struct MovementInput {
    /// Вперёд-назад и вправо-влево в диапазоне `[-1, 1]`.
    pub forward: f32,
    pub strafe: f32,
    pub jump: bool,
    pub descend: bool,
    pub sprint: bool,
}

pub struct Player {
    /// Центр ступней.
    pub position: Vec3,
    pub velocity: Vec3,
    pub on_ground: bool,
    pub flying: bool,
    /// Скорость полёта, блоков в секунду (с бегом — вчетверо больше).
    pub fly_speed: f32,
    /// В полёте сквозь блоки (творческий режим, осмотр пещер).
    pub noclip: bool,
    /// Наивысшая точка текущего полёта вниз; `None` — на земле, в воде или в режиме полёта.
    fall_peak: Option<f32>,
    /// Высота последнего завершённого падения — забирается через `take_fall_distance`.
    landed_fall: Option<f32>,
    /// В прошлом шаге упёрся сбоку — с шагом вперёд на лестнице лезет вверх.
    against_wall: bool,
    /// В руке планер: прыжок в падении раскрывает его (ставит игра каждый кадр).
    pub glider: bool,
    /// Сейчас скользит на планере.
    gliding: bool,
}

impl Player {
    pub fn new(position: Vec3) -> Self {
        Self {
            position,
            velocity: Vec3::ZERO,
            on_ground: false,
            flying: false,
            fly_speed: FLY_SPEED,
            noclip: false,
            fall_peak: None,
            landed_fall: None,
            against_wall: false,
            glider: false,
            gliding: false,
        }
    }

    /// Скользит на планере.
    pub fn gliding(&self) -> bool {
        self.gliding
    }

    /// Высота, с которой игрок только что упал, — для урона от падения.
    pub fn take_fall_distance(&mut self) -> Option<f32> {
        self.landed_fall.take()
    }

    pub fn head_in_water(&self, world: &World) -> bool {
        world
            .liquid_at(self.eye_position())
            .is_some_and(BlockId::is_water)
    }

    /// Самое сильное обжигающее касание (лава, огонь костра).
    pub fn contact(&self, world: &World) -> Option<Contact> {
        body_contact(world, self.position, (HALF_WIDTH, HEIGHT))
    }

    /// Перенос игрока (возрождение): скорость и падение сбрасываются.
    pub fn teleport(&mut self, position: Vec3) {
        self.position = position;
        self.velocity = Vec3::ZERO;
        self.fall_peak = None;
        self.landed_fall = None;
    }

    pub fn eye_position(&self) -> Vec3 {
        self.position + Vec3::Y * EYE_HEIGHT
    }

    pub fn toggle_flying(&mut self) {
        self.noclip = false;
        self.flying = !self.flying;
        self.velocity = Vec3::ZERO;
    }

    fn aabb(&self) -> (Vec3, Vec3) {
        (
            self.position - Vec3::new(HALF_WIDTH, 0.0, HALF_WIDTH),
            self.position + Vec3::new(HALF_WIDTH, HEIGHT, HALF_WIDTH),
        )
    }

    /// Занимает ли игрок клетку блока — туда нельзя ставить блок.
    pub fn intersects_block(&self, block: IVec3) -> bool {
        let (min, max) = self.aabb();
        let (block_min, block_max) = (block.as_vec3(), block.as_vec3() + Vec3::ONE);
        min.cmplt(block_max).all() && max.cmpgt(block_min).all()
    }

    /// Продвигает симуляцию на `dt` секунд мелкими шагами. `yaw` — направление взгляда камеры.
    pub fn update(&mut self, world: &World, input: &MovementInput, yaw: f32, dt: f32) {
        let mut remaining = dt;
        while remaining > 0.0 {
            let step = remaining.min(MAX_STEP);
            self.step(world, input, yaw, step);
            remaining -= step;
        }
    }

    fn step(&mut self, world: &World, input: &MovementInput, yaw: f32, dt: f32) {
        let (sin_yaw, cos_yaw) = yaw.sin_cos();
        let forward = Vec3::new(sin_yaw, 0.0, -cos_yaw);
        let right = Vec3::new(cos_yaw, 0.0, sin_yaw);
        let wish = (forward * input.forward + right * input.strafe).normalize_or_zero();

        if self.flying {
            let speed = if input.sprint {
                self.fly_speed * FLY_SPRINT_FACTOR
            } else {
                self.fly_speed
            };
            let vertical = input.jump as i32 as f32 - input.descend as i32 as f32;
            self.velocity = (wish + Vec3::Y * vertical).normalize_or_zero() * speed;
            if self.noclip {
                self.position += self.velocity * dt;
                self.on_ground = false;
                return;
            }
        } else {
            let in_water = self.touches(world, BlockId::is_water);

            let mut speed = if input.sprint {
                SPRINT_SPEED
            } else {
                WALK_SPEED
            };
            if in_water {
                speed *= WATER_SPEED_FACTOR;
            }
            let acceleration = if self.on_ground {
                // Поверхность под ногами: лёд скользкий, ил вязкий.
                let floor = world.block((self.position - Vec3::Y * 0.05).floor().as_ivec3());
                speed *= floor.def().walk_speed;
                GROUND_ACCELERATION * floor.def().friction
            } else {
                AIR_ACCELERATION
            };
            // Планер: в падении с зажатым прыжком — вперёд по взгляду и медленное снижение.
            self.gliding = self.glider
                && !self.on_ground
                && !in_water
                && input.jump
                && self.velocity.y < 0.0
                && !self.on_ladder(world);
            if self.gliding {
                let horizontal = Vec2::new(self.velocity.x, self.velocity.z);
                let steer = Vec2::new(forward.x, forward.z) * GLIDE_SPEED
                    + Vec2::new(right.x, right.z) * input.strafe * 2.0;
                let horizontal = move_towards(horizontal, steer, GLIDE_ACCELERATION * dt);
                self.velocity.x = horizontal.x;
                self.velocity.z = horizontal.y;
                self.velocity.y = (self.velocity.y - GRAVITY * dt).max(-GLIDE_SINK);
                self.move_and_track(world, dt);
                return;
            }
            let horizontal = Vec2::new(self.velocity.x, self.velocity.z);
            let mut target = Vec2::new(wish.x, wish.z) * speed;
            if in_water {
                let flow = body_current(world, self.position, (HALF_WIDTH, HEIGHT));
                target += Vec2::new(flow.x, flow.z) * CURRENT_SPEED;
            }
            let horizontal = move_towards(horizontal, target, acceleration * dt);
            self.velocity.x = horizontal.x;
            self.velocity.z = horizontal.y;

            if in_water {
                self.velocity.y -= WATER_GRAVITY * dt;
                if input.jump {
                    self.velocity.y = self.velocity.y.max(SWIM_UP_SPEED);
                }
                self.velocity.y = self.velocity.y.max(-WATER_SINK_SPEED);
            } else {
                if input.jump && self.on_ground {
                    self.velocity.y = JUMP_VELOCITY;
                }
                self.velocity.y = (self.velocity.y - GRAVITY * dt).max(-TERMINAL_VELOCITY);
            }
            // Лестница: прыжок или шаг в стену — вверх, приседание — держаться, иначе
            // медленно соскальзывать.
            if !in_water && self.on_ladder(world) {
                let climbing = input.jump || (self.against_wall && input.forward > 0.0);
                self.velocity.y = if climbing {
                    CLIMB_SPEED
                } else if input.descend {
                    0.0
                } else {
                    self.velocity.y.max(-CLIMB_SPEED)
                };
            }
        }

        self.move_and_track(world, dt);
    }

    /// Перемещение по скорости с упором в блоки, ступенькой и учётом падения.
    fn move_and_track(&mut self, world: &World, dt: f32) {
        // Вертикаль первой: так игрок «приземляется» до горизонтального шага.
        let was_on_ground = self.on_ground;
        self.on_ground = false;
        self.against_wall = false;
        for axis in [1, 0, 2] {
            let delta = self.velocity[axis] * dt;
            let before = (self.position, self.velocity);
            let blocked = self.move_axis(world, axis, delta);
            self.against_wall |= blocked;
            // Невысокую ступеньку (полублок) игрок проходит без прыжка.
            if blocked && axis != 1 && was_on_ground && !self.flying {
                self.try_step_up(world, axis, delta, before);
            }
        }
        self.track_fall(world);
    }

    /// Падение отсчитывается от наивысшей точки в воздухе; вода и полёт его обнуляют.
    fn track_fall(&mut self, world: &World) {
        let y = self.position.y;
        if self.gliding {
            // Под планером падение не копится: высота считается с конца полёта.
            self.fall_peak = Some(y);
        } else if self.flying || self.touches(world, BlockId::is_water) || self.on_ladder(world) {
            self.fall_peak = None;
        } else if self.on_ground {
            if let Some(peak) = self.fall_peak.take() {
                self.landed_fall = Some(peak - y);
            }
        } else {
            self.fall_peak = Some(self.fall_peak.map_or(y, |peak| peak.max(y)));
        }
    }

    /// Шаг на ступеньку: подняться на `STEP_HEIGHT`, пройти по оси и опуститься на неё.
    /// Не вышло (над ступенькой стена или потолок) — остаётся упор.
    fn try_step_up(&mut self, world: &World, axis: usize, delta: f32, before: (Vec3, Vec3)) {
        let size = (HALF_WIDTH, HEIGHT);
        let (mut position, mut velocity) = before;
        if move_body(world, &mut position, &mut velocity, size, 1, STEP_HEIGHT) != Collision::None {
            return;
        }
        if move_body(world, &mut position, &mut velocity, size, axis, delta) != Collision::None {
            return;
        }
        if move_body(world, &mut position, &mut velocity, size, 1, -STEP_HEIGHT)
            == Collision::Landed
        {
            self.position = position;
            self.velocity[axis] = before.1[axis];
            self.on_ground = true;
        }
    }

    /// Сдвигает игрока по одной оси и выталкивает из твёрдых блоков, с которыми он пересёкся.
    /// Возвращает, упёрся ли он сбоку.
    fn move_axis(&mut self, world: &World, axis: usize, delta: f32) -> bool {
        let outcome = move_body(
            world,
            &mut self.position,
            &mut self.velocity,
            (HALF_WIDTH, HEIGHT),
            axis,
            delta,
        );
        if outcome == Collision::Landed {
            self.on_ground = true;
        }
        outcome == Collision::Blocked && axis != 1
    }

    fn touches(&self, world: &World, kind: impl Fn(BlockId) -> bool) -> bool {
        body_touches(world, self.position, (HALF_WIDTH, HEIGHT), kind)
    }

    /// Тело в клетке лестницы — держится за неё.
    pub fn on_ladder(&self, world: &World) -> bool {
        let (min, max) = self.aabb();
        let mut found = false;
        for_each_block(min, max, |block| {
            found |= matches!(world.block(block).def().shape, BlockShape::Ladder { .. })
        });
        found
    }
}

/// Чем закончился шаг тела по одной оси.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Collision {
    None,
    /// Упёрлось в блок сбоку или головой.
    Blocked,
    /// Встало на блок.
    Landed,
}

/// AABB тела: `size` — полуширина и высота, `position` — центр основания.
fn body_aabb(position: Vec3, (half_width, height): (f32, f32)) -> (Vec3, Vec3) {
    (
        position - Vec3::new(half_width, 0.0, half_width),
        position + Vec3::new(half_width, height, half_width),
    )
}

/// Сдвигает тело по одной оси и выталкивает из твёрдых блоков, с которыми оно пересеклось.
/// Общая физика игрока и мобов.
pub fn move_body(
    world: &World,
    position: &mut Vec3,
    velocity: &mut Vec3,
    size: (f32, f32),
    axis: usize,
    delta: f32,
) -> Collision {
    if delta == 0.0 {
        return Collision::None;
    }
    position[axis] += delta;

    // Ближайшая по ходу движения граница твёрдых частей блоков, с которыми тело пересеклось.
    // Клетки снизу — на блок ниже тела: забор выше своей клетки.
    let (min, max) = body_aabb(*position, size);
    let mut limit: Option<f32> = None;
    for_each_block(min - Vec3::Y, max, |block| {
        for (box_min, box_max) in shape::solid_boxes(world, block) {
            let overlaps = (0..3).all(|i| box_min[i] < max[i] && box_max[i] > min[i]);
            if !overlaps {
                continue;
            }
            limit = Some(match (limit, delta > 0.0) {
                (None, true) => box_min[axis],
                (None, false) => box_max[axis],
                (Some(current), true) => current.min(box_min[axis]),
                (Some(current), false) => current.max(box_max[axis]),
            });
        }
    });
    let Some(limit) = limit else {
        return Collision::None;
    };

    let (min_offset, max_offset) = (min[axis] - position[axis], max[axis] - position[axis]);
    velocity[axis] = 0.0;
    if delta > 0.0 {
        position[axis] = limit - max_offset - SKIN;
        Collision::Blocked
    } else {
        position[axis] = limit - min_offset + SKIN;
        if axis == 1 {
            Collision::Landed
        } else {
            Collision::Blocked
        }
    }
}

/// Пересекается ли тело с блоком этого вида (вода, лава).
pub fn body_touches(
    world: &World,
    position: Vec3,
    size: (f32, f32),
    kind: impl Fn(BlockId) -> bool,
) -> bool {
    let (min, max) = body_aabb(position, size);
    let mut found = false;
    for_each_block(min, max, |block| found |= kind(world.block(block)));
    found
}

/// Течение воды, в которой стоит тело: среднее направление по клеткам (`liquids::current`).
pub fn body_current(world: &World, position: Vec3, size: (f32, f32)) -> Vec3 {
    let (min, max) = body_aabb(position, size);
    let mut flow = Vec3::ZERO;
    for_each_block(min, max, |cell| {
        if world.block(cell).is_water() {
            flow += current(world, cell);
        }
    });
    flow.normalize_or_zero()
}

/// Самое сильное касание (`BlockDef::contact`) среди блоков, в которых стоит тело или к
/// которым оно прижато вплотную (кактус твёрдый — внутрь не войти).
pub fn body_contact(world: &World, position: Vec3, size: (f32, f32)) -> Option<Contact> {
    let (min, max) = body_aabb(position, size);
    let (min, max) = (min - Vec3::splat(CONTACT_MARGIN), max + Vec3::splat(CONTACT_MARGIN));
    let mut strongest: Option<Contact> = None;
    for_each_block(min, max, |block| {
        if let Some(contact) = world.block(block).def().contact
            && strongest.is_none_or(|current| contact.rate() > current.rate())
        {
            strongest = Some(contact);
        }
    });
    strongest
}

/// Все блоки, пересекающиеся с AABB `[min, max)`.
fn for_each_block(min: Vec3, max: Vec3, mut visit: impl FnMut(IVec3)) {
    let first = min.floor().as_ivec3();
    let last = max.ceil().as_ivec3() - IVec3::ONE;
    for y in first.y..=last.y {
        for z in first.z..=last.z {
            for x in first.x..=last.x {
                visit(IVec3::new(x, y, z));
            }
        }
    }
}

fn move_towards(current: Vec2, target: Vec2, max_delta: f32) -> Vec2 {
    let difference = target - current;
    let distance = difference.length();
    if distance <= max_delta || distance == 0.0 {
        target
    } else {
        current + difference / distance * max_delta
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::block::Facing;

    const FLOOR: i32 = 10;

    /// Пол из камня на высоте `FLOOR` в квадрате 32×32 вокруг начала координат.
    fn world_with_floor() -> World {
        let mut world = World::default();
        for z in -16..16 {
            for x in -16..16 {
                world.set_block(IVec3::new(x, FLOOR, z), BlockId::STONE);
            }
        }
        world
    }

    fn simulate(player: &mut Player, world: &World, input: MovementInput, seconds: f32) {
        // Как в игре: кадры по ~16 мс.
        let frames = (seconds * 60.0) as usize;
        for _ in 0..frames {
            player.update(world, &input, 0.0, 1.0 / 60.0);
        }
    }

    fn standing_player(world: &World) -> Player {
        let mut player = Player::new(Vec3::new(0.5, FLOOR as f32 + 1.0, 0.5));
        simulate(&mut player, world, MovementInput::default(), 0.2);
        player
    }

    /// Лёд скользкий: без ввода игрок тормозит дольше; ил — медленнее ходьба; кактус колет
    /// вплотную.
    #[test]
    fn ice_slides_mud_slows_roads_speed_up_and_cactus_pricks() {
        let glide = |floor: BlockId| {
            let mut world = world_with_floor();
            for z in -16..16 {
                for x in -16..16 {
                    world.set_block(IVec3::new(x, FLOOR, z), floor);
                }
            }
            let mut player = standing_player(&world);
            player.velocity.x = WALK_SPEED;
            simulate(&mut player, &world, MovementInput::default(), 0.1);
            player.velocity.x
        };
        assert!(glide(BlockId::ICE) > glide(BlockId::STONE) + 2.0);

        let walk = |floor: BlockId| walk_frames(floor, 3);
        assert!(walk(BlockId::MUD) < walk(BlockId::STONE) * 0.8);
        // Дорога быстрее — на установившейся скорости.
        let cruise = |floor: BlockId| walk_frames(floor, 60);
        assert!(cruise(BlockId::GRAVEL) > cruise(BlockId::STONE) * 1.25);
        // Полублоки дороги — так же (игрок на них стоит ниже, проверка по свойству).
        assert_eq!(
            BlockId::COBBLESTONE_SLAB.def().walk_speed,
            crate::world::block::ROAD_SPEED
        );

        fn walk_frames(floor: BlockId, frames: usize) -> f32 {
            let mut world = world_with_floor();
            world.set_block(IVec3::new(0, FLOOR, 0), floor);
            let mut player = standing_player(&world);
            let input = MovementInput {
                forward: 1.0,
                ..Default::default()
            };
            player.update(&world, &input, 0.0, 1.0 / 60.0);
            for _ in 0..frames {
                player.position = Vec3::new(0.5, FLOOR as f32 + 1.0, 0.5);
                player.update(&world, &input, 0.0, 1.0 / 60.0);
            }
            player.velocity.length()
        }

        let mut world = world_with_floor();
        world.set_block(IVec3::new(1, FLOOR + 1, 0), BlockId::CACTUS);
        let mut player = standing_player(&world);
        assert!(player.contact(&world).is_none());
        player.position.x = 1.0 - HALF_WIDTH - SKIN;
        assert!(player.contact(&world).is_some());
    }

    #[test]
    fn falls_and_lands_on_floor() {
        let world = world_with_floor();
        let mut player = Player::new(Vec3::new(0.5, 30.0, 0.5));
        simulate(&mut player, &world, MovementInput::default(), 3.0);

        assert!(player.on_ground);
        assert!(
            (player.position.y - (FLOOR as f32 + 1.0)).abs() < 0.01,
            "{}",
            player.position.y
        );
    }

    #[test]
    fn walks_onto_slab_without_jumping_but_not_onto_block() {
        let mut world = world_with_floor();
        for z in -16..16 {
            world.set_block(IVec3::new(3, FLOOR + 1, z), BlockId::STONE_SLAB);
            world.set_block(IVec3::new(8, FLOOR + 1, z), BlockId::STONE);
        }
        let mut player = standing_player(&world);
        let input = MovementInput {
            strafe: 1.0,
            ..Default::default()
        };
        simulate(&mut player, &world, input, 0.8);
        assert!(player.position.x > 3.5, "{}", player.position.x);
        assert!((player.position.y - (FLOOR as f32 + 1.5)).abs() < 0.01);

        // Целый блок без прыжка не пройти.
        simulate(&mut player, &world, input, 2.0);
        assert!(player.position.x < 8.0, "{}", player.position.x);
    }

    #[test]
    fn walks_up_stairs_without_jumping() {
        let mut world = world_with_floor();
        // Ступень на востоке (+X) — подъём в сторону движения, за ступеньками — площадка.
        let stairs = BlockId::STONE
            .building_forms()
            .unwrap()
            .stairs
            .with(Facing::East);
        for z in -16..16 {
            world.set_block(IVec3::new(3, FLOOR + 1, z), stairs);
            for x in 4..12 {
                world.set_block(IVec3::new(x, FLOOR + 1, z), BlockId::STONE);
            }
        }
        let mut player = standing_player(&world);
        let input = MovementInput {
            strafe: 1.0,
            ..Default::default()
        };
        simulate(&mut player, &world, input, 1.5);
        assert!(player.position.x > 4.5, "{}", player.position.x);
        assert!((player.position.y - (FLOOR as f32 + 2.0)).abs() < 0.01, "{}", player.position);
    }

    #[test]
    fn wall_stops_horizontal_movement() {
        let mut world = world_with_floor();
        for z in -16..16 {
            world.set_block(IVec3::new(5, FLOOR + 1, z), BlockId::STONE);
            world.set_block(IVec3::new(5, FLOOR + 2, z), BlockId::STONE);
        }
        let mut player = standing_player(&world);
        // yaw = 0 смотрит вдоль -Z, поэтому вправо — это +X.
        let input = MovementInput {
            strafe: 1.0,
            ..Default::default()
        };
        simulate(&mut player, &world, input, 3.0);

        assert!(player.position.x <= 5.0 - HALF_WIDTH);
        assert!(player.position.x > 4.0);
    }

    #[test]
    fn jump_reaches_about_one_and_a_quarter_blocks() {
        let world = world_with_floor();
        let mut player = standing_player(&world);
        let ground = player.position.y;

        let jump = MovementInput {
            jump: true,
            ..Default::default()
        };
        player.update(&world, &jump, 0.0, 1.0 / 60.0);
        let mut peak = player.position.y;
        for _ in 0..60 {
            player.update(&world, &MovementInput::default(), 0.0, 1.0 / 60.0);
            peak = peak.max(player.position.y);
        }

        let height = peak - ground;
        assert!((1.1..1.4).contains(&height), "{height}");
        assert!(player.on_ground);
    }

    #[test]
    fn can_jump_onto_one_block_step() {
        let mut world = world_with_floor();
        for z in -16..16 {
            for x in 3..16 {
                world.set_block(IVec3::new(x, FLOOR + 1, z), BlockId::STONE);
            }
        }
        let mut player = standing_player(&world);
        let input = MovementInput {
            strafe: 1.0,
            jump: true,
            ..Default::default()
        };
        simulate(&mut player, &world, input, 2.0);

        assert!(player.position.x > 4.0);
        assert!(player.position.y >= FLOOR as f32 + 2.0 - 0.01);
    }

    #[test]
    fn fence_cannot_be_jumped_over() {
        let mut world = world_with_floor();
        for z in -16..16 {
            world.set_block(IVec3::new(3, FLOOR + 1, z), BlockId::FENCE);
        }
        let mut player = standing_player(&world);
        let input = MovementInput {
            strafe: 1.0,
            jump: true,
            ..Default::default()
        };
        simulate(&mut player, &world, input, 2.0);
        assert!(player.position.x < 3.5, "{}", player.position.x);
    }

    #[test]
    fn climbs_ladder_holds_on_and_slides_down_softly() {
        let mut world = world_with_floor();
        for y in FLOOR + 1..FLOOR + 9 {
            for x in -16..16 {
                world.set_block(IVec3::new(x, y, -2), BlockId::STONE);
            }
            if y < FLOOR + 7 {
                world.set_block(IVec3::new(0, y, -1), BlockId::ladder(Facing::South));
            }
        }
        let mut player = standing_player(&world);
        // Взгляд на север (yaw 0): шаг в стену с лестницей — подъём.
        let forward = MovementInput {
            forward: 1.0,
            ..Default::default()
        };
        simulate(&mut player, &world, forward, 1.5);
        let top = player.position.y;
        assert!(top > FLOOR as f32 + 3.5, "{top}");

        let hold = MovementInput {
            descend: true,
            ..Default::default()
        };
        simulate(&mut player, &world, hold, 1.0);
        assert!(
            (player.position.y - top).abs() < 0.05,
            "{}",
            player.position.y
        );

        simulate(&mut player, &world, MovementInput::default(), 3.0);
        assert!(player.on_ground);
        assert!(player.take_fall_distance().is_none_or(|fall| fall < 1.0));
    }

    #[test]
    fn ceiling_stops_jump() {
        let mut world = world_with_floor();
        world.set_block(IVec3::new(0, FLOOR + 3, 0), BlockId::STONE);
        let mut player = standing_player(&world);

        let jump = MovementInput {
            jump: true,
            ..Default::default()
        };
        player.update(&world, &jump, 0.0, 1.0 / 60.0);
        let mut peak = player.position.y;
        for _ in 0..60 {
            player.update(&world, &MovementInput::default(), 0.0, 1.0 / 60.0);
            peak = peak.max(player.position.y);
        }

        // Голова (высота 1,8) упирается в блок на FLOOR + 3.
        assert!(peak + HEIGHT <= (FLOOR + 3) as f32 + 0.001, "{peak}");
    }

    #[test]
    fn flying_ignores_gravity() {
        let world = World::default();
        let mut player = Player::new(Vec3::new(0.5, 50.0, 0.5));
        player.toggle_flying();
        simulate(&mut player, &world, MovementInput::default(), 1.0);
        assert_eq!(player.position.y, 50.0);
    }

    #[test]
    fn sinks_slowly_in_water() {
        let mut world = world_with_floor();
        for y in FLOOR + 1..FLOOR + 6 {
            for z in -3..3 {
                for x in -3..3 {
                    world.set_block(IVec3::new(x, y, z), BlockId::WATER);
                }
            }
        }
        let mut player = Player::new(Vec3::new(0.5, FLOOR as f32 + 4.0, 0.5));
        simulate(&mut player, &world, MovementInput::default(), 0.5);

        assert!(player.velocity.y >= -WATER_SINK_SPEED);
        assert!(player.position.y > FLOOR as f32 + 2.5);
    }

    #[test]
    fn reports_fall_height_on_landing() {
        let world = world_with_floor();
        let mut player = Player::new(Vec3::new(0.5, FLOOR as f32 + 9.0, 0.5));
        simulate(&mut player, &world, MovementInput::default(), 3.0);
        let fall = player
            .take_fall_distance()
            .expect("падение должно быть замечено");
        assert!((fall - 8.0).abs() < 0.1, "{fall}");
        assert_eq!(player.take_fall_distance(), None);
    }

    #[test]
    fn glider_carries_far_and_lands_softly() {
        // Длинная полоса пола на север (взгляд yaw = 0 — на −Z).
        let mut world = World::default();
        for z in -120..4 {
            for x in -2..3 {
                world.set_block(IVec3::new(x, FLOOR, z), BlockId::STONE);
            }
        }
        let start = Vec3::new(0.5, FLOOR as f32 + 21.0, 0.5);
        let fly = |glider: bool| {
            let mut player = Player::new(start);
            player.glider = glider;
            // Прыжок зажат, пока в воздухе (на земле он подбросил бы снова).
            for _ in 0..(15 * 60) {
                let input = MovementInput {
                    jump: !player.on_ground,
                    ..Default::default()
                };
                player.update(&world, &input, 0.0, 1.0 / 60.0);
            }
            (player.position, player.take_fall_distance())
        };
        let (glided, fall) = fly(true);
        assert!(
            start.z - glided.z > 50.0,
            "улетел на {}",
            start.z - glided.z
        );
        assert!(fall.unwrap_or(0.0) < 3.0, "мягкая посадка: {fall:?}");
        let (dropped, fall) = fly(false);
        assert!((start.z - dropped.z).abs() < 1.0);
        assert!(fall.unwrap_or(0.0) > 15.0);
    }

    #[test]
    fn player_cell_blocks_placement() {
        let player = Player::new(Vec3::new(0.5, 10.0, 0.5));
        assert!(player.intersects_block(IVec3::new(0, 10, 0)));
        assert!(player.intersects_block(IVec3::new(0, 11, 0)));
        assert!(!player.intersects_block(IVec3::new(0, 12, 0)));
        assert!(!player.intersects_block(IVec3::new(1, 10, 0)));
        assert!(!player.intersects_block(IVec3::new(0, 9, 0)));
    }
}
