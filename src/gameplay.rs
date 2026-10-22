//! Правила игры поверх мира: режим, инвентарь, что выпадает из блоков и что тратится.

use glam::{IVec3, Vec3};

use crate::{
    containers::has_container,
    crafting,
    items::{
        ClickButton, Inventory, InventoryTarget, ItemId, ItemKind, ItemStack, ToolKind, ToolTier,
        block_loot, click_slot,
    },
    simulation::sleep,
    world::{
        World,
        block::{BlockId, Facing, Lit, Mining},
        fixtures::{self, Door},
        noise::hash2,
    },
};

/// Дальность, на которой игрок ломает и ставит блоки, бьёт и кормит мобов. Сервер добавляет
/// к ней запас на задержку и округления.
pub const REACH: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GameMode {
    /// Блоки добываются и тратятся, полёта нет.
    Survival,
    /// Бесконечные блоки, полёт, любые предметы из палитры.
    Creative,
}

fn tool_speed(tier: ToolTier) -> f32 {
    match tier {
        ToolTier::Wood => 2.0,
        ToolTier::Stone => 4.0,
        ToolTier::Iron => 6.0,
        ToolTier::Diamond => 8.0,
    }
}

/// Подходит ли предмет в руке: нужный класс инструмента и достаточный материал.
fn tool_matches(mining: &Mining, held: Option<ItemId>) -> (bool, bool) {
    let tool = held.and_then(|item| match item.def().kind {
        ItemKind::Tool(kind, tier) => Some((kind, tier)),
        _ => None,
    });
    let right_kind =
        matches!((mining.tool, tool), (Some(wanted), Some((kind, _))) if wanted == kind);
    let tier_ok = match (mining.required, tool) {
        (None, _) => true,
        (Some(required), Some((kind, tier))) => Some(kind) == mining.tool && tier >= required,
        (Some(_), None) => false,
    };
    (right_kind, tier_ok)
}

/// Секунды на добычу блока предметом `held` (в выживании); `None` — блок не добывается.
pub fn break_time(block: BlockId, held: Option<ItemId>) -> Option<f32> {
    let mining = block.def().mining?;
    if mining.hardness == 0.0 {
        return Some(0.05);
    }
    let (right_kind, tier_ok) = tool_matches(&mining, held);
    let multiplier = if !tier_ok {
        5.0
    } else if right_kind {
        let tier = match held.map(|item| item.def().kind) {
            Some(ItemKind::Tool(_, tier)) => tier,
            _ => ToolTier::Wood,
        };
        1.5 / tool_speed(tier)
    } else {
        1.5
    };
    Some(mining.hardness * multiplier)
}

/// Роняет ли блок добычу, если сломан предметом `held`.
pub fn harvestable(block: BlockId, held: Option<ItemId>) -> bool {
    block
        .def()
        .mining
        .is_some_and(|mining| tool_matches(&mining, held).1)
}

/// Урон удара предметом `held`: меч бьёт сильнее прочих инструментов, рука слабее всего.
pub fn attack_damage(held: Option<ItemId>) -> f32 {
    match held.map(|item| item.def().kind) {
        Some(ItemKind::Tool(ToolKind::Sword, tier)) => 4.0 + tier as u8 as f32,
        Some(ItemKind::Tool(_, tier)) => 2.0 + tier as u8 as f32 * 0.5,
        _ => 1.0,
    }
}

/// Износ инструмента `held` за сломанный блок: мгновенно ломаемые (трава, факел) не изнашивают,
/// меч — вдвое быстрее, рука и прочие предметы не изнашиваются.
pub fn block_wear(block: BlockId, held: Option<ItemId>) -> u16 {
    let instant = block.def().mining.is_none_or(|mining| mining.hardness == 0.0);
    match held.map(|item| item.def().kind) {
        _ if instant => 0,
        Some(ItemKind::Tool(ToolKind::Sword, _)) => 2,
        Some(ItemKind::Tool(..)) => 1,
        _ => 0,
    }
}

/// Износ за удар по мобу: меч — на 1, другие инструменты — на 2.
pub fn attack_wear(held: Option<ItemId>) -> u16 {
    match held.map(|item| item.def().kind) {
        Some(ItemKind::Tool(ToolKind::Sword, _)) => 1,
        Some(ItemKind::Tool(..)) => 2,
        _ => 0,
    }
}

/// Куда и каким встанет блок `block`, поставленный по грани с нормалью `normal` блока `pos`
/// взглядом `forward`: полублок на такой же — целый блок, снег на слой — слой выше; по
/// заменяемому блоку (трава, тонкий снег) — на его место; иначе — в соседнюю клетку, если её
/// можно занять (`BlockDef::replaceable`: факел, цветок или пшеница не затираются). `None` —
/// ставить некуда. Загружена ли клетка и не занята ли телом — проверяет вызывающий; общая
/// функция для сервера и предсказания клиента.
pub fn placement(
    world: &World,
    pos: IVec3,
    normal: IVec3,
    block: BlockId,
    forward: Vec3,
) -> Option<(IVec3, BlockId)> {
    // Нулевая нормаль — камера внутри блока; ставить некуда.
    if normal == IVec3::ZERO {
        return None;
    }
    let clicked = world.block(pos);
    if let Some(stacked) = block.stack_onto(clicked, normal) {
        return Some((pos, stacked));
    }
    let target = if clicked.is_replaceable() { pos } else { pos + normal };
    world
        .block(target)
        .is_replaceable()
        .then(|| (target, block.placed_variant(normal, forward)))
}

/// Мастерская — закрытая комната не больше стольких клеток воздуха.
pub const WORKSHOP_MAX_AIR: usize = 512;

/// Верстак в мастерской: из клеток рядом с ним воздух комнаты (всё не твёрдое, кроме
/// дверей и люков, — они стены) обходится до стен и не выходит наружу больше чем на
/// `WORKSHOP_MAX_AIR` клеток, а у стен комнаты есть печь и сундук или бочка.
pub fn workshop_at(world: &World, table: IVec3) -> bool {
    const SIDES: [IVec3; 6] = [
        IVec3::X,
        IVec3::NEG_X,
        IVec3::Y,
        IVec3::NEG_Y,
        IVec3::Z,
        IVec3::NEG_Z,
    ];
    let open = |block: BlockId| {
        let def = block.def();
        !def.solid
            && !matches!(
                def.shape,
                crate::world::block::BlockShape::Door { .. }
                    | crate::world::block::BlockShape::Trapdoor { .. }
            )
    };
    let mut seen = std::collections::HashSet::from([table]);
    let mut queue = std::collections::VecDeque::from([table]);
    let (mut furnace, mut storage) = (false, false);
    let mut air = 0;
    while let Some(cell) = queue.pop_front() {
        for side in SIDES {
            let next = cell + side;
            if !seen.insert(next) {
                continue;
            }
            let block = world.block(next);
            match block.base() {
                BlockId::FURNACE | BlockId::FURNACE_LIT => furnace = true,
                BlockId::CHEST | BlockId::BARREL => storage = true,
                _ => {}
            }
            if open(block) {
                air += 1;
                if air > WORKSHOP_MAX_AIR {
                    return false;
                }
                queue.push_back(next);
            }
        }
    }
    furnace && storage
}

pub struct Gameplay {
    pub mode: GameMode,
    pub inventory: Inventory,
    /// Стек «в руке» в окне инвентаря.
    pub cursor_stack: Option<ItemStack>,
    /// Сетка крафта построчно; используется квадрат `craft_size × craft_size`.
    pub craft_grid: [Option<ItemStack>; 9],
    /// 2 — в инвентаре, 3 — у верстака.
    pub craft_size: usize,
    /// Верстак стоит в мастерской (`workshop_at`): в сетке можно чинить.
    pub workshop: bool,
}

impl Gameplay {
    pub fn new(mode: GameMode, inventory: Inventory) -> Self {
        Self {
            mode,
            inventory,
            cursor_stack: None,
            craft_grid: [None; 9],
            craft_size: 2,
            workshop: false,
        }
    }

    /// Открывается окно крафта нужного размера (инвентарь — 2, верстак — 3).
    pub fn open_crafting(&mut self, size: usize) {
        self.craft_size = size;
    }

    /// Что получится из текущей сетки.
    pub fn craft_result(&self) -> Option<ItemStack> {
        let side = self.craft_size;
        if self.workshop
            && side == 3
            && let Some(repaired) = crafting::repair(&self.craft_grid)
        {
            return Some(repaired);
        }
        let grid: Vec<Option<ItemId>> = self.craft_grid[..side * side]
            .iter()
            .map(|stack| stack.map(|stack| stack.item))
            .collect();
        crafting::craft(&grid, side)
    }

    /// Забрать результат крафта в руку: по одному предмету из каждой клетки сетки.
    fn take_craft_result(&mut self) {
        let Some(result) = self.craft_result() else {
            return;
        };
        match &mut self.cursor_stack {
            None => self.cursor_stack = Some(result),
            Some(held)
                if held.item == result.item
                    && held.count + result.count <= result.item.def().max_stack =>
            {
                held.count += result.count;
            }
            Some(_) => return,
        }
        let side = self.craft_size;
        for cell in &mut self.craft_grid[..side * side] {
            if let Some(stack) = cell {
                stack.count -= 1;
                if stack.count == 0 {
                    *cell = None;
                }
            }
        }
    }

    pub fn is_creative(&self) -> bool {
        self.mode == GameMode::Creative
    }

    /// Блок сломан игроком: в выживании возвращается его добыча (она выпадает в мир).
    pub fn on_block_broken(&self, block: BlockId, pos: IVec3) -> Vec<ItemStack> {
        if self.is_creative() {
            return Vec::new();
        }
        let held = self.inventory.selected_stack().map(|stack| stack.item);
        if !harvestable(block, held) {
            return Vec::new();
        }
        // Случайность редкой добычи зависит от места — без отдельного генератора.
        let roll = hash2(pos.y as u64, pos.x, pos.z);
        block_loot(block, roll)
            .map(|(item, count)| ItemStack::new(item, count))
            .collect()
    }

    /// Предмет в руке становится `item` (ведро наполнилось или опустело): одиночный — на
    /// месте, из стопки — один уходит в инвентарь. Возвращает то, что не поместилось.
    pub fn exchange_selected(&mut self, item: ItemId) -> Option<ItemStack> {
        let slot = &mut self.inventory.slots[self.inventory.selected];
        match slot {
            Some(stack) if stack.count == 1 => {
                *slot = Some(ItemStack::new(item, 1));
                None
            }
            Some(_) => {
                self.inventory.take_selected();
                let left = self.inventory.add(item, 1);
                (left > 0).then(|| ItemStack::new(item, left))
            }
            None => None,
        }
    }

    /// Всё содержимое инвентаря, брони, сетки крафта и руки — то, что рассыпается при смерти.
    pub fn take_all_items(&mut self) -> Vec<ItemStack> {
        let mut items: Vec<ItemStack> = self.cursor_stack.take().into_iter().collect();
        items.extend(self.craft_grid.iter_mut().filter_map(Option::take));
        items.extend(self.inventory.slots.iter_mut().filter_map(Option::take));
        items.extend(self.inventory.armor.iter_mut().filter_map(Option::take));
        items
    }

    /// Правая кнопка с бронёй в руке — надеть её (в обоих режимах).
    pub fn equip_selected(&mut self) -> bool {
        self.inventory.equip_selected()
    }

    /// Износ предмета в руке (только в выживании); `true` — инструмент сломался и исчез.
    pub fn wear_held(&mut self, amount: u16) -> bool {
        if self.is_creative() || amount == 0 {
            return false;
        }
        let slot = &mut self.inventory.slots[self.inventory.selected];
        let broken = slot.as_mut().is_some_and(|stack| stack.wear_out(amount));
        if broken {
            *slot = None;
        }
        broken
    }

    /// Блок, который поставит правая кнопка мыши.
    pub fn block_to_place(&self) -> Option<BlockId> {
        self.inventory.selected_stack()?.item.block()
    }

    /// Блок поставлен: в выживании он тратится из выбранного слота.
    pub fn consume_placed(&mut self) {
        if !self.is_creative() {
            self.inventory.take_selected();
        }
    }

    /// Творческий режим: взять блок под прицелом в выбранный слот (средняя кнопка мыши).
    pub fn pick_block(&mut self, block: BlockId) {
        if !self.is_creative() {
            return;
        }
        if let Some(item) = ItemId::for_block(block.base()) {
            let selected = self.inventory.selected;
            self.inventory.slots[selected] = Some(ItemStack::new(item, item.def().max_stack));
        }
    }

    pub fn inventory_click(&mut self, target: InventoryTarget, button: ClickButton) {
        match target {
            InventoryTarget::Slot(slot) => {
                self.inventory.click(slot, &mut self.cursor_stack, button)
            }
            // Палитра: пустой рукой — взять стек (или один предмет), с предметом в руке — выбросить его.
            InventoryTarget::Palette(item) => {
                self.cursor_stack = match (self.cursor_stack, button) {
                    (Some(_), _) => None,
                    (None, ClickButton::Primary) => {
                        Some(ItemStack::new(item, item.def().max_stack))
                    }
                    (None, ClickButton::Secondary) => Some(ItemStack::new(item, 1)),
                };
            }
            InventoryTarget::CraftGrid(cell) => {
                click_slot(&mut self.craft_grid[cell], &mut self.cursor_stack, button);
            }
            InventoryTarget::CraftOutput => self.take_craft_result(),
            InventoryTarget::Armor(index) => {
                self.inventory
                    .click_armor(index, &mut self.cursor_stack, button)
            }
            // Сундуки и печи хранит игра, клик по ним обрабатывает она.
            InventoryTarget::Container(_) | InventoryTarget::Panel | InventoryTarget::Outside => {}
        }
    }

    /// Окно инвентаря закрыто: предмет из руки и содержимое сетки крафта возвращаются
    /// в инвентарь. Возвращает то, что не поместилось, — его выбрасывают в мир.
    #[must_use]
    pub fn close_inventory(&mut self) -> Vec<ItemStack> {
        self.craft_size = 2;
        self.workshop = false;
        let returned: Vec<ItemStack> = self
            .cursor_stack
            .take()
            .into_iter()
            .chain(self.craft_grid.iter_mut().filter_map(Option::take))
            .collect();
        if self.is_creative() {
            return Vec::new();
        }
        returned
            .into_iter()
            .filter_map(|stack| {
                let left = self.inventory.add_stack(stack);
                (left > 0).then_some(ItemStack {
                    count: left,
                    ..stack
                })
            })
            .collect()
    }

    /// Выбор слота хотбара колесом мыши: `steps` > 0 — вправо, с переходом по кругу.
    pub fn scroll_hotbar(&mut self, steps: i32) {
        let slots = crate::items::HOTBAR_SLOTS as i32;
        self.inventory.selected =
            (self.inventory.selected as i32 + steps).rem_euclid(slots) as usize;
    }
}

/// Костёр от правой кнопки: лопата тушит горящий, факел зажигает потухший. `None` —
/// с этим предметом костёр не меняется.
pub fn campfire_toggle(block: BlockId, held: Option<ItemId>) -> Option<BlockId> {
    let held = held?;
    let lit = block.get::<Lit>().filter(|_| block.base() == BlockId::CAMPFIRE)?.0;
    match held.def().kind {
        ItemKind::Tool(ToolKind::Shovel, _) if lit => Some(block.with(Lit(false))),
        _ if !lit && held == ItemId::TORCH => Some(block.with(Lit(true))),
        _ => None,
    }
}

/// Что делает правая кнопка с блоком под прицелом — раньше, чем предмет в руке (ведро,
/// мотыга, еда, установка блока).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockUse {
    /// Дверь открывается или закрывается обеими половинами.
    Door(Door),
    /// Люк меняется на `BlockId::trapdoor(facing, !open)`.
    Trapdoor { facing: Facing, open: bool },
    /// Костёр тушится или зажигается — становится этим блоком (`campfire_toggle`).
    Campfire(BlockId),
    /// Кровать изголовьем `head`: точка возрождения и сон.
    Bed { head: IVec3, facing: Facing },
    /// Сундук, бочка или печь — открывается окно хранилища.
    Container,
    /// Верстак открывает сетку крафта 3×3 (в творческом режиме — нет: на него ставят блоки).
    CraftingTable,
    /// С черничного куста собираются ягоды; он снова зеленеет (`BERRY_BUSH`).
    PickBerries,
}

/// Взаимодействие с блоком `pos` правой кнопкой с предметом `held` в режиме `mode`; `None` —
/// блок не отвечает, и действует предмет в руке. Одна функция для сервера (выполняет) и
/// клиента (открывает окна сразу, не ставит блок поверх) — так они не расходятся. Порядок
/// проверок — приоритет: дверь, люк, костёр, кровать, хранилище, спелый куст, верстак.
pub fn block_use(
    world: &World,
    pos: IVec3,
    held: Option<ItemId>,
    mode: GameMode,
) -> Option<BlockUse> {
    if let Some(door) = fixtures::door_at(world, pos) {
        return Some(BlockUse::Door(door));
    }
    let block = world.block(pos);
    if let Some((facing, open)) = block.trapdoor_part() {
        return Some(BlockUse::Trapdoor { facing, open });
    }
    if let Some(toggled) = campfire_toggle(block, held) {
        return Some(BlockUse::Campfire(toggled));
    }
    if let Some((head, _, facing)) = sleep::bed_at(world, pos) {
        return Some(BlockUse::Bed { head, facing });
    }
    if has_container(block) {
        return Some(BlockUse::Container);
    }
    if block == BlockId::BERRY_BUSH_RIPE {
        return Some(BlockUse::PickBerries);
    }
    (block == BlockId::CRAFTING_TABLE && mode != GameMode::Creative)
        .then_some(BlockUse::CraftingTable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::block::WHEAT_STAGES;

    #[test]
    fn workshop_is_a_closed_room_with_furnace_and_chest() {
        // Каменная коробка 7×5×7 (внутри 5×3×5), дверь в стене.
        let mut world = World::default();
        for x in 0..7 {
            for y in 0..5 {
                for z in 0..7 {
                    let wall = x == 0 || x == 6 || y == 0 || y == 4 || z == 0 || z == 6;
                    if wall {
                        world.set_block(IVec3::new(x, y, z), BlockId::STONE);
                    }
                }
            }
        }
        crate::world::fixtures::place_door(
            &mut world,
            IVec3::new(3, 1, 0),
            crate::world::block::Facing::South,
        );
        let table = IVec3::new(1, 1, 1);
        world.set_block(table, BlockId::CRAFTING_TABLE);
        world.set_block(IVec3::new(5, 1, 5), BlockId::FURNACE);
        assert!(!workshop_at(&world, table), "без сундука — нет");
        world.set_block(IVec3::new(5, 1, 1), BlockId::CHEST);
        assert!(workshop_at(&world, table));
        // Дыра в крыше — комната открыта наружу.
        world.set_block(IVec3::new(3, 4, 3), BlockId::AIR);
        assert!(!workshop_at(&world, table));
    }

    #[test]
    fn placement_keeps_torches_and_crops_and_replaces_grass() {
        let mut world = World::default();
        let ground = IVec3::new(0, 0, 0);
        world.set_block(ground, BlockId::STONE);
        world.set_block(ground + IVec3::X, BlockId::STONE);
        let forward = Vec3::NEG_Z;
        // Над одним камнем факел, над другим пшеница: по верху камня блок их не затирает.
        world.set_block(ground + IVec3::Y, BlockId::TORCH);
        let side = ground + IVec3::X;
        world.set_block(side + IVec3::Y, BlockId::wheat(2));
        assert_eq!(placement(&world, side, IVec3::Y, BlockId::STONE, forward), None);
        assert_eq!(placement(&world, ground, IVec3::Y, BlockId::STONE, forward), None);
        // Клик по высокой траве ставит блок на её место.
        world.set_block(side + IVec3::Y, BlockId::TALL_GRASS);
        assert_eq!(
            placement(&world, side + IVec3::Y, IVec3::Y, BlockId::STONE, forward),
            Some((side + IVec3::Y, BlockId::STONE))
        );
        // В воду — можно.
        world.set_block(side + IVec3::Y, BlockId::WATER);
        assert_eq!(
            placement(&world, side, IVec3::Y, BlockId::STONE, forward),
            Some((side + IVec3::Y, BlockId::STONE))
        );
    }

    #[test]
    fn shovel_puts_out_campfire_and_torch_lights_it() {
        let shovel = ItemId::tool(ToolKind::Shovel, crate::items::ToolTier::Wood);
        assert_eq!(
            campfire_toggle(BlockId::CAMPFIRE, Some(shovel)),
            Some(BlockId::CAMPFIRE_OFF)
        );
        assert_eq!(
            campfire_toggle(BlockId::CAMPFIRE_OFF, Some(ItemId::TORCH)),
            Some(BlockId::CAMPFIRE)
        );
        assert_eq!(campfire_toggle(BlockId::CAMPFIRE, Some(ItemId::TORCH)), None);
        assert_eq!(campfire_toggle(BlockId::CAMPFIRE_OFF, None), None);
        assert_eq!(campfire_toggle(BlockId::STONE, Some(shovel)), None);
    }

    #[test]
    fn survival_collects_drops_and_spends_blocks() {
        let mut gameplay = Gameplay::new(GameMode::Survival, Inventory::default());
        assert_eq!(
            gameplay.on_block_broken(BlockId::STONE, IVec3::new(1, 2, 3)),
            [],
            "камень руками не добывается"
        );
        let drop = gameplay.on_block_broken(BlockId::GRASS, IVec3::new(1, 2, 3));
        assert_eq!(drop, [ItemStack::new(ItemId::DIRT, 1)]);
        gameplay.inventory.add(ItemId::DIRT, 1);
        assert_eq!(gameplay.block_to_place(), Some(BlockId::DIRT));
        gameplay.consume_placed();
        assert_eq!(gameplay.inventory.slots[0], None);
    }

    #[test]
    fn creative_has_infinite_blocks_and_palette() {
        let mut gameplay = Gameplay::new(GameMode::Creative, Inventory::default());
        assert_eq!(gameplay.on_block_broken(BlockId::STONE, IVec3::ZERO), []);

        gameplay.inventory_click(
            InventoryTarget::Palette(ItemId::PLANKS),
            ClickButton::Primary,
        );
        gameplay.inventory_click(InventoryTarget::Slot(0), ClickButton::Primary);
        gameplay.consume_placed();
        assert_eq!(
            gameplay.inventory.slots[0],
            Some(ItemStack::new(ItemId::PLANKS, 64))
        );
    }

    #[test]
    fn tools_speed_up_mining_and_gate_drops() {
        let wooden = ItemId::tool(ToolKind::Pickaxe, ToolTier::Wood);
        let iron = ItemId::tool(ToolKind::Pickaxe, ToolTier::Iron);

        let hand = break_time(BlockId::STONE, None).unwrap();
        let with_wood = break_time(BlockId::STONE, Some(wooden)).unwrap();
        let with_iron = break_time(BlockId::STONE, Some(iron)).unwrap();
        assert!(hand > with_wood && with_wood > with_iron);

        assert!(!harvestable(BlockId::STONE, None));
        assert!(harvestable(BlockId::STONE, Some(wooden)));
        assert!(!harvestable(BlockId::DIAMOND_ORE, Some(wooden)));
        assert!(harvestable(BlockId::DIAMOND_ORE, Some(iron)));
        assert!(harvestable(BlockId::DIRT, None));
        assert_eq!(break_time(BlockId::BEDROCK, Some(iron)), None);
    }

    #[test]
    fn crafting_consumes_one_of_each_ingredient() {
        let mut gameplay = Gameplay::new(GameMode::Survival, Inventory::default());
        gameplay.craft_grid[0] = Some(ItemStack::new(ItemId::OAK_LOG, 2));
        gameplay.inventory_click(InventoryTarget::CraftOutput, ClickButton::Primary);
        gameplay.inventory_click(InventoryTarget::CraftOutput, ClickButton::Primary);
        assert_eq!(
            gameplay.cursor_stack,
            Some(ItemStack::new(ItemId::PLANKS, 8))
        );
        assert_eq!(gameplay.craft_grid[0], None);

        // Закрытие окна возвращает всё в инвентарь.
        assert_eq!(gameplay.close_inventory(), []);
        assert_eq!(
            gameplay.inventory.slots[0],
            Some(ItemStack::new(ItemId::PLANKS, 8))
        );
    }

    #[test]
    fn closing_full_inventory_returns_what_did_not_fit() {
        let mut gameplay = Gameplay::new(GameMode::Survival, Inventory::default());
        gameplay.inventory.slots =
            [Some(ItemStack::new(ItemId::DIRT, 64)); crate::items::INVENTORY_SLOTS];
        gameplay.inventory.slots[0] = Some(ItemStack::new(ItemId::PLANKS, 60));
        gameplay.cursor_stack = Some(ItemStack::new(ItemId::PLANKS, 10));
        gameplay.craft_grid[3] = Some(ItemStack::new(ItemId::STICK, 2));
        assert_eq!(
            gameplay.close_inventory(),
            [
                ItemStack::new(ItemId::PLANKS, 6),
                ItemStack::new(ItemId::STICK, 2)
            ]
        );
        assert_eq!(
            gameplay.inventory.slots[0],
            Some(ItemStack::new(ItemId::PLANKS, 64))
        );
        assert_eq!(
            (gameplay.cursor_stack, gameplay.craft_grid),
            (None, [None; 9])
        );
    }

    #[test]
    fn hotbar_scroll_wraps() {
        let mut gameplay = Gameplay::new(GameMode::Survival, Inventory::default());
        gameplay.scroll_hotbar(-1);
        assert_eq!(gameplay.inventory.selected, 8);
        gameplay.scroll_hotbar(2);
        assert_eq!(gameplay.inventory.selected, 1);
    }

    #[test]
    fn tools_wear_out_in_survival_only() {
        let sword = ItemId::tool(ToolKind::Sword, ToolTier::Wood);
        let pickaxe = ItemId::tool(ToolKind::Pickaxe, ToolTier::Stone);
        assert_eq!(block_wear(BlockId::STONE, Some(pickaxe)), 1);
        assert_eq!(block_wear(BlockId::STONE, Some(sword)), 2);
        assert_eq!(block_wear(BlockId::TALL_GRASS, Some(pickaxe)), 0);
        assert_eq!(block_wear(BlockId::STONE, Some(ItemId::DIRT)), 0);
        assert_eq!(attack_wear(Some(sword)), 1);
        assert_eq!(attack_wear(Some(pickaxe)), 2);

        let mut gameplay = Gameplay::new(GameMode::Survival, Inventory::default());
        gameplay.inventory.add(sword, 1);
        for _ in 0..59 {
            assert!(!gameplay.wear_held(1));
        }
        assert!(gameplay.wear_held(1));
        assert_eq!(gameplay.inventory.slots[0], None);

        let mut creative = Gameplay::new(GameMode::Creative, Inventory::default());
        creative.inventory.add(sword, 1);
        assert!(!creative.wear_held(1000));
        assert_eq!(creative.inventory.slots[0].map(|stack| stack.wear), Some(0));
    }

    #[test]
    fn block_use_follows_priority_and_mode() {
        let mut world = World::default();
        let survival = GameMode::Survival;
        world.set_block(IVec3::ZERO, BlockId::STONE);
        assert_eq!(block_use(&world, IVec3::ZERO, None, survival), None);

        fixtures::place_door(&mut world, IVec3::new(2, 1, 0), Facing::North);
        assert!(matches!(
            block_use(&world, IVec3::new(2, 2, 0), None, survival),
            Some(BlockUse::Door(door)) if door.lower == IVec3::new(2, 1, 0)
        ));

        let bed_foot = IVec3::new(4, 1, 0);
        sleep::place_bed(&mut world, bed_foot, Facing::North);
        assert!(matches!(
            block_use(&world, bed_foot, None, survival),
            Some(BlockUse::Bed {
                facing: Facing::North,
                ..
            })
        ));

        world.set_block(IVec3::new(6, 1, 0), BlockId::CHEST);
        assert_eq!(
            block_use(&world, IVec3::new(6, 1, 0), None, survival),
            Some(BlockUse::Container)
        );

        // Костёр отвечает только на лопату или факел, иначе действует предмет в руке.
        let campfire = IVec3::new(8, 1, 0);
        world.set_block(campfire, BlockId::CAMPFIRE_OFF);
        assert_eq!(block_use(&world, campfire, None, survival), None);
        assert_eq!(
            block_use(&world, campfire, Some(ItemId::TORCH), survival),
            Some(BlockUse::Campfire(BlockId::CAMPFIRE))
        );

        // На верстак в творческом режиме ставят блоки.
        let table = IVec3::new(10, 1, 0);
        world.set_block(table, BlockId::CRAFTING_TABLE);
        assert_eq!(
            block_use(&world, table, None, survival),
            Some(BlockUse::CraftingTable)
        );
        assert_eq!(block_use(&world, table, None, GameMode::Creative), None);

        // Со спелого куста собирают ягоды; зелёный не отвечает (на него сыплют муку).
        let bush = IVec3::new(12, 1, 0);
        world.set_block(bush, BlockId::BERRY_BUSH_RIPE);
        assert_eq!(block_use(&world, bush, None, survival), Some(BlockUse::PickBerries));
        world.set_block(bush, BlockId::BERRY_BUSH);
        assert_eq!(block_use(&world, bush, Some(ItemId::BONE_MEAL), survival), None);
    }

    #[test]
    fn ripe_wheat_gives_wheat_and_seeds() {
        let gameplay = Gameplay::new(GameMode::Survival, Inventory::default());
        let ripe = gameplay.on_block_broken(BlockId::wheat(WHEAT_STAGES - 1), IVec3::ZERO);
        assert_eq!(ripe[0], ItemStack::new(ItemId::WHEAT, 1));
        assert_eq!(ripe[1].item, ItemId::SEEDS);
        assert!((1..=3).contains(&ripe[1].count));
        let young = gameplay.on_block_broken(BlockId::wheat(3), IVec3::ZERO);
        assert_eq!(young, [ItemStack::new(ItemId::SEEDS, 1)]);
        assert_eq!(
            gameplay.on_block_broken(BlockId::FARMLAND_WET, IVec3::ZERO),
            [ItemStack::new(ItemId::DIRT, 1)]
        );
    }
}
