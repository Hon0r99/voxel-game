//! Мобы: свиньи бродят по траве днём, зомби появляются в темноте, идут к игроку по A* и бьют.

use glam::{IVec2, IVec3, Vec2, Vec3};

use super::{
    pathfinding::find_path,
    player::{Collision, body_touches, move_body},
};
use crate::{
    items::{ItemId, ItemStack},
    world::{
        WORLD_MAX_Y, WORLD_MIN_Y, World, block::BlockId, chunk::ChunkPos, lighting,
        noise::SplitMix64, raycast::ray_box,
    },
};

const GRAVITY: f32 = 32.0;
const JUMP_VELOCITY: f32 = 9.0;
const MAX_STEP: f32 = 1.0 / 60.0;
/// Сколько секунд моб краснеет после удара и не получает новый урон.
const HURT_TIME: f32 = 0.5;
const ATTACK_COOLDOWN: f32 = 1.0;
const ZOMBIE_DAMAGE: f32 = 3.0;
const ZOMBIE_SIGHT: f32 = 24.0;
const ZOMBIE_REACH: f32 = 1.3;
/// Дальше этого расстояния от игрока мобы исчезают.
const DESPAWN_DISTANCE: f32 = 96.0;
/// Мирных животных всех видов вместе.
const MAX_ANIMALS: usize = 12;
const MAX_ZOMBIES: usize = 12;
/// Мобы появляются на кольце вокруг игрока: не на глазах и не за пределами загруженного мира.
const SPAWN_MIN_DISTANCE: i32 = 24;
const SPAWN_MAX_DISTANCE: i32 = 56;
const SPAWN_INTERVAL: f32 = 1.0;
/// Зомби появляются, где эффективный свет ниже этого.
const DARKNESS: f32 = 7.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MobKind {
    Pig,
    Sheep,
    Cow,
    Zombie,
}

impl MobKind {
    /// Мирные животные: бродят по траве и убегают от удара.
    pub fn is_passive(self) -> bool {
        self != Self::Zombie
    }

    /// Полуширина и высота тела.
    pub fn size(self) -> (f32, f32) {
        match self {
            Self::Pig => (0.45, 0.9),
            Self::Sheep => (0.45, 1.3),
            Self::Cow => (0.45, 1.4),
            Self::Zombie => (0.3, 1.9),
        }
    }

    fn max_health(self) -> f32 {
        match self {
            Self::Pig | Self::Cow => 10.0,
            Self::Sheep => 8.0,
            Self::Zombie => 20.0,
        }
    }

    fn speed(self) -> f32 {
        match self {
            Self::Pig | Self::Sheep | Self::Cow => 2.0,
            Self::Zombie => 3.0,
        }
    }

    fn drop(self, rng: &mut SplitMix64) -> Option<ItemStack> {
        match self {
            Self::Pig => Some(ItemStack::new(
                ItemId::RAW_PORKCHOP,
                1 + (rng.next() % 3) as u8,
            )),
            Self::Sheep => Some(ItemStack::new(ItemId::WOOL, 1)),
            Self::Cow => Some(ItemStack::new(ItemId::RAW_BEEF, 1 + (rng.next() % 3) as u8)),
            Self::Zombie => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Mob {
    pub kind: MobKind,
    /// Центр основания.
    pub position: Vec3,
    pub velocity: Vec3,
    /// Куда смотрит, радианы (как у камеры: 0 — на −Z).
    pub yaw: f32,
    pub health: f32,
    /// Оставшееся время красной вспышки после удара.
    pub hurt: f32,
    /// Фаза шага для анимации ног.
    pub walk_phase: f32,
    on_ground: bool,
    path: Vec<IVec3>,
    repath: f32,
    idle: f32,
    attack_cooldown: f32,
    /// Пока больше нуля, свинья убегает.
    panic: f32,
}

impl Mob {
    pub fn new(kind: MobKind, position: Vec3) -> Self {
        Self {
            kind,
            position,
            velocity: Vec3::ZERO,
            yaw: 0.0,
            health: kind.max_health(),
            hurt: 0.0,
            walk_phase: 0.0,
            on_ground: false,
            path: Vec::new(),
            repath: 0.0,
            idle: 0.0,
            attack_cooldown: 0.0,
            panic: 0.0,
        }
    }

    pub fn aabb(&self) -> (Vec3, Vec3) {
        let (half_width, height) = self.kind.size();
        (
            self.position - Vec3::new(half_width, 0.0, half_width),
            self.position + Vec3::new(half_width, height, half_width),
        )
    }

    fn feet_cell(&self) -> IVec3 {
        (self.position + Vec3::Y * 0.1).floor().as_ivec3()
    }

    /// Удар по мобу. Возвращает `false`, если он ещё неуязвим после прошлого удара.
    pub fn hurt(&mut self, damage: f32, from: Vec3) -> bool {
        if self.hurt > 0.0 {
            return false;
        }
        self.health -= damage;
        self.hurt = HURT_TIME;
        let away = (self.position - from).with_y(0.0).normalize_or_zero();
        self.velocity += away * 6.0 + Vec3::Y * 5.0;
        if self.kind.is_passive() {
            self.panic = 5.0;
            self.path.clear();
            self.repath = 0.0;
        }
        true
    }

    /// Идти к центру следующей клетки пути; прыгать, если упёрся.
    fn follow_path(&mut self, speed: f32) -> Vec2 {
        while let Some(&next) = self.path.first() {
            let target = Vec2::new(next.x as f32 + 0.5, next.z as f32 + 0.5);
            let offset = target - Vec2::new(self.position.x, self.position.z);
            if offset.length() < 0.35 && (self.position.y - next.y as f32).abs() < 1.0 {
                self.path.remove(0);
                continue;
            }
            if next.y as f32 > self.position.y + 0.5 && self.on_ground {
                self.velocity.y = JUMP_VELOCITY;
            }
            return offset.normalize_or_zero() * speed;
        }
        Vec2::ZERO
    }

    fn physics(&mut self, world: &World, wish: Vec2, dt: f32) {
        let size = self.kind.size();
        let horizontal = Vec2::new(self.velocity.x, self.velocity.z);
        let control = if self.on_ground { 12.0 } else { 2.0 };
        let horizontal = horizontal.lerp(wish, (control * dt).min(1.0));
        self.velocity.x = horizontal.x;
        self.velocity.z = horizontal.y;

        if body_touches(world, self.position, size, BlockId::WATER) {
            // Держаться на плаву.
            self.velocity.y = (self.velocity.y + 20.0 * dt).min(2.5);
        } else {
            self.velocity.y = (self.velocity.y - GRAVITY * dt).max(-50.0);
        }

        self.on_ground = false;
        let mut blocked = false;
        for axis in [1, 0, 2] {
            let delta = self.velocity[axis] * dt;
            match move_body(
                world,
                &mut self.position,
                &mut self.velocity,
                size,
                axis,
                delta,
            ) {
                Collision::Landed => self.on_ground = true,
                Collision::Blocked if axis != 1 => blocked = true,
                _ => {}
            }
        }
        // Упёрся в ступеньку — запрыгнуть.
        if blocked && self.on_ground && wish != Vec2::ZERO {
            self.velocity.y = JUMP_VELOCITY;
        }
        if wish.length_squared() > 0.01 {
            // Плавно повернуться по направлению движения.
            let target = wish.x.atan2(-wish.y);
            let turn = (target - self.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            self.yaw += turn * (dt * 8.0).min(1.0);
            self.walk_phase += horizontal.length() * dt * 4.0;
        }
    }
}

/// Что видят мобы о мире вокруг на этом кадре.
#[derive(Clone, Copy, Debug)]
pub struct MobContext {
    /// Центр ступней игрока; `None` — игрок мёртв или в творческом режиме: зомби его не видят.
    pub target: Option<Vec3>,
    /// Позиция игрока для появления и исчезновения мобов.
    pub player: Vec3,
    pub daylight: f32,
}

/// Итоги кадра для игры: урон игроку и добыча с убитых мобов.
#[derive(Debug, Default)]
pub struct MobEvents {
    /// Удары по игроку: урон и направление отбрасывания.
    pub hits: Vec<(f32, Vec3)>,
    pub drops: Vec<(Vec3, ItemStack)>,
}

pub struct Mobs {
    pub list: Vec<Mob>,
    rng: SplitMix64,
    spawn_timer: f32,
}

impl Mobs {
    pub fn new(seed: u64) -> Self {
        Self {
            list: Vec::new(),
            rng: SplitMix64(seed ^ 0x6d0b_5eed),
            spawn_timer: 0.0,
        }
    }

    pub fn update(&mut self, world: &World, dt: f32, context: MobContext) -> MobEvents {
        let mut events = MobEvents::default();
        let dt = dt.min(0.1);

        self.spawn_timer -= dt;
        if self.spawn_timer <= 0.0 {
            self.spawn_timer = SPAWN_INTERVAL;
            self.try_spawn(world, context);
        }

        for mob in &mut self.list {
            think(mob, world, dt, context, &mut self.rng, &mut events);
            let mut remaining = dt;
            let wish = desired_velocity(mob, context);
            while remaining > 0.0 {
                let step = remaining.min(MAX_STEP);
                mob.physics(world, wish, step);
                remaining -= step;
            }
            if body_touches(world, mob.position, mob.kind.size(), BlockId::LAVA) {
                mob.health -= 8.0 * dt;
            }
        }

        let rng = &mut self.rng;
        self.list.retain(|mob| {
            if mob.health <= 0.0 {
                if let Some(stack) = mob.kind.drop(rng) {
                    events.drops.push((mob.position + Vec3::Y * 0.5, stack));
                }
                return false;
            }
            // Выпавший из мира или ушедший далеко исчезает.
            mob.position.y > (WORLD_MIN_Y - 16) as f32
                && mob.position.distance(context.player) < DESPAWN_DISTANCE
        });
        events
    }

    /// Ближайший моб на луче и расстояние до него.
    pub fn raycast(
        &self,
        origin: Vec3,
        direction: Vec3,
        max_distance: f32,
    ) -> Option<(usize, f32)> {
        self.list
            .iter()
            .enumerate()
            .filter_map(|(index, mob)| {
                let (min, max) = mob.aabb();
                ray_box(origin, direction, min, max)
                    .filter(|&t| t <= max_distance)
                    .map(|t| (index, t))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    fn count(&self, kind: MobKind) -> usize {
        self.list.iter().filter(|mob| mob.kind == kind).count()
    }

    fn try_spawn(&mut self, world: &World, context: MobContext) {
        let around = context.player.floor().as_ivec3();
        let angle = (self.rng.next() % 3600) as f32 / 3600.0 * std::f32::consts::TAU;
        let span = (SPAWN_MAX_DISTANCE - SPAWN_MIN_DISTANCE) as u64;
        let distance = SPAWN_MIN_DISTANCE as f32 + (self.rng.next() % span) as f32;
        let column = IVec2::new(
            around.x + (angle.cos() * distance) as i32,
            around.z + (angle.sin() * distance) as i32,
        );

        // Животные — на поверхности, на траве под открытым небом, группами одного вида.
        let animals = self.list.iter().filter(|mob| mob.kind.is_passive()).count();
        if animals < MAX_ANIMALS && self.rng.next().is_multiple_of(4) {
            let kind = [MobKind::Pig, MobKind::Sheep, MobKind::Cow][(self.rng.next() % 3) as usize];
            if let Some(feet) = surface(world, column)
                && world.block(feet - IVec3::Y) == BlockId::GRASS
                && light_ready(world, feet)
            {
                for offset in [IVec3::ZERO, IVec3::X, IVec3::Z] {
                    if pathable(world, feet + offset) {
                        self.list.push(Mob::new(kind, center_of(feet + offset)));
                    }
                }
            }
            return;
        }

        // Зомби — в любой тёмной клетке столбца: ночью на поверхности, днём в пещерах.
        if self.count(MobKind::Zombie) >= MAX_ZOMBIES {
            return;
        }
        let y = around.y - 24 + (self.rng.next() % 48) as i32;
        let start = IVec3::new(
            column.x,
            y.clamp(WORLD_MIN_Y + 1, WORLD_MAX_Y - 2),
            column.y,
        );
        let feet = (0..16)
            .map(|dy| start - IVec3::Y * dy)
            .find(|cell| pathable(world, *cell));
        if let Some(feet) = feet
            && light_ready(world, feet)
            && can_spawn_zombie(world.light_at(feet), context.daylight)
        {
            self.list.push(Mob::new(MobKind::Zombie, center_of(feet)));
        }
    }
}

/// Цели ИИ: куда идти и кого бить.
fn think(
    mob: &mut Mob,
    world: &World,
    dt: f32,
    context: MobContext,
    rng: &mut SplitMix64,
    events: &mut MobEvents,
) {
    mob.hurt = (mob.hurt - dt).max(0.0);
    mob.attack_cooldown = (mob.attack_cooldown - dt).max(0.0);
    mob.panic = (mob.panic - dt).max(0.0);
    mob.repath -= dt;
    mob.idle -= dt;

    match mob.kind {
        MobKind::Zombie => {
            // На солнце горит: урон без отбрасывания.
            let light = world.light_at((mob.position + Vec3::Y * 1.6).floor().as_ivec3());
            if lighting::sky_of(light) == lighting::MAX_LIGHT && context.daylight > 0.7 {
                mob.health -= 2.0 * dt;
            }

            let target = context
                .target
                .filter(|target| target.distance(mob.position) < ZOMBIE_SIGHT);
            if let Some(target) = target {
                let reach = target.with_y(0.0).distance(mob.position.with_y(0.0));
                if reach < ZOMBIE_REACH
                    && (target.y - mob.position.y).abs() < 1.5
                    && mob.attack_cooldown == 0.0
                {
                    mob.attack_cooldown = ATTACK_COOLDOWN;
                    let direction = (target - mob.position).with_y(0.0).normalize_or_zero();
                    events.hits.push((ZOMBIE_DAMAGE, direction));
                }
                if mob.repath <= 0.0 {
                    mob.repath = 0.5 + (rng.next() % 500) as f32 / 1000.0;
                    let goal = (target + Vec3::Y * 0.1).floor().as_ivec3();
                    mob.path = find_path(world, mob.feet_cell(), goal, 600).unwrap_or_default();
                }
            } else {
                wander(mob, world, rng);
            }
        }
        MobKind::Pig | MobKind::Sheep | MobKind::Cow => {
            if mob.panic > 0.0 && mob.repath <= 0.0 {
                mob.repath = 1.0;
                let goal = random_nearby(mob.feet_cell(), 8, rng);
                mob.path = find_path(world, mob.feet_cell(), goal, 300).unwrap_or_default();
            } else if mob.panic == 0.0 {
                wander(mob, world, rng);
            }
        }
    }
}

/// Иногда отходить в случайную соседнюю точку.
fn wander(mob: &mut Mob, world: &World, rng: &mut SplitMix64) {
    if mob.idle > 0.0 || !mob.path.is_empty() {
        return;
    }
    mob.idle = 3.0 + (rng.next() % 5000) as f32 / 1000.0;
    if rng.next().is_multiple_of(2) {
        let goal = random_nearby(mob.feet_cell(), 6, rng);
        mob.path = find_path(world, mob.feet_cell(), goal, 200).unwrap_or_default();
    }
}

fn desired_velocity(mob: &mut Mob, context: MobContext) -> Vec2 {
    let mut speed = mob.kind.speed();
    if mob.panic > 0.0 {
        speed *= 2.0;
    }
    let wish = mob.follow_path(speed);
    // Вплотную к игроку зомби идёт прямо на него: путь кончается в клетке рядом.
    if mob.kind == MobKind::Zombie
        && wish == Vec2::ZERO
        && let Some(target) = context.target
    {
        let offset = Vec2::new(target.x - mob.position.x, target.z - mob.position.z);
        if offset.length() > 0.8 && offset.length() < 3.0 {
            return offset.normalize() * speed;
        }
    }
    wish
}

fn random_nearby(cell: IVec3, radius: i32, rng: &mut SplitMix64) -> IVec3 {
    let span = (radius * 2 + 1) as u64;
    cell + IVec3::new(
        (rng.next() % span) as i32 - radius,
        0,
        (rng.next() % span) as i32 - radius,
    )
}

/// Правило появления зомби по свету в клетке и времени суток.
pub fn can_spawn_zombie(light: u8, daylight: f32) -> bool {
    let sky = lighting::sky_of(light) as f32 * daylight;
    let block = lighting::block_of(light) as f32;
    sky.max(block) < DARKNESS
}

/// Свет у столбца уже посчитан: без него `light_at` считает всё освещённым.
fn light_ready(world: &World, cell: IVec3) -> bool {
    let column = ChunkPos::split(cell).0.column();
    world.column_light(column).is_some()
}

fn pathable(world: &World, cell: IVec3) -> bool {
    let free = |cell: IVec3| {
        let block = world.block(cell);
        !block.is_solid() && block != BlockId::WATER && block != BlockId::LAVA
    };
    free(cell) && free(cell + IVec3::Y) && world.block(cell - IVec3::Y).is_solid()
}

/// Первая клетка над поверхностью столбца, если он загружен.
fn surface(world: &World, column: IVec2) -> Option<IVec3> {
    let chunk = ChunkPos::split(IVec3::new(column.x, 0, column.y)).0;
    world.chunk(chunk)?;
    (WORLD_MIN_Y + 1..WORLD_MAX_Y - 2)
        .rev()
        .map(|y| IVec3::new(column.x, y, column.y))
        .find(|cell| world.block(*cell - IVec3::Y).is_solid())
        .filter(|cell| pathable(world, *cell))
}

fn center_of(cell: IVec3) -> Vec3 {
    cell.as_vec3() + Vec3::new(0.5, 0.0, 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floor_world() -> World {
        let mut world = World::default();
        for z in -8..8 {
            for x in -8..8 {
                world.set_block(IVec3::new(x, 10, z), BlockId::STONE);
            }
        }
        world
    }

    #[test]
    fn zombies_spawn_only_in_darkness() {
        let night = 0.2;
        let day = 1.0;
        assert!(can_spawn_zombie(lighting::pack(15, 0), night));
        assert!(!can_spawn_zombie(lighting::pack(15, 0), day));
        assert!(can_spawn_zombie(lighting::pack(0, 0), day));
        // Факел рядом защищает и ночью.
        assert!(!can_spawn_zombie(lighting::pack(0, 12), night));
    }

    #[test]
    fn zombie_walks_to_player_and_attacks() {
        let world = floor_world();
        let mut mobs = Mobs::new(1);
        mobs.spawn_timer = f32::MAX;
        mobs.list
            .push(Mob::new(MobKind::Zombie, Vec3::new(-5.5, 11.0, 0.5)));
        let player = Vec3::new(4.5, 11.0, 0.5);
        let context = MobContext {
            target: Some(player),
            player,
            daylight: 0.2,
        };

        let mut hits = 0;
        for _ in 0..(8 * 60) {
            hits += mobs.update(&world, 1.0 / 60.0, context).hits.len();
        }
        assert!(mobs.list[0].position.distance(player) < 2.0);
        assert!(hits > 0);
    }

    #[test]
    fn killed_pig_drops_meat_and_disappears() {
        let world = floor_world();
        let mut mobs = Mobs::new(1);
        mobs.spawn_timer = f32::MAX;
        mobs.list
            .push(Mob::new(MobKind::Pig, Vec3::new(0.5, 11.0, 0.5)));
        let origin = Vec3::new(0.5, 11.5, 4.0);
        let (index, _) = mobs.raycast(origin, Vec3::NEG_Z, 6.0).unwrap();
        assert!(mobs.list[index].hurt(20.0, origin));

        let context = MobContext {
            target: None,
            player: origin,
            daylight: 1.0,
        };
        let events = mobs.update(&world, 1.0 / 60.0, context);
        assert!(mobs.list.is_empty());
        assert_eq!(events.drops[0].1.item, ItemId::RAW_PORKCHOP);
    }
}
