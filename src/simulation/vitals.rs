//! Здоровье, сытость и воздух игрока в режиме выживания (единицы — половинки значков, 0–20).

use crate::world::block::Contact;

pub const MAX_HEALTH: f32 = 20.0;
pub const MAX_FOOD: f32 = 20.0;
/// Секунд под водой без урона.
pub const MAX_AIR: f32 = 10.0;

/// Безопасная высота падения: урон — по 1 за каждый блок сверх неё.
const SAFE_FALL: f32 = 3.0;
/// Сытость тратится порциями: каждые 4 единицы усталости — минус единица сытости.
const EXHAUSTION_PER_FOOD: f32 = 4.0;
const IDLE_EXHAUSTION: f32 = 0.02;
const WALK_EXHAUSTION: f32 = 0.05;
const SPRINT_EXHAUSTION: f32 = 0.15;
/// Регенерация при сытости не ниже порога: единица здоровья раз в интервал.
const REGEN_FOOD: f32 = 18.0;
const REGEN_INTERVAL: f32 = 4.0;
const REGEN_COST: f32 = 3.0;
const STARVE_INTERVAL: f32 = 4.0;
const DROWN_INTERVAL: f32 = 1.0;
const DROWN_DAMAGE: f32 = 2.0;
/// В водолазном шлеме воздух тратится во столько раз медленнее.
pub const DIVING_AIR_FACTOR: f32 = 4.0;
/// Обсидиановые сапоги оставляют такую долю урона от огня и лавы.
pub const FIREPROOF_DAMAGE: f32 = 0.2;

/// Что происходит с игроком в этом кадре.
#[derive(Clone, Copy, Debug, Default)]
pub struct Exposure {
    pub moving: bool,
    pub sprinting: bool,
    pub head_in_water: bool,
    /// Самое сильное обжигающее касание: лава, огонь костра (`BlockDef::contact`).
    pub contact: Option<Contact>,
    /// Надет водолазный шлем: воздух тратится медленнее.
    pub diving: bool,
    /// Надеты обсидиановые сапоги: огонь и лава обжигают слабее.
    pub fireproof: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Vitals {
    pub health: f32,
    pub food: f32,
    pub air: f32,
    exhaustion: f32,
    regen_timer: f32,
    starve_timer: f32,
    drown_timer: f32,
    contact_timer: f32,
}

impl Default for Vitals {
    fn default() -> Self {
        Self::new(MAX_HEALTH, MAX_FOOD)
    }
}

impl Vitals {
    pub fn new(health: f32, food: f32) -> Self {
        Self {
            health: health.clamp(0.0, MAX_HEALTH),
            food: food.clamp(0.0, MAX_FOOD),
            air: MAX_AIR,
            exhaustion: 0.0,
            regen_timer: 0.0,
            starve_timer: 0.0,
            drown_timer: 0.0,
            contact_timer: 0.0,
        }
    }

    pub fn is_dead(&self) -> bool {
        self.health <= 0.0
    }

    /// Шаг на `dt` секунд. Возвращает полученный урон (для красной вспышки).
    pub fn tick(&mut self, dt: f32, exposure: Exposure) -> f32 {
        let health_before = self.health;

        self.exhaustion += dt
            * if exposure.sprinting {
                SPRINT_EXHAUSTION
            } else if exposure.moving {
                WALK_EXHAUSTION
            } else {
                IDLE_EXHAUSTION
            };
        while self.exhaustion >= EXHAUSTION_PER_FOOD {
            self.exhaustion -= EXHAUSTION_PER_FOOD;
            self.food = (self.food - 1.0).max(0.0);
        }

        if self.food >= REGEN_FOOD && self.health < MAX_HEALTH {
            self.regen_timer += dt;
            if self.regen_timer >= REGEN_INTERVAL {
                self.regen_timer = 0.0;
                self.health = (self.health + 1.0).min(MAX_HEALTH);
                self.exhaustion += REGEN_COST;
            }
        } else {
            self.regen_timer = 0.0;
        }

        // Голод не убивает: здоровье падает до единицы.
        if self.food <= 0.0 && self.health > 1.0 {
            self.starve_timer += dt;
            if self.starve_timer >= STARVE_INTERVAL {
                self.starve_timer = 0.0;
                self.health = (self.health - 1.0).max(1.0);
            }
        } else {
            self.starve_timer = 0.0;
        }

        if exposure.head_in_water {
            let drain = if exposure.diving {
                dt / DIVING_AIR_FACTOR
            } else {
                dt
            };
            self.air = (self.air - drain).max(0.0);
            if self.air <= 0.0 {
                self.drown_timer += dt;
                if self.drown_timer >= DROWN_INTERVAL {
                    self.drown_timer = 0.0;
                    self.health -= DROWN_DAMAGE;
                }
            }
        } else {
            self.air = MAX_AIR;
            self.drown_timer = 0.0;
        }

        if let Some(contact) = exposure.contact {
            self.contact_timer += dt;
            if self.contact_timer >= contact.interval {
                self.contact_timer = 0.0;
                let guard = if contact.fire && exposure.fireproof {
                    FIREPROOF_DAMAGE
                } else {
                    1.0
                };
                self.health -= contact.damage * guard;
            }
        } else {
            // Первое же касание обжигает.
            self.contact_timer = f32::INFINITY;
        }

        self.health = self.health.max(0.0);
        (health_before - self.health).max(0.0)
    }

    /// Приземление после падения с высоты `distance` блоков. Возвращает урон.
    pub fn land(&mut self, distance: f32) -> f32 {
        let damage = (distance - SAFE_FALL).floor().max(0.0);
        self.health = (self.health - damage).max(0.0);
        damage
    }

    /// Можно ли съесть ещё что-нибудь.
    pub fn is_hungry(&self) -> bool {
        self.food < MAX_FOOD
    }

    pub fn eat(&mut self, nourishment: u8) {
        self.food = (self.food + nourishment as f32).min(MAX_FOOD);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::block::BlockId;

    fn run(vitals: &mut Vitals, seconds: f32, exposure: Exposure) -> f32 {
        let mut damage = 0.0;
        for _ in 0..(seconds * 20.0) as usize {
            damage += vitals.tick(0.05, exposure);
        }
        damage
    }

    #[test]
    fn diving_helmet_saves_air_and_obsidian_boots_resist_lava() {
        let water = Exposure {
            head_in_water: true,
            ..Default::default()
        };
        let mut plain = Vitals::default();
        assert!(
            run(&mut plain, 15.0, water) > 0.0,
            "без шлема тонет за 15 с"
        );
        let mut diver = Vitals::default();
        let diving = Exposure {
            diving: true,
            ..water
        };
        assert_eq!(run(&mut diver, 15.0, diving), 0.0);
        assert!(diver.air > 0.0);

        let lava = Exposure {
            contact: BlockId::LAVA.def().contact,
            ..Default::default()
        };
        let mut bare = Vitals::default();
        let mut booted = Vitals::default();
        let burned = run(&mut bare, 1.0, lava);
        let guarded = run(
            &mut booted,
            1.0,
            Exposure {
                fireproof: true,
                ..lava
            },
        );
        assert!(guarded > 0.0 && guarded <= burned * FIREPROOF_DAMAGE + 1e-3);
    }

    #[test]
    fn falls_hurt_only_beyond_three_blocks() {
        let mut vitals = Vitals::default();
        assert_eq!(vitals.land(3.0), 0.0);
        assert_eq!(vitals.land(7.5), 4.0);
        assert_eq!(vitals.health, 16.0);
    }

    #[test]
    fn drowning_starts_after_air_runs_out() {
        let mut vitals = Vitals::default();
        let underwater = Exposure {
            head_in_water: true,
            ..Default::default()
        };
        assert_eq!(run(&mut vitals, 9.5, underwater), 0.0);
        assert!(run(&mut vitals, 3.0, underwater) >= 4.0);
        run(&mut vitals, 0.1, Exposure::default());
        assert_eq!(vitals.air, MAX_AIR);
    }

    #[test]
    fn full_food_regenerates_and_starvation_stops_at_one() {
        let mut healing = Vitals::new(10.0, MAX_FOOD);
        run(&mut healing, 8.5, Exposure::default());
        assert_eq!(healing.health, 12.0);

        let mut starving = Vitals::new(3.0, 0.0);
        run(&mut starving, 60.0, Exposure::default());
        assert_eq!(starving.health, 1.0);
        assert!(!starving.is_dead());
    }

    #[test]
    fn campfire_burns_slowly() {
        let mut vitals = Vitals::default();
        let fire = Exposure {
            contact: BlockId::CAMPFIRE.def().contact,
            ..Default::default()
        };
        run(&mut vitals, 2.5, fire);
        let lost = Vitals::default().health - vitals.health;
        assert!((2.0..=3.0).contains(&lost), "{lost}");
    }

    #[test]
    fn lava_kills() {
        let mut vitals = Vitals::default();
        let lava = Exposure {
            contact: BlockId::LAVA.def().contact,
            ..Default::default()
        };
        run(&mut vitals, 3.0, lava);
        assert!(vitals.is_dead());
    }
}
