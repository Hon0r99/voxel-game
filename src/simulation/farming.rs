//! Фермерство: вспашка земли, посадка семян, влажность пашни, рост пшеницы и ягод на кустах.
//!
//! Рост — не по таймеру на каждое растение: раз в `TICK` секунд обходятся чанки рядом
//! с игроком, в палитре которых есть пашня или пшеница, и каждая стадия растёт со своей
//! вероятностью. Состояние — только блоки (стадия пшеницы — её ID), сохранять нечего.

use std::collections::HashSet;

use glam::{IVec2, IVec3};

use crate::world::{
    MAX_CHUNK_Y, MIN_CHUNK_Y, World,
    block::{BlockId, WHEAT_STAGES, Wet},
    chunk::{CHUNK_SIZE, ChunkPos},
    lighting,
    noise::SplitMix64,
};

/// Как часто обходятся грядки.
const TICK: f32 = 1.0;
/// Радиус обхода в чанках по горизонтали: дальше пшеница не растёт (как в Minecraft —
/// только рядом с игроком).
const RADIUS_CHUNKS: i32 = 6;
/// Средняя длительность стадии на влажной и сухой пашне, секунды: спелая пшеница —
/// примерно через 7 и 17 минут.
const STAGE_SECONDS_WET: f32 = 60.0;
const STAGE_SECONDS_DRY: f32 = 150.0;
/// Сколько обходов наверстать за сон (ночь — около 8 минут).
const MAX_CATCH_UP_TICKS: usize = 600;
/// Наименьший свет (небо или факелы), при котором пшеница растёт.
const MIN_LIGHT: u8 = 9;
/// Средняя длительность, за которую на кусте отрастают ягоды, секунды.
const BERRY_SECONDS: f32 = 180.0;
/// Ягод с куста за один сбор.
pub const BERRIES_PER_HARVEST: u8 = 2;
/// Вода увлажняет пашню на столько блоков по горизонтали (на её уровне и на блок выше).
const WATER_REACH: i32 = 4;

/// Землю можно вспахать мотыгой.
pub fn tillable(block: BlockId) -> bool {
    matches!(
        block,
        BlockId::GRASS | BlockId::DIRT | BlockId::DRY_GRASS | BlockId::PODZOL
    )
}

/// Есть ли вода рядом с пашней в `pos`.
pub fn water_near(world: &World, pos: IVec3) -> bool {
    (0..=1).any(|dy| {
        (-WATER_REACH..=WATER_REACH).any(|dx| {
            (-WATER_REACH..=WATER_REACH)
                .any(|dz| world.block(pos + IVec3::new(dx, dy, dz)).is_water())
        })
    })
}

/// Сухая или влажная пашня — по воде рядом.
fn farmland_for(world: &World, pos: IVec3) -> BlockId {
    BlockId::FARMLAND.with(Wet(water_near(world, pos)))
}

/// Вспаханная клетка и срезанная над ней трава (её добыча выпадает).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tilled {
    pub soil: IVec3,
    pub cut: Option<BlockId>,
}

/// Над землёй можно пахать: пусто или заменяемая трава (не вода, не цветок).
fn clear_above(block: BlockId) -> bool {
    block == BlockId::AIR || (block.is_replaceable() && block.liquid().is_none())
}

/// Вспахать землю в `pos` или под травой в `pos`, если над землёй пусто или трава —
/// она срезается. `None` — пахать нельзя.
pub fn till(world: &mut World, pos: IVec3) -> Option<Tilled> {
    let soil = if tillable(world.block(pos)) {
        pos
    } else {
        pos - IVec3::Y
    };
    let above = world.block(soil + IVec3::Y);
    if !tillable(world.block(soil)) || !clear_above(above) {
        return None;
    }
    let cut = (above != BlockId::AIR).then_some(above);
    if cut.is_some() {
        world.set_block(soil + IVec3::Y, BlockId::AIR);
    }
    let farmland = farmland_for(world, soil);
    world.set_block(soil, farmland);
    Some(Tilled { soil, cut })
}

/// Посадить `crop` на пашню в `farmland`. `true` — получилось.
pub fn plant(world: &mut World, farmland: IVec3, crop: BlockId) -> bool {
    let above = farmland + IVec3::Y;
    if !world.block(farmland).is_farmland() || world.block(above) != BlockId::AIR {
        return false;
    }
    world.set_block(above, crop);
    true
}

/// Следующая стадия пшеницы в `pos`, если она выросла: `roll` — случайное число 0–1 на этот
/// обход, `light` — упакованный свет клетки. `None` — не растёт (спелая, не на пашне, темно).
pub fn crop_step(world: &World, pos: IVec3, light: u8, roll: f32) -> Option<BlockId> {
    let stage = world.block(pos).wheat_stage()?;
    if stage + 1 >= WHEAT_STAGES {
        return None;
    }
    let soil = world.block(pos - IVec3::Y);
    if !soil.is_farmland() {
        return None;
    }
    if lighting::sky_of(light).max(lighting::block_of(light)) < MIN_LIGHT {
        return None;
    }
    let stage_seconds = if soil == BlockId::FARMLAND_WET {
        STAGE_SECONDS_WET
    } else {
        STAGE_SECONDS_DRY
    };
    (roll < TICK / stage_seconds).then(|| BlockId::wheat(stage + 1))
}

/// Отросли ли ягоды на кусте в `pos` за этот обход (`roll` — случайное 0–1, `light` —
/// упакованный свет клетки): `None` — не куст без ягод, темно или не отросли.
pub fn berry_step(world: &World, pos: IVec3, light: u8, roll: f32) -> Option<BlockId> {
    if world.block(pos) != BlockId::BERRY_BUSH {
        return None;
    }
    if lighting::sky_of(light).max(lighting::block_of(light)) < MIN_LIGHT {
        return None;
    }
    (roll < TICK / BERRY_SECONDS).then_some(BlockId::BERRY_BUSH_RIPE)
}

/// Собирает ягоды с куста в `pos`: куст остаётся без ягод. `false` — там нет спелого куста.
pub fn harvest_berries(world: &mut World, pos: IVec3) -> bool {
    if world.block(pos) != BlockId::BERRY_BUSH_RIPE {
        return false;
    }
    world.set_block(pos, BlockId::BERRY_BUSH);
    true
}

pub struct Farming {
    timer: f32,
    rng: SplitMix64,
}

impl Farming {
    pub fn new(seed: u64) -> Self {
        Self {
            timer: 0.0,
            rng: SplitMix64(seed ^ 0x6661_726d),
        }
    }

    /// Раз в `TICK`: влажность пашни и рост пшеницы в чанках вокруг игроков `centers`
    /// (каждый столбец — один раз, даже если рядом несколько игроков).
    pub fn update(&mut self, world: &mut World, centers: &[IVec3], dt: f32) {
        self.timer += dt;
        if self.timer < TICK {
            return;
        }
        // Без догоняющих обходов после паузы: рост — вероятностный, пропуск незаметен.
        self.timer = 0.0;

        let mut columns = HashSet::new();
        for center in centers {
            let column = ChunkPos::split(*center).0.column();
            for dx in -RADIUS_CHUNKS..=RADIUS_CHUNKS {
                for dz in -RADIUS_CHUNKS..=RADIUS_CHUNKS {
                    columns.insert(column + IVec2::new(dx, dz));
                }
            }
        }
        // Порядок обхода задаёт случайность роста — один и тот же при тех же столбцах.
        let mut columns: Vec<IVec2> = columns.into_iter().collect();
        columns.sort_unstable_by_key(|column| (column.x, column.y));
        let mut changes = Vec::new();
        for column in columns {
            for cy in MIN_CHUNK_Y..MAX_CHUNK_Y {
                let chunk_pos = ChunkPos(IVec3::new(column.x, cy, column.y));
                self.tick_chunk(world, chunk_pos, &mut changes);
            }
        }
        for (pos, block) in changes {
            world.set_block(pos, block);
        }
    }

    /// Наверстать рост за `seconds` пропущенного времени (сон до утра).
    pub fn catch_up(&mut self, world: &mut World, centers: &[IVec3], seconds: f32) {
        let ticks = ((seconds / TICK) as usize).min(MAX_CATCH_UP_TICKS);
        for _ in 0..ticks {
            self.update(world, centers, TICK);
        }
    }

    fn tick_chunk(
        &mut self,
        world: &World,
        chunk_pos: ChunkPos,
        changes: &mut Vec<(IVec3, BlockId)>,
    ) {
        let Some(chunk) = world.chunk(chunk_pos) else {
            return;
        };
        let farm = |block: &BlockId| {
            block.is_farmland() || block.wheat_stage().is_some() || *block == BlockId::BERRY_BUSH
        };
        if !chunk.palette().iter().any(farm) {
            return;
        }
        let origin = chunk_pos.origin();
        for y in 0..CHUNK_SIZE {
            for z in 0..CHUNK_SIZE {
                for x in 0..CHUNK_SIZE {
                    let block = chunk.get(x, y, z);
                    if !farm(&block) {
                        continue;
                    }
                    let pos = origin + IVec3::new(x as i32, y as i32, z as i32);
                    if block.is_farmland() {
                        let moisture = farmland_for(world, pos);
                        if moisture != block {
                            changes.push((pos, moisture));
                        }
                        continue;
                    }
                    let roll = (self.rng.next() >> 40) as f32 / (1u64 << 24) as f32;
                    let light = world.light_at(pos);
                    if let Some(next) = crop_step(world, pos, light, roll)
                        .or_else(|| berry_step(world, pos, light, roll))
                    {
                        changes.push((pos, next));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Свет полного дня.
    const DAYLIGHT: u8 = 15;

    fn field() -> World {
        let mut world = World::default();
        for x in -8..8 {
            for z in -8..8 {
                world.set_block(IVec3::new(x, 0, z), BlockId::GRASS);
            }
        }
        world
    }

    #[test]
    fn hoe_tills_open_ground_and_water_makes_it_wet() {
        let mut world = field();
        let dry = IVec3::new(-6, 0, -6);
        assert!(till(&mut world, dry).is_some());
        assert_eq!(world.block(dry), BlockId::FARMLAND);

        world.set_block(IVec3::new(3, 0, 0), BlockId::WATER);
        let wet = IVec3::new(0, 0, 0);
        assert!(till(&mut world, wet).is_some());
        assert_eq!(world.block(wet), BlockId::FARMLAND_WET);

        // Под блоком, под цветком и не на земле — нельзя.
        world.set_block(IVec3::new(1, 1, 1), BlockId::STONE);
        assert_eq!(till(&mut world, IVec3::new(1, 0, 1)), None);
        assert_eq!(till(&mut world, IVec3::new(1, 1, 1)), None);
        world.set_block(IVec3::new(2, 1, 2), BlockId::YELLOW_FLOWER);
        assert_eq!(till(&mut world, IVec3::new(2, 0, 2)), None);

        // Трава срезается — и по клику на землю, и по клику на саму траву.
        let soil = IVec3::new(-3, 0, -3);
        for clicked in [soil, soil + IVec3::Y] {
            world.set_block(soil, BlockId::GRASS);
            world.set_block(soil + IVec3::Y, BlockId::TALL_GRASS);
            assert_eq!(
                till(&mut world, clicked),
                Some(Tilled {
                    soil,
                    cut: Some(BlockId::TALL_GRASS)
                })
            );
            assert_eq!(world.block(soil + IVec3::Y), BlockId::AIR);
            assert!(world.block(soil).is_farmland());
        }
    }

    #[test]
    fn seeds_go_only_on_farmland() {
        let mut world = field();
        assert!(!plant(&mut world, IVec3::ZERO, BlockId::WHEAT_SEEDLING));
        till(&mut world, IVec3::ZERO).unwrap();
        assert!(plant(&mut world, IVec3::ZERO, BlockId::WHEAT_SEEDLING));
        assert_eq!(world.block(IVec3::Y), BlockId::WHEAT_SEEDLING);
        assert!(!plant(&mut world, IVec3::ZERO, BlockId::WHEAT_SEEDLING));
    }

    #[test]
    fn wheat_grows_in_light_faster_when_wet_and_stops_when_ripe() {
        let mut world = field();
        till(&mut world, IVec3::ZERO).unwrap();
        plant(&mut world, IVec3::ZERO, BlockId::WHEAT_SEEDLING);
        let crop = IVec3::Y;
        let dry_chance = TICK / STAGE_SECONDS_DRY;
        let wet_chance = TICK / STAGE_SECONDS_WET;

        assert_eq!(
            crop_step(&world, crop, DAYLIGHT, dry_chance * 0.9),
            Some(BlockId::wheat(1))
        );
        assert_eq!(crop_step(&world, crop, DAYLIGHT, dry_chance * 1.1), None);
        // В темноте не растёт.
        assert_eq!(crop_step(&world, crop, 4, 0.0), None);

        world.set_block(IVec3::ZERO, BlockId::FARMLAND_WET);
        assert!(crop_step(&world, crop, DAYLIGHT, wet_chance * 0.9).is_some());

        world.set_block(crop, BlockId::wheat(WHEAT_STAGES - 1));
        assert_eq!(crop_step(&world, crop, DAYLIGHT, 0.0), None);
        // Не на пашне — не растёт.
        world.set_block(IVec3::ZERO, BlockId::DIRT);
        world.set_block(crop, BlockId::WHEAT_SEEDLING);
        assert_eq!(crop_step(&world, crop, DAYLIGHT, 0.0), None);
    }

    #[test]
    fn farmland_dries_without_water() {
        let mut world = field();
        world.set_block(IVec3::new(2, 0, 0), BlockId::WATER);
        till(&mut world, IVec3::ZERO).unwrap();
        assert_eq!(world.block(IVec3::ZERO), BlockId::FARMLAND_WET);
        world.set_block(IVec3::new(2, 0, 0), BlockId::DIRT);
        let mut farming = Farming::new(1);
        farming.update(&mut world, &[IVec3::ZERO], TICK);
        assert_eq!(world.block(IVec3::ZERO), BlockId::FARMLAND);
    }

    /// Ягоды отрастают на свету, в темноте — нет; сбор оставляет куст без ягод, и с него
    /// падают ягоды (`Loot` спелого куста — сам куст и ягоды).
    #[test]
    fn berries_regrow_in_light_and_harvest_resets_bush() {
        let mut world = field();
        let bush = IVec3::new(0, 1, 0);
        world.set_block(bush, BlockId::BERRY_BUSH);
        let chance = TICK / BERRY_SECONDS;
        assert_eq!(
            berry_step(&world, bush, DAYLIGHT, chance * 0.9),
            Some(BlockId::BERRY_BUSH_RIPE)
        );
        assert_eq!(berry_step(&world, bush, DAYLIGHT, chance * 1.1), None);
        assert_eq!(berry_step(&world, bush, 4, 0.0), None);

        assert!(!harvest_berries(&mut world, bush));
        world.set_block(bush, BlockId::BERRY_BUSH_RIPE);
        assert!(harvest_berries(&mut world, bush));
        assert_eq!(world.block(bush), BlockId::BERRY_BUSH);
        assert_eq!(BlockId::BERRY_BUSH_RIPE.base(), BlockId::BERRY_BUSH);
        let drops_berries = BlockId::BERRY_BUSH_RIPE.def().loot.iter().any(|loot| {
            matches!(loot, crate::world::block::Loot::Item { item, .. }
                if *item == crate::items::ItemId::BERRIES)
        });
        assert!(drops_berries);
    }
}
