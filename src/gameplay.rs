//! Правила игры поверх мира: режим, инвентарь, что выпадает из блоков и что тратится.

use glam::IVec3;

use crate::{
    crafting,
    hud::InventoryTarget,
    items::{
        ClickButton, Inventory, ItemId, ItemKind, ItemStack, ToolKind, ToolTier, block_drop,
        bonus_drop, click_slot,
    },
    world::{block::BlockId, noise::hash2},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GameMode {
    /// Блоки добываются и тратятся, полёта нет.
    Survival,
    /// Бесконечные блоки, полёт, любые предметы из палитры.
    Creative,
}

/// Как добывается блок.
struct Mining {
    /// Секунд на добычу голыми руками без штрафа (как «прочность» в Minecraft).
    hardness: f32,
    /// Инструмент, который ускоряет добычу.
    tool: Option<ToolKind>,
    /// Без инструмента этого класса и не хуже этого материала блок ничего не роняет
    /// и добывается втрое дольше.
    required: Option<ToolTier>,
}

/// `None` — блок нельзя сломать (бедрок) или он не добывается (жидкости, воздух).
fn mining(block: BlockId) -> Option<Mining> {
    use ToolKind::{Axe, Pickaxe, Shovel};
    // Полублок добывается как его полный блок, только вдвое быстрее.
    if let Some(full) = block.slab_full() {
        return mining(full).map(|full| Mining {
            hardness: full.hardness * 0.5,
            ..full
        });
    }
    // Половины кровати и двери, лестницы по сторонам — как один блок.
    if block.base() != block {
        return mining(block.base());
    }
    if block.wheat_stage().is_some() {
        return mining(BlockId::TALL_GRASS);
    }
    let (hardness, tool, required) = match block {
        BlockId::DIRT | BlockId::SAND | BlockId::RED_SAND => (0.5, Some(Shovel), None),
        BlockId::CLAY
        | BlockId::MUD
        | BlockId::PODZOL
        | BlockId::DRY_GRASS
        | BlockId::FARMLAND
        | BlockId::FARMLAND_WET => (0.6, Some(Shovel), None),
        BlockId::GRANITE | BlockId::DIORITE | BlockId::ANDESITE => {
            (1.5, Some(Pickaxe), Some(ToolTier::Wood))
        }
        BlockId::DEEPSLATE => (3.0, Some(Pickaxe), Some(ToolTier::Wood)),
        BlockId::TERRACOTTA
        | BlockId::WHITE_TERRACOTTA
        | BlockId::ORANGE_TERRACOTTA
        | BlockId::YELLOW_TERRACOTTA
        | BlockId::RED_TERRACOTTA
        | BlockId::BROWN_TERRACOTTA
        | BlockId::BASALT => (1.25, Some(Pickaxe), Some(ToolTier::Wood)),
        BlockId::ICE | BlockId::PACKED_ICE => (0.5, Some(Pickaxe), None),
        BlockId::GRASS | BlockId::GRAVEL => (0.6, Some(Shovel), None),
        BlockId::SNOW => (0.2, Some(Shovel), None),
        _ if block.snow_layer_eighths().is_some() => (0.1, Some(Shovel), None),
        BlockId::STONE => (1.5, Some(Pickaxe), Some(ToolTier::Wood)),
        BlockId::COBBLESTONE => (2.0, Some(Pickaxe), Some(ToolTier::Wood)),
        BlockId::SANDSTONE => (0.8, Some(Pickaxe), Some(ToolTier::Wood)),
        BlockId::COAL_ORE => (3.0, Some(Pickaxe), Some(ToolTier::Wood)),
        BlockId::IRON_ORE => (3.0, Some(Pickaxe), Some(ToolTier::Stone)),
        BlockId::GOLD_ORE | BlockId::DIAMOND_ORE => (3.0, Some(Pickaxe), Some(ToolTier::Iron)),
        BlockId::OAK_LOG
        | BlockId::BIRCH_LOG
        | BlockId::SPRUCE_LOG
        | BlockId::PLANKS
        | BlockId::OAK_TRUNK
        | BlockId::BIRCH_TRUNK
        | BlockId::SPRUCE_TRUNK
        | BlockId::ACACIA_LOG
        | BlockId::ACACIA_TRUNK
        | BlockId::DARK_OAK_LOG
        | BlockId::DARK_OAK_TRUNK
        | BlockId::JUNGLE_LOG
        | BlockId::JUNGLE_TRUNK => (2.0, Some(Axe), None),
        BlockId::OAK_BRANCH
        | BlockId::BIRCH_BRANCH
        | BlockId::SPRUCE_BRANCH
        | BlockId::ACACIA_BRANCH
        | BlockId::DARK_OAK_BRANCH
        | BlockId::JUNGLE_BRANCH => (0.8, Some(Axe), None),
        BlockId::CRAFTING_TABLE | BlockId::CHEST => (2.5, Some(Axe), None),
        BlockId::FURNACE | BlockId::FURNACE_LIT => (3.5, Some(Pickaxe), Some(ToolTier::Wood)),
        BlockId::GLASS => (0.3, None, None),
        BlockId::WOOL => (0.8, None, None),
        BlockId::BED => (0.2, None, None),
        BlockId::FENCE => (2.0, Some(Axe), None),
        BlockId::DOOR => (3.0, Some(Axe), None),
        BlockId::LADDER => (0.4, Some(Axe), None),
        BlockId::CAMPFIRE | BlockId::CAMPFIRE_OFF => (2.0, Some(Axe), None),
        BlockId::LANTERN | BlockId::LANTERN_HANGING | BlockId::CHAIN => {
            (1.0, Some(Pickaxe), Some(ToolTier::Wood))
        }
        BlockId::TRAPDOOR => (1.0, Some(Axe), None),
        BlockId::BOOKSHELF => (1.5, Some(Axe), None),
        BlockId::BARREL => (2.0, Some(Axe), None),
        BlockId::OAK_LEAVES
        | BlockId::BIRCH_LEAVES
        | BlockId::SPRUCE_LEAVES
        | BlockId::ACACIA_LEAVES
        | BlockId::DARK_OAK_LEAVES
        | BlockId::JUNGLE_LEAVES
        | BlockId::PALM_LEAVES => (0.2, None, None),
        BlockId::MOSSY_COBBLESTONE => (2.0, Some(Pickaxe), Some(ToolTier::Wood)),
        BlockId::CACTUS => (0.4, None, None),
        BlockId::TALL_GRASS
        | BlockId::YELLOW_FLOWER
        | BlockId::RED_FLOWER
        | BlockId::FERN
        | BlockId::DEAD_BUSH
        | BlockId::TORCH
        | BlockId::SHORT_GRASS
        | BlockId::PEBBLES
        | BlockId::TWIGS
        | BlockId::CLOVER
        | BlockId::BROWN_MUSHROOM
        | BlockId::RED_MUSHROOM => (0.0, None, None),
        _ => return None,
    };
    Some(Mining {
        hardness,
        tool,
        required,
    })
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
    let mining = mining(block)?;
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
    mining(block).is_some_and(|mining| tool_matches(&mining, held).1)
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
    let instant = mining(block).is_none_or(|mining| mining.hardness == 0.0);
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

pub struct Gameplay {
    pub mode: GameMode,
    pub inventory: Inventory,
    /// Стек «в руке» в окне инвентаря.
    pub cursor_stack: Option<ItemStack>,
    /// Сетка крафта построчно; используется квадрат `craft_size × craft_size`.
    pub craft_grid: [Option<ItemStack>; 9],
    /// 2 — в инвентаре, 3 — у верстака.
    pub craft_size: usize,
}

impl Gameplay {
    pub fn new(mode: GameMode, inventory: Inventory) -> Self {
        Self {
            mode,
            inventory,
            cursor_stack: None,
            craft_grid: [None; 9],
            craft_size: 2,
        }
    }

    /// Открывается окно крафта нужного размера (инвентарь — 2, верстак — 3).
    pub fn open_crafting(&mut self, size: usize) {
        self.craft_size = size;
    }

    /// Что получится из текущей сетки.
    pub fn craft_result(&self) -> Option<ItemStack> {
        let side = self.craft_size;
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
        block_drop(block, roll)
            .into_iter()
            .chain(bonus_drop(block, roll))
            .map(|(item, count)| ItemStack::new(item, count))
            .collect()
    }

    /// Всё содержимое инвентаря, сетки крафта и руки — то, что рассыпается при смерти.
    pub fn take_all_items(&mut self) -> Vec<ItemStack> {
        let mut items: Vec<ItemStack> = self.cursor_stack.take().into_iter().collect();
        items.extend(self.craft_grid.iter_mut().filter_map(Option::take));
        items.extend(self.inventory.slots.iter_mut().filter_map(Option::take));
        items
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
            // Сундуки и печи хранит игра, клик по ним обрабатывает она.
            InventoryTarget::Container(_) | InventoryTarget::Panel | InventoryTarget::Outside => {}
        }
    }

    /// Окно инвентаря закрыто: предмет из руки и содержимое сетки крафта возвращаются
    /// в инвентарь.
    pub fn close_inventory(&mut self) {
        let creative = self.is_creative();
        let leftovers = self
            .cursor_stack
            .take()
            .into_iter()
            .chain(self.craft_grid.iter_mut().filter_map(Option::take));
        for stack in leftovers {
            if !creative {
                self.inventory.add_stack(stack);
            }
        }
        self.craft_size = 2;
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
    match (block, held.def().kind) {
        (BlockId::CAMPFIRE, ItemKind::Tool(ToolKind::Shovel, _)) => Some(BlockId::CAMPFIRE_OFF),
        (BlockId::CAMPFIRE_OFF, _) if held == ItemId::TORCH => Some(BlockId::CAMPFIRE),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::block::WHEAT_STAGES;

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
        gameplay.close_inventory();
        assert_eq!(
            gameplay.inventory.slots[0],
            Some(ItemStack::new(ItemId::PLANKS, 8))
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
