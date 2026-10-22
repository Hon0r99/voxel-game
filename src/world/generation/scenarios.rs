//! Сценарии клетки построек: к основной постройке добавляются связанные части, из которых
//! складывается история места, — шахта отшельника под хижиной (ствол с лестницей, штрек,
//! подземелье), застава (развалины у сторожевой башни и тропа между ними), подвал под
//! развалинами (в болоте и джунглях — затопленный). Части лежат в
//! своей клетке, поэтому столбцу и дереву хватает проверить одну клетку. Всё — чистые
//! функции seed и клетки. Устройство — docs/structures.md.

use glam::{IVec2, IVec3};

use super::{
    ColumnBuilder, TerrainGenerator,
    structures::{
        BlockAccess, CLEARANCE, Placement, STRUCTURE_CELL, STRUCTURE_KINDS, Site, Siting,
    },
};
use crate::world::{
    WORLD_MIN_Y,
    block::{BlockId, Facing},
    generation::Biome,
    noise::{derive_seed, hash2},
    structure::Rotation,
};

/// Доля хижин с шахтой и башен с заставой.
const MINE_CHANCE: f32 = 0.6;
const OUTPOST_CHANCE: f32 = 0.75;
/// Доля развалин с подвалом.
const CELLAR_CHANCE: f32 = 0.6;
/// Подвал: стены — кольцо на столько блоков внутрь от края следа развалин (9×9), высота
/// комнаты с полом.
const CELLAR_INSET: i32 = 1;
const CELLAR_HEIGHT: i32 = 4;
/// Ствол шахты — на столько блоков к западу от хижины.
const SHAFT_OFFSET: i32 = 3;
/// Подземелье шахты — глубже пола хижины на столько блоков и ещё до `MINE_EXTRA_DEPTH`.
const MINE_DEPTH: i32 = 22;
const MINE_EXTRA_DEPTH: u64 = 14;
/// Ниже этой высоты подземелье шахты не ставится (там лава).
const MINE_MIN_Y: i32 = WORLD_MIN_Y + 16;
/// Длина штрека от ствола до стены подземелья (последний блок — сама стена).
const TUNNEL_LENGTH: i32 = 3;
/// Развалины заставы — на столько блоков от башни (плюс разброс), не ближе `OUTPOST_GAP`
/// к её следу.
const OUTPOST_DISTANCE: i32 = 24;
const OUTPOST_GAP: i32 = 4;
/// Полуширина тропы; деревья не растут ближе `TRAIL_CLEAR`.
const TRAIL_HALF_WIDTH: f32 = 0.9;
const TRAIL_CLEAR: f32 = 2.5;
/// Направления от башни к развалинам (диагонали — 7/10 длины).
const DIRECTIONS: [(i32, i32); 8] = [
    (10, 0),
    (7, 7),
    (0, 10),
    (-7, 7),
    (-10, 0),
    (-7, -7),
    (0, -10),
    (7, -7),
];

/// Виды, у которых сундуки хранят набросок карты с соседней постройкой.
const LEAD_KINDS: &[&str] = &["ruins", "watchtower"];
/// Набросок ищет постройку не дальше стольких клеток сетки.
const LEAD_CELLS: i32 = 4;

/// Индекс вида постройки по имени.
fn kind_index(name: &str) -> usize {
    STRUCTURE_KINDS
        .iter()
        .position(|kind| kind.name == name)
        .unwrap_or_else(|| panic!("нет вида постройки {name}"))
}

/// Раскладка сценария только по хешу клетки (без рельефа) — для дешёвых проверок.
#[derive(Clone, Copy, Debug)]
pub(super) enum Layout {
    /// Ствол у хижины и подземелье под ним.
    Mine { shaft: IVec2, dungeon: Site },
    /// Развалины у башни и тропа от середины башни к их середине.
    Outpost { ruins: Site, trail: (IVec2, IVec2) },
    /// Подвал под развалинами (основной постройкой клетки).
    Cellar { ruins: Site },
}

impl Layout {
    /// Прямоугольник `[min, max)` (x, z), который могут задеть части сценария.
    fn bounds(&self) -> (IVec2, IVec2) {
        match self {
            Self::Mine { shaft, dungeon } => (
                (*shaft - IVec2::splat(3)).min(dungeon.corner),
                (*shaft + IVec2::splat(4)).max(dungeon.corner + dungeon.size),
            ),
            Self::Cellar { ruins } => (ruins.corner, ruins.corner + ruins.size),
            Self::Outpost { ruins, trail } => {
                let pad = IVec2::splat(TRAIL_CLEAR.ceil() as i32);
                (
                    ruins.corner.min(trail.0.min(trail.1) - pad),
                    (ruins.corner + ruins.size).max(trail.0.max(trail.1) + pad + IVec2::ONE),
                )
            }
        }
    }

    /// Части сценария задевают столбцы `[min, max)`.
    pub(super) fn touches(&self, min: IVec2, max: IVec2) -> bool {
        let (low, high) = self.bounds();
        low.cmplt(max).all() && high.cmpgt(min).all()
    }

    /// Угол хоть одной части на поверхности проходит проверку `inside`.
    pub(super) fn parts_inside(&self, inside: &dyn Fn(IVec2) -> bool) -> bool {
        match self {
            Self::Mine { .. } | Self::Cellar { .. } => false,
            Self::Outpost { ruins, .. } => inside(ruins.corner),
        }
    }

    /// Точка у частей сценария на поверхности: деревья и декор здесь не растут.
    pub(super) fn near_surface(&self, x: i32, z: i32) -> bool {
        match self {
            Self::Mine { shaft, .. } => {
                (x - shaft.x).abs() <= SHAFT_OFFSET && (z - shaft.y).abs() <= SHAFT_OFFSET
            }
            Self::Outpost { ruins, trail } => {
                ruins.covers(x, z, CLEARANCE) || trail_distance(*trail, x, z) <= TRAIL_CLEAR
            }
            // Подвал под основной постройкой — её след и так свободен.
            Self::Cellar { .. } => false,
        }
    }
}

/// Расстояние от середины столбца до отрезка тропы.
fn trail_distance((from, to): (IVec2, IVec2), x: i32, z: i32) -> f32 {
    let a = from.as_vec2() + 0.5;
    let b = to.as_vec2() + 0.5;
    let p = glam::Vec2::new(x as f32 + 0.5, z as f32 + 0.5);
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
    (p - (a + ab * t)).length()
}

/// Что ещё строится в клетке, кроме шаблонов.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Feature {
    /// Ствол с лестницей от поверхности `top` до пола подземелья `floor` и штрек к нему.
    Mine { shaft: IVec2, top: i32, floor: i32 },
    /// Тропа из гравия и старого булыжника.
    Trail { from: IVec2, to: IVec2 },
    /// Подвал под развалинами с углом следа `corner` и полом развалин на `floor`: лестница
    /// через пол, сундук в дальнем углу; `flooded` — залит водой.
    Cellar {
        corner: IVec2,
        floor: i32,
        flooded: bool,
    },
}

impl Feature {
    /// Сундук части (подвала) в `pos`.
    pub(super) fn chest(&self) -> Option<IVec3> {
        match *self {
            Feature::Cellar { corner, floor, .. } => Some(cellar_chest(corner, floor)),
            _ => None,
        }
    }
}

/// Сундук подвала: в дальнем от лестницы углу, на полу.
fn cellar_chest(corner: IVec2, floor: i32) -> IVec3 {
    let far = CELLAR_INSET + 5;
    IVec3::new(corner.x + far, floor - CELLAR_HEIGHT + 1, corner.y + far)
}

/// Всё, что генератор ставит в клетке: части-шаблоны (первая — основная) и прочее.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CellPlan {
    pub parts: Vec<Placement>,
    pub features: Vec<Feature>,
}

impl TerrainGenerator {
    /// Точка у частей плана на поверхности, кроме основной (её проверяет вызывающий):
    /// деревья и декор здесь не растут.
    pub(super) fn near_scenario(&self, plan: &CellPlan, x: i32, z: i32) -> bool {
        plan.features.iter().any(|feature| match *feature {
            Feature::Mine { shaft, .. } => {
                (x - shaft.x).abs() <= SHAFT_OFFSET && (z - shaft.y).abs() <= SHAFT_OFFSET
            }
            Feature::Trail { from, to } => trail_distance((from, to), x, z) <= TRAIL_CLEAR,
            Feature::Cellar { .. } => false,
        }) || plan.parts.iter().skip(1).any(|part| {
            let size = self.structures.template(part.kind, part.rotation).size();
            let site = Site {
                kind: part.kind,
                rotation: part.rotation,
                corner: IVec2::new(part.origin.x, part.origin.z),
                size: IVec2::new(size.x, size.z),
            };
            matches!(STRUCTURE_KINDS[part.kind].siting, Siting::Surface { .. })
                && site.covers(x, z, CLEARANCE)
        })
    }

    /// Раскладка сценария клетки по её основной постройке `site` — только хеш.
    pub(super) fn scenario_layout(&self, site: &Site, cell: IVec2) -> Option<Layout> {
        let hash = hash2(derive_seed(self.seed, 610), cell.x, cell.y);
        let roll = (hash & 0xffff) as f32 / 65535.0;
        let cell_min = cell * STRUCTURE_CELL;
        let fits = |part: &Site, margin: i32| {
            part.corner.cmpge(cell_min + margin).all()
                && (part.corner + part.size)
                    .cmple(cell_min + STRUCTURE_CELL - margin)
                    .all()
        };
        match STRUCTURE_KINDS[site.kind].name {
            "hut" if roll < MINE_CHANCE => {
                let shaft = IVec2::new(
                    site.corner.x - SHAFT_OFFSET,
                    site.corner.y + site.size.y / 2,
                );
                let kind = kind_index("dungeon");
                let size = self.structures.template(kind, Rotation(0)).size();
                let dungeon = Site {
                    kind,
                    rotation: Rotation(0),
                    corner: IVec2::new(shaft.x - size.x / 2, shaft.y + TUNNEL_LENGTH),
                    size: IVec2::new(size.x, size.z),
                };
                fits(&dungeon, 0).then_some(Layout::Mine { shaft, dungeon })
            }
            "watchtower" if roll < OUTPOST_CHANCE => {
                let kind = kind_index("ruins");
                let rotation = Rotation(((hash >> 16) & 3) as u8);
                let size = self.structures.template(kind, rotation).size();
                let size = IVec2::new(size.x, size.z);
                let (dx, dz) = DIRECTIONS[((hash >> 20) % 8) as usize];
                let distance = OUTPOST_DISTANCE + ((hash >> 24) % 10) as i32;
                let tower = site.corner + site.size / 2;
                let center = tower + IVec2::new(dx, dz) * distance / 10;
                let low = cell_min + CLEARANCE;
                let high = cell_min + STRUCTURE_CELL - CLEARANCE - size;
                let corner = (center - size / 2).clamp(low, high);
                let ruins = Site {
                    kind,
                    rotation,
                    corner,
                    size,
                };
                // Развалины не налезают на башню.
                let gap = IVec2::splat(OUTPOST_GAP);
                let apart = (corner + size).cmple(site.corner - gap).any()
                    || corner.cmpge(site.corner + site.size + gap).any();
                (fits(&ruins, CLEARANCE) && apart).then_some(Layout::Outpost {
                    ruins,
                    trail: (tower, corner + size / 2),
                })
            }
            "ruins" if roll < CELLAR_CHANCE => Some(Layout::Cellar { ruins: *site }),
            _ => None,
        }
    }

    /// Основная постройка клетки и части её сценария, если место им подходит.
    pub(super) fn cell_plan(&self, cell_x: i32, cell_z: i32) -> Option<CellPlan> {
        let primary = self.structure_in_cell(cell_x, cell_z)?;
        let mut plan = CellPlan {
            parts: vec![primary],
            features: Vec::new(),
        };
        let site = self.structure_site(cell_x, cell_z)?;
        let cell = IVec2::new(cell_x, cell_z);
        match self.scenario_layout(&site, cell) {
            Some(Layout::Mine { shaft, dungeon }) => {
                let (top, _, water) = self.terrain(shaft.x, shaft.y);
                let hash = hash2(derive_seed(self.seed, 611), cell_x, cell_z);
                let floor =
                    primary.origin.y.min(top) - MINE_DEPTH - (hash % MINE_EXTRA_DEPTH) as i32;
                let center = dungeon.corner + dungeon.size / 2;
                let (above, _, _) = self.terrain(center.x, center.y);
                let height = self
                    .structures
                    .template(dungeon.kind, dungeon.rotation)
                    .size()
                    .y;
                if top >= water && floor >= MINE_MIN_Y && floor + height + 4 <= above {
                    plan.parts.push(Placement {
                        kind: dungeon.kind,
                        rotation: dungeon.rotation,
                        origin: IVec3::new(dungeon.corner.x, floor, dungeon.corner.y),
                    });
                    plan.features.push(Feature::Mine { shaft, top, floor });
                }
            }
            Some(Layout::Outpost { ruins, trail }) => {
                let Siting::Surface { max_drop } = STRUCTURE_KINDS[ruins.kind].siting else {
                    return Some(plan);
                };
                if let Some(floor) = self.surface_floor(&ruins, max_drop) {
                    let ground = self.structures.template(ruins.kind, ruins.rotation).ground;
                    plan.parts.push(Placement {
                        kind: ruins.kind,
                        rotation: ruins.rotation,
                        origin: IVec3::new(ruins.corner.x, floor - ground, ruins.corner.y),
                    });
                    plan.features.push(Feature::Trail {
                        from: trail.0,
                        to: trail.1,
                    });
                }
            }
            Some(Layout::Cellar { ruins }) => {
                let ground = self.structures.template(ruins.kind, ruins.rotation).ground;
                let floor = primary.origin.y + ground;
                let center = ruins.corner + ruins.size / 2;
                let flooded = matches!(self.biome_at(center.x, center.y), Biome::Swamp | Biome::Jungle);
                if floor - CELLAR_HEIGHT > MINE_MIN_Y {
                    plan.features.push(Feature::Cellar {
                        corner: ruins.corner,
                        floor,
                        flooded,
                    });
                }
            }
            None => {}
        }
        Some(plan)
    }

    /// Ствол, штрек и тропы плана в столбцах `[min, max)` — после шаблонов (штрек пробивает
    /// стену подземелья).
    pub(super) fn build_features(
        &self,
        plan: &CellPlan,
        columns: (IVec2, IVec2),
        column: &mut ColumnBuilder,
    ) {
        for feature in &plan.features {
            match *feature {
                Feature::Mine { shaft, top, floor } => {
                    self.build_mine(shaft, top, floor, columns, column);
                }
                Feature::Trail { from, to } => {
                    self.build_trail(plan, (from, to), columns, column);
                }
                Feature::Cellar {
                    corner,
                    floor,
                    flooded,
                } => self.build_cellar(corner, floor, flooded, columns, column),
            }
        }
    }

    fn build_mine(
        &self,
        shaft: IVec2,
        top: i32,
        floor: i32,
        (min, max): (IVec2, IVec2),
        access: &mut dyn BlockAccessDyn,
    ) {
        let inside =
            |pos: IVec3| (min.x..max.x).contains(&pos.x) && (min.y..max.y).contains(&pos.z);
        let ore_seed = derive_seed(self.seed, 612);
        // Не твёрдое (воздух пещеры, вода) вокруг ствола и штрека — булыжник; камень стен
        // местами — руда: шахту копали не зря.
        let line = |pos: IVec3, access: &mut dyn BlockAccessDyn| {
            if !inside(pos) {
                return;
            }
            match access.get_dyn(pos) {
                Some(BlockId::STONE) => {
                    let roll = hash2(ore_seed ^ pos.y as u64, pos.x, pos.z) % 23;
                    let ore = match roll {
                        0 | 1 => Some(BlockId::IRON_ORE),
                        2 if pos.y < 40 => Some(BlockId::GOLD_ORE),
                        3..=5 => Some(BlockId::COAL_ORE),
                        _ => None,
                    };
                    if let Some(ore) = ore {
                        access.set_dyn(pos, ore);
                    }
                }
                Some(block) if block.def().solid => {}
                _ => access.set_dyn(pos, BlockId::COBBLESTONE),
            }
        };
        let tunnel = |y: i32| y <= floor + 2;
        for y in floor + 1..=top {
            for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                let pos = IVec3::new(shaft.x + dx, y, shaft.y + dz);
                if dz == 1 && tunnel(y) {
                    continue;
                }
                if y == top {
                    // Край ствола на поверхности — старая кладка.
                    if inside(pos) {
                        access.set_dyn(pos, BlockId::MOSSY_COBBLESTONE);
                    }
                    continue;
                }
                line(pos, access);
            }
            let pos = IVec3::new(shaft.x, y, shaft.y);
            if inside(pos) {
                access.set_dyn(pos, BlockId::ladder(Facing::East));
            }
        }
        line(IVec3::new(shaft.x, floor, shaft.y), access);
        // Штрек на юг до подземелья: проход в два блока, стены, пол и потолок.
        for step in 1..=TUNNEL_LENGTH {
            let z = shaft.y + step;
            for y in floor + 1..=floor + 2 {
                let pos = IVec3::new(shaft.x, y, z);
                if inside(pos) {
                    access.set_dyn(pos, BlockId::AIR);
                }
            }
            if step < TUNNEL_LENGTH {
                for pos in [
                    IVec3::new(shaft.x, floor, z),
                    IVec3::new(shaft.x, floor + 3, z),
                    IVec3::new(shaft.x - 1, floor + 1, z),
                    IVec3::new(shaft.x - 1, floor + 2, z),
                    IVec3::new(shaft.x + 1, floor + 1, z),
                    IVec3::new(shaft.x + 1, floor + 2, z),
                ] {
                    line(pos, access);
                }
            }
        }
        // Остывшее кострище у ствола — здесь кто-то жил.
        let camp = IVec2::new(shaft.x - 2, shaft.y + 2);
        for y in (top - 4..=top + 4).rev() {
            let pos = IVec3::new(camp.x, y, camp.y);
            if !inside(pos) {
                break;
            }
            match access.get_dyn(pos) {
                Some(BlockId::AIR) => continue,
                Some(block) if block.def().solid && !block.def().shape.is_ground_cover() => {
                    access.set_dyn(pos + IVec3::Y, BlockId::CAMPFIRE_OFF);
                    break;
                }
                _ => break,
            }
        }
    }

    /// Подвал: кольцо стен, пол и потолок из старой кладки, внутри вода или воздух,
    /// лестница от пола развалин вниз у западной стены, сундук в дальнем углу; в сухом —
    /// осыпь гравия.
    fn build_cellar(
        &self,
        corner: IVec2,
        floor: i32,
        flooded: bool,
        (min, max): (IVec2, IVec2),
        access: &mut impl BlockAccess,
    ) {
        let inside =
            |pos: IVec3| (min.x..max.x).contains(&pos.x) && (min.y..max.y).contains(&pos.z);
        let masonry = derive_seed(self.seed, 614);
        let stone = |pos: IVec3| {
            if hash2(masonry ^ pos.y as u64, pos.x, pos.z).is_multiple_of(3) {
                BlockId::MOSSY_COBBLESTONE
            } else {
                BlockId::COBBLESTONE
            }
        };
        let (low, high) = (CELLAR_INSET, CELLAR_INSET + 6);
        let bottom = floor - CELLAR_HEIGHT;
        let ladder = IVec2::new(corner.x + low + 1, corner.y + (low + high) / 2);
        for dz in low..=high {
            for dx in low..=high {
                let (x, z) = (corner.x + dx, corner.y + dz);
                let wall = dx == low || dx == high || dz == low || dz == high;
                for y in bottom..=floor {
                    let pos = IVec3::new(x, y, z);
                    if !inside(pos) {
                        continue;
                    }
                    let block = if y == floor {
                        // Потолок — пол развалин; дыры и сыпучее над комнатой заделаны.
                        match access.get(pos) {
                            Some(block) if block.def().solid => continue,
                            _ if wall => continue,
                            _ => stone(pos),
                        }
                    } else if wall || y == bottom {
                        stone(pos)
                    } else if flooded {
                        BlockId::WATER
                    } else {
                        BlockId::AIR
                    };
                    access.set(pos, block);
                }
            }
        }
        for y in bottom + 1..=floor {
            let pos = IVec3::new(ladder.x, y, ladder.y);
            if inside(pos) {
                access.set(pos, BlockId::ladder(Facing::East));
            }
        }
        let chest = cellar_chest(corner, floor);
        if inside(chest) {
            access.set(chest, BlockId::CHEST);
        }
        if !flooded {
            for (dx, dz) in [(4, 1), (5, 2), (5, 1)] {
                let pos = IVec3::new(corner.x + low + dx, bottom + 1, corner.y + low + dz);
                if inside(pos) {
                    access.set(pos, BlockId::GRAVEL);
                }
            }
        }
    }

    fn build_trail(
        &self,
        plan: &CellPlan,
        trail: (IVec2, IVec2),
        (min, max): (IVec2, IVec2),
        access: &mut impl BlockAccess,
    ) {
        let low = trail.0.min(trail.1).max(min) - IVec2::ONE;
        let high = (trail.0.max(trail.1) + IVec2::splat(2)).min(max);
        let footprints: Vec<(IVec2, IVec2)> = plan
            .parts
            .iter()
            .map(|part| {
                let size = self.structures.template(part.kind, part.rotation).size();
                let corner = IVec2::new(part.origin.x, part.origin.z);
                (corner, corner + IVec2::new(size.x, size.z))
            })
            .collect();
        let paving = derive_seed(self.seed, 613);
        for z in low.y.max(min.y)..high.y {
            for x in low.x.max(min.x)..high.x {
                if trail_distance(trail, x, z) > TRAIL_HALF_WIDTH {
                    continue;
                }
                let point = IVec2::new(x, z);
                if footprints
                    .iter()
                    .any(|(a, b)| point.cmpge(*a).all() && point.cmplt(*b).all())
                {
                    continue;
                }
                let (height, _, water) = self.terrain(x, z);
                if height < water {
                    continue;
                }
                // Верх столбца рядом с высотой рельефа (на уступах склона он ниже).
                for y in (height - 4..=height + 2).rev() {
                    let pos = IVec3::new(x, y, z);
                    match access.get(pos) {
                        Some(BlockId::AIR) => continue,
                        Some(
                            BlockId::GRASS
                            | BlockId::DIRT
                            | BlockId::PODZOL
                            | BlockId::DRY_GRASS
                            | BlockId::SAND
                            | BlockId::RED_SAND
                            | BlockId::MUD,
                        ) => {
                            let old = hash2(paving, x, z).is_multiple_of(7);
                            let block = if old {
                                BlockId::MOSSY_COBBLESTONE
                            } else {
                                BlockId::GRAVEL
                            };
                            access.set(pos, block);
                            break;
                        }
                        _ => break,
                    }
                }
            }
        }
    }

    /// Набросок карты из сундука `pos`: у развалин и башен — середина ближайшей постройки на
    /// поверхности в соседних клетках (не дальше `LEAD_CELLS`).
    pub fn structure_lead(&self, pos: IVec3) -> Option<IVec2> {
        let part = self.storage_part(pos)?;
        if !LEAD_KINDS.contains(&STRUCTURE_KINDS[part.kind].name) {
            return None;
        }
        let own = IVec2::new(pos.x, pos.z).div_euclid(IVec2::splat(STRUCTURE_CELL));
        let reach = IVec2::splat(LEAD_CELLS * STRUCTURE_CELL);
        let here = IVec2::new(pos.x, pos.z);
        let base = own * STRUCTURE_CELL;
        self.structure_marks(base - reach, base + STRUCTURE_CELL + reach)
            .into_iter()
            .map(|(_, center)| center)
            .filter(|center| center.div_euclid(IVec2::splat(STRUCTURE_CELL)) != own)
            .min_by_key(|center| {
                let offset = (*center - here).as_i64vec2();
                (
                    offset.x * offset.x + offset.y * offset.y,
                    center.x,
                    center.y,
                )
            })
    }
}

/// `BlockAccess` без обобщения — для замыканий в `build_mine`.
trait BlockAccessDyn {
    fn get_dyn(&self, pos: IVec3) -> Option<BlockId>;
    fn set_dyn(&mut self, pos: IVec3, block: BlockId);
}

impl<T: BlockAccess> BlockAccessDyn for T {
    fn get_dyn(&self, pos: IVec3) -> Option<BlockId> {
        self.get(pos)
    }

    fn set_dyn(&mut self, pos: IVec3, block: BlockId) {
        self.set(pos, block);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::world::chunk::{CHUNK_SIZE, Chunk, ChunkPos};

    /// Блоки сгенерированных столбцов вокруг прямоугольника `[min, max]` (x, z).
    struct Area {
        chunks: HashMap<ChunkPos, Chunk>,
    }

    impl Area {
        fn generate(generator: &TerrainGenerator, min: IVec2, max: IVec2) -> Self {
            let side = CHUNK_SIZE as i32;
            let mut chunks = HashMap::new();
            for cz in min.y.div_euclid(side)..=max.y.div_euclid(side) {
                for cx in min.x.div_euclid(side)..=max.x.div_euclid(side) {
                    chunks.extend(generator.generate_column(cx, cz));
                }
            }
            Self { chunks }
        }

        fn block(&self, pos: IVec3) -> BlockId {
            let (chunk, local) = ChunkPos::split(pos);
            self.chunks
                .get(&chunk)
                .map_or(BlockId::AIR, |chunk| chunk.get_local(local))
        }
    }

    /// Первые планы клеток с шахтой и с заставой в области.
    fn find_plans(generator: &TerrainGenerator) -> (CellPlan, CellPlan) {
        let mut mine = None;
        let mut outpost = None;
        for cell_z in -20..20 {
            for cell_x in -20..20 {
                let Some(plan) = generator.cell_plan(cell_x, cell_z) else {
                    continue;
                };
                for feature in &plan.features {
                    match feature {
                        Feature::Mine { .. } if mine.is_none() => mine = Some(plan.clone()),
                        Feature::Trail { .. } if outpost.is_none() => {
                            outpost = Some(plan.clone());
                        }
                        _ => {}
                    }
                }
            }
        }
        (
            mine.expect("шахта в области"),
            outpost.expect("застава в области"),
        )
    }

    #[test]
    fn ruins_cellar_has_a_ladder_and_a_chest_and_floods_in_swamps() {
        let generator = TerrainGenerator::new(42);
        let mut seen = [false; 2];
        'cells: for cell_z in -30..30 {
            for cell_x in -30..30 {
                let Some(plan) = generator.cell_plan(cell_x, cell_z) else {
                    continue;
                };
                let Some(&Feature::Cellar {
                    corner,
                    floor,
                    flooded,
                }) = plan.features.first()
                else {
                    continue;
                };
                if seen[usize::from(flooded)] {
                    continue;
                }
                seen[usize::from(flooded)] = true;
                let area = Area::generate(&generator, corner, corner + IVec2::splat(9));
                let ladder = IVec2::new(corner.x + 2, corner.y + 4);
                for y in floor - CELLAR_HEIGHT + 1..=floor {
                    let block = area.block(IVec3::new(ladder.x, y, ladder.y));
                    assert_eq!(block.base(), BlockId::LADDER, "лестница на {y}");
                }
                let chest = cellar_chest(corner, floor);
                assert_eq!(area.block(chest), BlockId::CHEST);
                assert!(generator.structure_loot(chest).is_some_and(|loot| !loot.is_empty()));
                let room = IVec3::new(corner.x + 4, floor - 2, corner.y + 4);
                let expected = if flooded { BlockId::WATER } else { BlockId::AIR };
                assert_eq!(area.block(room), expected);
                // Стены держат воду: кольцо вокруг комнаты твёрдое.
                for y in floor - CELLAR_HEIGHT..floor {
                    let wall = IVec3::new(corner.x + 1, y, corner.y + 5);
                    assert!(area.block(wall).def().solid, "стена {wall}");
                }
                if seen == [true; 2] {
                    break 'cells;
                }
            }
        }
        assert!(seen[0], "сухой подвал в области");
        assert!(seen[1], "затопленный подвал в области");
    }

    #[test]
    fn mine_shaft_leads_from_surface_into_dungeon() {
        let generator = TerrainGenerator::new(42);
        let (plan, _) = find_plans(&generator);
        assert_eq!(plan.parts.len(), 2);
        let Feature::Mine { shaft, top, floor } = plan.features[0] else {
            unreachable!()
        };
        let dungeon = plan.parts[1];
        assert_eq!(STRUCTURE_KINDS[dungeon.kind].name, "dungeon");
        assert_eq!(dungeon.origin.y, floor);
        let area = Area::generate(
            &generator,
            shaft - IVec2::splat(4),
            shaft + IVec2::new(4, 14),
        );
        // Лестница от поверхности до дна, над ней — открыто.
        for y in floor + 1..=top {
            let block = area.block(IVec3::new(shaft.x, y, shaft.y));
            assert_eq!(block.base(), BlockId::LADDER, "ствол на высоте {y}");
            let wall = area.block(IVec3::new(shaft.x - 1, y, shaft.y));
            assert!(wall.def().solid, "лестница держится за стену на {y}");
        }
        assert!(
            !area
                .block(IVec3::new(shaft.x, top + 1, shaft.y))
                .def()
                .solid
        );
        // Штрек на два блока ведёт в комнату подземелья.
        for step in 1..=TUNNEL_LENGTH + 1 {
            for y in floor + 1..=floor + 2 {
                let pos = IVec3::new(shaft.x, y, shaft.y + step);
                assert_eq!(area.block(pos), BlockId::AIR, "проход в {pos}");
            }
        }
        // Сундуки подземелья шахты с добычей.
        let template = generator.structure_template(dungeon.kind, dungeon.rotation);
        let chests: Vec<IVec3> = template
            .blocks()
            .filter(|(_, block)| *block == BlockId::CHEST)
            .map(|(pos, _)| dungeon.origin + pos)
            .collect();
        assert!(!chests.is_empty());
        for chest in chests {
            assert_eq!(area.block(chest), BlockId::CHEST);
            assert!(
                generator
                    .structure_loot(chest)
                    .is_some_and(|loot| !loot.is_empty())
            );
        }
    }

    #[test]
    fn outpost_has_ruins_and_a_trail_without_trees() {
        let generator = TerrainGenerator::new(42);
        let (_, plan) = find_plans(&generator);
        let tower = plan.parts[0];
        let ruins = plan.parts[1];
        assert_eq!(STRUCTURE_KINDS[tower.kind].name, "watchtower");
        assert_eq!(STRUCTURE_KINDS[ruins.kind].name, "ruins");
        let Feature::Trail { from, to } = plan.features[0] else {
            unreachable!()
        };
        let area = Area::generate(
            &generator,
            from.min(to) - IVec2::splat(8),
            from.max(to) + IVec2::splat(8),
        );
        let template = generator.structure_template(ruins.kind, ruins.rotation);
        for (pos, block) in template.blocks() {
            let world = area.block(ruins.origin + pos);
            let covered = block == BlockId::AIR
                && (world.def().shape.is_ground_cover() || world.snow_layer_eighths().is_some());
            assert!(
                world == block || covered,
                "развалины: {world:?} вместо {block:?}"
            );
        }
        // Тропа вымощена хотя бы на половине пути.
        let mut paved = 0;
        let mut total = 0;
        let steps = (to - from).abs().max_element();
        for step in 0..=steps {
            let point = from + (to - from) * step / steps.max(1);
            let (height, _, _) = generator.terrain(point.x, point.y);
            let column: Vec<BlockId> = (height - 4..=height + 12)
                .map(|y| area.block(IVec3::new(point.x, y, point.y)))
                .collect();
            if generator.near_scenario(&plan, point.x, point.y) {
                total += 1;
                if column
                    .iter()
                    .any(|block| matches!(*block, BlockId::GRAVEL | BlockId::MOSSY_COBBLESTONE))
                {
                    paved += 1;
                }
            }
            // Кроны могут нависать над тропой, стволов на ней нет (кроме самих построек).
            let in_part = plan.parts.iter().any(|part| {
                let size = generator
                    .structure_template(part.kind, part.rotation)
                    .size();
                let corner = IVec2::new(part.origin.x, part.origin.z);
                point.cmpge(corner).all() && point.cmplt(corner + IVec2::new(size.x, size.z)).all()
            });
            assert!(
                in_part || column[..9].iter().all(|block| !block.def().wood),
                "ствол на тропе в {point}"
            );
        }
        assert!(
            total > 0 && paved * 2 >= total,
            "вымощено {paved} из {total}"
        );
    }

    #[test]
    fn lead_points_to_a_structure_in_another_cell() {
        let generator = TerrainGenerator::new(42);
        let (_, plan) = find_plans(&generator);
        let tower = plan.parts[0];
        let template = generator.structure_template(tower.kind, tower.rotation);
        let chest = template
            .blocks()
            .find(|(_, block)| *block == BlockId::CHEST)
            .map(|(pos, _)| tower.origin + pos)
            .expect("сундук на башне");
        let lead = generator.structure_lead(chest).expect("набросок карты");
        let cell = |point: IVec2| point.div_euclid(IVec2::splat(STRUCTURE_CELL));
        assert_ne!(cell(lead), cell(IVec2::new(chest.x, chest.z)));
        assert!(
            generator
                .structure_marks(lead, lead + IVec2::ONE)
                .iter()
                .any(|(_, center)| *center == lead)
        );
        // У хижины набросков нет.
        let (mine, _) = find_plans(&generator);
        let hut = mine.parts[0];
        let hut_chest = generator
            .structure_template(hut.kind, hut.rotation)
            .blocks()
            .find(|(_, block)| *block == BlockId::CHEST)
            .map(|(pos, _)| hut.origin + pos)
            .unwrap();
        assert_eq!(generator.structure_lead(hut_chest), None);
    }
}
