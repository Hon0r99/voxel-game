//! Случайные тики (как в Minecraft): несколько раз в секунду в каждой секции вокруг игроков
//! выбираются случайные клетки, и блок в клетке делает свой медленный шаг. Секции, в палитре
//! которых нет таких блоков, пропускаются. Так живёт трава (`BlockDef::spread`): разрастается
//! на землю при свете и гибнет под непрозрачным блоком или водой; цветы изредка
//! рассеиваются на траву рядом; у старых деревьев изредка прорастают молодые; черника
//! поспевает на свету.

use std::collections::HashSet;

use glam::{IVec2, IVec3};

use crate::world::{
    MAX_CHUNK_Y, MIN_CHUNK_Y, World,
    block::{BlockId, BlockShape, Material, Persistent},
    chunk::{CHUNK_SIZE, ChunkPos},
    lighting,
    noise::SplitMix64,
};

/// Период тиков, с.
const TICK: f32 = 0.25;
/// Случайных клеток на секцию за тик: каждая клетка — в среднем раз в ~85 с.
const PICKS_PER_SECTION: usize = 12;
/// Радиус вокруг игрока, столбцов чанков.
const RADIUS_CHUNKS: i32 = 4;
/// Трава разрастается при свете над ней не слабее этого, а новая трава приживается при
/// свете не слабее `SPREAD_SURVIVE_LIGHT`.
const SPREAD_LIGHT: u8 = 9;
const SPREAD_SURVIVE_LIGHT: u8 = 4;
/// Попыток разрастись за тик травы.
const SPREAD_ATTEMPTS: usize = 4;
/// Цветок при тике рассеивается с такой вероятностью (1 из N) — не дальше
/// `FLOWER_REACH`, и только если в кубе с ребром `2·FLOWER_REACH + 1` (по высоте ±1) цветов
/// меньше `FLOWER_CROWD`.
const FLOWER_CHANCE: u64 = 4;
const FLOWER_REACH: i32 = 3;
const FLOWER_CROWD: usize = 3;

/// Молодое дерево пробует прорасти при одном из стольких тиков сгенерированной листвы — в
/// лесу вокруг игрока примерно раз в минуту, приживается не каждое.
const YOUNG_TREE_CHANCE: u64 = 50_000;
/// Молодое дерево — не ближе и не дальше стольких блоков от ствола старого.
const YOUNG_TREE_REACH: (i32, i32) = (3, 6);
/// Вокруг места нет древесины ближе (по горизонтали) и постройки ближе.
const YOUNG_TREE_ROOM: i32 = 3;
const WILD_RADIUS: i32 = 4;

/// Черничный куст при тике поспевает с такой вероятностью (1 из N) при свете не слабее
/// `SPREAD_LIGHT` — в среднем за ~6 минут.
const BERRY_CHANCE: u64 = 4;

/// Лужа при тике без дождя высыхает с вероятностью 1 из N.
const PUDDLE_DRY_CHANCE: u64 = 2;

/// Цветы, которые рассеиваются.
fn is_flower(block: BlockId) -> bool {
    matches!(block, BlockId::YELLOW_FLOWER | BlockId::RED_FLOWER)
}

pub struct RandomTicks {
    timer: f32,
    rng: SplitMix64,
    /// Дождя нет (слабее `rainfall::PUDDLE_RAIN`): лужи высыхают. Ставит сервер по погоде.
    pub dry: bool,
}

impl RandomTicks {
    pub fn new(seed: u64) -> Self {
        Self {
            timer: 0.0,
            rng: SplitMix64(seed ^ 0x7261_6e64),
            dry: true,
        }
    }

    /// Раз в `TICK`: случайные клетки секций вокруг игроков `centers` (каждый столбец —
    /// один раз).
    pub fn update(&mut self, world: &mut World, centers: &[IVec3], dt: f32) {
        self.timer += dt;
        if self.timer < TICK {
            return;
        }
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
        let mut columns: Vec<IVec2> = columns.into_iter().collect();
        columns.sort_unstable_by_key(|column| (column.x, column.y));
        let mut changes = Vec::new();
        for column in columns {
            for cy in MIN_CHUNK_Y..MAX_CHUNK_Y {
                self.tick_section(world, ChunkPos(IVec3::new(column.x, cy, column.y)), &mut changes);
            }
        }
        for (pos, block) in changes {
            world.set_block(pos, block);
        }
    }

    fn tick_section(&mut self, world: &World, pos: ChunkPos, changes: &mut Vec<(IVec3, BlockId)>) {
        let Some(chunk) = world.chunk(pos) else {
            return;
        };
        if !chunk
            .palette()
            .iter()
            .any(|block| {
                block.def().spread.is_some()
                    || is_flower(*block)
                    || wild_leaves(*block)
                    || *block == BlockId::BERRY_BUSH
                    || (*block == BlockId::PUDDLE && self.dry)
            })
        {
            return;
        }
        let origin = pos.origin();
        let size = CHUNK_SIZE as u64;
        for _ in 0..PICKS_PER_SECTION {
            let roll = self.rng.next();
            let local = IVec3::new(
                (roll % size) as i32,
                (roll / size % size) as i32,
                (roll / (size * size) % size) as i32,
            );
            let cell = origin + local;
            let block = chunk.get(local.x as usize, local.y as usize, local.z as usize);
            if block.def().spread.is_some() {
                self.grass_tick(world, cell, block, changes);
            } else if is_flower(block) {
                self.flower_tick(world, cell, block, changes);
            } else if block == BlockId::PUDDLE {
                // Без дождя лужа высыхает (в среднем за ~3 минуты).
                if self.dry && self.rng.next().is_multiple_of(PUDDLE_DRY_CHANCE) {
                    changes.push((cell, BlockId::AIR));
                }
            } else if block == BlockId::BERRY_BUSH {
                if self.rng.next().is_multiple_of(BERRY_CHANCE)
                    && light_above(world, cell - IVec3::Y) >= SPREAD_LIGHT
                {
                    changes.push((cell, BlockId::BERRY_BUSH_RIPE));
                }
            } else if wild_leaves(block) && self.rng.next().is_multiple_of(YOUNG_TREE_CHANCE) {
                self.young_tree(world, cell, block, changes);
            }
        }
    }

    /// Трава: под непрозрачным блоком или водой гибнет; при свете — разрастается на основу
    /// рядом (на блок вверх, на три вниз), если над той светло и не закрыто.
    fn grass_tick(
        &mut self,
        world: &World,
        cell: IVec3,
        block: BlockId,
        changes: &mut Vec<(IVec3, BlockId)>,
    ) {
        let Some(spread) = block.def().spread else {
            return;
        };
        if smothered(world, cell) {
            changes.push((cell, spread.decays_to));
            return;
        }
        if light_above(world, cell) < SPREAD_LIGHT {
            return;
        }
        for _ in 0..SPREAD_ATTEMPTS {
            let roll = self.rng.next();
            let target = cell
                + IVec3::new(
                    (roll % 3) as i32 - 1,
                    (roll / 3 % 5) as i32 - 3,
                    (roll / 15 % 3) as i32 - 1,
                );
            if world.block(target) == spread.onto
                && !smothered(world, target)
                && light_above(world, target) >= SPREAD_SURVIVE_LIGHT
            {
                changes.push((target, block));
            }
        }
    }
}

impl RandomTicks {
    /// Цветок: изредка — такой же на свободную освещённую траву рядом, пока вокруг их мало.
    fn flower_tick(
        &mut self,
        world: &World,
        cell: IVec3,
        block: BlockId,
        changes: &mut Vec<(IVec3, BlockId)>,
    ) {
        let roll = self.rng.next();
        if !roll.is_multiple_of(FLOWER_CHANCE) {
            return;
        }
        let side = (2 * FLOWER_REACH + 1) as u64;
        let roll = roll / FLOWER_CHANCE;
        let target = cell
            + IVec3::new(
                (roll % side) as i32 - FLOWER_REACH,
                (roll / side % 3) as i32 - 1,
                (roll / (side * 3) % side) as i32 - FLOWER_REACH,
            );
        if world.block(target) != BlockId::AIR
            || world.block(target - IVec3::Y) != BlockId::GRASS
            || light_above(world, target - IVec3::Y) < SPREAD_LIGHT
        {
            return;
        }
        let crowd = (-FLOWER_REACH..=FLOWER_REACH)
            .flat_map(|dx| (-FLOWER_REACH..=FLOWER_REACH).map(move |dz| (dx, dz)))
            .flat_map(|(dx, dz)| (-1..=1).map(move |dy| target + IVec3::new(dx, dy, dz)))
            .filter(|near| is_flower(world.block(*near)))
            .count();
        if crowd < FLOWER_CROWD {
            changes.push((target, block));
        }
    }
}

impl RandomTicks {
    /// Молодое дерево у старого, крона которого — `leaves` в `cell`: ствол того же дерева
    /// в 2–3 блока и шапка той же листвы на свободной освещённой траве в 3–6 блоках от
    /// ствола, где рядом нет других стволов и построек.
    fn young_tree(
        &mut self,
        world: &World,
        cell: IVec3,
        leaves: BlockId,
        changes: &mut Vec<(IVec3, BlockId)>,
    ) {
        let Some(wood) = crate::simulation::lightning::find_trunk(world, cell) else {
            return;
        };
        let log = world.block(wood).base();
        if log.def().shape != BlockShape::Cube {
            return;
        }
        let mut base = wood;
        while world.block(base - IVec3::Y).base() == log {
            base -= IVec3::Y;
        }
        let (near, far) = YOUNG_TREE_REACH;
        let side = (2 * far + 1) as u64;
        let roll = self.rng.next();
        let offset = IVec2::new((roll % side) as i32 - far, (roll / side % side) as i32 - far);
        if offset.abs().max_element() < near {
            return;
        }
        let Some(ground) = (-3..=2)
            .rev()
            .map(|dy| base + IVec3::new(offset.x, dy - 1, offset.y))
            .find(|pos| {
                matches!(world.block(*pos), BlockId::GRASS | BlockId::PODZOL | BlockId::DIRT)
                    && clear(world.block(*pos + IVec3::Y))
            })
        else {
            return;
        };
        if light_above(world, ground) < SPREAD_LIGHT {
            return;
        }
        let height = 2 + (roll / (side * side) % 2) as i32;
        let top = ground + IVec3::Y * height;
        let mut crown: Vec<IVec3> = Vec::new();
        for dz in -1..=1 {
            for dx in -1..=1 {
                if (dx, dz) != (0, 0) {
                    crown.push(top + IVec3::new(dx, 0, dz));
                }
                if dx == 0 || dz == 0 {
                    crown.push(top + IVec3::new(dx, 1, dz));
                }
            }
        }
        let trunk = (1..=height).map(|dy| ground + IVec3::Y * dy);
        if !trunk.clone().chain(crown.iter().copied()).all(|pos| clear(world.block(pos))) {
            return;
        }
        // Тесно (другой ствол рядом) или рядом постройка — не прорастает.
        let room = YOUNG_TREE_ROOM;
        for dy in 0..=height + 2 {
            for dz in -WILD_RADIUS..=WILD_RADIUS {
                for dx in -WILD_RADIUS..=WILD_RADIUS {
                    let block = world.block(ground + IVec3::new(dx, dy - 1, dz));
                    let close = dx.abs() <= room && dz.abs() <= room;
                    if (close && dy > 0 && block.def().wood) || !wild(block) {
                        return;
                    }
                }
            }
        }
        changes.push((ground, BlockId::DIRT));
        changes.extend(trunk.map(|pos| (pos, log)));
        changes.extend(crown.into_iter().map(|pos| (pos, leaves)));
    }
}

/// Сгенерированная листва (поставленная игроком деревьев не рождает).
fn wild_leaves(block: BlockId) -> bool {
    block.get::<Persistent>() == Some(Persistent(false))
}

/// Клетку может занять молодое дерево: воздух или трава и мелочь.
fn clear(block: BlockId) -> bool {
    block == BlockId::AIR || (block.def().replaceable && block.liquid().is_none())
}

/// Блок дикой природы — не постройка: земля, камень, песок, снег, древесина, своя листва,
/// растения, вода.
fn wild(block: BlockId) -> bool {
    let def = block.def();
    block == BlockId::AIR
        || block == BlockId::STONE
        || def.replaceable
        || def.liquid.is_some()
        || def.wood
        || wild_leaves(block)
        || matches!(
            def.material,
            Some(Material::Earth | Material::Grass | Material::Sand | Material::Snow | Material::Plant)
        ) && !block.is_farmland()
}

/// Покров задавлен: над ним непрозрачный блок или жидкость.
fn smothered(world: &World, cell: IVec3) -> bool {
    let above = world.block(cell + IVec3::Y);
    above.is_opaque() || above.liquid().is_some()
}

/// Свет над клеткой: сильнейший из неба и блоков.
fn light_above(world: &World, cell: IVec3) -> u8 {
    let packed = world.light_at(cell + IVec3::Y);
    lighting::sky_of(packed).max(lighting::block_of(packed))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Земля 8×8 с травой в середине; свет не посчитан — `light_at` считает полный день.
    fn meadow() -> World {
        let mut world = World::default();
        for x in -4..4 {
            for z in -4..4 {
                world.set_block(IVec3::new(x, 0, z), BlockId::DIRT);
            }
        }
        world.set_block(IVec3::ZERO, BlockId::GRASS);
        world
    }

    fn run(world: &mut World, seconds: f32) {
        let mut ticks = RandomTicks::new(1);
        let steps = (seconds / TICK) as usize;
        for _ in 0..steps {
            ticks.update(world, &[IVec3::ZERO], TICK);
        }
    }

    #[test]
    fn puddles_dry_up_only_without_rain() {
        let mut world = meadow();
        let puddle = IVec3::new(3, 1, 3);
        world.set_block(puddle, BlockId::PUDDLE);
        let mut ticks = RandomTicks::new(2);
        ticks.dry = false;
        for _ in 0..(600.0 / TICK) as usize {
            ticks.update(&mut world, &[IVec3::ZERO], TICK);
        }
        assert_eq!(world.block(puddle), BlockId::PUDDLE, "в дождь лужа стоит");
        ticks.dry = true;
        for _ in 0..(1200.0 / TICK) as usize {
            ticks.update(&mut world, &[IVec3::ZERO], TICK);
        }
        assert_eq!(world.block(puddle), BlockId::AIR, "без дождя высохла");
    }

    #[test]
    fn grass_spreads_over_lit_dirt_and_dies_under_stone() {
        let mut world = meadow();
        // Камень над одной клеткой земли — трава на неё не придёт.
        world.set_block(IVec3::new(1, 1, 0), BlockId::STONE);
        run(&mut world, 3600.0);
        let grass = (-4..4)
            .flat_map(|x| (-4..4).map(move |z| IVec3::new(x, 0, z)))
            .filter(|pos| world.block(*pos) == BlockId::GRASS)
            .count();
        assert!(grass > 50, "{grass}");
        assert_eq!(world.block(IVec3::new(1, 0, 0)), BlockId::DIRT);

        // Трава под поставленным блоком гибнет.
        world.set_block(IVec3::new(-1, 1, 0), BlockId::PLANKS);
        run(&mut world, 1200.0);
        assert_eq!(world.block(IVec3::new(-1, 0, 0)), BlockId::DIRT);
    }

    /// Трава 24×24 на высоте 0 и дуб: ствол до 5, крона 5×5 на 5–6.
    fn grove() -> World {
        let mut world = World::default();
        for x in -12..12 {
            for z in -12..12 {
                world.set_block(IVec3::new(x, -1, z), BlockId::DIRT);
                world.set_block(IVec3::new(x, 0, z), BlockId::GRASS);
            }
        }
        for y in 1..=5 {
            world.set_block(IVec3::new(0, y, 0), BlockId::OAK_LOG);
        }
        for dx in -2..=2 {
            for dz in -2..=2 {
                for y in 5..=6 {
                    let pos = IVec3::new(dx, y, dz);
                    if world.block(pos) == BlockId::AIR {
                        world.set_block(pos, BlockId::OAK_LEAVES);
                    }
                }
            }
        }
        world
    }

    /// Пробует прорастить молодое дерево у кроны, пока не выйдет (или 500 раз).
    fn sprout(world: &World) -> Vec<(IVec3, BlockId)> {
        let mut ticks = RandomTicks::new(5);
        let mut changes = Vec::new();
        for _ in 0..500 {
            ticks.young_tree(world, IVec3::new(1, 6, 1), BlockId::OAK_LEAVES, &mut changes);
            if !changes.is_empty() {
                break;
            }
        }
        changes
    }

    #[test]
    fn young_trees_sprout_near_old_ones_but_not_by_buildings() {
        let mut world = grove();
        let changes = sprout(&world);
        assert!(!changes.is_empty(), "молодое дерево проросло");
        for (pos, block) in &changes {
            world.set_block(*pos, *block);
        }
        let trunk: Vec<IVec3> = changes
            .iter()
            .filter(|(_, block)| *block == BlockId::OAK_LOG)
            .map(|(pos, _)| *pos)
            .collect();
        assert!((2..=3).contains(&trunk.len()));
        let foot = trunk[0];
        let reach = foot.x.abs().max(foot.z.abs());
        assert!((YOUNG_TREE_REACH.0..=YOUNG_TREE_REACH.1).contains(&reach));
        assert_eq!(world.block(foot - IVec3::Y), BlockId::DIRT);
        assert!(changes.iter().any(|(_, block)| wild_leaves(*block)));

        // Рядом с постройкой (доски по кругу) — не прорастает.
        let mut built = grove();
        for x in -12..12 {
            for z in -12..12 {
                if (x + z) % 3 == 0 && IVec2::new(x, z).abs().max_element() > 2 {
                    built.set_block(IVec3::new(x, 1, z), BlockId::PLANKS);
                }
            }
        }
        assert!(sprout(&built).is_empty());
    }

    #[test]
    fn flowers_spread_over_grass_but_not_into_crowds() {
        let mut world = World::default();
        for x in -12..12 {
            for z in -12..12 {
                world.set_block(IVec3::new(x, 0, z), BlockId::GRASS);
            }
        }
        world.set_block(IVec3::Y, BlockId::RED_FLOWER);
        run(&mut world, 3.0 * 3600.0);
        let flowers: Vec<IVec3> = (-12..12)
            .flat_map(|x| (-12..12).map(move |z| IVec3::new(x, 1, z)))
            .filter(|pos| world.block(*pos) == BlockId::RED_FLOWER)
            .collect();
        assert!(flowers.len() > 1, "цветы рассеялись: {}", flowers.len());
        // Густота ограничена: поляна не зарастает цветами сплошь.
        assert!(flowers.len() < 24 * 24 / 8, "слишком густо: {}", flowers.len());
    }
}
