//! Растекание жидкостей (как в Minecraft): одна логика на воду и лаву, параметры — в
//! `LiquidDef` (дальность, период, бесконечный источник). Источник держит течение вокруг
//! себя; течение уровня `L` поддерживается соседом уровня `L − 1` и без него высыхает.
//! Жидкость сначала стекает вниз и только над опорой растекается в стороны.
//!
//! Обновляется только то, что рядом с изменёнными клетками (`notify`): нетронутый мир с
//! морями и лавовыми озёрами стоит, пока рядом не копнут.

use glam::{IVec3, Vec3};

use super::schedule::Schedule;
use crate::world::{
    World,
    block::{BlockId, Falling, Level, LiquidDef},
};

/// Не больше шагов за тик: большой потоп растекается за несколько тиков, а не за один.
const MAX_STEPS_PER_TICK: usize = 2048;

const SIDES: [IVec3; 4] = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];
const AROUND: [IVec3; 7] = [
    IVec3::ZERO,
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

/// Что жидкость сделала с миром, кроме растекания, — для звука, дыма и добычи.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiquidEvent {
    /// Вода смыла растение, факел или пшеницу — роняет добычу.
    Washed(IVec3, BlockId),
    /// Лава застыла от воды (обсидиан, булыжник, камень) — шипит и дымит.
    Hardened(IVec3),
}

#[derive(Default)]
pub struct Liquids {
    schedule: Schedule,
}

impl Liquids {
    /// Клетки изменились: жидкости в них и рядом шагнут через свой `tick_delay`.
    pub fn notify(&mut self, world: &World, changed: &[IVec3], tick: u64) {
        for &cell in changed {
            for offset in AROUND {
                let pos = cell + offset;
                if let Some(liquid) = world.block(pos).liquid() {
                    self.schedule.insert(pos, tick + u64::from(liquid.tick_delay));
                }
            }
        }
    }

    /// Шаги клеток, чей срок наступил к тику `tick`. Блоки меняются через `World::set_block`
    /// (сервер разошлёт изменения и снова вызовет `notify`). `loaded` — загружен ли столбец:
    /// в незагруженный жидкость не течёт.
    pub fn update(
        &mut self,
        world: &mut World,
        tick: u64,
        loaded: impl Fn(IVec3) -> bool,
    ) -> Vec<LiquidEvent> {
        let mut events = Vec::new();
        let mut steps = 0;
        while steps < MAX_STEPS_PER_TICK {
            let Some(pos) = self.schedule.pop_due(tick) else {
                break;
            };
            if loaded(pos) {
                step(world, pos, &loaded, &mut events);
                steps += 1;
            }
        }
        events
    }
}

/// Скорость течения воды, блоков в секунду: сносит игрока, мобов и предметы.
pub const CURRENT_SPEED: f32 = 1.4;

/// Направление течения в клетке (горизонтальное, длина 0 или 1): к соседям с более слабым
/// уровнем своей жидкости и к свободным клеткам, куда она стекает; от более сильных.
/// У источника и вне жидкости — ноль.
pub fn current(world: &World, cell: IVec3) -> Vec3 {
    let block = world.block(cell);
    let Some(liquid) = block.liquid() else {
        return Vec3::ZERO;
    };
    if block.is_liquid_source() {
        return Vec3::ZERO;
    }
    let own = i32::from(spread_level(block));
    let mut flow = Vec3::ZERO;
    for side in SIDES {
        let neighbor = world.block(cell + side);
        let pull = if same(neighbor, liquid) {
            i32::from(spread_level(neighbor)) - own
        } else if can_flow_into(neighbor) {
            1
        } else {
            0
        };
        flow += side.as_vec3() * pull as f32;
    }
    flow.normalize_or_zero()
}

/// Течение уровня `level` (0 — источник).
fn flowing(liquid: &LiquidDef, level: u8) -> BlockId {
    liquid.source.with(Level(level))
}

fn falling(liquid: &LiquidDef) -> BlockId {
    liquid.source.with(Falling(true))
}

fn same(block: BlockId, liquid: &LiquidDef) -> bool {
    block.liquid() == Some(liquid)
}

fn is_falling(block: BlockId) -> bool {
    block.get::<Falling>() == Some(Falling(true))
}

/// Уровень для растекания в стороны: стекающая — как источник.
fn spread_level(block: BlockId) -> u8 {
    if is_falling(block) {
        0
    } else {
        block.get::<Level>().map_or(0, |level| level.0)
    }
}

/// Можно ли жидкости занять клетку: заменяемое (воздух, трава) или мелочь на земле, которую
/// она смоет (факел, цветок, пшеница). В другую жидкость не течёт — они реагируют.
fn can_flow_into(block: BlockId) -> bool {
    block.liquid().is_none()
        && (block.is_replaceable() || (!block.is_solid() && block.def().shape.is_ground_cover()))
}

/// Застывшая лава: источник — обсидиан, течение — булыжник.
fn hardened(lava: BlockId) -> BlockId {
    if lava.is_liquid_source() {
        BlockId::OBSIDIAN
    } else {
        BlockId::COBBLESTONE
    }
}

/// Жидкость занимает клетку; смытое водой — событие с добычей.
fn flow_into(world: &mut World, pos: IVec3, block: BlockId, events: &mut Vec<LiquidEvent>) {
    let old = world.block(pos);
    if !old.is_replaceable() && block.is_water() {
        events.push(LiquidEvent::Washed(pos, old));
    }
    world.set_block(pos, block);
}

/// Каким должно стать течение в `pos` по соседям: под стекающей сверху — стекающая, иначе
/// на уровень слабее сильнейшего соседа в стороны; два источника по бокам над опорой —
/// новый источник (если жидкость бесконечна); без питания — воздух.
fn flow_state(world: &World, pos: IVec3, liquid: &LiquidDef) -> BlockId {
    if same(world.block(pos + IVec3::Y), liquid) {
        return falling(liquid);
    }
    let mut strongest: Option<u8> = None;
    let mut sources = 0;
    for side in SIDES {
        let neighbor = world.block(pos + side);
        if !same(neighbor, liquid) {
            continue;
        }
        if neighbor.is_liquid_source() {
            sources += 1;
        }
        let level = spread_level(neighbor);
        strongest = Some(strongest.map_or(level, |best| best.min(level)));
    }
    let below = world.block(pos - IVec3::Y);
    if liquid.infinite && sources >= 2 && (below.is_solid() || below == liquid.source) {
        return liquid.source;
    }
    match strongest {
        Some(level) if level < liquid.reach => flowing(liquid, level + 1),
        _ => BlockId::AIR,
    }
}

/// Один шаг клетки: реакция лавы с водой, новое состояние течения, затем — вниз, а если
/// некуда, в стороны.
fn step(
    world: &mut World,
    pos: IVec3,
    loaded: &impl Fn(IVec3) -> bool,
    events: &mut Vec<LiquidEvent>,
) {
    let block = world.block(pos);
    let Some(liquid) = block.liquid() else {
        return;
    };
    // Лава рядом с водой (сбоку или под ней) застывает.
    if block.is_lava()
        && SIDES
            .iter()
            .chain(&[IVec3::Y])
            .any(|&offset| world.block(pos + offset).is_water())
    {
        world.set_block(pos, hardened(block));
        events.push(LiquidEvent::Hardened(pos));
        return;
    }
    let current = if block.is_liquid_source() {
        block
    } else {
        flow_state(world, pos, liquid)
    };
    if current != block {
        world.set_block(pos, current);
    }
    if current.liquid().is_none() {
        return;
    }

    let below = pos - IVec3::Y;
    if !loaded(below) {
        return;
    }
    let under = world.block(below);
    // Вниз: в свободную клетку — стекающей жидкостью; вода на лаву и лава на воду застывают.
    if current.is_water() && under.is_lava() {
        world.set_block(below, hardened(under));
        events.push(LiquidEvent::Hardened(below));
        return;
    }
    if current.is_lava() && under.is_water() {
        world.set_block(below, BlockId::STONE);
        events.push(LiquidEvent::Hardened(below));
        return;
    }
    if can_flow_into(under) {
        flow_into(world, below, falling(liquid), events);
        return;
    }
    // Над падающим потоком своей жидкости в стороны не растекается.
    if same(under, liquid) && !under.is_liquid_source() {
        return;
    }
    let next = spread_level(current) + 1;
    if next > liquid.reach {
        return;
    }
    let wanted = flowing(liquid, next);
    let toward = spread_sides(world, pos, liquid, loaded);
    for (index, side) in SIDES.into_iter().enumerate() {
        let target = pos + side;
        if !loaded(target) {
            continue;
        }
        let neighbor = world.block(target);
        if current.is_water() && neighbor.is_lava() {
            world.set_block(target, hardened(neighbor));
            events.push(LiquidEvent::Hardened(target));
        } else if can_flow_into(neighbor) {
            if toward & 1 << index != 0 {
                flow_into(world, target, wanted, events);
            }
        } else if same(neighbor, liquid)
            && !neighbor.is_liquid_source()
            && !is_falling(neighbor)
            && spread_level(neighbor) > next
        {
            world.set_block(target, wanted);
        }
    }
}

/// Сторона сетки поиска обрыва: клетки до `slope_find` от соседей `pos` (до 4 + 1 у воды).
const SLOPE_GRID: i32 = 2 * 5 + 1;

/// В какие стороны (биты по `SIDES`) растекаться над опорой: как в Minecraft — только к
/// ближайшему обрыву, куда жидкость сможет стечь, не дальше `slope_find` клеток по ровному
/// через клетки, которые она может занять; без обрыва рядом — во все стороны. Ищется,
/// только если хоть в одну сторону есть куда течь.
fn spread_sides(
    world: &World,
    pos: IVec3,
    liquid: &LiquidDef,
    loaded: &impl Fn(IVec3) -> bool,
) -> u8 {
    const ALL: u8 = 0b1111;
    let open = |cell: IVec3| loaded(cell) && can_flow_into(world.block(cell));
    if !SIDES.iter().any(|&side| open(pos + side)) {
        return ALL;
    }
    let reach = i32::from(liquid.slope_find).min(SLOPE_GRID / 2 - 1);
    // Клетки сетки: 0 — не проверена, 1 — занять нельзя, 2 — можно, 3 — можно, и под ней обрыв.
    let mut cells = [0u8; (SLOPE_GRID * SLOPE_GRID) as usize];
    let mut probe = |cell: IVec3| -> u8 {
        let local = cell - pos + IVec3::new(SLOPE_GRID / 2, 0, SLOPE_GRID / 2);
        let slot = &mut cells[(local.z * SLOPE_GRID + local.x) as usize];
        if *slot == 0 {
            let passable = loaded(cell) && {
                let block = world.block(cell);
                can_flow_into(block) || (same(block, liquid) && !block.is_liquid_source())
            };
            *slot = if !passable {
                1
            } else if open(cell - IVec3::Y) {
                3
            } else {
                2
            };
        }
        *slot
    };
    // Расстояние до обрыва от каждой стороны — поиск в ширину, назад через `pos` не ходит.
    let mut best = u8::MAX;
    let mut toward = 0;
    let mut frontier = Vec::new();
    let mut next = Vec::new();
    for (index, &side) in SIDES.iter().enumerate() {
        let start = pos + side;
        let mut seen = [false; (SLOPE_GRID * SLOPE_GRID) as usize];
        let mark = |seen: &mut [bool], cell: IVec3| {
            let local = cell - pos + IVec3::new(SLOPE_GRID / 2, 0, SLOPE_GRID / 2);
            std::mem::replace(&mut seen[(local.z * SLOPE_GRID + local.x) as usize], true)
        };
        mark(&mut seen, pos);
        mark(&mut seen, start);
        frontier.clear();
        frontier.push(start);
        let mut found = None;
        for distance in 0..=reach as u8 {
            if distance > best || frontier.is_empty() {
                break;
            }
            next.clear();
            for &cell in &frontier {
                match probe(cell) {
                    3 => found = Some(distance),
                    2 if found.is_none() => {
                        for &step in &SIDES {
                            let neighbor = cell + step;
                            let offset = neighbor - pos;
                            if offset.x.abs().max(offset.z.abs()) <= reach + 1
                                && !mark(&mut seen, neighbor)
                            {
                                next.push(neighbor);
                            }
                        }
                    }
                    _ => {}
                }
            }
            if found.is_some() {
                break;
            }
            std::mem::swap(&mut frontier, &mut next);
        }
        match found {
            Some(distance) if distance < best => {
                best = distance;
                toward = 1 << index;
            }
            Some(distance) if distance == best => toward |= 1 << index,
            _ => {}
        }
    }
    if toward == 0 { ALL } else { toward }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::block::{LAVA_LIQUID, WATER_LIQUID};

    /// Каменная площадка 31×31 на высоте 0.
    fn floor() -> World {
        let mut world = World::default();
        for x in -15..=15 {
            for z in -15..=15 {
                world.set_block(IVec3::new(x, 0, z), BlockId::STONE);
            }
        }
        world
    }

    /// Тики, пока жидкости не успокоятся: каждый тик изменения снова уведомляют соседей.
    fn settle(world: &mut World, liquids: &mut Liquids, ticks: u64) -> Vec<LiquidEvent> {
        world.record_changes();
        let mut events = Vec::new();
        for tick in 0..ticks {
            let changed = world.take_changes();
            liquids.notify(world, &changed, tick);
            events.extend(liquids.update(world, tick, |_| true));
        }
        events
    }

    fn place(world: &mut World, pos: IVec3, block: BlockId) {
        world.record_changes();
        world.set_block(pos, block);
    }

    #[test]
    fn water_spreads_seven_blocks_and_dries_without_source() {
        let mut world = floor();
        let mut liquids = Liquids::default();
        let source = IVec3::new(0, 1, 0);
        place(&mut world, source, BlockId::WATER);
        settle(&mut world, &mut liquids, 200);
        for distance in 1..=7 {
            let block = world.block(source + IVec3::X * distance);
            assert_eq!(block, flowing(&WATER_LIQUID, distance as u8), "{distance}");
        }
        assert_eq!(world.block(source + IVec3::X * 8), BlockId::AIR);
        // По диагонали — тоже по манхэттенскому расстоянию.
        assert_eq!(world.block(source + IVec3::new(3, 0, 4)), flowing(&WATER_LIQUID, 7));
        assert_eq!(liquids.schedule.len(), 0);

        place(&mut world, source, BlockId::AIR);
        settle(&mut world, &mut liquids, 300);
        for distance in 0..=8 {
            assert_eq!(world.block(source + IVec3::X * distance), BlockId::AIR);
        }
    }

    #[test]
    fn water_falls_down_a_shaft_and_spreads_at_the_bottom() {
        let mut world = floor();
        let mut liquids = Liquids::default();
        // Колонна-уступ: источник на столбе высотой 4 над площадкой.
        for y in 1..=4 {
            world.set_block(IVec3::new(0, y, 0), BlockId::STONE);
        }
        place(&mut world, IVec3::new(0, 5, 0), BlockId::WATER);
        settle(&mut world, &mut liquids, 400);
        // Течение ушло со столба и стекает вниз во всю высоту.
        assert_eq!(world.block(IVec3::new(1, 5, 0)), flowing(&WATER_LIQUID, 1));
        assert!(is_falling(world.block(IVec3::new(1, 3, 0))));
        // Внизу растекается заново, начиная с первого уровня.
        assert_eq!(world.block(IVec3::new(2, 1, 0)), flowing(&WATER_LIQUID, 1));
    }

    #[test]
    fn water_on_flat_ground_flows_only_toward_the_nearest_drop() {
        let mut world = floor();
        let mut liquids = Liquids::default();
        // Яма в трёх клетках по +X и подальше — в пяти по −Z (дальше, чем ищет вода).
        world.set_block(IVec3::new(3, 0, 0), BlockId::AIR);
        world.set_block(IVec3::new(0, 0, -5), BlockId::AIR);
        place(&mut world, IVec3::new(0, 1, 0), BlockId::WATER);
        settle(&mut world, &mut liquids, 200);
        assert_eq!(world.block(IVec3::new(1, 1, 0)), flowing(&WATER_LIQUID, 1));
        assert!(is_falling(world.block(IVec3::new(3, 0, 0))));
        // К другим сторонам не течёт.
        for side in [IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
            assert_eq!(world.block(IVec3::new(0, 1, 0) + side), BlockId::AIR, "{side}");
        }
        // Без ямы рядом — во все стороны.
        let mut world = floor();
        let mut liquids = Liquids::default();
        world.set_block(IVec3::new(0, 0, -6), BlockId::AIR);
        place(&mut world, IVec3::new(0, 1, 0), BlockId::WATER);
        settle(&mut world, &mut liquids, 200);
        for side in SIDES {
            assert_eq!(world.block(IVec3::new(0, 1, 0) + side), flowing(&WATER_LIQUID, 1));
        }
    }

    #[test]
    fn two_water_sources_make_a_third() {
        let mut world = floor();
        let mut liquids = Liquids::default();
        // Канава 3×1 с бортами.
        for x in -2..=2 {
            world.set_block(IVec3::new(x, 1, 1), BlockId::STONE);
            world.set_block(IVec3::new(x, 1, -1), BlockId::STONE);
        }
        world.set_block(IVec3::new(-2, 1, 0), BlockId::STONE);
        world.set_block(IVec3::new(2, 1, 0), BlockId::STONE);
        place(&mut world, IVec3::new(-1, 1, 0), BlockId::WATER);
        place(&mut world, IVec3::new(1, 1, 0), BlockId::WATER);
        settle(&mut world, &mut liquids, 100);
        assert_eq!(world.block(IVec3::new(0, 1, 0)), BlockId::WATER);
    }

    #[test]
    fn lava_spreads_three_blocks_slowly_and_hardens_next_to_water() {
        let mut world = floor();
        let mut liquids = Liquids::default();
        let source = IVec3::new(0, 1, 0);
        place(&mut world, source, BlockId::LAVA);
        // За 25 тиков лава ещё не шагнула (период 30).
        settle(&mut world, &mut liquids, 25);
        assert_eq!(world.block(source + IVec3::X), BlockId::AIR);
        settle(&mut world, &mut liquids, 400);
        assert_eq!(world.block(source + IVec3::X * 3), flowing(&LAVA_LIQUID, 3));
        assert_eq!(world.block(source + IVec3::X * 4), BlockId::AIR);

        // Вода рядом с течением — булыжник, рядом с источником — обсидиан.
        place(&mut world, source + IVec3::new(4, 0, 0), BlockId::WATER);
        place(&mut world, source + IVec3::new(0, 0, 3), BlockId::WATER);
        let events = settle(&mut world, &mut liquids, 400);
        assert!(events.iter().any(|event| matches!(event, LiquidEvent::Hardened(_))));
        assert_eq!(world.block(source + IVec3::X * 3), BlockId::COBBLESTONE);
        place(&mut world, source + IVec3::Y, BlockId::WATER);
        settle(&mut world, &mut liquids, 100);
        assert_eq!(world.block(source), BlockId::OBSIDIAN);
    }

    #[test]
    fn current_points_away_from_the_source() {
        let mut world = floor();
        let mut liquids = Liquids::default();
        place(&mut world, IVec3::new(0, 1, 0), BlockId::WATER);
        settle(&mut world, &mut liquids, 200);
        assert_eq!(current(&world, IVec3::new(0, 1, 0)), Vec3::ZERO);
        assert_eq!(current(&world, IVec3::new(3, 1, 0)), Vec3::X);
        assert_eq!(current(&world, IVec3::new(0, 1, -2)), Vec3::NEG_Z);
    }

    #[test]
    fn water_washes_away_torches_and_flowers() {
        let mut world = floor();
        let mut liquids = Liquids::default();
        world.set_block(IVec3::new(2, 1, 0), BlockId::TORCH);
        world.set_block(IVec3::new(-2, 1, 0), BlockId::YELLOW_FLOWER);
        place(&mut world, IVec3::new(0, 1, 0), BlockId::WATER);
        let events = settle(&mut world, &mut liquids, 200);
        assert!(events.contains(&LiquidEvent::Washed(IVec3::new(2, 1, 0), BlockId::TORCH)));
        assert!(events.contains(&LiquidEvent::Washed(
            IVec3::new(-2, 1, 0),
            BlockId::YELLOW_FLOWER
        )));
        assert!(world.block(IVec3::new(2, 1, 0)).is_water());
    }
}
