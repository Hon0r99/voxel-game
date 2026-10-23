//! Формы деревьев: тонкие стволы и ветви-брусья (соединяются сами, см. `world::shape`),
//! кроны неправильной формы на концах ветвей, у старых дубов — полный ствол и корни.
//!
//! Дерево — «чертёж»: список блоков древесины и листвы, полностью заданный seed клетки.
//! Поэтому столбец, в который заходит чужая крона, строит её так же, как столбец ствола.

use glam::{IVec2, IVec3};

use crate::world::{
    block::BlockId,
    noise::{SplitMix64, hash2},
};

/// Дальше этого (в блоках по горизонтали) от основания дерево не выступает:
/// столько столбцов вокруг чанка проверяется на деревья.
pub(super) const MAX_REACH: i32 = 9;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum TreeKind {
    Oak,
    /// Старый дуб: полный ствол, корни, толстые ветви и большие кроны.
    OldOak,
    Birch,
    Spruce,
    Cactus,
    /// Акация: наклонный ствол, развилка, плоские кроны-зонтики.
    Acacia,
    /// Тёмный дуб: ствол 2×2 и широкий низкий купол.
    DarkOak,
    /// Тропическое дерево: тонкое с кроной наверху.
    Jungle,
    /// Гигантское тропическое дерево: ствол 2×2 до двадцати блоков, ветви с кронами.
    GiantJungle,
    /// Пальма: изогнутый ствол и свисающие вайи.
    Palm,
    /// Осенний дуб: форма дуба, крона красная или оранжевая (по seed).
    AutumnOak,
    /// Осенняя берёза: форма берёзы, жёлтая крона.
    AutumnBirch,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Tree {
    pub base: IVec3,
    pub kind: TreeKind,
    /// Случайность формы дерева.
    pub seed: u64,
}

/// Блоки дерева. Древесина ставится поверх всего (кроме уже стоящей), листва — только в воздух.
#[derive(Default)]
pub(super) struct Blueprint {
    pub wood: Vec<(IVec3, BlockId)>,
    pub leaves: Vec<(IVec3, BlockId)>,
}

/// Восемь направлений роста ветвей по горизонтали.
const DIRECTIONS: [IVec2; 8] = [
    IVec2::new(1, 0),
    IVec2::new(1, 1),
    IVec2::new(0, 1),
    IVec2::new(-1, 1),
    IVec2::new(-1, 0),
    IVec2::new(-1, -1),
    IVec2::new(0, -1),
    IVec2::new(1, -1),
];

struct Grower {
    rng: SplitMix64,
    seed: u64,
    blueprint: Blueprint,
}

impl Grower {
    fn range(&mut self, low: i32, high: i32) -> i32 {
        low + (self.rng.next() % (high - low + 1) as u64) as i32
    }

    fn unit(&mut self) -> f32 {
        (self.rng.next() % 10_000) as f32 / 10_000.0
    }

    fn wood(&mut self, pos: IVec3, block: BlockId) {
        self.blueprint.wood.push((pos, block));
    }

    /// Ветвь из `start` наружу по `direction` и вверх: на каждом шаге по горизонтали
    /// (диагональ — двумя шагами по осям, чтобы брусья соединялись гранями), через
    /// `rise_every` шагов — вверх. Возвращает конец ветви.
    fn branch(
        &mut self,
        start: IVec3,
        direction: IVec2,
        length: i32,
        rise_every: i32,
        block: BlockId,
    ) -> IVec3 {
        let mut pos = start;
        for step in 0..length {
            for axis in [0, 1] {
                let delta = direction[axis];
                if delta != 0 {
                    pos += if axis == 0 {
                        IVec3::new(delta, 0, 0)
                    } else {
                        IVec3::new(0, 0, delta)
                    };
                    self.wood(pos, block);
                }
            }
            if (step + 1) % rise_every == 0 {
                pos.y += 1;
                self.wood(pos, block);
            }
        }
        pos
    }

    /// Крона-эллипсоид с неровным краем: радиус по горизонтали `rx`, по вертикали `ry`,
    /// снизу немного срезана.
    fn crown(&mut self, center: IVec3, rx: f32, ry: f32, leaves: BlockId) {
        let (reach_x, reach_y) = (rx.ceil() as i32, ry.ceil() as i32);
        for dy in -reach_y..=reach_y {
            for dz in -reach_x..=reach_x {
                for dx in -reach_x..=reach_x {
                    let (fx, fy, fz) = (dx as f32 / rx, dy as f32 / ry, dz as f32 / rx);
                    // Низ кроны плоский: под ней видны ветви и ствол.
                    let fy = if dy < 0 { fy * 1.35 } else { fy };
                    let distance = fx * fx + fy * fy + fz * fz;
                    let pos = center + IVec3::new(dx, dy, dz);
                    let jitter = (hash2(self.seed ^ pos.y as u64, pos.x, pos.z) % 1000) as f32;
                    // Рыхлый край: часть внешних листьев выпадает — крона не похожа на коробку.
                    if distance < 1.0 - 0.5 * jitter / 1000.0 {
                        self.blueprint.leaves.push((pos, leaves));
                    }
                }
            }
        }
    }

    /// Направление ветви: чаще по сторонам света — диагональ растёт «лесенкой» из колен.
    fn direction(&mut self) -> IVec2 {
        let index = (self.rng.next() % 8) as usize;
        if self.rng.next().is_multiple_of(4) {
            DIRECTIONS[index]
        } else {
            DIRECTIONS[index & !1]
        }
    }
}

impl Tree {
    pub fn grow(&self) -> Blueprint {
        let mut grower = Grower {
            rng: SplitMix64(self.seed),
            seed: self.seed,
            blueprint: Blueprint::default(),
        };
        match self.kind {
            TreeKind::Oak => oak(&mut grower, self.base, BlockId::OAK_LEAVES),
            TreeKind::OldOak => old_oak(&mut grower, self.base),
            TreeKind::Birch => birch(&mut grower, self.base, BlockId::BIRCH_LEAVES),
            TreeKind::AutumnOak => {
                let leaves = if (self.seed >> 20) & 1 == 0 {
                    BlockId::RED_LEAVES
                } else {
                    BlockId::ORANGE_LEAVES
                };
                oak(&mut grower, self.base, leaves);
            }
            TreeKind::AutumnBirch => birch(&mut grower, self.base, BlockId::YELLOW_LEAVES),
            TreeKind::Spruce => spruce(&mut grower, self.base),
            TreeKind::Cactus => {
                let height = grower.range(1, 3);
                for y in 0..height {
                    grower.wood(self.base + IVec3::Y * y, BlockId::CACTUS);
                }
            }
            TreeKind::Acacia => acacia(&mut grower, self.base),
            TreeKind::DarkOak => dark_oak(&mut grower, self.base),
            TreeKind::Jungle => jungle(&mut grower, self.base),
            TreeKind::GiantJungle => giant_jungle(&mut grower, self.base),
            TreeKind::Palm => palm(&mut grower, self.base),
        }
        grower.blueprint
    }
}

/// Ствол из брусьев высотой `height`, иногда с изгибом в сторону. Возвращает клетки
/// ствола снизу вверх.
fn bent_trunk(grower: &mut Grower, base: IVec3, height: i32, block: BlockId) -> Vec<IVec3> {
    // Изгиб — только у высоких стволов и под самой кроной: ниже он похож на забор.
    let bend_at = (height >= 5 && grower.range(0, 2) == 0).then(|| grower.range(3, height - 2));
    let bend = grower.direction();
    let bend = if bend.x != 0 {
        IVec3::new(bend.x, 0, 0)
    } else {
        IVec3::new(0, 0, bend.y)
    };
    let mut cells = Vec::new();
    let mut pos = base;
    for y in 0..height {
        if y > 0 {
            pos.y += 1;
        }
        grower.wood(pos, block);
        cells.push(pos);
        if Some(y) == bend_at {
            pos += bend;
            grower.wood(pos, block);
            cells.push(pos);
        }
    }
    cells
}

fn oak(grower: &mut Grower, base: IVec3, leaves: BlockId) {
    let height = grower.range(5, 7);
    let trunk = bent_trunk(grower, base, height, BlockId::OAK_TRUNK);
    let top = *trunk.last().expect("ствол не пуст");
    let branches = grower.range(2, 4);
    // Ветви — из верхней трети ствола, не ниже трёх блоков: ниже они похожи на забор.
    let first = (trunk.len() as i32 * 2 / 3)
        .max(3)
        .min(trunk.len() as i32 - 1);
    for _ in 0..branches {
        let from = trunk[grower.range(first, trunk.len() as i32 - 1) as usize];
        let direction = grower.direction();
        let length = grower.range(2, 3);
        let end = grower.branch(from, direction, length, 2, BlockId::OAK_BRANCH);
        // Крона прямо на конце ветви: конец прячется в листве.
        let (rx, ry) = (1.9 + 0.6 * grower.unit(), 1.5 + 0.3 * grower.unit());
        grower.crown(end, rx, ry, leaves);
    }
    let rx = 2.1 + 0.6 * grower.unit();
    grower.crown(top + IVec3::Y, rx, 1.9, leaves);
}

fn old_oak(grower: &mut Grower, base: IVec3) {
    let height = grower.range(7, 9);
    for y in 0..height {
        grower.wood(base + IVec3::Y * y, BlockId::OAK_LOG);
    }
    // Корни: брусья у основания по сторонам, уходят в землю.
    for direction in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
        if grower.range(0, 3) != 0 {
            grower.wood(base + direction, BlockId::OAK_TRUNK);
        }
    }
    let top = base + IVec3::Y * (height - 1);
    let branches = grower.range(3, 4);
    for index in 0..branches {
        let from = base + IVec3::Y * grower.range(height - 4, height - 2);
        // Ветви расходятся в разные стороны: направление по кругу со сдвигом.
        let direction = DIRECTIONS[((index * 2 + grower.range(0, 1)) % 8) as usize];
        let length = grower.range(3, 4);
        let end = grower.branch(from, direction, length, 2, BlockId::OAK_TRUNK);
        let (rx, ry) = (2.8 + 0.8 * grower.unit(), 2.0 + 0.5 * grower.unit());
        grower.crown(end, rx, ry, BlockId::OAK_LEAVES);
    }
    grower.crown(top + IVec3::Y * 2, 3.5, 2.6, BlockId::OAK_LEAVES);
}

fn birch(grower: &mut Grower, base: IVec3, leaves: BlockId) {
    let height = grower.range(6, 9);
    for y in 0..height {
        grower.wood(base + IVec3::Y * y, BlockId::BIRCH_TRUNK);
    }
    let top = base + IVec3::Y * (height - 1);
    let branches = grower.range(1, 2);
    for _ in 0..branches {
        let from = base + IVec3::Y * grower.range(height - 4, height - 2);
        let direction = grower.direction();
        let length = grower.range(1, 2);
        let end = grower.branch(from, direction, length, 1, BlockId::BIRCH_BRANCH);
        grower.crown(end, 1.6, 1.5, leaves);
    }
    // Узкая вытянутая крона.
    let rx = 2.0 + 0.4 * grower.unit();
    grower.crown(top, rx, 3.0, leaves);
}

fn spruce(grower: &mut Grower, base: IVec3) {
    let height = grower.range(8, 12);
    for y in 0..height {
        grower.wood(base + IVec3::Y * y, BlockId::SPRUCE_TRUNK);
    }
    let top = base.y + height - 1;
    // Ярусы конуса сверху вниз: каждый второй уже — хвоя лапами.
    let layers = height - 2;
    for layer in 0..=layers {
        let y = top + 1 - layer;
        let t = layer as f32 / layers as f32;
        let mut radius = 0.6 + 2.8 * t;
        if layer % 2 == 1 {
            radius *= 0.7;
        }
        let reach = radius.ceil() as i32;
        for dz in -reach..=reach {
            for dx in -reach..=reach {
                let pos = IVec3::new(base.x + dx, y, base.z + dz);
                let jitter = (hash2(grower.seed ^ y as u64, pos.x, pos.z) % 1000) as f32 / 1000.0;
                let distance = ((dx * dx + dz * dz) as f32).sqrt();
                if distance <= radius - 0.4 * jitter {
                    grower.blueprint.leaves.push((pos, BlockId::SPRUCE_LEAVES));
                }
            }
        }
    }
}

/// Плоская крона-зонтик: диск радиуса `radius` толщиной в два слоя (верхний уже).
fn canopy_disk(grower: &mut Grower, center: IVec3, radius: f32, leaves: BlockId) {
    let reach = radius.ceil() as i32;
    for (dy, layer_radius) in [(0, radius), (1, radius - 1.2)] {
        for dz in -reach..=reach {
            for dx in -reach..=reach {
                let pos = center + IVec3::new(dx, dy, dz);
                let jitter = (hash2(grower.seed ^ pos.y as u64, pos.x, pos.z) % 1000) as f32;
                let distance = ((dx * dx + dz * dz) as f32).sqrt();
                if distance <= layer_radius - 0.6 * jitter / 1000.0 {
                    grower.blueprint.leaves.push((pos, leaves));
                }
            }
        }
    }
}

/// Ствол 2×2 из брёвен от `base` (угол -X -Z) высотой `height`, с корнями-брусьями.
fn thick_trunk(grower: &mut Grower, base: IVec3, height: i32, log: BlockId, root: BlockId) {
    for y in 0..height {
        for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            grower.wood(base + IVec3::new(dx, y, dz), log);
        }
    }
    for offset in [
        IVec3::new(-1, 0, 0),
        IVec3::new(2, 0, 1),
        IVec3::new(0, 0, 2),
        IVec3::new(1, 0, -1),
    ] {
        if grower.range(0, 2) != 0 {
            grower.wood(base + offset, root);
        }
    }
}

fn acacia(grower: &mut Grower, base: IVec3) {
    // Ствол наклонён: каждые два шага вверх — шаг вбок.
    let lean = grower.direction();
    let lean = if lean.x != 0 {
        IVec3::new(lean.x, 0, 0)
    } else {
        IVec3::new(0, 0, lean.y)
    };
    let height = grower.range(4, 6);
    let mut pos = base;
    grower.wood(pos, BlockId::ACACIA_TRUNK);
    for y in 1..height {
        pos.y += 1;
        grower.wood(pos, BlockId::ACACIA_TRUNK);
        if y >= 2 && y % 2 == 0 {
            pos += lean;
            grower.wood(pos, BlockId::ACACIA_TRUNK);
        }
    }
    // Развилка: две ветви вверх-наружу, на каждой — плоская крона.
    let first = grower.direction();
    for direction in [first, -first] {
        let length = grower.range(2, 3);
        let end = grower.branch(pos, direction, length, 1, BlockId::ACACIA_BRANCH);
        let radius = 2.6 + 0.8 * grower.unit();
        canopy_disk(grower, end + IVec3::Y, radius, BlockId::ACACIA_LEAVES);
    }
}

fn dark_oak(grower: &mut Grower, base: IVec3) {
    let height = grower.range(5, 7);
    thick_trunk(
        grower,
        base,
        height,
        BlockId::DARK_OAK_LOG,
        BlockId::DARK_OAK_TRUNK,
    );
    let top = base + IVec3::new(0, height - 1, 0);
    // Короткие толстые ветви во все стороны, на них — части широкого купола.
    for index in 0..4 {
        let from = top - IVec3::Y * grower.range(0, 2) + IVec3::new(index % 2, 0, index / 2);
        let direction = DIRECTIONS[(index * 2 + grower.range(0, 1)) as usize % 8];
        let end = grower.branch(from, direction, 2, 2, BlockId::DARK_OAK_TRUNK);
        grower.crown(end + IVec3::Y, 2.8, 1.8, BlockId::DARK_OAK_LEAVES);
    }
    let center = top + IVec3::new(0, 2, 0);
    grower.crown(center, 3.8, 2.2, BlockId::DARK_OAK_LEAVES);
    grower.crown(
        center + IVec3::new(1, 0, 1),
        3.8,
        2.2,
        BlockId::DARK_OAK_LEAVES,
    );
}

fn jungle(grower: &mut Grower, base: IVec3) {
    let height = grower.range(6, 10);
    let trunk = bent_trunk(grower, base, height, BlockId::JUNGLE_TRUNK);
    let top = *trunk.last().expect("ствол не пуст");
    for _ in 0..grower.range(1, 2) {
        let from = trunk[grower.range(trunk.len() as i32 / 2, trunk.len() as i32 - 1) as usize];
        let direction = grower.direction();
        let end = grower.branch(from, direction, 2, 1, BlockId::JUNGLE_BRANCH);
        grower.crown(end, 1.8, 1.3, BlockId::JUNGLE_LEAVES);
    }
    let radius = 2.6 + 0.6 * grower.unit();
    grower.crown(top + IVec3::Y, radius, 1.8, BlockId::JUNGLE_LEAVES);
}

fn giant_jungle(grower: &mut Grower, base: IVec3) {
    let height = grower.range(14, 20);
    thick_trunk(
        grower,
        base,
        height,
        BlockId::JUNGLE_LOG,
        BlockId::JUNGLE_TRUNK,
    );
    let top = base + IVec3::new(0, height - 1, 0);
    // Ветви из верхней половины ствола в разные стороны.
    for index in 0..grower.range(3, 5) {
        let y = grower.range(height / 2, height - 3);
        let corner = IVec3::new(index % 2, y, (index / 2) % 2);
        let direction = DIRECTIONS[(index * 3 + grower.range(0, 1)) as usize % 8];
        let length = grower.range(2, 3);
        let end = grower.branch(base + corner, direction, length, 1, BlockId::JUNGLE_TRUNK);
        grower.crown(end + IVec3::Y, 2.4, 1.6, BlockId::JUNGLE_LEAVES);
    }
    grower.crown(top + IVec3::new(0, 2, 0), 4.2, 2.6, BlockId::JUNGLE_LEAVES);
    grower.crown(top + IVec3::new(1, 2, 1), 4.2, 2.6, BlockId::JUNGLE_LEAVES);
}

fn palm(grower: &mut Grower, base: IVec3) {
    // Ствол изогнут: сначала прямо, потом всё чаще шаг вбок.
    let lean = grower.direction();
    let lean = if lean.x != 0 {
        IVec3::new(lean.x, 0, 0)
    } else {
        IVec3::new(0, 0, lean.y)
    };
    let height = grower.range(6, 9);
    let mut pos = base;
    grower.wood(pos, BlockId::JUNGLE_TRUNK);
    let mut shifts = 0;
    for y in 1..height {
        pos.y += 1;
        grower.wood(pos, BlockId::JUNGLE_TRUNK);
        if y >= 3 && shifts < 3 && grower.range(0, 2) != 0 {
            pos += lean;
            grower.wood(pos, BlockId::JUNGLE_TRUNK);
            shifts += 1;
        }
    }
    // Вайи: восемь лучей из верхушки, к концу свисают.
    let top = pos + IVec3::Y;
    grower.blueprint.leaves.push((top, BlockId::PALM_LEAVES));
    grower.blueprint.leaves.push((pos, BlockId::PALM_LEAVES));
    for direction in DIRECTIONS {
        let length = grower.range(3, 4);
        let mut leaf = top;
        for step in 1..=length {
            leaf += IVec3::new(direction.x, 0, direction.y);
            if step >= length - 1 {
                leaf.y -= 1;
            }
            grower.blueprint.leaves.push((leaf, BlockId::PALM_LEAVES));
        }
    }
}

/// Все породы в ряд вдоль X через 16 блоков от `base` — для превью деревьев.
/// Древесина поверх листвы, как при генерации.
#[cfg(test)]
pub fn gallery(base: IVec3) -> Vec<(IVec3, BlockId)> {
    let kinds = [
        TreeKind::Oak,
        TreeKind::OldOak,
        TreeKind::Birch,
        TreeKind::Spruce,
        TreeKind::Acacia,
        TreeKind::DarkOak,
        TreeKind::Jungle,
        TreeKind::GiantJungle,
        TreeKind::Palm,
        TreeKind::Cactus,
        TreeKind::AutumnOak,
        TreeKind::AutumnBirch,
    ];
    let mut blocks = Vec::new();
    for (index, kind) in kinds.into_iter().enumerate() {
        let tree = Tree {
            base: base + IVec3::X * (index as i32 * 16),
            kind,
            seed: 1000 + index as u64 * 31,
        };
        let blueprint = tree.grow();
        blocks.extend(blueprint.leaves);
        blocks.extend(blueprint.wood);
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trees_stay_within_reach_and_wood_is_connected() {
        for (index, kind) in [
            TreeKind::Oak,
            TreeKind::OldOak,
            TreeKind::Birch,
            TreeKind::Spruce,
            TreeKind::Acacia,
            TreeKind::DarkOak,
            TreeKind::Jungle,
            TreeKind::GiantJungle,
            TreeKind::Palm,
            TreeKind::AutumnOak,
            TreeKind::AutumnBirch,
        ]
        .into_iter()
        .cycle()
        .take(200)
        .enumerate()
        {
            let base = IVec3::new(0, 60, 0);
            let tree = Tree {
                base,
                kind,
                seed: index as u64 * 7919,
            };
            let blueprint = tree.grow();
            for (pos, _) in blueprint.wood.iter().chain(&blueprint.leaves) {
                let offset = *pos - base;
                assert!(
                    offset.x.abs() <= MAX_REACH && offset.z.abs() <= MAX_REACH,
                    "{kind:?} выходит за {MAX_REACH}: {offset}"
                );
            }
            // Каждый брус древесины соседствует гранью с другой древесиной или стоит на земле.
            let wood: std::collections::HashSet<IVec3> =
                blueprint.wood.iter().map(|(pos, _)| *pos).collect();
            for &(pos, block) in &blueprint.wood {
                let grounded = pos.y == base.y;
                let neighbors = [
                    IVec3::X,
                    IVec3::NEG_X,
                    IVec3::Y,
                    IVec3::NEG_Y,
                    IVec3::Z,
                    IVec3::NEG_Z,
                ]
                .into_iter()
                .any(|step| wood.contains(&(pos + step)));
                assert!(
                    grounded || neighbors,
                    "{kind:?}: {block:?} в {pos} висит в воздухе"
                );
            }
        }
    }
}
