//! Правила игры поверх мира: режим, инвентарь, что выпадает из блоков и что тратится.

use glam::IVec3;

use crate::{
    hud::InventoryTarget,
    items::{ClickButton, Inventory, ItemId, ItemStack, block_drop},
    world::{block::BlockId, noise::hash2},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameMode {
    /// Блоки добываются и тратятся, полёта нет.
    Survival,
    /// Бесконечные блоки, полёт, любые предметы из палитры.
    Creative,
}

pub struct Gameplay {
    pub mode: GameMode,
    pub inventory: Inventory,
    /// Стек «в руке» в окне инвентаря.
    pub cursor_stack: Option<ItemStack>,
}

impl Gameplay {
    pub fn new(mode: GameMode, inventory: Inventory) -> Self {
        Self {
            mode,
            inventory,
            cursor_stack: None,
        }
    }

    pub fn is_creative(&self) -> bool {
        self.mode == GameMode::Creative
    }

    /// Блок сломан игроком: в выживании его добыча попадает в инвентарь.
    pub fn on_block_broken(&mut self, block: BlockId, pos: IVec3) {
        if self.is_creative() {
            return;
        }
        // Случайность редкой добычи зависит от места — без отдельного генератора.
        let roll = hash2(pos.y as u64, pos.x, pos.z);
        if let Some((item, count)) = block_drop(block, roll) {
            self.inventory.add(item, count);
        }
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
        if let Some(item) = ItemId::for_block(block) {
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
            InventoryTarget::Panel | InventoryTarget::Outside => {}
        }
    }

    /// Окно инвентаря закрыто: предмет из руки возвращается в инвентарь.
    pub fn close_inventory(&mut self) {
        if let Some(stack) = self.cursor_stack.take()
            && !self.is_creative()
        {
            self.inventory.add(stack.item, stack.count);
        }
    }

    /// Выбор слота хотбара колесом мыши: `steps` > 0 — вправо, с переходом по кругу.
    pub fn scroll_hotbar(&mut self, steps: i32) {
        let slots = crate::items::HOTBAR_SLOTS as i32;
        self.inventory.selected =
            (self.inventory.selected as i32 + steps).rem_euclid(slots) as usize;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survival_collects_drops_and_spends_blocks() {
        let mut gameplay = Gameplay::new(GameMode::Survival, Inventory::default());
        gameplay.on_block_broken(BlockId::STONE, IVec3::new(1, 2, 3));
        assert_eq!(
            gameplay.inventory.slots[0],
            Some(ItemStack::new(ItemId::COBBLESTONE, 1))
        );
        assert_eq!(gameplay.block_to_place(), Some(BlockId::COBBLESTONE));
        gameplay.consume_placed();
        assert_eq!(gameplay.inventory.slots[0], None);
    }

    #[test]
    fn creative_has_infinite_blocks_and_palette() {
        let mut gameplay = Gameplay::new(GameMode::Creative, Inventory::default());
        gameplay.on_block_broken(BlockId::STONE, IVec3::ZERO);
        assert_eq!(gameplay.inventory.slots[0], None);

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
    fn hotbar_scroll_wraps() {
        let mut gameplay = Gameplay::new(GameMode::Survival, Inventory::default());
        gameplay.scroll_hotbar(-1);
        assert_eq!(gameplay.inventory.selected, 8);
        gameplay.scroll_hotbar(2);
        assert_eq!(gameplay.inventory.selected, 1);
    }
}
