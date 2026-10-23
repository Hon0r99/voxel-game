//! Здоровье, сытость и воздух игрока в режиме выживания (единицы — половинки значков, 0–20);
//! мягкие холод и жажда для походов: тепло (`warmth`) уходит только в морозных местах ночью
//! или в снегопад, вода (`water`) — только на солнце в жарких сухих землях. Ни то ни другое
//! не ранит: на нуле здоровье не восстанавливается и сытость тратится быстрее.

use glam::Vec3;

use crate::{
    items::{ArmorTier, ItemKind, ItemStack},
    simulation::weather::SNOW_HEIGHT,
    world::{
        World,
        block::{BlockId, Contact},
        generation::{Biome, Precipitation},
        lighting,
    },
};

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
/// Тепло и вода — по 10 значков, как воздух.
pub const MAX_WARMTH: f32 = 10.0;
pub const MAX_WATER: f32 = 10.0;
/// За сколько секунд полного холода тепло уходит до нуля и за сколько возвращается.
const COOL_SECONDS: f32 = 240.0;
const WARM_SECONDS: f32 = 30.0;
/// За сколько секунд на солнце в пустыне уходит вода, за сколько возвращается сама (в тени,
/// ночью, вне пустыни) и в воде или под дождём.
const THIRST_SECONDS: f32 = 300.0;
const QUENCH_SECONDS: f32 = 60.0;
const SOAK_SECONDS: f32 = 5.0;
/// Замёрзший или томимый жаждой тратит сытость быстрее (на каждую нужду).
const NEED_EXHAUSTION: f32 = 0.05;
/// Свет от блоков у головы не слабее этого — рядом огонь или факел, греет.
const HEAT_LIGHT: u8 = 11;
/// Днём в морозном месте холодно только на вершинах — вдвое слабее, чем ночью.
const PEAK_DAY_COLD: f32 = 0.5;
/// Крыша над головой вдвое ослабляет холод.
const ROOF_COLD: f32 = 0.5;
/// Каждая часть кожаной брони убирает такую долю холода, другой — вдвое меньше.
const LEATHER_WARMTH: f32 = 0.2;
const ARMOR_WARMTH: f32 = 0.1;
/// Дождь сильнее этого мочит и считается снегопадом в морозных местах.
const WET_RAIN: f32 = 0.3;

/// Где стоит игрок — для холода и жажды.
pub struct Climate<'a> {
    pub world: &'a World,
    pub biome: Biome,
    pub feet: Vec3,
    pub eye: Vec3,
    pub night: bool,
    pub daylight: f32,
    pub rain: f32,
    pub armor: &'a [Option<ItemStack>],
}

/// Холод, тепло, сушь и влага для `Exposure` (`cold`, `heat`, `parch`, `wet`): холодно в
/// морозных биомах и выше `SNOW_HEIGHT` ночью или в снегопад (на вершинах — и днём,
/// слабее); крыша и броня (кожа — лучше) ослабляют; огонь или факел рядом греют. Сушит
/// солнце (день, открытое небо) в пустыне, бесплодных землях и вулканах. Мочат вода и
/// дождь.
pub fn climate(place: Climate) -> (f32, bool, f32, bool) {
    let cell = place.eye.floor().as_ivec3();
    let feet = place.feet.floor().as_ivec3();
    let roof = place
        .world
        .precipitation_height(cell.x, cell.z)
        .is_some_and(|height| height > cell.y + 1);
    let high = feet.y >= SNOW_HEIGHT;
    let freezing = place.biome.freezes() || high;
    let snowing = freezing && place.rain > WET_RAIN;
    let mut cold = match (freezing, place.night || snowing, high) {
        (false, _, _) => 0.0,
        (true, true, _) => 1.0,
        (true, false, true) => PEAK_DAY_COLD,
        (true, false, false) => 0.0,
    };
    if roof {
        cold *= ROOF_COLD;
    }
    let insulation: f32 = place
        .armor
        .iter()
        .flatten()
        .map(|stack| match stack.item.def().kind {
            ItemKind::Armor(_, ArmorTier::Leather) => LEATHER_WARMTH,
            ItemKind::Armor(..) => ARMOR_WARMTH,
            _ => 0.0,
        })
        .sum();
    cold *= (1.0 - insulation).max(0.0);
    let heat = lighting::block_of(place.world.light_at(cell)) >= HEAT_LIGHT;
    let hot_dry = matches!(
        place.biome,
        Biome::Desert | Biome::Badlands | Biome::Volcanic
    );
    let parch = if hot_dry && place.daylight > 0.5 && !roof {
        1.0
    } else {
        0.0
    };
    let in_water = place
        .world
        .liquid_at(place.feet + Vec3::Y * 0.2)
        .is_some_and(BlockId::is_water);
    let rained_on = place.rain > WET_RAIN
        && !roof
        && place.biome.precipitation() == Precipitation::Rain
        && !high;
    (cold, heat, parch, in_water || rained_on)
}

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
    /// Насколько холодно (0..1, уже с учётом крыши и брони): тепло уходит.
    pub cold: f32,
    /// Рядом огонь или факел: тепло возвращается и в холоде.
    pub heat: bool,
    /// Насколько сушит (0..1): солнце в жаркой сухой земле — вода уходит.
    pub parch: f32,
    /// В воде или под дождём: вода возвращается быстро.
    pub wet: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Vitals {
    pub health: f32,
    pub food: f32,
    pub air: f32,
    pub warmth: f32,
    pub water: f32,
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
            warmth: MAX_WARMTH,
            water: MAX_WATER,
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
        let warm_rate = MAX_WARMTH / WARM_SECONDS;
        self.warmth += if exposure.heat || exposure.cold <= 0.0 {
            warm_rate
        } else {
            -exposure.cold * MAX_WARMTH / COOL_SECONDS
        } * dt;
        self.warmth = self.warmth.clamp(0.0, MAX_WARMTH);
        self.water += if exposure.wet {
            MAX_WATER / SOAK_SECONDS
        } else if exposure.parch > 0.0 {
            -exposure.parch * MAX_WATER / THIRST_SECONDS
        } else {
            MAX_WATER / QUENCH_SECONDS
        } * dt;
        self.water = self.water.clamp(0.0, MAX_WATER);
        let needs = u8::from(self.is_freezing()) + u8::from(self.is_parched());
        self.exhaustion += f32::from(needs) * NEED_EXHAUSTION * dt;

        while self.exhaustion >= EXHAUSTION_PER_FOOD {
            self.exhaustion -= EXHAUSTION_PER_FOOD;
            self.food = (self.food - 1.0).max(0.0);
        }

        if self.food >= REGEN_FOOD && self.health < MAX_HEALTH && needs == 0 {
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

    /// Замёрз: тепло кончилось.
    pub fn is_freezing(&self) -> bool {
        self.warmth <= 0.0
    }

    /// Томит жажда: вода кончилась.
    pub fn is_parched(&self) -> bool {
        self.water <= 0.0
    }

    /// Хочется пить (ведро воды можно выпить).
    pub fn is_thirsty(&self) -> bool {
        self.water < MAX_WATER
    }

    /// Выпить воды (ведро) — вода полная.
    pub fn drink(&mut self) {
        self.water = MAX_WATER;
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

    #[test]
    fn cold_and_thirst_are_soft_and_pass() {
        let freezing = Exposure {
            cold: 1.0,
            parch: 1.0,
            ..Default::default()
        };
        let mut vitals = Vitals::new(14.0, MAX_FOOD);
        // Минута холода и солнца — ещё не край.
        run(&mut vitals, 60.0, freezing);
        assert!(!vitals.is_freezing() && !vitals.is_parched());
        // Десять минут — край, но здоровье не падает, только не восстанавливается.
        let health = vitals.health;
        run(&mut vitals, 600.0, freezing);
        assert!(vitals.is_freezing() && vitals.is_parched());
        assert!(vitals.health >= health, "холод и жажда не ранят");
        // У огня тепло возвращается за полминуты, в воде вода — за секунды.
        let warm = Exposure {
            cold: 1.0,
            heat: true,
            wet: true,
            ..Default::default()
        };
        run(&mut vitals, 30.0, warm);
        assert_eq!(vitals.warmth, MAX_WARMTH);
        assert_eq!(vitals.water, MAX_WATER);
        vitals.water = 0.0;
        vitals.drink();
        assert!(!vitals.is_thirsty());
    }

    #[test]
    fn snowy_nights_are_cold_and_leather_and_fire_help() {
        use crate::items::{ArmorSlot, ItemId};
        let mut world = World::default();
        for x in -4..4 {
            for z in -4..4 {
                world.set_block(glam::IVec3::new(x, 63, z), BlockId::SNOW);
            }
        }
        for cz in -1..=0 {
            for cx in -1..=0 {
                let column = glam::IVec2::new(cx, cz);
                let light =
                    lighting::compute_column_light(&lighting::LightRegion::gather(&world, column));
                world.set_column_light(column, light);
            }
        }
        let feet = Vec3::new(0.5, 64.0, 0.5);
        let place = |world: &World, biome, night, daylight, armor: &[Option<ItemStack>]| {
            climate(Climate {
                world,
                biome,
                feet,
                eye: feet + Vec3::Y * 1.6,
                night,
                daylight,
                rain: 0.0,
                armor,
            })
        };
        let none = [None; 4];
        assert_eq!(place(&world, Biome::SnowyPlains, true, 0.2, &none).0, 1.0);
        assert_eq!(place(&world, Biome::SnowyPlains, false, 1.0, &none).0, 0.0, "днём тепло");
        assert_eq!(place(&world, Biome::Plains, true, 0.2, &none).0, 0.0);
        let leather = ArmorSlot::ALL
            .map(|slot| Some(ItemStack::new(ItemId::armor(slot, ArmorTier::Leather), 1)));
        let dressed = place(&world, Biome::SnowyPlains, true, 0.2, &leather).0;
        assert!(dressed < 0.25, "кожа почти спасает: {dressed}");
        let (_, _, parch, _) = place(&world, Biome::Desert, false, 1.0, &none);
        assert_eq!(parch, 1.0);
        assert_eq!(place(&world, Biome::Desert, true, 0.2, &none).2, 0.0, "ночью не сушит");
        // Факел рядом греет.
        world.set_block(glam::IVec3::new(1, 64, 0), BlockId::TORCH);
        for cz in -1..=0 {
            for cx in -1..=0 {
                let column = glam::IVec2::new(cx, cz);
                let light =
                    lighting::compute_column_light(&lighting::LightRegion::gather(&world, column));
                world.set_column_light(column, light);
            }
        }
        assert!(place(&world, Biome::SnowyPlains, true, 0.2, &none).1);
    }
}
