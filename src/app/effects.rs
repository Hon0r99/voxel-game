//! Эффекты мира у клиента: руки и предметы, модели, частицы, звуки шагов и окружения.

use super::*;

/// Громкость ветра, пока игрок скользит на планере.
const GLIDE_WIND: f32 = 0.8;

/// Косметика кадра: затемнения и вспышки, шаги и всплески, анимации других игроков и мобов.
pub(super) struct Effects {
    /// Случайность косметики: сердечки, крошки.
    pub(super) rng: SplitMix64,
    /// Затемнение экрана после сна, гаснет со временем.
    pub(super) wake_fade: f32,
    /// Непрозрачность красной вспышки после урона, гаснет со временем.
    pub(super) damage_flash: f32,
    /// Пройденное по земле расстояние с последнего шага — для звука шагов.
    pub(super) stride: f32,
    /// Камера была под водой в прошлом кадре — для всплеска при погружении.
    pub(super) was_underwater: bool,
    /// Анимация других игроков (замах, добыча, поза в воздухе и в воде) — по `id`.
    pub(super) player_animators: HashMap<PlayerId, PlayerAnimator>,
    /// Фаза шага других игроков с прошлого кадра — крошки из-под ног бегущих.
    pub(super) remote_steps: HashMap<PlayerId, f32>,
    /// Вспышка удара мобов с прошлого кадра — новый удар даёт частицы.
    pub(super) mob_hurt: HashMap<EntityId, f32>,
    /// Анимация мобов (пружины, время на месте) — по `id`, пока моб в снимках.
    pub(super) mob_animators: HashMap<EntityId, MobAnimator>,
}

/// Биом под камерой: дымка, звуковой фон, северное сияние — плавно догоняют цель.
pub(super) struct Surroundings {
    /// Дымка биома: текущая (плавно догоняет цель), цель и когда брался биом.
    pub(super) haze: ([f32; 3], f32),
    pub(super) haze_target: ([f32; 3], f32),
    /// Звуковой фон биома под камерой; берётся вместе с дымкой.
    pub(super) soundscape: Soundscape,
    pub(super) haze_sampled: Instant,
    /// Северное сияние: плавно к `Biome::aurora` биома под камерой, как дымка.
    pub(super) aurora: f32,
    pub(super) aurora_target: f32,
    /// Сколько светлячков в ночь светлячков: `Biome::fireflies` биома под камерой.
    pub(super) fireflies: f32,
}

impl State {
    /// Приземление: пыль и звук — сразу; урон считает сервер по высоте из `Move`.
    pub(super) fn land(&mut self) {
        let Some(fall) = self.player.take_fall_distance() else {
            return;
        };
        let feet = self.player.position;
        let below = self.world.block((feet - Vec3::Y * 0.1).floor().as_ivec3());
        self.particles.landing(feet, below, fall);
        self.hand.land(fall);
        if fall > LANDING_SOUND_HEIGHT
            && let Some(material) = below.def().material
        {
            self.audio.play(Sound::Land(material));
        }
        self.net.pending_fall = Some(
            self.net
                .pending_fall
                .map_or(fall, |pending| pending.max(fall)),
        );
    }

    /// Рука от первого лица и замахи других игроков (по счётчикам из снимков).
    pub(super) fn update_hands(&mut self, dt: f32) {
        let held = self
            .gameplay
            .inventory
            .selected_stack()
            .map(|stack| stack.item);
        let speed = if self.player.on_ground && !self.player.flying {
            self.player.velocity.with_y(0.0).length()
        } else {
            0.0
        };
        self.hand.update(dt, held, speed, self.mining.is_some());
        self.hand
            .follow_view(self.camera.yaw, self.camera.pitch, dt);

        let players = &self.entities.players;
        self.effects
            .player_animators
            .retain(|id, _| players.iter().any(|player| player.id == *id));
        let time = (self.clock.seconds % 3600.0) as f32;
        for player in players {
            let around = Around {
                time,
                player: None,
                distance: player.position.distance(self.camera.position),
                in_water: self
                    .world
                    .liquid_at(player.position + Vec3::Y * 0.9)
                    .is_some_and(BlockId::is_water),
            };
            self.effects
                .player_animators
                .entry(player.id)
                .or_insert_with(|| PlayerAnimator::new(player))
                .update(player, &around, dt);
        }
    }

    /// Поза другого игрока.
    fn player_shape(&self, player: &crate::net::protocol::PlayerView) -> Shape {
        self.effects
            .player_animators
            .get(&player.id)
            .map_or_else(|| PlayerAnimator::new(player).shape(), PlayerAnimator::shape)
    }

    /// Предметы в руках других игроков.
    pub(super) fn held_items(&self) -> Vec<ItemDraw> {
        self.entities
            .players
            .iter()
            .filter(|player| !player.sleeping)
            .filter_map(|player| {
                let brightness = self.brightness_at(player.position + Vec3::Y * 1.0);
                player_item(player, self.player_shape(player), brightness)
            })
            .collect()
    }

    /// Своя рука: не во сне и не после смерти. Факел в руке светит на неё сам.
    pub(super) fn hand_items(&self) -> Vec<ItemDraw> {
        if self.sleep.is_some() || self.screen == Screen::Dead || self.debug.interface_hidden {
            return Vec::new();
        }
        let eye = self.camera.position;
        let held = 0.8f32.powi(15 - i32::from(self.held_light()));
        let brightness =
            self.brightness_at(eye)
                .max(if self.held_light() > 0 { held } else { 0.0 });
        self.hand.draws(eye, self.camera.forward(), brightness)
    }

    /// Модели мобов и других игроков.
    pub(super) fn models(&self) -> Vec<ModelBox> {
        let mut boxes = Vec::new();
        for mob in &self.entities.mobs {
            let brightness = self.brightness_at(mob.position + Vec3::Y * 0.5);
            let shape = self
                .effects
                .mob_animators
                .get(&mob.id)
                .map_or_else(|| MobAnimator::new(mob).shape(), MobAnimator::shape);
            mob_boxes(mob, shape, brightness, &mut boxes);
        }
        for player in &self.entities.players {
            let brightness = self.brightness_at(player.position + Vec3::Y * 1.5);
            player_boxes(player, self.player_shape(player), brightness, &mut boxes);
        }
        boxes
    }

    /// Частицы: физика, источники вокруг камеры, брызги дождя.
    pub(super) fn update_particles(&mut self, dt: f32) {
        let camera = self.player.eye_position();
        let rate = self.weather_view.splash_rate();
        let view = &self.weather_view;
        self.particles
            .rain_splashes(dt, rate, |u, v| view.splash_point(camera, u, v));
        let night = ((1.0 - self.daylight()) / 0.8).clamp(0.0, 1.0);
        let rain = self.weather_view.rain();
        let swarm = self
            .weather
            .phenomena
            .strength(Phenomenon::Fireflies, self.clock.seconds)
            * self.surroundings.fireflies;
        self.particles
            .emit_ambient(&self.world, camera, dt, night, rain, swarm);
        for impact in self.weather_view.take_impacts() {
            for _ in 0..8 {
                let offset = self.particles.spread() * Vec3::new(3.0, 1.5, 3.0);
                self.particles.puff(impact + Vec3::Y + offset);
            }
        }
        let flags: Vec<glam::IVec2> = self
            .map
            .marks
            .iter()
            .filter(|mark| mark.kind == MarkKind::Flag)
            .map(|mark| glam::IVec2::new(mark.pos.x, mark.pos.z))
            .collect();
        self.particles.emit_beacons(&self.world, camera, &flags, dt);
        self.particles.update(&self.world, camera, dt);
    }

    /// Частицы для отрисовки с освещением в их точке.
    pub(super) fn particle_instances(&self) -> Vec<ParticleInstance> {
        self.particles
            .list
            .iter()
            .map(|particle| ParticleInstance::of(particle, self.brightness_at(particle.position)))
            .collect()
    }

    /// Выпавшие предметы с освещением в их точке: объёмные модели вращаются и покачиваются,
    /// у стопки — 2–3 копии; падающие сыпучие блоки — в натуральную величину.
    pub(super) fn dropped_items(&self) -> Vec<ItemDraw> {
        let mut draws = Vec::new();
        for item in &self.entities.items {
            let brightness = self.brightness_at(item.position);
            draws.extend(hand::dropped_item(item, brightness));
        }
        for falling in &self.entities.falling {
            let brightness = self.brightness_at(falling.position + Vec3::Y * 0.5);
            draws.extend(hand::falling_block(falling, brightness));
        }
        draws
    }

    /// Фон по месту: пещера (темно и толща над головой), вода, а под открытым небом — по
    /// биому и времени суток; дождь глушит птиц и сверчков и усиливает ветер.
    pub(super) fn update_ambience(&mut self, underwater: bool) {
        let camera = self.camera.position.floor().as_ivec3();
        let sky_light = f32::from(lighting::sky_of(self.world.light_at(camera)));
        let roof = self.weather_view.roof;
        let depth = ((roof - CAVE_ROOF_MIN) as f32 / CAVE_ROOF_FADE).clamp(0.0, 1.0);
        let darkness = (1.0 - sky_light / CAVE_SKY_LIGHT).clamp(0.0, 1.0);
        let cave = depth * darkness;
        let outdoors = if underwater {
            0.0
        } else {
            sky_light / f32::from(lighting::MAX_LIGHT) * (1.0 - cave)
        };
        let day = ((self.clock.daylight() - 0.3) / 0.4).clamp(0.0, 1.0);
        let rain = self.weather_view.rain();
        let calm = outdoors * (1.0 - rain);
        let altitude = ((camera.y - WIND_ALTITUDE_MIN) as f32 / WIND_ALTITUDE_FADE).clamp(0.0, 1.0);
        let biome_wind = match self.surroundings.soundscape {
            Soundscape::Cold => 0.7,
            Soundscape::Dry => 0.4,
            _ => 0.0,
        };
        let mut wind =
            outdoors * self.weather_view.open_sky * altitude.max(biome_wind).max(rain * 0.5);
        // На планере ветер свистит в ушах.
        if self.player.gliding() {
            wind = wind.max(GLIDE_WIND);
        }
        let lively = matches!(
            self.surroundings.soundscape,
            Soundscape::Forest | Soundscape::Meadow
        );
        let near_sea = camera.y <= SEA_LEVEL + SHORE_HEIGHT;
        self.audio.set_ambience(Ambience {
            cave,
            underwater: f32::from(u8::from(underwater)),
            wind,
            forest: calm
                * day
                * f32::from(u8::from(self.surroundings.soundscape == Soundscape::Forest)),
            meadow: calm
                * day
                * f32::from(u8::from(self.surroundings.soundscape == Soundscape::Meadow)),
            night: calm * (1.0 - day) * f32::from(u8::from(lively)),
            shore: outdoors
                * f32::from(u8::from(
                    self.surroundings.soundscape == Soundscape::Shore && near_sea,
                )),
        });
    }

    /// Шаг звучит каждые 1,7 блока, пройденных по земле; звук — по материалу под ногами.
    pub(super) fn play_footsteps(&mut self, before: Vec3) {
        const STEP_LENGTH: f32 = 1.7;
        if !self.player.on_ground || self.player.flying {
            return;
        }
        let moved = (self.player.position - before) * Vec3::new(1.0, 0.0, 1.0);
        self.effects.stride += moved.length();
        if self.effects.stride < STEP_LENGTH {
            return;
        }
        self.effects.stride = 0.0;
        let below = (self.player.position - Vec3::Y * 0.1).floor().as_ivec3();
        let block = self.world.block(below);
        if let Some(material) = block.def().material {
            self.audio.play(Sound::Step(material));
            let crumbs = step_crumbs(material, self.input.movement().sprint);
            self.particles
                .step(self.player.position, block, self.player.velocity, crumbs);
        }
        // Два следа на шаг: левый здесь, правый — на полшага позади.
        if moved.length_squared() > 1e-6 {
            let direction = moved.normalize();
            let yaw = direction.x.atan2(-direction.z);
            let feet = self.player.position;
            self.particles.print(feet, block, yaw, -1.0, PRINT_SIZE);
            let back = feet - direction * STEP_LENGTH * 0.5;
            let below = (back - Vec3::Y * 0.1).floor().as_ivec3();
            self.particles
                .print(back, self.world.block(below), yaw, 1.0, PRINT_SIZE);
        }
    }

    /// Частицы от чужих действий по снимкам: крошки из-под ног бегущих игроков (шаг —
    /// каждые полпериода фазы ходьбы) и брызги удара по мобу (вспышка удара выросла).
    pub(super) fn entity_effects(&mut self, dt: f32) {
        let players = &self.entities.players;
        self.effects
            .remote_steps
            .retain(|id, _| players.iter().any(|player| player.id == *id));
        for index in 0..self.entities.players.len() {
            let player = self.entities.players[index];
            let before = self
                .effects
                .remote_steps
                .insert(player.id, player.walk_phase)
                .unwrap_or(player.walk_phase);
            let step = (player.walk_phase / std::f32::consts::PI).floor()
                != (before / std::f32::consts::PI).floor();
            // Фаза растёт на 3 за блок пути (`Server::move_player`).
            let speed = (player.walk_phase - before) / 3.0 / dt.max(1e-3);
            if step && !player.sleeping {
                let below = self
                    .world
                    .block((player.position - Vec3::Y * 0.1).floor().as_ivec3());
                if let Some(material) = below.def().material {
                    let crumbs = step_crumbs(material, speed > SPRINT_SPEED);
                    let forward = Vec3::new(player.yaw.sin(), 0.0, -player.yaw.cos());
                    self.particles
                        .step(player.position, below, forward * speed, crumbs);
                }
                let side = foot_side(player.walk_phase);
                self.particles
                    .print(player.position, below, player.yaw, side, PRINT_SIZE);
            }
        }

        let mobs = &self.entities.mobs;
        self.effects
            .mob_hurt
            .retain(|id, _| mobs.iter().any(|mob| mob.id == *id));
        self.effects
            .mob_animators
            .retain(|id, _| mobs.iter().any(|mob| mob.id == *id));
        let time = (self.clock.seconds % 3600.0) as f32;
        let camera = self.camera.position;
        // Глаза игроков, на которых мобы смотрят: свои (если жив) и чужие.
        let mut eyes: Vec<Vec3> = self
            .entities
            .players
            .iter()
            .filter(|player| !player.sleeping)
            .map(|player| player.position + Vec3::Y * 1.62)
            .collect();
        if self.screen != Screen::Dead && self.sleep.is_none() {
            eyes.push(self.player.eye_position());
        }
        let mut prints = Vec::new();
        for mob in mobs {
            let distance = mob.position.distance(camera);
            let player = eyes
                .iter()
                .copied()
                .filter(|eye| eye.distance_squared(mob.position) < 16.0 * 16.0)
                .min_by(|a, b| {
                    a.distance_squared(mob.position)
                        .total_cmp(&b.distance_squared(mob.position))
                });
            let in_water = distance < ANIM_DETAIL_RANGE
                && self
                    .world
                    .liquid_at(mob.position + Vec3::Y * 0.2)
                    .is_some_and(BlockId::is_water);
            let around = Around {
                time,
                player,
                distance,
                in_water,
            };
            let animator = self
                .effects
                .mob_animators
                .entry(mob.id)
                .or_insert_with(|| MobAnimator::new(mob));
            // Шаг моба — каждые полпериода фазы ходьбы: след под ним (зверя видно по следам).
            let stepped = (mob.walk_phase / std::f32::consts::PI).floor()
                != (animator.last_walk_phase() / std::f32::consts::PI).floor();
            if stepped && mob.death == 0.0 {
                prints.push((mob.position, mob.yaw, foot_side(mob.walk_phase), mob.scale()));
            }
            animator.update(mob, &around, dt);
        }
        for (feet, yaw, side, scale) in prints {
            let below = self.world.block((feet - Vec3::Y * 0.1).floor().as_ivec3());
            self.particles
                .print(feet, below, yaw, side, PRINT_SIZE * 0.8 * scale);
        }
        for index in 0..self.entities.mobs.len() {
            let mob = self.entities.mobs[index];
            let before = self
                .effects
                .mob_hurt
                .insert(mob.id, mob.hurt)
                .unwrap_or(mob.hurt);
            if mob.hurt > before + 0.05 {
                let height = mob.kind.size().1 * mob.scale();
                self.particles.hit(mob.position + Vec3::Y * height * 0.6);
            }
        }
    }

    /// Над влюблёнными животными изредка всплывают сердечки.
    pub(super) fn mob_hearts(&mut self, dt: f32) {
        for index in 0..self.entities.mobs.len() {
            let mob = self.entities.mobs[index];
            if mob.love && (self.effects.rng.next() % 1000) as f32 / 1000.0 < dt * 2.0 {
                let height = mob.kind.size().1 * mob.scale();
                self.particles.hearts(mob.position + Vec3::Y * height, 1);
            }
        }
    }
}
