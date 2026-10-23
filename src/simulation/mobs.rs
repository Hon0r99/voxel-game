//! Мобы: свиньи бродят по траве днём, зомби появляются в темноте, идут к игроку по A* и бьют.

use glam::{IVec2, IVec3, Vec2, Vec3};

use super::{
    liquids::CURRENT_SPEED,
    pathfinding::find_path,
    player::{Collision, body_contact, body_current, body_touches, move_body},
};
use crate::{
    containers::smelting_result,
    items::{ItemId, ItemKind, ItemStack},
    net::protocol::MobView,
    world::{
        WORLD_MAX_Y, WORLD_MIN_Y, World,
        block::BlockId,
        chunk::ChunkPos,
        generation::{Biome, Precipitation},
        lighting,
        noise::SplitMix64,
    },
};

const GRAVITY: f32 = 32.0;
const JUMP_VELOCITY: f32 = 9.0;
const MAX_STEP: f32 = 1.0 / 60.0;
/// Сколько секунд моб краснеет после удара и не получает новый урон.
const HURT_TIME: f32 = 0.5;
/// Сколько секунд погибший моб лежит на боку, прежде чем исчезнуть облачком.
pub const DEATH_TIME: f32 = 1.0;
const ATTACK_COOLDOWN: f32 = 1.0;
/// Сколько секунд после удара враждебного моба клиент видит замах (`MobAction::Attack`).
const ATTACK_SWING: f32 = 0.4;
/// Дальше этого расстояния от игрока мобы исчезают.
const DESPAWN_DISTANCE: f32 = 96.0;
/// Мирных животных всех видов вместе.
const MAX_ANIMALS: usize = 12;
/// Враждебных всех видов вместе.
const MAX_MONSTERS: usize = 12;
/// Мобы появляются на кольце вокруг игрока: не на глазах и не за пределами загруженного мира.
const SPAWN_MIN_DISTANCE: i32 = 24;
const SPAWN_MAX_DISTANCE: i32 = 56;
/// Пугливый дикий зверь (`MobDef::skittish`) замечает игрока ближе стольких блоков и убегает.
const SKITTISH_ALERT: f32 = 8.0;
/// Убегая, пугливый зверь отходит на столько блоков.
const SKITTISH_FLEE: f32 = 10.0;
const SPAWN_INTERVAL: f32 = 1.0;
/// Зомби появляются, где эффективный свет ниже этого.
const DARKNESS: f32 = 7.0;
/// Сколько секунд накормленное животное ищет пару.
const LOVE_TIME: f32 = 30.0;
/// Пауза между потомством у родителей.
const BREED_COOLDOWN: f32 = 300.0;
/// Детёныш вырастает за сутки.
const BABY_TIME: f32 = 1200.0;
/// Кормление детёныша приближает взросление на эту долю.
const FEED_GROWTH: f32 = 0.1;
/// Пару ищут в этом радиусе, потомство появляется, когда пара сошлась ближе `BREED_DISTANCE`.
const PARTNER_RANGE: f32 = 8.0;
const BREED_DISTANCE: f32 = 1.4;
/// Сколько секунд моб горит после касания огня.
const BURN_TIME: f32 = 3.0;

/// Вид моба: индекс в `MOBS`. В сохранениях и сети — имя варианта (`serde`), поэтому новые
/// виды можно добавлять в любое место, а варианты не переименовываются.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MobKind {
    Pig,
    Sheep,
    Cow,
    Zombie,
    /// Тайга и леса: пугливый, убегает от игрока.
    Deer,
    /// Горы: ходит по камню и снегу.
    Goat,
    /// У воды любого биома: плавает, ест семена.
    Duck,
}

/// Как вид себя ведёт: ИИ, кормление, предел и правило появления.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Behavior {
    /// Мирное животное: появляется на траве днём, бродит, убегает от удара, ест пшеницу,
    /// размножается.
    Animal,
    /// Враждебный: появляется в темноте, идёт к ближайшему игроку по пути и бьёт.
    Hostile {
        /// Урон за удар.
        damage: f32,
        /// Дальше этого игрока не замечает.
        sight: f32,
        /// С какого расстояния по горизонтали достаёт ударом.
        reach: f32,
        /// Горит под открытым небом днём.
        burns_in_daylight: bool,
    },
}

/// Добыча с убитого: от `min` до `max` штук (ноль — ничего).
#[derive(Clone, Copy, Debug)]
pub struct Drop {
    pub item: ItemId,
    pub min: u8,
    pub max: u8,
}

const fn drop(item: ItemId, min: u8, max: u8) -> Drop {
    Drop { item, min, max }
}

/// Свойства вида моба.
#[derive(Debug)]
pub struct MobDef {
    /// Имя в старых сохранениях (`mobs.txt`).
    pub name: &'static str,
    /// Полуширина и высота тела.
    pub size: (f32, f32),
    pub max_health: f32,
    /// Скорость ходьбы, блоков в секунду (в панике — вдвое больше).
    pub speed: f32,
    pub behavior: Behavior,
    /// Дикий убегает от подошедшего игрока (олень); прирученный — нет.
    pub skittish: bool,
    /// Дикие ходят стадом и вместе кочуют в сторону `Mobs::migration` (олени, козлы).
    pub herds: bool,
    /// Добыча по порядку: каждая строка — независимо.
    pub drops: &'static [Drop],
}

/// Свойства видов по порядку `MobKind`.
static MOBS: [MobDef; MobKind::ALL.len()] = [
    MobDef {
        name: "pig",
        size: (0.45, 0.9),
        max_health: 10.0,
        speed: 2.0,
        behavior: Behavior::Animal,
        skittish: false,
        herds: false,
        drops: &[drop(ItemId::RAW_PORKCHOP, 1, 3)],
    },
    MobDef {
        name: "sheep",
        size: (0.45, 1.3),
        max_health: 8.0,
        speed: 2.0,
        behavior: Behavior::Animal,
        skittish: false,
        herds: false,
        drops: &[drop(ItemId::WOOL, 1, 1), drop(ItemId::RAW_MUTTON, 1, 2)],
    },
    MobDef {
        name: "cow",
        size: (0.45, 1.4),
        max_health: 10.0,
        speed: 2.0,
        behavior: Behavior::Animal,
        skittish: false,
        herds: false,
        drops: &[drop(ItemId::RAW_BEEF, 1, 3), drop(ItemId::LEATHER, 0, 2)],
    },
    MobDef {
        name: "zombie",
        size: (0.3, 1.9),
        max_health: 20.0,
        speed: 3.0,
        behavior: Behavior::Hostile {
            damage: 3.0,
            sight: 24.0,
            reach: 1.3,
            burns_in_daylight: true,
        },
        skittish: false,
        herds: false,
        drops: &[drop(ItemId::ROTTEN_FLESH, 0, 2), drop(ItemId::BONE, 0, 1)],
    },
    MobDef {
        name: "deer",
        size: (0.4, 1.5),
        max_health: 10.0,
        speed: 2.6,
        behavior: Behavior::Animal,
        skittish: true,
        herds: true,
        drops: &[drop(ItemId::RAW_VENISON, 1, 3), drop(ItemId::LEATHER, 0, 2)],
    },
    MobDef {
        name: "goat",
        size: (0.4, 1.2),
        max_health: 8.0,
        speed: 2.0,
        behavior: Behavior::Animal,
        skittish: false,
        herds: true,
        drops: &[drop(ItemId::RAW_MUTTON, 1, 2), drop(ItemId::LEATHER, 0, 1)],
    },
    MobDef {
        name: "duck",
        size: (0.25, 0.7),
        max_health: 4.0,
        speed: 1.6,
        behavior: Behavior::Animal,
        skittish: false,
        herds: false,
        drops: &[drop(ItemId::RAW_DUCK, 1, 1)],
    },
];

impl MobKind {
    /// Все виды по порядку `MOBS`.
    pub const ALL: [MobKind; 7] = [
        Self::Pig,
        Self::Sheep,
        Self::Cow,
        Self::Zombie,
        Self::Deer,
        Self::Goat,
        Self::Duck,
    ];

    /// Чем кормят животное: утку — семенами, остальных — пшеницей.
    pub fn food(self) -> ItemId {
        match self {
            Self::Duck => ItemId::SEEDS,
            _ => ItemId::WHEAT,
        }
    }

    pub fn def(self) -> &'static MobDef {
        &MOBS[self as usize]
    }

    /// Мирные животные: бродят по траве и убегают от удара.
    pub fn is_passive(self) -> bool {
        self.def().behavior == Behavior::Animal
    }

    /// Полуширина и высота тела.
    pub fn size(self) -> (f32, f32) {
        self.def().size
    }

    /// Вид по имени из старых сохранений.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.def().name == name)
    }

    fn max_health(self) -> f32 {
        self.def().max_health
    }

    /// Добыча с убитого по `MobDef::drops`: случайное число для каждой строки, кроме
    /// постоянных (`min == max`).
    fn drops(self, rng: &mut SplitMix64) -> Vec<ItemStack> {
        self.def()
            .drops
            .iter()
            .filter_map(|drop| {
                let span = u64::from(drop.max - drop.min) + 1;
                let count = if span == 1 {
                    drop.min
                } else {
                    drop.min + (rng.next() % span) as u8
                };
                (count > 0).then(|| ItemStack::new(drop.item, count))
            })
            .collect()
    }
}

/// Случайный вид из `kinds` (один — без броска: последовательность случайностей не меняется).
fn pick(kinds: &[MobKind], rng: &mut SplitMix64) -> Option<MobKind> {
    match kinds {
        [] => None,
        [only] => Some(*only),
        _ => Some(kinds[(rng.next() % kinds.len() as u64) as usize]),
    }
}

/// Виды с поведением, подходящим под `filter`.
fn kinds_where(filter: impl Fn(Behavior) -> bool) -> Vec<MobKind> {
    MobKind::ALL
        .into_iter()
        .filter(|kind| filter(kind.def().behavior))
        .collect()
}

/// Прирученное животное в сохранении (`mobs.json`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SavedMob {
    pub kind: MobKind,
    /// Центр основания.
    pub position: Vec3,
    pub health: f32,
    /// Возраст: меньше нуля — детёныш.
    #[serde(default)]
    pub age: f32,
}

/// Чем занят моб — для анимации у клиента (решает `think`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MobAction {
    #[default]
    Idle,
    /// Убегает в панике.
    Flee,
    /// Преследует игрока.
    Chase,
    /// Только что ударил.
    Attack,
}

#[derive(Clone, Debug)]
pub struct Mob {
    /// Номер для клиентов сервера; выдаёт `Mobs`.
    pub id: u32,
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
    /// Секунд с гибели; ноль — жив. Погибший падает на бок и через `DEATH_TIME` исчезает.
    pub death: f32,
    on_ground: bool,
    path: Vec<IVec3>,
    repath: f32,
    idle: f32,
    attack_cooldown: f32,
    /// Видит цель и идёт к ней (враждебный).
    chasing: bool,
    /// Откуда пришёл последний удар: направление от моба по горизонтали.
    hit_from: Vec2,
    /// Пока больше нуля, свинья убегает.
    panic: f32,
    /// Возраст: меньше нуля — детёныш (столько секунд до взросления).
    pub age: f32,
    /// Пока больше нуля, животное накормлено и ищет пару.
    pub love: f32,
    breed_cooldown: f32,
    /// Пока больше нуля, моб горит (касался лавы или огня): мясо с него выпадает жареным.
    on_fire: f32,
    /// Прирученное (кормленое или рождённое у игрока): не исчезает вдали и сохраняется.
    pub persistent: bool,
}

impl Mob {
    pub fn new(kind: MobKind, position: Vec3) -> Self {
        Self {
            id: 0,
            kind,
            position,
            velocity: Vec3::ZERO,
            yaw: 0.0,
            health: kind.max_health(),
            hurt: 0.0,
            walk_phase: 0.0,
            death: 0.0,
            on_ground: false,
            path: Vec::new(),
            repath: 0.0,
            idle: 0.0,
            attack_cooldown: 0.0,
            chasing: false,
            hit_from: Vec2::ZERO,
            panic: 0.0,
            age: 0.0,
            love: 0.0,
            breed_cooldown: 0.0,
            on_fire: 0.0,
            persistent: false,
        }
    }

    /// Детёныш у прирученных родителей.
    fn baby(kind: MobKind, position: Vec3) -> Self {
        let mut mob = Self::new(kind, position);
        mob.age = -BABY_TIME;
        mob.persistent = true;
        mob
    }

    pub fn is_baby(&self) -> bool {
        self.age < 0.0
    }

    /// Погиб и доигрывает падение: его не бьют, не кормят и не сохраняют.
    pub fn is_dying(&self) -> bool {
        self.death > 0.0
    }

    /// Масштаб модели и тела: детёныш вдвое меньше.
    pub fn scale(&self) -> f32 {
        if self.is_baby() { 0.5 } else { 1.0 }
    }

    /// Полуширина и высота тела с учётом возраста.
    pub fn size(&self) -> (f32, f32) {
        let (half_width, height) = self.kind.size();
        (half_width * self.scale(), height * self.scale())
    }

    pub fn aabb(&self) -> (Vec3, Vec3) {
        let (half_width, height) = self.size();
        (
            self.position - Vec3::new(half_width, 0.0, half_width),
            self.position + Vec3::new(half_width, height, half_width),
        )
    }

    /// Что видит о мобе клиент.
    pub fn view(&self) -> MobView {
        MobView {
            id: self.id,
            kind: self.kind,
            position: self.position,
            yaw: self.yaw,
            hurt: self.hurt,
            walk_phase: self.walk_phase,
            death: self.death,
            baby: self.is_baby(),
            love: self.love > 0.0,
            action: self.action(),
            hit_from: self.hit_from,
        }
    }

    /// Чем занят: паника важнее замаха, замах — преследования.
    pub fn action(&self) -> MobAction {
        if self.panic > 0.0 {
            MobAction::Flee
        } else if self.attack_cooldown > ATTACK_COOLDOWN - ATTACK_SWING {
            MobAction::Attack
        } else if self.chasing {
            MobAction::Chase
        } else {
            MobAction::Idle
        }
    }

    fn feet_cell(&self) -> IVec3 {
        (self.position + Vec3::Y * 0.1).floor().as_ivec3()
    }

    /// Удар молнии рядом: урон и огонь — погибший роняет мясо жареным.
    pub fn strike(&mut self, damage: f32, from: Vec3) {
        self.on_fire = BURN_TIME;
        self.hurt(damage, from);
    }

    /// Удар по мобу. Возвращает `false`, если он ещё неуязвим после прошлого удара.
    pub fn hurt(&mut self, damage: f32, from: Vec3) -> bool {
        if self.hurt > 0.0 || self.is_dying() {
            return false;
        }
        self.health -= damage;
        self.hurt = HURT_TIME;
        let away = (self.position - from).with_y(0.0).normalize_or_zero();
        self.hit_from = -Vec2::new(away.x, away.z);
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
        let size = self.size();
        let horizontal = Vec2::new(self.velocity.x, self.velocity.z);
        let control = if self.on_ground { 12.0 } else { 2.0 };
        let flow = body_current(world, self.position, size);
        let wish = wish + Vec2::new(flow.x, flow.z) * CURRENT_SPEED;
        let horizontal = horizontal.lerp(wish, (control * dt).min(1.0));
        self.velocity.x = horizontal.x;
        self.velocity.z = horizontal.y;

        if body_touches(world, self.position, size, BlockId::is_water) {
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
#[derive(Clone, Copy)]
pub struct MobContext<'a> {
    /// Центры ступней игроков и можно ли их бить (`false` — мёртв или в творческом режиме:
    /// зомби его не видят). Вокруг игроков мобы появляются и вдали от всех исчезают.
    pub players: &'a [(Vec3, bool)],
    pub daylight: f32,
    /// Биом столбца (x, z) — какие животные здесь появляются.
    pub biome: &'a dyn Fn(i32, i32) -> Biome,
    /// Сила дождя (0..1): животные под открытым небом уходят под деревья и крыши.
    pub rain: f32,
}

impl MobContext<'_> {
    /// Ближайший игрок, которого можно бить: его индекс и позиция.
    fn target_near(&self, position: Vec3) -> Option<(usize, Vec3)> {
        self.players
            .iter()
            .enumerate()
            .filter(|(_, (_, targetable))| *targetable)
            .map(|(index, (player, _))| (index, *player))
            .min_by(|a, b| a.1.distance(position).total_cmp(&b.1.distance(position)))
    }

    /// Ближайший живой игрок (любой режим) — от него убегает олень.
    fn nearest(&self, position: Vec3) -> Option<Vec3> {
        self.players
            .iter()
            .map(|(player, _)| *player)
            .min_by(|a, b| a.distance(position).total_cmp(&b.distance(position)))
    }

    /// Расстояние до ближайшего игрока; без игроков — бесконечность.
    fn nearest_player(&self, position: Vec3) -> f32 {
        self.players
            .iter()
            .map(|(player, _)| player.distance(position))
            .fold(f32::INFINITY, f32::min)
    }
}

/// Итоги кадра для игры: урон игрокам, добыча с убитых мобов, новорождённые.
#[derive(Debug, Default)]
pub struct MobEvents {
    /// Удары по игрокам: индекс игрока в `MobContext::players`, урон и направление отбрасывания.
    pub hits: Vec<(usize, f32, Vec3)>,
    pub drops: Vec<(Vec3, ItemStack)>,
    /// Где исчезли тела погибших (облачко).
    pub vanished: Vec<Vec3>,
    /// Где появились детёныши.
    pub births: Vec<Vec3>,
}

pub struct Mobs {
    pub list: Vec<Mob>,
    rng: SplitMix64,
    spawn_timer: f32,
    next_id: u32,
    /// Куда кочуют дикие стада (единичный вектор по x, z); меняется раз в `MIGRATION_PERIOD`.
    pub migration: Vec2,
    migration_timer: f32,
}

impl Mobs {
    pub fn new(seed: u64) -> Self {
        Self {
            list: Vec::new(),
            rng: SplitMix64(seed ^ 0x6d0b_5eed),
            spawn_timer: 0.0,
            next_id: 1,
            migration: Vec2::X,
            migration_timer: 0.0,
        }
    }

    /// Новый моб с собственным номером.
    fn add(&mut self, mut mob: Mob) {
        mob.id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.list.push(mob);
    }

    /// Индекс живого моба по номеру.
    pub fn index_of(&self, id: u32) -> Option<usize> {
        self.list
            .iter()
            .position(|mob| mob.id == id && !mob.is_dying())
    }

    pub fn update(&mut self, world: &World, dt: f32, context: MobContext) -> MobEvents {
        let mut events = MobEvents::default();
        let dt = dt.min(0.1);

        self.spawn_timer -= dt;
        if self.spawn_timer <= 0.0 {
            self.spawn_timer = SPAWN_INTERVAL;
            for &(player, _) in context.players {
                self.try_spawn(world, player, context);
            }
        }

        self.migration_timer -= dt;
        if self.migration_timer <= 0.0 {
            self.migration_timer = MIGRATION_PERIOD;
            let angle = (self.rng.next() % 3600) as f32 / 3600.0 * std::f32::consts::TAU;
            self.migration = Vec2::new(angle.cos(), angle.sin());
        }
        let migration = self.migration;
        let partners = self.partners();
        let herds = self.herd_centers();
        for ((mob, partner), herd) in self.list.iter_mut().zip(partners).zip(herds) {
            // Пока мир под мобом не загружен, он замирает, а не падает в пустоту.
            if !light_ready(world, mob.feet_cell()) {
                continue;
            }
            if mob.is_dying() {
                // Тело падает и катится по инерции, но не думает и не горит.
                mob.death += dt;
                mob.hurt = (mob.hurt - dt).max(0.0);
                let mut remaining = dt;
                while remaining > 0.0 {
                    let step = remaining.min(MAX_STEP);
                    mob.physics(world, Vec2::ZERO, step);
                    remaining -= step;
                }
                continue;
            }
            let company = Company {
                partner,
                herd,
                migration,
            };
            think(mob, world, dt, context, company, &mut self.rng, &mut events);
            let mut remaining = dt;
            let wish = desired_velocity(mob, context);
            while remaining > 0.0 {
                let step = remaining.min(MAX_STEP);
                mob.physics(world, wish, step);
                remaining -= step;
            }
            mob.on_fire = (mob.on_fire - dt).max(0.0);
            if let Some(contact) = body_contact(world, mob.position, mob.size()) {
                mob.health -= contact.rate() * dt;
                if contact.fire {
                    mob.on_fire = BURN_TIME;
                }
            }
        }
        self.breed(&mut events);

        let rng = &mut self.rng;
        self.list.retain_mut(|mob| {
            if mob.is_dying() {
                if mob.death < DEATH_TIME {
                    return true;
                }
                events.vanished.push(mob.position);
                return false;
            }
            if mob.health <= 0.0 {
                // Добыча выпадает сразу, тело ещё `DEATH_TIME` лежит на боку.
                mob.death = f32::EPSILON;
                mob.love = 0.0;
                mob.path.clear();
                if !mob.is_baby() {
                    for mut stack in mob.kind.drops(rng) {
                        // Мясо погибшего в огне — жареное, шерсть и кожа как есть.
                        if mob.on_fire > 0.0
                            && let Some(cooked) = smelting_result(stack.item)
                            && matches!(cooked.def().kind, ItemKind::Food(_))
                        {
                            stack.item = cooked;
                        }
                        events.drops.push((mob.position + Vec3::Y * 0.5, stack));
                    }
                }
                return true;
            }
            // Выпавший из мира исчезает; ушедший далеко — если не приручён.
            mob.position.y > (WORLD_MIN_Y - 16) as f32
                && (mob.persistent || context.nearest_player(mob.position) < DESPAWN_DISTANCE)
        });
        events
    }

    /// Покормить моба `index` предметом `item`. `true` — съел: взрослое животное ищет пару,
    /// детёныш быстрее растёт; накормленное становится прирученным.
    pub fn feed(&mut self, index: usize, item: ItemId) -> bool {
        let mob = &mut self.list[index];
        if !mob.kind.is_passive() || item != mob.kind.food() {
            return false;
        }
        if mob.is_baby() {
            mob.age *= 1.0 - FEED_GROWTH;
        } else if mob.love > 0.0 || mob.breed_cooldown > 0.0 {
            return false;
        } else {
            mob.love = LOVE_TIME;
        }
        mob.persistent = true;
        true
    }

    /// Для каждого дикого стадного — центр своих (того же вида, дикие) в `HERD_RANGE`
    /// вместе с ним; `None` — не стадный или один.
    fn herd_centers(&self) -> Vec<Option<Vec3>> {
        let wild = |mob: &Mob| mob.kind.def().herds && !mob.persistent && !mob.is_dying();
        self.list
            .iter()
            .map(|mob| {
                if !wild(mob) {
                    return None;
                }
                let (sum, count) = self
                    .list
                    .iter()
                    .filter(|other| {
                        other.kind == mob.kind
                            && wild(other)
                            && other.position.distance(mob.position) < HERD_RANGE
                    })
                    .fold((Vec3::ZERO, 0), |(sum, count), other| (sum + other.position, count + 1));
                (count > 1).then(|| sum / count as f32)
            })
            .collect()
    }

    /// Для каждого влюблённого — ближайший влюблённый того же вида рядом.
    fn partners(&self) -> Vec<Option<Vec3>> {
        let ready = |mob: &Mob| mob.love > 0.0 && !mob.is_baby();
        self.list
            .iter()
            .enumerate()
            .map(|(index, mob)| {
                if !ready(mob) {
                    return None;
                }
                self.list
                    .iter()
                    .enumerate()
                    .filter(|&(other, partner)| {
                        other != index && partner.kind == mob.kind && ready(partner)
                    })
                    .map(|(_, partner)| partner.position)
                    .filter(|position| position.distance(mob.position) < PARTNER_RANGE)
                    .min_by(|a, b| {
                        a.distance(mob.position)
                            .total_cmp(&b.distance(mob.position))
                    })
            })
            .collect()
    }

    /// Сошедшиеся пары влюблённых рождают детёныша.
    fn breed(&mut self, events: &mut MobEvents) {
        let ready = |mob: &Mob| mob.love > 0.0 && !mob.is_baby();
        for first in 0..self.list.len() {
            for second in first + 1..self.list.len() {
                let (a, b) = (&self.list[first], &self.list[second]);
                if a.kind != b.kind
                    || !ready(a)
                    || !ready(b)
                    || a.position.distance(b.position) > BREED_DISTANCE
                {
                    continue;
                }
                let (kind, middle) = (a.kind, (a.position + b.position) * 0.5);
                for parent in [first, second] {
                    let parent = &mut self.list[parent];
                    parent.love = 0.0;
                    parent.breed_cooldown = BREED_COOLDOWN;
                }
                self.add(Mob::baby(kind, middle));
                events.births.push(middle);
            }
        }
    }

    /// Прирученные животные для сохранения.
    pub fn saved(&self) -> Vec<SavedMob> {
        self.list
            .iter()
            .filter(|mob| mob.persistent && !mob.is_dying())
            .map(|mob| SavedMob {
                kind: mob.kind,
                position: mob.position,
                health: mob.health,
                age: mob.age,
            })
            .collect()
    }

    /// Прирученные животные из сохранения.
    pub fn load(&mut self, saved: Vec<SavedMob>) {
        for saved in saved {
            let mut mob = Mob::new(saved.kind, saved.position);
            mob.health = saved.health.clamp(1.0, saved.kind.max_health());
            mob.age = saved.age.min(0.0);
            mob.persistent = true;
            self.add(mob);
        }
    }

    /// Ближайший моб на луче и расстояние до него.
    #[cfg(test)]
    pub fn raycast(
        &self,
        origin: Vec3,
        direction: Vec3,
        max_distance: f32,
    ) -> Option<(usize, f32)> {
        use crate::world::raycast::ray_box;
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

    /// Попытка появления моба около игрока `player`; пределы растут с числом игроков.
    fn try_spawn(&mut self, world: &World, player: Vec3, context: MobContext) {
        let around = player.floor().as_ivec3();
        let players = context.players.len().max(1);
        let angle = (self.rng.next() % 3600) as f32 / 3600.0 * std::f32::consts::TAU;
        let span = (SPAWN_MAX_DISTANCE - SPAWN_MIN_DISTANCE) as u64;
        let distance = SPAWN_MIN_DISTANCE as f32 + (self.rng.next() % span) as f32;
        let column = IVec2::new(
            around.x + (angle.cos() * distance) as i32,
            around.z + (angle.sin() * distance) as i32,
        );
        // Кольцо отсчитано от одного игрока, а рядом может стоять другой: не на глазах ни у кого.
        let spot = Vec2::new(column.x as f32 + 0.5, column.y as f32 + 0.5);
        if context.players.iter().any(|(other, _)| {
            spot.distance(Vec2::new(other.x, other.z)) < SPAWN_MIN_DISTANCE as f32
        }) {
            return;
        }

        // Животные — на поверхности, на траве под открытым небом, группами одного вида.
        // Прирученные в предел не входят.
        let animals = self
            .list
            .iter()
            .filter(|mob| mob.kind.is_passive() && !mob.persistent)
            .count();
        if animals < MAX_ANIMALS * players && self.rng.next().is_multiple_of(4) {
            let kinds = animals_of((context.biome)(column.x, column.y));
            let mut kind = kinds[(self.rng.next() % kinds.len() as u64) as usize];
            let feet = surface(world, column);
            // На берегу любого биома — утки (часто).
            if feet.is_some_and(|feet| water_within(world, feet, DUCK_SHORE))
                && !self.rng.next().is_multiple_of(3)
            {
                kind = MobKind::Duck;
            }
            if let Some(feet) = feet
                && grazes_on(kind, world.block(feet - IVec3::Y))
                && light_ready(world, feet)
            {
                for offset in [IVec3::ZERO, IVec3::X, IVec3::Z] {
                    if pathable(world, feet + offset) {
                        self.add(Mob::new(kind, center_of(feet + offset)));
                    }
                }
            }
            return;
        }

        // Враждебные — в любой тёмной клетке столбца: ночью на поверхности, днём в пещерах.
        let monsters = self
            .list
            .iter()
            .filter(|mob| !mob.kind.is_passive())
            .count();
        if monsters >= MAX_MONSTERS * players {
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
            && let Some(kind) = pick(&kinds_where(|b| b != Behavior::Animal), &mut self.rng)
        {
            self.add(Mob::new(kind, center_of(feet)));
        }
    }
}

/// Цели ИИ: куда идти и кого бить.
fn think(
    mob: &mut Mob,
    world: &World,
    dt: f32,
    context: MobContext,
    company: Company,
    rng: &mut SplitMix64,
    events: &mut MobEvents,
) {
    mob.age = (mob.age + dt).min(0.0);
    mob.love = (mob.love - dt).max(0.0);
    mob.breed_cooldown = (mob.breed_cooldown - dt).max(0.0);
    mob.hurt = (mob.hurt - dt).max(0.0);
    mob.attack_cooldown = (mob.attack_cooldown - dt).max(0.0);
    mob.panic = (mob.panic - dt).max(0.0);
    mob.repath -= dt;
    mob.idle -= dt;

    match mob.kind.def().behavior {
        Behavior::Hostile {
            damage,
            sight,
            reach,
            burns_in_daylight,
        } => {
            // На солнце горит: урон без отбрасывания.
            let light = world.light_at((mob.position + Vec3::Y * 1.6).floor().as_ivec3());
            if burns_in_daylight
                && lighting::sky_of(light) == lighting::MAX_LIGHT
                && context.daylight > 0.7
            {
                mob.health -= 2.0 * dt;
            }

            let target = context
                .target_near(mob.position)
                .filter(|(_, target)| target.distance(mob.position) < sight);
            mob.chasing = target.is_some();
            if let Some((player, target)) = target {
                let distance = target.with_y(0.0).distance(mob.position.with_y(0.0));
                if distance < reach
                    && (target.y - mob.position.y).abs() < 1.5
                    && mob.attack_cooldown == 0.0
                {
                    mob.attack_cooldown = ATTACK_COOLDOWN;
                    let direction = (target - mob.position).with_y(0.0).normalize_or_zero();
                    events.hits.push((player, damage, direction));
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
        Behavior::Animal => {
            // Пугливый дикий зверь (олень) убегает от подошедшего игрока — прочь от него.
            if mob.kind.def().skittish
                && !mob.persistent
                && let Some(player) = context.nearest(mob.position)
                && player.distance(mob.position) < SKITTISH_ALERT
                && mob.panic == 0.0
            {
                mob.panic = 3.0;
                let away = (mob.position - player).with_y(0.0).normalize_or_zero();
                let goal = (mob.position + away * SKITTISH_FLEE).floor().as_ivec3();
                mob.repath = 1.0;
                mob.path = find_path(world, mob.feet_cell(), goal, 300).unwrap_or_default();
            } else if mob.panic > 0.0 && mob.repath <= 0.0 {
                mob.repath = 1.0;
                let goal = random_nearby(mob.feet_cell(), 8, rng);
                mob.path = find_path(world, mob.feet_cell(), goal, 300).unwrap_or_default();
            } else if mob.panic == 0.0
                && let Some(partner) = company.partner
            {
                // Влюблённые идут друг к другу.
                if mob.repath <= 0.0 {
                    mob.repath = 0.5;
                    let goal = (partner + Vec3::Y * 0.1).floor().as_ivec3();
                    mob.path = find_path(world, mob.feet_cell(), goal, 200).unwrap_or_default();
                }
            } else if mob.panic == 0.0 && mob.kind == MobKind::Duck {
                // Утки дождя не боятся.
                duck_wander(mob, world, rng);
            } else if mob.panic == 0.0 {
                let feet = mob.feet_cell();
                let wet = context.rain > SHELTER_RAIN
                    && (context.biome)(feet.x, feet.z).precipitation() != Precipitation::None;
                if mob.kind.def().herds && !mob.persistent && !wet {
                    herd_wander(mob, world, rng, company);
                } else {
                    animal_wander(mob, world, rng, wet);
                }
            }
        }
    }
}

/// Кто рядом с мобом на этом кадре: пара для влюблённого, центр стада, куда кочуют стада.
#[derive(Clone, Copy)]
struct Company {
    partner: Option<Vec3>,
    herd: Option<Vec3>,
    migration: Vec2,
}

/// Направление кочёвки стад меняется раз в столько секунд.
const MIGRATION_PERIOD: f32 = 600.0;
/// Свои в стаде — ближе стольких блоков; отбившийся дальше `HERD_GATHER` от центра
/// возвращается, остальные шагают на `MIGRATION_STEP` в сторону кочёвки.
const HERD_RANGE: f32 = 20.0;
const HERD_GATHER: f32 = 5.0;
const MIGRATION_STEP: f32 = 6.0;

/// Дикое стадное животное: держится своих и вместе с ними медленно кочует — за полчаса
/// стадо уходит далеко, его ищут по следам.
fn herd_wander(mob: &mut Mob, world: &World, rng: &mut SplitMix64, company: Company) {
    if mob.idle > 0.0 || !mob.path.is_empty() {
        return;
    }
    mob.idle = 2.0 + (rng.next() % 4000) as f32 / 1000.0;
    let target = match company.herd {
        Some(center) if center.distance(mob.position) > HERD_GATHER => center,
        _ => {
            let step = company.migration * MIGRATION_STEP;
            let jitter = random_nearby(IVec3::ZERO, 2, rng).as_vec3();
            mob.position + Vec3::new(step.x, 0.0, step.y) + jitter
        }
    };
    let goal = target.floor().as_ivec3().with_y(mob.feet_cell().y);
    // Цель на склоне: ищем проходимую клетку по высоте рядом.
    let goal = (-SPOT_HEIGHT..=SPOT_HEIGHT)
        .map(|dy| goal + IVec3::Y * dy)
        .find(|cell| pathable(world, *cell))
        .unwrap_or(goal);
    mob.path = find_path(world, mob.feet_cell(), goal, 300).unwrap_or_default();
}

/// Животное бродит: в дождь — под деревья и крыши, иногда — к воде, иначе — как все.
fn animal_wander(mob: &mut Mob, world: &World, rng: &mut SplitMix64, rain: bool) {
    if mob.idle > 0.0 || !mob.path.is_empty() {
        return;
    }
    let feet = mob.feet_cell();
    if rain {
        mob.idle = 3.0 + (rng.next() % 5000) as f32 / 1000.0;
        // Под крышей стоят или переходят только под крышей; на открытом — ищут укрытие.
        let covered = sheltered(world, feet);
        if covered && !rng.next().is_multiple_of(3) {
            return;
        }
        let radius = if covered { 4 } else { SHELTER_RADIUS };
        if let Some(goal) = find_spot(world, feet, radius, rng, sheltered) {
            mob.path = find_path(world, feet, goal, 300).unwrap_or_default();
        }
        return;
    }
    if rng.next().is_multiple_of(THIRST_ROLL)
        && !near_water(world, feet)
        && let Some(goal) = find_spot(world, feet, WATER_RADIUS, rng, near_water)
    {
        mob.idle = 6.0 + (rng.next() % 6000) as f32 / 1000.0;
        mob.path = find_path(world, feet, goal, 400).unwrap_or_default();
        return;
    }
    wander(mob, world, rng);
}

/// Над клеткой есть крыша (крона, навес): осадки задерживаются выше головы.
fn sheltered(world: &World, cell: IVec3) -> bool {
    world
        .precipitation_height(cell.x, cell.z)
        .is_some_and(|height| height > cell.y + 1)
}

/// Рядом с клеткой (сбоку на её уровне или под соседней) — вода.
fn near_water(world: &World, cell: IVec3) -> bool {
    [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z]
        .iter()
        .any(|side| {
            (0..=1).any(|down| {
                let block = world.block(cell + *side - IVec3::Y * down);
                block.is_water() || block == BlockId::PUDDLE
            })
        })
}

/// Случайная проходимая клетка у земли не дальше `radius` по горизонтали (по высоте — рядом
/// с `from`), подходящая под `wanted`; `SPOT_TRIES` попыток.
fn find_spot(
    world: &World,
    from: IVec3,
    radius: i32,
    rng: &mut SplitMix64,
    wanted: fn(&World, IVec3) -> bool,
) -> Option<IVec3> {
    (0..SPOT_TRIES).find_map(|_| {
        let column = random_nearby(from, radius, rng);
        (-SPOT_HEIGHT..=SPOT_HEIGHT)
            .map(|dy| column + IVec3::Y * dy)
            .find(|cell| pathable(world, *cell))
            .filter(|cell| wanted(world, *cell))
    })
}

/// Какие животные появляются в биоме (вид выбирается случайно, повтор — чаще).
fn animals_of(biome: Biome) -> &'static [MobKind] {
    use MobKind::{Cow, Deer, Goat, Pig, Sheep};
    match biome {
        Biome::Taiga | Biome::OldGrowthTaiga | Biome::SnowyTaiga => &[Deer, Deer, Sheep],
        Biome::Forest | Biome::BirchForest | Biome::DarkForest | Biome::AutumnForest => {
            &[Pig, Cow, Deer, Deer]
        }
        Biome::AlpineMeadow
        | Biome::StonyPeaks
        | Biome::SnowySlopes
        | Biome::FrozenPeaks
        | Biome::Crags => &[Goat, Goat, Sheep],
        _ => &[Pig, Sheep, Cow],
    }
}

/// Может ли животное появиться на этой поверхности: козлы — и на камне, и на снегу,
/// олени — и на подзоле и снегу, остальные — на траве.
fn grazes_on(kind: MobKind, ground: BlockId) -> bool {
    let snow = ground == BlockId::SNOW || ground.snow_layer_eighths().is_some();
    match kind {
        MobKind::Goat => {
            snow || matches!(
                ground,
                BlockId::GRASS | BlockId::STONE | BlockId::GRAVEL | BlockId::ANDESITE
            )
        }
        MobKind::Deer => snow || matches!(ground, BlockId::GRASS | BlockId::PODZOL),
        MobKind::Duck => matches!(
            ground,
            BlockId::GRASS | BlockId::SAND | BlockId::MUD | BlockId::GRAVEL | BlockId::CLAY
        ),
        _ => ground == BlockId::GRASS,
    }
}

/// Утки появляются, если вода не дальше стольких блоков; плавают к точкам не дальше
/// `DUCK_SWIM` блоков.
const DUCK_SHORE: i32 = 3;
const DUCK_SWIM: i32 = 6;

/// Вода в квадрате ±`radius` вокруг клетки (на её уровне и на блок ниже).
fn water_within(world: &World, cell: IVec3, radius: i32) -> bool {
    (-radius..=radius).any(|dx| {
        (-radius..=radius).any(|dz| {
            (0..=1).any(|down| world.block(cell + IVec3::new(dx, -down, dz)).is_water())
        })
    })
}

/// Утка: то плавает к случайной точке поверхности воды рядом (по прямой — путь по суше
/// воду обходит), то выходит на берег.
fn duck_wander(mob: &mut Mob, world: &World, rng: &mut SplitMix64) {
    if mob.idle > 0.0 || !mob.path.is_empty() {
        return;
    }
    mob.idle = 2.0 + (rng.next() % 4000) as f32 / 1000.0;
    let feet = mob.feet_cell();
    let swimming = body_touches(world, mob.position, mob.size(), BlockId::is_water);
    // На суше чаще идёт к воде, в воде — чаще плавает дальше.
    if swimming || !rng.next().is_multiple_of(3) {
        let water = (0..SPOT_TRIES).find_map(|_| {
            let column = random_nearby(feet, DUCK_SWIM, rng);
            (-SPOT_HEIGHT..=1)
                .map(|dy| column + IVec3::Y * dy)
                .find(|cell| world.block(*cell).is_water() && world.block(*cell + IVec3::Y) == BlockId::AIR)
        });
        if let Some(water) = water {
            mob.path = vec![water];
            return;
        }
    }
    wander(mob, world, rng);
}

/// Сильнее этого дождь гонит животных в укрытие.
const SHELTER_RAIN: f32 = 0.3;
/// Укрытие и воду животное ищет не дальше стольких блоков.
const SHELTER_RADIUS: i32 = 10;
const WATER_RADIUS: i32 = 14;
/// Сухой погодой животное идёт на водопой при одном из стольких решений побродить.
const THIRST_ROLL: u64 = 8;
/// Сколько случайных клеток пробуется в поисках места и как далеко по высоте.
const SPOT_TRIES: usize = 16;
const SPOT_HEIGHT: i32 = 3;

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
    let mut speed = mob.kind.def().speed;
    if mob.panic > 0.0 {
        speed *= 2.0;
    }
    let wish = mob.follow_path(speed);
    // Вплотную к игроку враждебный идёт прямо на него: путь кончается в клетке рядом.
    if !mob.kind.is_passive()
        && wish == Vec2::ZERO
        && let Some((_, target)) = context.target_near(mob.position)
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
        !block.is_solid() && block.liquid().is_none()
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

    /// Биом тестового мира — везде равнина.
    fn plains(_: i32, _: i32) -> Biome {
        Biome::Plains
    }

    /// Каменный пол с посчитанным светом: без света мобы считают столбец незагруженным.
    fn floor_world() -> World {
        let mut world = World::default();
        for z in -8..8 {
            for x in -8..8 {
                world.set_block(IVec3::new(x, 10, z), BlockId::STONE);
            }
        }
        for cz in -1..=0 {
            for cx in -1..=0 {
                let column = IVec2::new(cx, cz);
                let light =
                    lighting::compute_column_light(&lighting::LightRegion::gather(&world, column));
                world.set_column_light(column, light);
            }
        }
        world
    }

    fn day(players: &[(Vec3, bool)]) -> MobContext<'_> {
        MobContext {
            players,
            daylight: 1.0,
            biome: &plains,
            rain: 0.0,
        }
    }

    #[test]
    fn animals_hide_from_rain_under_a_roof() {
        let mut world = floor_world();
        // Навес над восточной частью площадки.
        for z in -8..8 {
            for x in 2..8 {
                world.set_block(IVec3::new(x, 13, z), BlockId::PLANKS);
            }
        }
        for cz in -1..=0 {
            for cx in -1..=0 {
                let column = IVec2::new(cx, cz);
                let light =
                    lighting::compute_column_light(&lighting::LightRegion::gather(&world, column));
                world.set_column_light(column, light);
            }
        }
        let mut mobs = Mobs::new(3);
        mobs.spawn_timer = f32::MAX;
        mobs.list
            .push(Mob::new(MobKind::Sheep, Vec3::new(-5.5, 11.0, 0.5)));
        assert!(!sheltered(&world, mobs.list[0].feet_cell()));
        let players = [(Vec3::new(-7.5, 11.0, -7.5), false)];
        let rain = MobContext {
            rain: 1.0,
            ..day(&players)
        };
        for _ in 0..(60 * 60) {
            mobs.update(&world, 1.0 / 60.0, rain);
        }
        assert!(
            sheltered(&world, mobs.list[0].feet_cell()),
            "овца под навесом: {}",
            mobs.list[0].position
        );
    }

    #[test]
    fn wild_herds_keep_together_and_migrate() {
        // Длинная каменная полоса на восток.
        let mut world = World::default();
        for z in -8..8 {
            for x in -8..72 {
                world.set_block(IVec3::new(x, 10, z), BlockId::STONE);
            }
        }
        for cz in -1..=0 {
            for cx in -1..=4 {
                let column = IVec2::new(cx, cz);
                let light =
                    lighting::compute_column_light(&lighting::LightRegion::gather(&world, column));
                world.set_column_light(column, light);
            }
        }
        let mut mobs = Mobs::new(7);
        mobs.spawn_timer = f32::MAX;
        mobs.migration_timer = f32::MAX;
        mobs.migration = Vec2::X;
        for (x, z) in [(0.5, 0.5), (2.5, -1.5), (1.5, 2.5)] {
            mobs.list.push(Mob::new(MobKind::Deer, Vec3::new(x, 11.0, z)));
        }
        // Прирученный олень и корова не кочуют.
        let mut tame = Mob::new(MobKind::Deer, Vec3::new(-4.5, 11.0, 0.5));
        tame.persistent = true;
        mobs.list.push(tame);
        mobs.list.push(Mob::new(MobKind::Cow, Vec3::new(-5.5, 11.0, -3.5)));
        assert!(mobs.herd_centers()[0].is_some());
        assert!(mobs.herd_centers()[3].is_none() && mobs.herd_centers()[4].is_none());

        let player = [(Vec3::new(-6.5, 11.0, 6.5), true)];
        for _ in 0..(90 * 20) {
            mobs.update(&world, 1.0 / 20.0, day(&player));
        }
        let herd: Vec<Vec3> = mobs.list[..3].iter().map(|mob| mob.position).collect();
        let center = herd.iter().sum::<Vec3>() / 3.0;
        assert!(center.x > 15.0, "стадо ушло на восток: {center}");
        for deer in &herd {
            assert!(deer.distance(center) < HERD_RANGE, "отбился: {deer} от {center}");
        }
        assert!(mobs.list[3].position.x < 10.0, "прирученный остался");
    }

    #[test]
    fn ducks_eat_seeds_live_by_water_and_swim() {
        let mut world = floor_world();
        // Пруд 4×4 вровень с полом.
        for z in 0..4 {
            for x in 0..4 {
                world.set_block(IVec3::new(x, 10, z), BlockId::WATER);
            }
        }
        let mut mobs = Mobs::new(3);
        mobs.list.push(Mob::new(MobKind::Duck, Vec3::new(1.5, 10.6, 1.5)));
        assert!(!mobs.feed(0, ItemId::WHEAT));
        assert!(mobs.feed(0, ItemId::SEEDS));
        assert!(grazes_on(MobKind::Duck, BlockId::SAND));
        assert!(water_within(&world, IVec3::new(-2, 11, 1), DUCK_SHORE));
        assert!(!water_within(&world, IVec3::new(-7, 11, -7), DUCK_SHORE));

        // В воде утка плывёт к точке на поверхности пруда.
        let mut rng = SplitMix64(5);
        let duck = &mut mobs.list[0];
        for _ in 0..20 {
            duck.idle = 0.0;
            duck.path.clear();
            duck_wander(duck, &world, &mut rng);
            if let Some(&goal) = duck.path.first()
                && world.block(goal).is_water()
            {
                return;
            }
        }
        panic!("утка не поплыла");
    }

    #[test]
    fn fed_animals_pair_up_and_have_a_baby_that_grows() {
        let world = floor_world();
        let mut mobs = Mobs::new(1);
        mobs.spawn_timer = f32::MAX;
        mobs.list
            .push(Mob::new(MobKind::Cow, Vec3::new(-4.5, 11.0, 0.5)));
        mobs.list
            .push(Mob::new(MobKind::Cow, Vec3::new(3.5, 11.0, 0.5)));
        assert!(!mobs.feed(0, ItemId::APPLE));
        assert!(mobs.feed(0, ItemId::WHEAT));
        assert!(!mobs.feed(0, ItemId::WHEAT), "уже ищет пару");
        assert!(mobs.feed(1, ItemId::WHEAT));

        let mut births = Vec::new();
        for _ in 0..(10 * 60) {
            births.extend(
                mobs.update(
                    &world,
                    1.0 / 60.0,
                    day(&[(Vec3::new(0.5, 11.0, 0.5), false)]),
                )
                .births,
            );
        }
        assert_eq!(births.len(), 1);
        assert_eq!(mobs.list.len(), 3);
        let baby = &mobs.list[2];
        assert!(baby.is_baby() && baby.persistent);
        assert!(baby.size().1 < MobKind::Cow.size().1);
        assert!(!mobs.feed(0, ItemId::WHEAT), "родители отдыхают");

        let before = mobs.list[2].age;
        assert!(mobs.feed(2, ItemId::WHEAT));
        assert!(mobs.list[2].age > before);
        mobs.list[2].age = -0.01;
        mobs.update(&world, 0.05, day(&[(Vec3::ZERO, false)]));
        assert!(!mobs.list[2].is_baby());
    }

    #[test]
    fn tamed_animals_stay_and_are_saved() {
        let world = floor_world();
        let mut mobs = Mobs::new(1);
        mobs.spawn_timer = f32::MAX;
        mobs.list
            .push(Mob::new(MobKind::Sheep, Vec3::new(0.5, 11.0, 0.5)));
        mobs.list
            .push(Mob::new(MobKind::Pig, Vec3::new(2.5, 11.0, 0.5)));
        mobs.feed(0, ItemId::WHEAT);
        // Игрок далеко: дикая свинья исчезает, прирученная овца остаётся.
        mobs.update(&world, 0.05, day(&[(Vec3::new(500.0, 11.0, 0.0), false)]));
        assert_eq!(mobs.list.len(), 1);
        assert_eq!(mobs.list[0].kind, MobKind::Sheep);

        let mut loaded = Mobs::new(2);
        let json = serde_json::to_string(&mobs.saved()).unwrap();
        loaded.load(serde_json::from_str(&json).unwrap());
        assert_eq!(loaded.list.len(), 1);
        let sheep = &loaded.list[0];
        assert_eq!(sheep.kind, MobKind::Sheep);
        assert!(sheep.persistent);
        assert!(sheep.position.distance(mobs.list[0].position) < 1e-4);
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
        // Второй игрок далеко и в творческом режиме: зомби идёт к первому.
        let players = [(Vec3::new(-60.0, 11.0, 0.5), false), (player, true)];
        let context = MobContext {
            players: &players,
            daylight: 0.2,
            biome: &plains,
            rain: 0.0,
        };

        let mut hits = Vec::new();
        for _ in 0..(8 * 60) {
            hits.extend(mobs.update(&world, 1.0 / 60.0, context).hits);
        }
        assert!(mobs.list[0].position.distance(player) < 2.0);
        assert!(!hits.is_empty());
        assert!(hits.iter().all(|(index, _, _)| *index == 1));
    }

    /// Действие в снимке — решение `think`: зомби преследует и бьёт, ударенная свинья
    /// убегает и знает, откуда пришёл удар.
    #[test]
    fn snapshot_action_follows_think() {
        let world = floor_world();
        let mut mobs = Mobs::new(1);
        mobs.spawn_timer = f32::MAX;
        mobs.list
            .push(Mob::new(MobKind::Zombie, Vec3::new(-5.5, 11.0, 0.5)));
        mobs.list.push(Mob::new(MobKind::Pig, Vec3::new(20.5, 11.0, 20.5)));
        let players = [(Vec3::new(4.5, 11.0, 0.5), true)];
        let context = MobContext {
            players: &players,
            daylight: 0.2,
            biome: &plains,
            rain: 0.0,
        };
        assert_eq!(mobs.list[0].view().action, MobAction::Idle);
        mobs.update(&world, 1.0 / 60.0, context);
        assert_eq!(mobs.list[0].view().action, MobAction::Chase);
        let mut attacked = false;
        for _ in 0..(8 * 60) {
            let hits = mobs.update(&world, 1.0 / 60.0, context).hits;
            if !hits.is_empty() {
                attacked = true;
                assert_eq!(mobs.list[0].view().action, MobAction::Attack);
            }
        }
        assert!(attacked);

        let pig = &mut mobs.list[1];
        assert_eq!(pig.view().action, MobAction::Idle);
        assert!(pig.hurt(1.0, pig.position + Vec3::new(2.0, 1.0, 0.0)));
        let view = pig.view();
        assert_eq!(view.action, MobAction::Flee);
        assert!(view.hit_from.distance(Vec2::X) < 1e-4);
    }

    #[test]
    fn mobs_do_not_spawn_next_to_another_player() {
        // Тёмный каменный пол 128×128: ночью на нём появляются зомби.
        let mut world = World::default();
        for z in -64..64 {
            for x in -64..64 {
                world.set_block(IVec3::new(x, 10, z), BlockId::STONE);
            }
        }
        for cz in -4..4 {
            for cx in -4..4 {
                let column = IVec2::new(cx, cz);
                let light =
                    lighting::compute_column_light(&lighting::LightRegion::gather(&world, column));
                world.set_column_light(column, light);
            }
        }
        let mut mobs = Mobs::new(3);
        // Второй игрок — на кольце появления первого.
        let players = [
            (Vec3::new(-20.0, 11.0, 0.5), true),
            (Vec3::new(20.0, 11.0, 0.5), true),
        ];
        let context = MobContext {
            players: &players,
            daylight: 0.0,
            biome: &plains,
            rain: 0.0,
        };
        for _ in 0..400 {
            mobs.try_spawn(&world, players[0].0, context);
        }
        assert!(!mobs.list.is_empty());
        for mob in &mobs.list {
            for (player, _) in players {
                let distance = mob.position.with_y(0.0).distance(player.with_y(0.0));
                assert!(distance >= 23.0, "моб в {distance} блоках от игрока");
            }
        }
    }

    #[test]
    fn killed_pig_drops_meat_falls_over_and_disappears() {
        let world = floor_world();
        let mut mobs = Mobs::new(1);
        mobs.spawn_timer = f32::MAX;
        mobs.list
            .push(Mob::new(MobKind::Pig, Vec3::new(0.5, 11.0, 0.5)));
        let origin = Vec3::new(0.5, 11.5, 4.0);
        let (index, _) = mobs.raycast(origin, Vec3::NEG_Z, 6.0).unwrap();
        assert!(mobs.list[index].hurt(20.0, origin));

        let players = [(origin, true)];
        let context = MobContext {
            players: &players,
            daylight: 1.0,
            biome: &plains,
            rain: 0.0,
        };
        let events = mobs.update(&world, 1.0 / 60.0, context);
        // Добыча сразу, тело ещё лежит: его не бьют и не находят по номеру.
        assert_eq!(events.drops[0].1.item, ItemId::RAW_PORKCHOP);
        let id = mobs.list[0].id;
        assert!(mobs.list[0].is_dying());
        assert!(mobs.index_of(id).is_none());
        assert!(!mobs.list[0].hurt(20.0, origin));
        assert!(mobs.saved().is_empty());

        let mut vanished = Vec::new();
        for _ in 0..(DEATH_TIME * 30.0) as usize {
            let events = mobs.update(&world, 1.0 / 20.0, context);
            assert!(events.drops.is_empty());
            vanished.extend(events.vanished);
        }
        assert!(mobs.list.is_empty());
        assert_eq!(vanished.len(), 1);
    }

    #[test]
    fn biomes_have_their_own_animals_and_ground() {
        assert!(animals_of(Biome::Taiga).contains(&MobKind::Deer));
        assert!(!animals_of(Biome::Taiga).contains(&MobKind::Pig));
        assert!(animals_of(Biome::StonyPeaks).contains(&MobKind::Goat));
        assert!(!animals_of(Biome::Plains).contains(&MobKind::Deer));
        assert!(grazes_on(MobKind::Goat, BlockId::STONE));
        assert!(grazes_on(MobKind::Goat, BlockId::SNOW_LAYER));
        assert!(!grazes_on(MobKind::Sheep, BlockId::STONE));
        assert!(grazes_on(MobKind::Deer, BlockId::PODZOL));
        let mut rng = SplitMix64(3);
        for _ in 0..20 {
            let deer = MobKind::Deer.drops(&mut rng);
            assert_eq!(deer[0].item, ItemId::RAW_VENISON);
            let goat = MobKind::Goat.drops(&mut rng);
            assert_eq!(goat[0].item, ItemId::RAW_MUTTON);
        }
    }

    #[test]
    fn wild_deer_runs_from_a_player_but_a_tame_one_does_not() {
        let world = floor_world();
        let start = Vec3::new(0.5, 11.0, 0.5);
        let player = Vec3::new(-3.5, 11.0, 0.5);
        let run = |persistent: bool| {
            let mut mobs = Mobs::new(1);
            mobs.spawn_timer = f32::MAX;
            let mut deer = Mob::new(MobKind::Deer, start);
            deer.persistent = persistent;
            mobs.list.push(deer);
            let players = [(player, false)];
            let context = MobContext {
                players: &players,
                daylight: 1.0,
                biome: &plains,
                rain: 0.0,
            };
            for _ in 0..(2 * 60) {
                mobs.update(&world, 1.0 / 60.0, context);
            }
            mobs.list[0].position.distance(player)
        };
        assert!(run(false) > 6.0, "дикий олень отбежал: {}", run(false));
        assert!(run(true) < 6.0, "прирученный остался: {}", run(true));
    }

    #[test]
    fn sheep_drop_mutton_and_zombies_rotten_flesh() {
        let mut rng = SplitMix64(5);
        for _ in 0..30 {
            let sheep = MobKind::Sheep.drops(&mut rng);
            assert_eq!(sheep[0], ItemStack::new(ItemId::WOOL, 1));
            assert!(matches!(
                sheep[1],
                ItemStack {
                    item: ItemId::RAW_MUTTON,
                    count: 1..=2,
                    ..
                }
            ));
        }
        let zombies: Vec<_> = (0..30).map(|_| MobKind::Zombie.drops(&mut rng)).collect();
        assert!(
            zombies
                .iter()
                .flatten()
                .all(|stack| matches!(stack.item, ItemId::ROTTEN_FLESH | ItemId::BONE))
        );
        assert!(zombies.iter().flatten().any(|stack| stack.item == ItemId::BONE));
        assert!(zombies.iter().any(Vec::is_empty) && zombies.iter().any(|drop| !drop.is_empty()));
    }

    #[test]
    fn animals_killed_by_fire_drop_cooked_meat_and_by_cactus_raw() {
        for (block, meat) in [
            (BlockId::LAVA, ItemId::COOKED_PORKCHOP),
            (BlockId::CACTUS, ItemId::RAW_PORKCHOP),
        ] {
            let mut world = floor_world();
            world.set_block(IVec3::new(1, 11, 0), block);
            let mut mobs = Mobs::new(1);
            mobs.spawn_timer = f32::MAX;
            let mut pig = Mob::new(MobKind::Pig, Vec3::new(0.5, 11.0, 0.5));
            pig.health = 0.5;
            // Вплотную к блоку: тело касается его боком.
            pig.position.x = 1.0 - MobKind::Pig.size().0 - 0.01;
            mobs.list.push(pig);
            let players = [(Vec3::new(0.5, 11.0, 5.0), true)];
            let mut drops = Vec::new();
            for _ in 0..40 {
                drops.extend(mobs.update(&world, 0.05, day(&players)).drops);
            }
            assert!(mobs.list.is_empty(), "{block:?}");
            assert_eq!(drops[0].1.item, meat);
        }
    }

    /// Таблица видов — по порядку `MobKind`, имена различаются.
    #[test]
    fn mob_table_follows_kind_order() {
        for kind in MobKind::ALL {
            assert_eq!(kind.def().name, format!("{kind:?}").to_lowercase());
            assert_eq!(MobKind::from_name(kind.def().name), Some(kind));
            let def = kind.def();
            assert!(
                def.drops.iter().all(|drop| drop.min <= drop.max),
                "{kind:?}"
            );
        }
        assert!(MobKind::Zombie.def().behavior != Behavior::Animal);
    }

    #[test]
    fn cows_drop_beef_and_sometimes_leather() {
        let mut rng = SplitMix64(7);
        let drops: Vec<_> = (0..30).map(|_| MobKind::Cow.drops(&mut rng)).collect();
        assert!(drops.iter().all(|drop| drop[0].item == ItemId::RAW_BEEF));
        let leather = |drop: &&Vec<ItemStack>| drop.iter().any(|s| s.item == ItemId::LEATHER);
        assert!(drops.iter().any(|drop| leather(&drop)));
        assert!(!drops.iter().all(|drop| leather(&drop)));
    }
}
