//! Фермерство: вспашка земли, посадка семян, влажность пашни и рост пшеницы. В холоде и
//! засухе пшеница растёт медленно; под стеклянной крышей (теплица) — быстрее и в любом
//! климате.
//!
//! Рост — не по таймеру на каждое растение: раз в `TICK` секунд обходятся чанки рядом
//! с игроком, в палитре которых есть пашня или пшеница, и каждая стадия растёт со своей
//! вероятностью. Стадия пшеницы — её ID. Столбцы с грядками, из которых ушли игроки,
//! запоминаются со временем ухода (`away`, в `world.json`): когда игрок вернётся, рост за
//! время отсутствия наверстывается — вдали симуляции нет, но поле успевает созреть.

use std::collections::{HashMap, HashSet};

use glam::{IVec2, IVec3};

use crate::world::{
    MAX_CHUNK_Y, MIN_CHUNK_Y, World,
    block::{BlockId, WHEAT_STAGES, Wet},
    chunk::{CHUNK_SIZE, ChunkPos},
    generation::{Biome, TerrainGenerator},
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
/// Сколько обходов наверстать по возвращении к полю: хватает и сухой пашне в холоде.
const MAX_AWAY_TICKS: usize = 3600;
/// Наименьший свет (небо или факелы), при котором пшеница растёт.
const MIN_LIGHT: u8 = 9;
/// Вода увлажняет пашню на столько блоков по горизонтали (на её уровне и на блок выше).
const WATER_REACH: i32 = 4;
/// Множители роста: в морозных биомах, в засушливых и под стеклом (теплица).
const COLD_GROWTH: f32 = 0.25;
const DRY_GROWTH: f32 = 0.3;
const GREENHOUSE_GROWTH: f32 = 1.5;
/// Стеклянная крыша теплицы — не выше стольких блоков над растением.
const GREENHOUSE_HEIGHT: i32 = 6;

/// Множитель роста по климату биома: холод и засуха замедляют.
pub fn climate_growth(biome: Biome) -> f32 {
    if biome.freezes() {
        COLD_GROWTH
    } else if matches!(biome, Biome::Desert | Biome::Badlands | Biome::Volcanic) {
        DRY_GROWTH
    } else {
        1.0
    }
}

/// Над растением в `pos` — стеклянная крыша: первый непрозрачный для неба блок не выше
/// `GREENHOUSE_HEIGHT` — стекло.
pub fn under_glass(world: &World, pos: IVec3) -> bool {
    (1..=GREENHOUSE_HEIGHT)
        .map(|dy| world.block(pos + IVec3::Y * dy))
        .find(|block| *block != BlockId::AIR)
        == Some(BlockId::GLASS)
}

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
    dig(world, pos, farmland_for)
}

/// Утоптать лопатой тропу из земли в `pos` (или под травой в `pos`) — как вспашка, но
/// получается `DIRT_PATH`: по ней ходят быстрее.
pub fn tread_path(world: &mut World, pos: IVec3) -> Option<Tilled> {
    dig(world, pos, |_, _| BlockId::DIRT_PATH)
}

/// Земля в `pos` или под травой в `pos` становится блоком `make(world, soil)`, трава над
/// ней срезается.
fn dig(
    world: &mut World,
    pos: IVec3,
    make: impl Fn(&World, IVec3) -> BlockId,
) -> Option<Tilled> {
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
    let block = make(world, soil);
    world.set_block(soil, block);
    Some(Tilled { soil, cut })
}

/// Сколько стадий пшеницы добавляет костная мука.
const MEAL_STAGES: u8 = 2;
/// Костная мука по траве — растения на свободной траве рядом: радиус и сколько попыток.
const MEAL_REACH: i32 = 2;
const MEAL_SPROUTS: u32 = 6;

/// Костная мука по блоку `pos`: пшеница подрастает на `MEAL_STAGES` стадии, черничный куст
/// поспевает, на траве вокруг прорастают трава и цветы. `roll` — случайное число. `true` —
/// что-то выросло (мука тратится).
pub fn fertilize(world: &mut World, pos: IVec3, roll: u64) -> bool {
    let block = world.block(pos);
    if let Some(stage) = block.wheat_stage() {
        if stage + 1 >= WHEAT_STAGES {
            return false;
        }
        world.set_block(pos, BlockId::wheat(stage + MEAL_STAGES));
        return true;
    }
    if block == BlockId::BERRY_BUSH {
        world.set_block(pos, BlockId::BERRY_BUSH_RIPE);
        return true;
    }
    if block != BlockId::GRASS || world.block(pos + IVec3::Y) != BlockId::AIR {
        return false;
    }
    let mut rng = SplitMix64(roll);
    let side = (2 * MEAL_REACH + 1) as u64;
    let mut grown = false;
    for _ in 0..MEAL_SPROUTS {
        let roll = rng.next();
        let ground = pos
            + IVec3::new(
                (roll % side) as i32 - MEAL_REACH,
                0,
                (roll / side % side) as i32 - MEAL_REACH,
            );
        if world.block(ground) != BlockId::GRASS || world.block(ground + IVec3::Y) != BlockId::AIR
        {
            continue;
        }
        let plant = match roll / (side * side) % 8 {
            0 => BlockId::YELLOW_FLOWER,
            1 => BlockId::RED_FLOWER,
            _ => BlockId::TALL_GRASS,
        };
        world.set_block(ground + IVec3::Y, plant);
        grown = true;
    }
    grown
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
/// обход, `light` — упакованный свет клетки, `climate` — `climate_growth` биома (под стеклом
/// не важен). `None` — не растёт (спелая, не на пашне, темно).
pub fn crop_step(
    world: &World,
    pos: IVec3,
    light: u8,
    climate: f32,
    roll: f32,
) -> Option<BlockId> {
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
    let growth = if under_glass(world, pos) {
        GREENHOUSE_GROWTH
    } else {
        climate
    };
    (roll < growth * TICK / stage_seconds).then(|| BlockId::wheat(stage + 1))
}

pub struct Farming {
    timer: f32,
    rng: SplitMix64,
    /// Столбцы с грядками в прошлом обходе.
    farms: HashSet<IVec2>,
    /// Столбцы с грядками, ушедшие из обхода, и когда (секунды часов мира).
    pub away: HashMap<IVec2, f64>,
}

impl Farming {
    pub fn new(seed: u64) -> Self {
        Self {
            timer: 0.0,
            rng: SplitMix64(seed ^ 0x6661_726d),
            farms: HashSet::new(),
            away: HashMap::new(),
        }
    }

    /// Раз в `TICK`: влажность пашни и рост пшеницы в чанках вокруг игроков `centers`
    /// (каждый столбец — один раз, даже если рядом несколько игроков). `now` — часы мира:
    /// поле, ушедшее из обхода, запоминается, вернувшееся — наверстывает рост.
    pub fn update(
        &mut self,
        world: &mut World,
        generator: &TerrainGenerator,
        centers: &[IVec3],
        dt: f32,
        now: f64,
    ) {
        self.timer += dt;
        if self.timer < TICK {
            return;
        }
        // Без догоняющих обходов после паузы: рост — вероятностный, пропуск незаметен.
        self.timer = 0.0;

        let columns = columns_around(centers);
        let mut climate = HashMap::new();
        // Вернувшиеся поля (столбец уже со светом) наверстывают время отсутствия.
        for &column in &columns {
            let Some(&left) = self.away.get(&column) else {
                continue;
            };
            if world.column_light(column).is_none() {
                continue;
            }
            self.away.remove(&column);
            let ticks = (((now - left) / f64::from(TICK)).max(0.0) as usize).min(MAX_AWAY_TICKS);
            for _ in 0..ticks {
                if !self.tick_column(world, generator, &mut climate, column) {
                    break;
                }
            }
        }
        let mut farms = HashSet::new();
        for &column in &columns {
            if self.tick_column(world, generator, &mut climate, column) {
                farms.insert(column);
            }
        }
        // Поля, из которых ушли игроки (без грядок их не запоминаем).
        for column in self.farms.difference(&columns.iter().copied().collect()) {
            self.away.entry(*column).or_insert(now);
        }
        self.farms = farms;
    }

    /// Один обход столбца; `false` — грядок в нём нет.
    fn tick_column(
        &mut self,
        world: &mut World,
        generator: &TerrainGenerator,
        climate: &mut HashMap<IVec2, f32>,
        column: IVec2,
    ) -> bool {
        let mut changes = Vec::new();
        let mut farm = false;
        for cy in MIN_CHUNK_Y..MAX_CHUNK_Y {
            let chunk_pos = ChunkPos(IVec3::new(column.x, cy, column.y));
            farm |= self.tick_chunk(world, generator, climate, chunk_pos, &mut changes);
        }
        for (pos, block) in changes {
            world.set_block(pos, block);
        }
        farm
    }

    /// Наверстать рост за `seconds` пропущенного времени (сон до утра).
    pub fn catch_up(
        &mut self,
        world: &mut World,
        generator: &TerrainGenerator,
        centers: &[IVec3],
        seconds: f32,
    ) {
        let ticks = ((seconds / TICK) as usize).min(MAX_CATCH_UP_TICKS);
        let columns = columns_around(centers);
        let mut climate = HashMap::new();
        for _ in 0..ticks {
            for &column in &columns {
                self.tick_column(world, generator, &mut climate, column);
            }
        }
    }

    /// `climate` — множители роста по столбцам за обход (биом считается один раз).
    /// `false` — грядок в чанке нет.
    fn tick_chunk(
        &mut self,
        world: &World,
        generator: &TerrainGenerator,
        climate: &mut HashMap<IVec2, f32>,
        chunk_pos: ChunkPos,
        changes: &mut Vec<(IVec3, BlockId)>,
    ) -> bool {
        let Some(chunk) = world.chunk(chunk_pos) else {
            return false;
        };
        let farm = |block: &BlockId| block.is_farmland() || block.wheat_stage().is_some();
        if !chunk.palette().iter().any(farm) {
            return false;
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
                    let growth = *climate
                        .entry(IVec2::new(pos.x, pos.z))
                        .or_insert_with(|| climate_growth(generator.biome_at(pos.x, pos.z)));
                    if let Some(next) = crop_step(world, pos, world.light_at(pos), growth, roll) {
                        changes.push((pos, next));
                    }
                }
            }
        }
        true
    }
}

/// Столбцы обхода вокруг игроков (каждый — один раз). Порядок задаёт случайность роста —
/// один и тот же при тех же столбцах.
fn columns_around(centers: &[IVec3]) -> Vec<IVec2> {
    let mut columns = HashSet::new();
    for center in centers {
        let column = ChunkPos::split(*center).0.column();
        for dx in -RADIUS_CHUNKS..=RADIUS_CHUNKS {
            for dz in -RADIUS_CHUNKS..=RADIUS_CHUNKS {
                columns.insert(column + IVec2::new(dx, dz));
            }
        }
    }
    let mut columns: Vec<IVec2> = columns.into_iter().collect();
    columns.sort_unstable_by_key(|column| (column.x, column.y));
    columns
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
    fn shovel_treads_a_path_and_bone_meal_grows_plants() {
        let mut world = field();
        let soil = IVec3::new(-5, 0, -5);
        world.set_block(soil + IVec3::Y, BlockId::TALL_GRASS);
        let path = tread_path(&mut world, soil + IVec3::Y).expect("тропа");
        assert_eq!(path.cut, Some(BlockId::TALL_GRASS));
        assert_eq!(world.block(soil), BlockId::DIRT_PATH);
        assert!(BlockId::DIRT_PATH.def().walk_speed > 1.0);
        assert_eq!(tread_path(&mut world, soil), None, "по тропе тропу не утоптать");

        // Пшеница подрастает, спелая — нет; куст поспевает; на траве — растения.
        let crop = IVec3::new(0, 1, 0);
        world.set_block(crop, BlockId::wheat(0));
        assert!(fertilize(&mut world, crop, 1));
        assert_eq!(world.block(crop).wheat_stage(), Some(2));
        world.set_block(crop, BlockId::wheat(WHEAT_STAGES - 1));
        assert!(!fertilize(&mut world, crop, 1));
        world.set_block(crop, BlockId::BERRY_BUSH);
        assert!(fertilize(&mut world, crop, 1));
        assert_eq!(world.block(crop), BlockId::BERRY_BUSH_RIPE);
        assert!(!fertilize(&mut world, crop, 1));
        let meadow = IVec3::new(4, 0, 4);
        assert!(fertilize(&mut world, meadow, 7));
        let sprouted = (-2..=2)
            .flat_map(|dx| (-2..=2).map(move |dz| meadow + IVec3::new(dx, 1, dz)))
            .filter(|pos| world.block(*pos) != BlockId::AIR)
            .count();
        assert!(sprouted > 0);
        assert!(!fertilize(&mut world, IVec3::new(4, 5, 4), 7), "по воздуху");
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
            crop_step(&world, crop, DAYLIGHT, 1.0, dry_chance * 0.9),
            Some(BlockId::wheat(1))
        );
        assert_eq!(crop_step(&world, crop, DAYLIGHT, 1.0, dry_chance * 1.1), None);
        // В темноте не растёт.
        assert_eq!(crop_step(&world, crop, 4, 1.0, 0.0), None);

        world.set_block(IVec3::ZERO, BlockId::FARMLAND_WET);
        assert!(crop_step(&world, crop, DAYLIGHT, 1.0, wet_chance * 0.9).is_some());

        world.set_block(crop, BlockId::wheat(WHEAT_STAGES - 1));
        assert_eq!(crop_step(&world, crop, DAYLIGHT, 1.0, 0.0), None);
        // Не на пашне — не растёт.
        world.set_block(IVec3::ZERO, BlockId::DIRT);
        world.set_block(crop, BlockId::WHEAT_SEEDLING);
        assert_eq!(crop_step(&world, crop, DAYLIGHT, 1.0, 0.0), None);
    }

    #[test]
    fn cold_slows_wheat_and_a_glass_roof_speeds_it_up() {
        let mut world = field();
        till(&mut world, IVec3::ZERO).unwrap();
        plant(&mut world, IVec3::ZERO, BlockId::WHEAT_SEEDLING);
        let crop = IVec3::Y;
        let chance = TICK / STAGE_SECONDS_DRY;
        let cold = climate_growth(Biome::SnowyPlains);
        assert_eq!(cold, COLD_GROWTH);
        assert_eq!(climate_growth(Biome::Desert), DRY_GROWTH);
        assert_eq!(climate_growth(Biome::Plains), 1.0);
        // В холоде обычный шанс не срабатывает.
        assert_eq!(crop_step(&world, crop, DAYLIGHT, cold, chance * 0.9), None);
        // Стекло над растением — теплица: быстрее обычного и без поправки на холод.
        world.set_block(crop + IVec3::Y * 3, BlockId::GLASS);
        assert!(under_glass(&world, crop));
        let boosted = chance * GREENHOUSE_GROWTH * 0.9;
        assert!(crop_step(&world, crop, DAYLIGHT, cold, boosted).is_some());
        // Крыша не из стекла (или стекло выше доски) — не теплица.
        world.set_block(crop + IVec3::Y * 2, BlockId::PLANKS);
        assert!(!under_glass(&world, crop));
    }

    #[test]
    fn farmland_dries_without_water() {
        let mut world = field();
        world.set_block(IVec3::new(2, 0, 0), BlockId::WATER);
        till(&mut world, IVec3::ZERO).unwrap();
        assert_eq!(world.block(IVec3::ZERO), BlockId::FARMLAND_WET);
        world.set_block(IVec3::new(2, 0, 0), BlockId::DIRT);
        let mut farming = Farming::new(1);
        farming.update(&mut world, &TerrainGenerator::new(1), &[IVec3::ZERO], TICK, 0.0);
        assert_eq!(world.block(IVec3::ZERO), BlockId::FARMLAND);
    }

    #[test]
    fn left_field_catches_up_when_the_player_returns() {
        let mut world = field();
        world.set_block(IVec3::new(2, 0, 0), BlockId::WATER);
        till(&mut world, IVec3::ZERO).unwrap();
        plant(&mut world, IVec3::ZERO, BlockId::WHEAT_SEEDLING);
        for cz in -1..=0 {
            for cx in -1..=0 {
                let column = IVec2::new(cx, cz);
                let light = lighting::compute_column_light(&lighting::LightRegion::gather(
                    &world, column,
                ));
                world.set_column_light(column, light);
            }
        }
        let generator = TerrainGenerator::new(1);
        let mut farming = Farming::new(1);
        farming.update(&mut world, &generator, &[IVec3::ZERO], TICK, 0.0);
        // Игрок ушёл далеко: поле не растёт, но запомнено.
        let far = IVec3::new(100_000, 0, 0);
        farming.update(&mut world, &generator, &[far], TICK, 1.0);
        assert_eq!(farming.away.get(&IVec2::ZERO), Some(&1.0));
        assert!(world.block(IVec3::Y).wheat_stage().unwrap() < 2);
        // Вернулся через час — пшеница спелая.
        farming.update(&mut world, &generator, &[IVec3::ZERO], TICK, 3601.0);
        assert!(farming.away.is_empty());
        assert_eq!(
            world.block(IVec3::Y).wheat_stage(),
            Some(WHEAT_STAGES - 1),
            "поле созрело"
        );
    }
}
