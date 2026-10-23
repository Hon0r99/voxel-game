//! Частицы: крошки блоков, дым и искры, брызги, пыль, падающие листья, светлячки. Только для вида — на диск не
//! сохраняются, на игру не влияют. Физика простая: скорость, сопротивление воздуха,
//! тяжесть и столкновение с твёрдыми блоками (как с целыми кубами).

use std::time::{Duration, Instant};

use glam::{IVec3, Vec3};

use crate::world::{
    MAX_CHUNK_Y, MIN_CHUNK_Y, World,
    block::{BlockId, BlockShape, TextureId},
    chunk::{CHUNK_SIZE, ChunkPos},
    noise::SplitMix64,
};

/// Больше частиц не бывает: новые не появляются, пока старые не погаснут.
pub const MAX_PARTICLES: usize = 4000;
/// Источники (факелы, печи, лава) ищутся в стольких чанках от камеры.
const EMITTER_CHUNK_RADIUS: i32 = 2;
/// Костры видны дальше: их дымовой столб — метка стоянки издалека.
const CAMPFIRE_CHUNK_RADIUS: i32 = 6;
/// Как часто перечитываются источники вокруг камеры.
const EMITTER_PERIOD: Duration = Duration::from_millis(500);
/// Пыль видна, только когда небесный свет у камеры ниже этого (пещеры, глубокая тень).
const DUST_MAX_SKY_LIGHT: u8 = 10;
/// Больше стольких открытых блоков лавы искрами не стреляет.
const MAX_LAVA_EMITTERS: usize = 96;
/// Листья и светлячки: сколько случайных клеток вокруг камеры проверяется в секунду и в
/// каком радиусе. Полного обхода чанков нет — выборка дешёвая и не зависит от леса вокруг.
const AMBIENT_SAMPLES_PER_SECOND: f32 = 900.0;
const AMBIENT_RADIUS: f32 = 14.0;
/// Доля найденных листьев с воздухом снизу, с которых срывается лист (в дождь — втрое).
const LEAF_CHANCE: f32 = 0.06;
/// Светлячков одновременно не больше.
const MAX_FIREFLIES: usize = 40;
/// В ночь светлячков их во столько раз больше.
const SWARM_FIREFLIES: f32 = 5.0;

/// Метки-столбы видны над флажками не дальше стольких блоков; огоньков в секунду на столб,
/// их скорость и жизнь (высота столба — скорость × жизнь).
const BEACON_RANGE: f32 = 384.0;
const BEACON_RATE: f32 = 6.0;
const BEACON_SPEED: f32 = 4.0;
const BEACON_LIFE: f32 = 10.0;

/// Следы держатся столько секунд и их одновременно не больше `MAX_PRINTS`.
const PRINT_LIFE: f32 = 45.0;
const MAX_PRINTS: usize = 800;

/// На каком блоке остаются следы: снег (`Some(true)`), песок и ил (`Some(false)`).
pub fn print_ground(block: BlockId) -> Option<bool> {
    match block {
        BlockId::SNOW | BlockId::SNOW_SLAB => Some(true),
        _ if block.snow_layer_eighths().is_some() => Some(true),
        BlockId::SAND | BlockId::RED_SAND | BlockId::SAND_SLAB | BlockId::MUD => Some(false),
        _ => None,
    }
}

/// Вид частицы — от него зависят физика и отрисовка.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParticleKind {
    /// Кусочек текстуры блока: слой и угол квадратика 4×4 текселя (в долях текстуры).
    Crumb { texture: TextureId, uv: [f32; 2] },
    /// Дым факела и печи: поднимается, растёт и тает.
    Smoke,
    /// Огонёк или искра: светится сам.
    Spark,
    /// Капля воды: падает и исчезает при ударе.
    Droplet,
    /// Пылинка: медленно плывёт в воздухе.
    Dust,
    /// Белое облачко (гибель моба).
    Puff,
    /// Лист, сорвавшийся с кроны: кусочек текстуры листвы, кружится и медленно опускается.
    Leaf { texture: TextureId, uv: [f32; 2] },
    /// Светлячок: ночью над травой, мигает и светится сам.
    Firefly,
    /// Розовое сердечко над накормленным животным: медленно всплывает.
    Heart,
    /// Красная капелька удара по мобу: падает и гаснет.
    Hit,
    /// Пузырёк воздуха: всплывает, покачиваясь, и лопается у поверхности воды.
    Bubble,
    /// Огонёк метки-столба над флажком карты: ровно поднимается и светится сам.
    Beacon,
    /// След на снегу (`snow`) или песке и иле: лежит на земле носком в сторону `yaw`.
    Print { yaw: f32, snow: bool },
}

#[derive(Clone, Copy, Debug)]
pub struct Particle {
    pub kind: ParticleKind,
    pub position: Vec3,
    pub velocity: Vec3,
    pub age: f32,
    pub life: f32,
    /// Половина стороны, блоки.
    pub size: f32,
}

impl Particle {
    /// Доля прожитого (0..1).
    pub fn progress(&self) -> f32 {
        (self.age / self.life).min(1.0)
    }

    /// Ускорение тяжести и сопротивление воздуха вида.
    fn physics(&self) -> (f32, f32) {
        match self.kind {
            ParticleKind::Crumb { .. } => (20.0, 0.5),
            ParticleKind::Smoke => (-0.4, 1.2),
            ParticleKind::Spark => (6.0, 0.8),
            ParticleKind::Droplet => (22.0, 0.3),
            ParticleKind::Dust => (0.0, 0.6),
            ParticleKind::Puff => (-0.8, 2.5),
            ParticleKind::Leaf { .. } => (1.6, 2.6),
            ParticleKind::Firefly => (0.0, 1.0),
            ParticleKind::Heart => (-1.0, 3.0),
            ParticleKind::Hit => (16.0, 0.5),
            ParticleKind::Bubble => (-6.0, 3.0),
            ParticleKind::Beacon | ParticleKind::Print { .. } => (0.0, 0.0),
        }
    }
}

/// Блок, который сам испускает частицы.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Emitter {
    Torch,
    Furnace,
    /// Лава с воздухом сверху.
    Lava,
    /// Горящий костёр: столб дыма и искры.
    Campfire,
}

pub struct Particles {
    pub list: Vec<Particle>,
    rng: SplitMix64,
    emitters: Vec<(IVec3, Emitter)>,
    emitters_read: Option<Instant>,
    /// Накопленные доли частиц пыли и брызг дождя между кадрами.
    dust_debt: f32,
    splash_debt: f32,
    bubble_debt: f32,
    /// Доля появляющихся частиц (настройка «Эффекты»), 1 — все.
    pub density: f32,
    /// Накопленные доли проверок клеток для листьев и светлячков.
    ambient_debt: f32,
}

impl Particles {
    pub fn new(seed: u64) -> Self {
        Self {
            list: Vec::new(),
            rng: SplitMix64(seed ^ 0x7061_7274),
            emitters: Vec::new(),
            emitters_read: None,
            dust_debt: 0.0,
            splash_debt: 0.0,
            bubble_debt: 0.0,
            density: 1.0,
            ambient_debt: 0.0,
        }
    }

    fn unit(&mut self) -> f32 {
        (self.rng.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Случайный вектор в кубе [−1, 1]³.
    pub fn spread(&mut self) -> Vec3 {
        Vec3::new(self.unit(), self.unit(), self.unit()) * 2.0 - 1.0
    }

    fn push(&mut self, particle: Particle) {
        // Настройка «Эффекты»: часть частиц не появляется.
        if self.density < 1.0 && self.unit() > self.density {
            return;
        }
        if self.list.len() < MAX_PARTICLES {
            self.list.push(particle);
        }
    }

    /// Случайный кусочек текстуры блока; `None` — блок без текстуры.
    fn crumb(&mut self, block: BlockId) -> Option<ParticleKind> {
        let textures = block.def().textures?;
        // Боковая сторона, у травы — с зелёной каймой.
        let texture = textures[0];
        let uv = [
            (self.unit() * 12.0).floor() / 16.0,
            (self.unit() * 12.0).floor() / 16.0,
        ];
        Some(ParticleKind::Crumb { texture, uv })
    }

    /// Блок разрушен: крошки разлетаются из всего объёма.
    pub fn break_block(&mut self, pos: IVec3, block: BlockId) {
        let center = pos.as_vec3() + Vec3::splat(0.5);
        for _ in 0..24 {
            let Some(kind) = self.crumb(block) else {
                return;
            };
            let offset = self.spread() * 0.4;
            let velocity = offset * 4.0 + Vec3::Y * (1.5 + self.unit() * 2.0);
            let (life, size) = (0.5 + self.unit() * 0.7, 0.05 + self.unit() * 0.04);
            self.push(Particle {
                kind,
                position: center + offset,
                velocity,
                age: 0.0,
                life,
                size,
            });
        }
    }

    /// Блок добывается: редкие крошки с грани под прицелом.
    pub fn mining(&mut self, pos: IVec3, block: BlockId, point: Vec3, normal: Vec3) {
        let Some(kind) = self.crumb(block) else {
            return;
        };
        let tangent = (self.spread() * (Vec3::ONE - normal.abs())) * 0.35;
        let start =
            (point + normal * 0.06 + tangent).clamp(pos.as_vec3() - 0.1, pos.as_vec3() + 1.1);
        let velocity = normal * (1.0 + self.unit()) + Vec3::Y * self.unit() * 1.5;
        let (life, size) = (0.4 + self.unit() * 0.4, 0.04 + self.unit() * 0.03);
        self.push(Particle {
            kind,
            position: start,
            velocity,
            age: 0.0,
            life,
            size,
        });
    }

    /// Приземление после падения: пыль из блока под ногами, больше — с большей высоты.
    pub fn landing(&mut self, feet: Vec3, block: BlockId, fall: f32) {
        let count = ((fall - 1.5) * 4.0).clamp(0.0, 30.0) as usize;
        for _ in 0..count {
            let Some(kind) = self.crumb(block) else {
                return;
            };
            let angle = self.unit() * std::f32::consts::TAU;
            let direction = Vec3::new(angle.cos(), 0.0, angle.sin());
            let position = feet + direction * 0.3 + Vec3::Y * 0.05;
            let velocity =
                direction * (1.5 + self.unit() * 2.0) + Vec3::Y * (1.0 + self.unit() * 1.5);
            let (life, size) = (0.4 + self.unit() * 0.4, 0.04 + self.unit() * 0.03);
            self.push(Particle {
                kind,
                position,
                velocity,
                age: 0.0,
                life,
                size,
            });
        }
    }

    /// Шаг бегущего (или идущего по песку и снегу): `count` крошек блока под ногами
    /// отлетают назад и вверх от скорости `velocity`.
    pub fn step(&mut self, feet: Vec3, block: BlockId, velocity: Vec3, count: usize) {
        let back = -velocity.with_y(0.0).normalize_or_zero();
        for _ in 0..count {
            let Some(kind) = self.crumb(block) else {
                return;
            };
            let offset = self.spread() * Vec3::new(0.25, 0.0, 0.25);
            let velocity = back * (0.8 + self.unit()) + offset * 2.0 + Vec3::Y * (1.2 + self.unit());
            let (life, size) = (0.35 + self.unit() * 0.3, 0.03 + self.unit() * 0.025);
            self.push(Particle {
                kind,
                position: feet + offset + Vec3::Y * 0.05,
                velocity,
                age: 0.0,
                life,
                size,
            });
        }
    }

    /// След ноги на снегу, песке или иле (`block` под ногами, иначе ничего): `feet` —
    /// ступни, `yaw` — куда шёл (как у камеры), `side` — левая (−1) или правая (1) нога,
    /// `size` — половина длины следа.
    pub fn print(&mut self, feet: Vec3, block: BlockId, yaw: f32, side: f32, size: f32) {
        let Some(snow) = print_ground(block) else {
            return;
        };
        let prints = self
            .list
            .iter()
            .filter(|p| matches!(p.kind, ParticleKind::Print { .. }))
            .count();
        if prints >= MAX_PRINTS {
            return;
        }
        let right = Vec3::new(yaw.cos(), 0.0, yaw.sin());
        let life = PRINT_LIFE * (0.9 + 0.2 * self.unit());
        self.push(Particle {
            kind: ParticleKind::Print { yaw, snow },
            position: feet + right * side * size * 0.9 + Vec3::Y * 0.02,
            velocity: Vec3::ZERO,
            age: 0.0,
            life,
            size,
        });
    }

    /// Удар по мобу: красные капельки и маленькое облачко.
    pub fn hit(&mut self, center: Vec3) {
        for _ in 0..8 {
            let offset = self.spread() * 0.25;
            let velocity = offset * 6.0 + Vec3::Y * (1.5 + self.unit() * 1.5);
            let (life, size) = (0.4 + self.unit() * 0.3, 0.025 + self.unit() * 0.02);
            self.push(Particle {
                kind: ParticleKind::Hit,
                position: center + offset,
                velocity,
                age: 0.0,
                life,
                size,
            });
        }
        for _ in 0..3 {
            let offset = self.spread() * 0.2;
            let (life, size) = (0.25 + self.unit() * 0.15, 0.06 + self.unit() * 0.04);
            self.push(Particle {
                kind: ParticleKind::Puff,
                position: center + offset,
                velocity: offset * 2.0,
                age: 0.0,
                life,
                size,
            });
        }
    }

    /// Кирка бьёт по камню: пара искр с грани.
    pub fn pick_sparks(&mut self, point: Vec3, normal: Vec3) {
        for _ in 0..2 {
            let velocity = normal * (1.5 + self.unit() * 1.5) + self.spread() * 1.5 + Vec3::Y;
            let life = 0.15 + self.unit() * 0.15;
            self.push(Particle {
                kind: ParticleKind::Spark,
                position: point + normal * 0.03,
                velocity,
                age: 0.0,
                life,
                size: 0.018,
            });
        }
    }

    /// Всплеск при погружении в воду.
    pub fn splash(&mut self, surface: Vec3) {
        for _ in 0..28 {
            let offset = self.spread() * Vec3::new(0.5, 0.0, 0.5);
            let velocity = offset * 3.0 + Vec3::Y * (2.5 + self.unit() * 3.0);
            let (life, size) = (0.6 + self.unit() * 0.5, 0.035 + self.unit() * 0.02);
            self.push(Particle {
                kind: ParticleKind::Droplet,
                position: surface + offset,
                velocity,
                age: 0.0,
                life,
                size,
            });
        }
    }

    /// Облачко на месте погибшего моба.
    pub fn puff(&mut self, center: Vec3) {
        for _ in 0..14 {
            let offset = self.spread() * Vec3::new(0.4, 0.5, 0.4);
            let velocity = offset * 1.5 + Vec3::Y * 0.4;
            let (life, size) = (0.6 + self.unit() * 0.5, 0.12 + self.unit() * 0.1);
            self.push(Particle {
                kind: ParticleKind::Puff,
                position: center + offset,
                velocity,
                age: 0.0,
                life,
                size,
            });
        }
    }

    /// Сердечки над головой животного, которое ищет пару или родилось.
    pub fn hearts(&mut self, center: Vec3, count: usize) {
        for _ in 0..count {
            let offset = self.spread() * Vec3::new(0.4, 0.2, 0.4);
            let life = 1.0 + self.unit() * 0.5;
            self.push(Particle {
                kind: ParticleKind::Heart,
                position: center + offset,
                velocity: Vec3::Y * 0.3,
                age: 0.0,
                life,
                size: 0.08,
            });
        }
    }

    /// Брызги капель дождя: `rate` — сколько в секунду, `point` даёт случайную точку
    /// земли под открытым небом рядом с игроком.
    pub fn rain_splashes(
        &mut self,
        dt: f32,
        rate: f32,
        mut point: impl FnMut(f32, f32) -> Option<Vec3>,
    ) {
        self.splash_debt += rate * dt;
        while self.splash_debt >= 1.0 {
            self.splash_debt -= 1.0;
            let (u, v) = (self.unit(), self.unit());
            let Some(ground) = point(u, v) else {
                continue;
            };
            for _ in 0..2 {
                let offset = self.spread() * Vec3::new(0.3, 0.0, 0.3);
                let velocity = offset * 2.0 + Vec3::Y * (1.2 + self.unit() * 1.2);
                let life = 0.3 + self.unit() * 0.2;
                self.push(Particle {
                    kind: ParticleKind::Droplet,
                    position: ground + offset + Vec3::Y * 0.02,
                    velocity,
                    age: 0.0,
                    life,
                    size: 0.025,
                });
            }
        }
    }

    /// Игрок под водой выдыхает пузырьки у лица — `rate` в секунду.
    pub fn bubbles(&mut self, mouth: Vec3, rate: f32, dt: f32) {
        self.bubble_debt += rate * dt;
        while self.bubble_debt >= 1.0 {
            self.bubble_debt -= 1.0;
            let offset = self.spread() * 0.08;
            let velocity = Vec3::Y * (0.5 + self.unit() * 0.5) + self.spread() * 0.2;
            let (life, size) = (3.0 + self.unit() * 2.0, 0.02 + self.unit() * 0.025);
            self.push(Particle {
                kind: ParticleKind::Bubble,
                position: mouth + offset,
                velocity,
                age: 0.0,
                life,
                size,
            });
        }
    }

    /// Метки-столбы: над поверхностью столбцов `flags` (флажки карты) поднимаются огоньки
    /// столбом в 40 блоков — флажок видно в мире издалека. Вдали огоньки крупнее, чтобы не
    /// пропадать меньше пикселя. Столбец без света (не загружен) пропускается.
    pub fn emit_beacons(&mut self, world: &World, camera: Vec3, flags: &[glam::IVec2], dt: f32) {
        for flag in flags {
            let center = glam::Vec2::new(flag.x as f32 + 0.5, flag.y as f32 + 0.5);
            let distance = center.distance(glam::Vec2::new(camera.x, camera.z));
            if distance > BEACON_RANGE {
                continue;
            }
            let Some(ground) = world.precipitation_height(flag.x, flag.y) else {
                continue;
            };
            let mut debt = BEACON_RATE * dt;
            while debt > 0.0 {
                if self.unit() < debt {
                    let offset = self.spread() * Vec3::new(0.12, 0.0, 0.12);
                    let life = BEACON_LIFE * (0.8 + 0.2 * self.unit());
                    self.push(Particle {
                        kind: ParticleKind::Beacon,
                        position: Vec3::new(center.x, ground as f32 + 0.2, center.y) + offset,
                        velocity: Vec3::Y * BEACON_SPEED,
                        age: 0.0,
                        life,
                        size: 0.08 * (distance / 48.0).max(1.0),
                    });
                }
                debt -= 1.0;
            }
        }
    }

    /// Частицы на кадр: источники вокруг камеры, пыль, физика и угасание.
    pub fn update(&mut self, world: &World, camera: Vec3, dt: f32) {
        self.read_emitters(world, camera);
        self.emit(dt);
        self.emit_dust(world, camera, dt);

        for particle in &mut self.list {
            particle.age += dt;
            let (gravity, drag) = particle.physics();
            particle.velocity.y -= gravity * dt;
            particle.velocity *= (-drag * dt).exp();
            match particle.kind {
                ParticleKind::Dust | ParticleKind::Firefly => continue_dust(particle, dt),
                ParticleKind::Leaf { .. } => continue_leaf(particle, dt),
                // Пузырёк покачивается и лопается, выйдя из воды.
                ParticleKind::Bubble => {
                    let wobble = (particle.age * 9.0 + particle.position.y * 3.0).sin();
                    particle.velocity.x += wobble * 2.0 * dt;
                    if !world.liquid_at(particle.position).is_some_and(BlockId::is_water) {
                        particle.age = particle.life;
                    }
                }
                _ => {}
            }
            let next = particle.position + particle.velocity * dt;
            let solid = |p: Vec3| world.block(p.floor().as_ivec3()).is_solid();
            if !solid(next) {
                particle.position = next;
                continue;
            }
            match particle.kind {
                // Капли разбиваются, дым и пыль гаснут в стене.
                ParticleKind::Droplet
                | ParticleKind::Dust
                | ParticleKind::Smoke
                | ParticleKind::Puff
                | ParticleKind::Firefly
                | ParticleKind::Heart
                | ParticleKind::Hit
                | ParticleKind::Bubble
                | ParticleKind::Beacon
                | ParticleKind::Print { .. } => {
                    particle.age = particle.life;
                }
                // Лист ложится на землю и тает за пару секунд.
                ParticleKind::Leaf { .. } => {
                    particle.velocity = Vec3::ZERO;
                    particle.age = particle.age.max(particle.life - 2.0);
                }
                // Крошки и искры: по каждой оси отдельно — скользят по полу и стенам.
                ParticleKind::Crumb { .. } | ParticleKind::Spark => {
                    let mut position = particle.position;
                    for axis in 0..3 {
                        let mut moved = position;
                        moved[axis] = next[axis];
                        if solid(moved) {
                            particle.velocity[axis] = 0.0;
                            if axis == 1 {
                                particle.velocity.x *= 0.6;
                                particle.velocity.z *= 0.6;
                            }
                        } else {
                            position = moved;
                        }
                    }
                    particle.position = position;
                }
            }
        }
        self.list.retain(|particle| particle.age < particle.life);
    }

    /// Факелы, горящие печи и открытая лава в чанках вокруг камеры. Чанки без них в палитре
    /// пропускаются целиком.
    fn read_emitters(&mut self, world: &World, camera: Vec3) {
        if self
            .emitters_read
            .is_some_and(|read| read.elapsed() < EMITTER_PERIOD)
        {
            return;
        }
        self.emitters_read = Some(Instant::now());
        self.emitters.clear();
        let (center, _) = ChunkPos::split(camera.floor().as_ivec3());
        let r = EMITTER_CHUNK_RADIUS;
        let mut lava = Vec::new();
        for dy in -r..=r {
            let cy = center.0.y + dy;
            if !(MIN_CHUNK_Y..MAX_CHUNK_Y).contains(&cy) {
                continue;
            }
            for dz in -r..=r {
                for dx in -r..=r {
                    let pos = ChunkPos(IVec3::new(center.0.x + dx, cy, center.0.z + dz));
                    let Some(chunk) = world.chunk(pos) else {
                        continue;
                    };
                    let palette = chunk.palette();
                    let wanted = [
                        BlockId::TORCH,
                        BlockId::FURNACE_LIT,
                        BlockId::LAVA,
                        BlockId::CAMPFIRE,
                    ];
                    if !palette.iter().any(|block| wanted.contains(block)) {
                        continue;
                    }
                    let origin = pos.0 * CHUNK_SIZE as i32;
                    for y in 0..CHUNK_SIZE {
                        for z in 0..CHUNK_SIZE {
                            for x in 0..CHUNK_SIZE {
                                let block = chunk.get(x, y, z);
                                let world_pos = origin + IVec3::new(x as i32, y as i32, z as i32);
                                match block {
                                    BlockId::TORCH => {
                                        self.emitters.push((world_pos, Emitter::Torch))
                                    }
                                    BlockId::FURNACE_LIT => {
                                        self.emitters.push((world_pos, Emitter::Furnace))
                                    }
                                    BlockId::CAMPFIRE => {
                                        self.emitters.push((world_pos, Emitter::Campfire))
                                    }
                                    BlockId::LAVA
                                        if world.block(world_pos + IVec3::Y) == BlockId::AIR =>
                                    {
                                        lava.push(world_pos)
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
        }
        // Дальние костры — только ради дымового столба.
        let far = CAMPFIRE_CHUNK_RADIUS;
        for dy in -r..=r {
            let cy = center.0.y + dy;
            if !(MIN_CHUNK_Y..MAX_CHUNK_Y).contains(&cy) {
                continue;
            }
            for dz in -far..=far {
                for dx in -far..=far {
                    if dx.abs() <= r && dz.abs() <= r {
                        continue;
                    }
                    let pos = ChunkPos(IVec3::new(center.0.x + dx, cy, center.0.z + dz));
                    let Some(chunk) = world.chunk(pos) else {
                        continue;
                    };
                    if !chunk.palette().contains(&BlockId::CAMPFIRE) {
                        continue;
                    }
                    let origin = pos.0 * CHUNK_SIZE as i32;
                    for y in 0..CHUNK_SIZE {
                        for z in 0..CHUNK_SIZE {
                            for x in 0..CHUNK_SIZE {
                                if chunk.get(x, y, z) == BlockId::CAMPFIRE {
                                    let cell = origin + IVec3::new(x as i32, y as i32, z as i32);
                                    self.emitters.push((cell, Emitter::Campfire));
                                }
                            }
                        }
                    }
                }
            }
        }
        // Ближняя лава важнее: дальние искры всё равно почти не видны.
        let camera_block = camera.floor().as_ivec3();
        lava.sort_by_key(|pos| (*pos - camera_block).length_squared());
        lava.truncate(MAX_LAVA_EMITTERS);
        self.emitters
            .extend(lava.into_iter().map(|pos| (pos, Emitter::Lava)));
    }

    fn emit(&mut self, dt: f32) {
        for index in 0..self.emitters.len() {
            let (pos, emitter) = self.emitters[index];
            let base = pos.as_vec3();
            match emitter {
                Emitter::Torch => {
                    let flame = base + Vec3::new(0.5, 0.72, 0.5);
                    if self.unit() < dt * 1.6 {
                        let velocity = Vec3::new(0.0, 0.5, 0.0) + self.spread() * 0.05;
                        let life = 1.6 + self.unit();
                        self.push(Particle {
                            kind: ParticleKind::Smoke,
                            position: flame + Vec3::Y * 0.08,
                            velocity,
                            age: 0.0,
                            life,
                            size: 0.05,
                        });
                    }
                    if self.unit() < dt * 0.8 {
                        let velocity = Vec3::Y * 0.6 + self.spread() * 0.15;
                        self.push(Particle {
                            kind: ParticleKind::Spark,
                            position: flame,
                            velocity,
                            age: 0.0,
                            life: 0.5,
                            size: 0.03,
                        });
                    }
                }
                Emitter::Campfire => {
                    let center = base + Vec3::new(0.5, 0.6, 0.5);
                    if self.unit() < dt * 4.0 {
                        let offset = self.spread() * Vec3::new(0.15, 0.0, 0.15);
                        let velocity = Vec3::Y * (0.9 + self.unit() * 0.4) + self.spread() * 0.06;
                        let life = 3.0 + self.unit() * 1.5;
                        let size = 0.08 + self.unit() * 0.04;
                        self.push(Particle {
                            kind: ParticleKind::Smoke,
                            position: center + Vec3::Y * 0.4 + offset,
                            velocity,
                            age: 0.0,
                            life,
                            size,
                        });
                    }
                    // Дымовой столб: крупные медленные клубы высоко над стоянкой.
                    if self.unit() < dt * 0.8 {
                        let offset = self.spread() * Vec3::new(0.2, 0.0, 0.2);
                        let velocity = Vec3::Y * (1.4 + self.unit() * 0.4) + self.spread() * 0.1;
                        let life = 8.0 + self.unit() * 2.0;
                        let size = 0.3 + self.unit() * 0.1;
                        self.push(Particle {
                            kind: ParticleKind::Smoke,
                            position: center + Vec3::Y * 1.2 + offset,
                            velocity,
                            age: 0.0,
                            life,
                            size,
                        });
                    }
                    if self.unit() < dt * 2.5 {
                        let velocity = Vec3::Y * (1.0 + self.unit()) + self.spread() * 0.4;
                        let life = 0.6 + self.unit() * 0.6;
                        self.push(Particle {
                            kind: ParticleKind::Spark,
                            position: center,
                            velocity,
                            age: 0.0,
                            life,
                            size: 0.025,
                        });
                    }
                }
                Emitter::Furnace => {
                    if self.unit() < dt * 2.0 {
                        let offset = self.spread() * Vec3::new(0.3, 0.0, 0.3);
                        let velocity = Vec3::Y * 0.7 + self.spread() * 0.05;
                        let life = 2.0 + self.unit();
                        self.push(Particle {
                            kind: ParticleKind::Smoke,
                            position: base + Vec3::new(0.5, 1.05, 0.5) + offset,
                            velocity,
                            age: 0.0,
                            life,
                            size: 0.08,
                        });
                    }
                }
                Emitter::Lava => {
                    if self.unit() < dt * 0.12 {
                        let position = base + Vec3::new(self.unit(), 1.0, self.unit());
                        let velocity = self.spread() * Vec3::new(1.0, 0.0, 1.0)
                            + Vec3::Y * (3.0 + self.unit() * 2.0);
                        let life = 0.9 + self.unit() * 0.6;
                        self.push(Particle {
                            kind: ParticleKind::Spark,
                            position,
                            velocity,
                            age: 0.0,
                            life,
                            size: 0.04,
                        });
                    }
                }
            }
        }
    }

    /// Листья с крон и светлячки над травой. `night` — 0 днём, 1 глубокой ночью; `rain` —
    /// сила дождя у игрока (листья срываются чаще, светлячков нет); `swarm` — ночь светлячков
    /// (0..1): их до `SWARM_FIREFLIES` раз больше и появляются охотнее. Клетки вокруг камеры
    /// выбираются случайно (`AMBIENT_SAMPLES_PER_SECOND`), источник — то, что нашлось.
    pub fn emit_ambient(
        &mut self,
        world: &World,
        camera: Vec3,
        dt: f32,
        night: f32,
        rain: f32,
        swarm: f32,
    ) {
        self.ambient_debt += dt * AMBIENT_SAMPLES_PER_SECOND;
        let fireflies_wanted = night > 0.6 && rain < 0.2;
        let max_fireflies =
            (MAX_FIREFLIES as f32 * (1.0 + (SWARM_FIREFLIES - 1.0) * swarm)) as usize;
        let firefly_chance = 0.25 + 0.75 * swarm;
        let mut fireflies = if fireflies_wanted {
            self.list
                .iter()
                .filter(|p| p.kind == ParticleKind::Firefly)
                .count()
        } else {
            max_fireflies
        };
        while self.ambient_debt >= 1.0 {
            self.ambient_debt -= 1.0;
            let offset = self.spread() * AMBIENT_RADIUS;
            let cell = (camera + Vec3::new(offset.x, offset.y * 0.5, offset.z))
                .floor()
                .as_ivec3();
            let block = world.block(cell);
            let def = block.def();
            if def.waves && def.shape == BlockShape::Cube {
                if world.block(cell - IVec3::Y) != BlockId::AIR
                    || self.unit() > LEAF_CHANCE * (1.0 + 2.0 * rain)
                {
                    continue;
                }
                let Some(textures) = def.textures else {
                    continue;
                };
                let uv = [
                    (self.unit() * 12.0).floor() / 16.0,
                    (self.unit() * 12.0).floor() / 16.0,
                ];
                let position = cell.as_vec3() + Vec3::new(self.unit(), -0.05, self.unit());
                let life = 7.0 + self.unit() * 4.0;
                let velocity = Vec3::new(self.unit() - 0.5, 0.0, self.unit() - 0.5) * 0.6;
                self.push(Particle {
                    kind: ParticleKind::Leaf {
                        texture: textures[0],
                        uv,
                    },
                    position,
                    velocity,
                    age: 0.0,
                    life,
                    size: 0.06,
                });
            } else if fireflies < max_fireflies
                && block == BlockId::GRASS
                && world.block(cell + IVec3::Y).def().shape != BlockShape::Cube
                && crate::world::lighting::sky_of(world.light_at(cell + IVec3::Y)) >= 13
                && self.unit() < firefly_chance
            {
                fireflies += 1;
                let position =
                    cell.as_vec3() + Vec3::new(self.unit(), 1.4 + self.unit() * 1.8, self.unit());
                let life = 6.0 + self.unit() * 6.0;
                let velocity = self.spread() * 0.3;
                self.push(Particle {
                    kind: ParticleKind::Firefly,
                    position,
                    velocity,
                    age: 0.0,
                    life,
                    size: 0.035,
                });
            }
        }
    }

    /// Пылинки в воздухе вокруг камеры — только в пещерах и под толщей: на открытом месте
    /// они выглядели бы как снег.
    fn emit_dust(&mut self, world: &World, camera: Vec3, dt: f32) {
        let sky = crate::world::lighting::sky_of(world.light_at(camera.floor().as_ivec3()));
        if sky >= DUST_MAX_SKY_LIGHT {
            return;
        }
        self.dust_debt += dt * 8.0;
        while self.dust_debt >= 1.0 {
            self.dust_debt -= 1.0;
            let position = camera + self.spread() * 5.0;
            if world.block(position.floor().as_ivec3()) != BlockId::AIR {
                continue;
            }
            let velocity = self.spread() * 0.08;
            let life = 4.0 + self.unit() * 3.0;
            let size = 0.012 + self.unit() * 0.01;
            self.push(Particle {
                kind: ParticleKind::Dust,
                position,
                velocity,
                age: 0.0,
                life,
                size,
            });
        }
    }
}

/// Лист кружится: покачивание из стороны в сторону, сильнее при падении.
fn continue_leaf(particle: &mut Particle, dt: f32) {
    let phase = particle.age * 2.3 + particle.position.z * 1.7;
    particle.velocity += Vec3::new(phase.cos(), 0.0, (phase * 0.7).sin()) * 2.2 * dt;
}

/// Пылинка блуждает: медленное случайное покачивание по фазе её возраста.
fn continue_dust(particle: &mut Particle, dt: f32) {
    let phase = particle.age * 0.7 + particle.position.x * 3.1;
    particle.velocity +=
        Vec3::new(phase.sin(), (phase * 1.3).cos() * 0.5, (phase * 0.8).cos()) * 0.02 * dt;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floor_world() -> World {
        let mut world = World::default();
        for z in -4..=4 {
            for x in -4..=4 {
                world.set_block(IVec3::new(x, 60, z), BlockId::STONE);
            }
        }
        world
    }

    #[test]
    fn footprints_stay_on_snow_and_sand_then_melt_away() {
        let world = floor_world();
        let mut particles = Particles::new(4);
        let feet = Vec3::new(0.5, 61.0, 0.5);
        particles.print(feet, BlockId::STONE, 0.0, 1.0, 0.13);
        particles.print(feet, BlockId::GRASS, 0.0, 1.0, 0.13);
        assert!(particles.list.is_empty(), "на камне и траве следов нет");
        particles.print(feet, BlockId::SNOW_LAYER, 0.0, -1.0, 0.13);
        particles.print(feet, BlockId::SAND, 0.0, 1.0, 0.13);
        assert_eq!(particles.list.len(), 2);
        // Левая и правая нога — по разные стороны от линии шага (yaw 0 — на −Z, право — +X).
        assert!(particles.list[0].position.x < feet.x && particles.list[1].position.x > feet.x);
        let camera = Vec3::new(0.5, 70.0, 0.5);
        for _ in 0..30 * 10 {
            particles.update(&world, camera, 0.1);
        }
        assert_eq!(particles.list.len(), 2, "следы лежат полминуты");
        assert!(particles.list.iter().all(|p| (p.position.y - 61.02).abs() < 1e-4));
        for _ in 0..30 * 10 {
            particles.update(&world, camera, 0.1);
        }
        assert!(particles.list.is_empty(), "и тают");
    }

    #[test]
    fn flags_rise_as_beacon_columns_above_the_ground() {
        use crate::world::lighting;
        let mut world = floor_world();
        let column = glam::IVec2::ZERO;
        let light = lighting::compute_column_light(&lighting::LightRegion::gather(&world, column));
        world.set_column_light(column, light);
        let mut particles = Particles::new(2);
        let camera = Vec3::new(0.5, 70.0, 0.5);
        let flags = [glam::IVec2::new(1, 1), glam::IVec2::new(2000, 0)];
        for _ in 0..120 {
            particles.emit_beacons(&world, camera, &flags, 1.0 / 60.0);
            particles.update(&world, camera, 1.0 / 60.0);
        }
        let beacons: Vec<_> = particles
            .list
            .iter()
            .filter(|p| p.kind == ParticleKind::Beacon)
            .collect();
        assert!(beacons.len() > 4, "{}", beacons.len());
        // Только над ближним флажком, выше земли и поднимаются.
        assert!(beacons.iter().all(|p| (p.position.x - 1.5).abs() < 0.2 && p.position.y > 61.0));
        assert!(beacons.iter().any(|p| p.position.y > 66.0));
    }

    #[test]
    fn crumbs_fall_onto_the_floor_and_fade() {
        let world = floor_world();
        let mut particles = Particles::new(1);
        particles.break_block(IVec3::new(0, 61, 0), BlockId::DIRT);
        assert!(!particles.list.is_empty());
        let camera = Vec3::new(0.5, 70.0, 0.5);
        for _ in 0..30 {
            particles.update(&world, camera, 1.0 / 60.0);
        }
        let crumbs = particles
            .list
            .iter()
            .filter(|p| matches!(p.kind, ParticleKind::Crumb { .. }));
        for crumb in crumbs {
            assert!(
                crumb.position.y >= 61.0 - 1e-3,
                "крошка провалилась: {crumb:?}"
            );
        }
        for _ in 0..120 {
            particles.update(&world, camera, 1.0 / 60.0);
        }
        assert!(
            particles
                .list
                .iter()
                .all(|p| !matches!(p.kind, ParticleKind::Crumb { .. })),
            "крошки должны погаснуть"
        );
    }

    #[test]
    fn leaves_fall_from_canopy_and_fireflies_glow_only_at_night() {
        let mut world = World::default();
        for z in -12..=12 {
            for x in -12..=12 {
                world.set_block(IVec3::new(x, 60, z), BlockId::GRASS);
                world.set_block(IVec3::new(x, 66, z), BlockId::OAK_LEAVES);
            }
        }
        let camera = Vec3::new(0.5, 62.0, 0.5);
        let count = |particles: &Particles, kind: fn(&ParticleKind) -> bool| {
            particles.list.iter().filter(|p| kind(&p.kind)).count()
        };
        let is_leaf = |kind: &ParticleKind| matches!(kind, ParticleKind::Leaf { .. });
        let is_firefly = |kind: &ParticleKind| *kind == ParticleKind::Firefly;

        let mut day = Particles::new(3);
        for _ in 0..300 {
            day.emit_ambient(&world, camera, 1.0 / 60.0, 0.0, 0.0, 0.0);
            day.update(&world, camera, 1.0 / 60.0);
        }
        assert!(count(&day, is_leaf) > 0, "с кроны должны падать листья");
        assert_eq!(count(&day, is_firefly), 0, "днём светлячков нет");
        for leaf in day.list.iter().filter(|p| is_leaf(&p.kind)) {
            assert!(
                leaf.position.y < 66.0 && leaf.position.y >= 61.0 - 1e-3,
                "{leaf:?}"
            );
        }

        // Ночью под кроной небесного света мало (в пустом мире без расчёта света он 0),
        // поэтому проверяем только предел числа светлячков.
        let mut night = Particles::new(4);
        for _ in 0..600 {
            night.emit_ambient(&world, camera, 1.0 / 60.0, 1.0, 0.0, 0.0);
            night.update(&world, camera, 1.0 / 60.0);
        }
        assert!(count(&night, is_firefly) <= MAX_FIREFLIES);
    }

    /// Шаг бегущего бросает крошки назад; удар по мобу — красные капли падают и гаснут.
    #[test]
    fn steps_kick_crumbs_back_and_hits_drip_away() {
        let world = floor_world();
        let mut particles = Particles::new(3);
        let feet = Vec3::new(0.5, 62.0, 0.5);
        particles.step(feet, BlockId::DIRT, Vec3::new(0.0, 0.0, -5.0), 4);
        assert_eq!(particles.list.len(), 4);
        assert!(particles.list.iter().all(|p| p.velocity.z > 0.0));

        particles.list.clear();
        particles.hit(Vec3::new(0.5, 63.0, 0.5));
        assert!(particles.list.iter().any(|p| p.kind == ParticleKind::Hit));
        let camera = Vec3::new(0.5, 70.0, 0.5);
        for _ in 0..90 {
            particles.update(&world, camera, 1.0 / 60.0);
        }
        assert!(!particles.list.iter().any(|p| p.kind == ParticleKind::Hit));
    }

    /// Пузырьки всплывают и лопаются у поверхности воды.
    #[test]
    fn bubbles_rise_and_pop_at_the_surface() {
        let mut world = floor_world();
        for y in 61..64 {
            world.set_block(IVec3::new(0, y, 0), BlockId::WATER);
        }
        let mut particles = Particles::new(4);
        particles.bubbles(Vec3::new(0.5, 61.2, 0.5), 10.0, 1.0);
        assert!(!particles.list.is_empty());
        let camera = Vec3::new(0.5, 70.0, 0.5);
        for _ in 0..240 {
            particles.update(&world, camera, 1.0 / 60.0);
            assert!(
                particles
                    .list
                    .iter()
                    .filter(|p| p.kind == ParticleKind::Bubble)
                    .all(|p| p.position.y < 64.5)
            );
        }
        assert!(!particles.list.iter().any(|p| p.kind == ParticleKind::Bubble));
    }

    #[test]
    fn torches_smoke_and_count_is_capped() {
        let mut world = floor_world();
        world.set_block(IVec3::new(1, 61, 1), BlockId::TORCH);
        let mut particles = Particles::new(2);
        let camera = Vec3::new(0.5, 62.0, 0.5);
        for _ in 0..240 {
            particles.update(&world, camera, 1.0 / 60.0);
        }
        assert!(
            particles.list.iter().any(|p| p.kind == ParticleKind::Smoke),
            "факел должен дымить"
        );
        for _ in 0..400 {
            particles.break_block(IVec3::new(0, 61, 0), BlockId::STONE);
        }
        assert_eq!(particles.list.len(), MAX_PARTICLES);
    }
}
