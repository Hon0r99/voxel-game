//! Блоки с содержимым: сундуки и печи. Хранятся отдельно от чанков (чанк — только ID блоков)
//! по координатам блока и сохраняются одним текстовым файлом мира.

use std::collections::{HashMap, HashSet, hash_map::Entry};

use glam::IVec3;

use crate::{
    items::{
        ClickButton, ItemId, ItemKind, ItemStack, ToolTier, click_slot, parse_slots,
        serialize_slots,
    },
    world::block::{BlockId, BlockShape},
};

pub const CHEST_SLOTS: usize = 27;
/// Слоты печи: что плавится, топливо, результат.
pub const FURNACE_INPUT: usize = 0;
pub const FURNACE_FUEL: usize = 1;
pub const FURNACE_OUTPUT: usize = 2;
/// Секунд на переплавку одного предмета.
const SMELT_TIME: f32 = 10.0;

/// Что получается из предмета в печи.
pub fn smelting_result(item: ItemId) -> Option<ItemId> {
    // Глина обжигается в терракоту.
    if Some(item) == ItemId::for_block(BlockId::CLAY) {
        return ItemId::for_block(BlockId::TERRACOTTA);
    }
    Some(match item {
        ItemId::IRON_ORE => ItemId::IRON_INGOT,
        ItemId::GOLD_ORE => ItemId::GOLD_INGOT,
        ItemId::RAW_PORKCHOP => ItemId::COOKED_PORKCHOP,
        ItemId::RAW_BEEF => ItemId::COOKED_BEEF,
        ItemId::RAW_MUTTON => ItemId::COOKED_MUTTON,
        ItemId::SAND => ItemId::GLASS,
        ItemId::COBBLESTONE => ItemId::STONE,
        _ => return None,
    })
}

/// Сколько секунд горит предмет как топливо.
pub fn fuel_time(item: ItemId) -> Option<f32> {
    // Деревянные инструменты и мотыги — как в Minecraft, по 10 с.
    if matches!(item.def().kind, ItemKind::Tool(_, ToolTier::Wood)) {
        return Some(10.0);
    }
    // Ступеньки из досок — как доски, брус — как полублок.
    if let Some(block) = item.block()
        && block.building_forms().is_some_and(|forms| forms.full == BlockId::PLANKS)
    {
        match block.def().shape {
            BlockShape::Stairs { .. } => return Some(15.0),
            BlockShape::Post { .. } => return Some(7.5),
            _ => {}
        }
    }
    Some(match item {
        ItemId::LAVA_BUCKET => 1000.0,
        ItemId::COAL => 80.0,
        ItemId::OAK_LOG
        | ItemId::BIRCH_LOG
        | ItemId::SPRUCE_LOG
        | ItemId::ACACIA_LOG
        | ItemId::DARK_OAK_LOG
        | ItemId::JUNGLE_LOG
        | ItemId::PLANKS => 15.0,
        ItemId::CRAFTING_TABLE
        | ItemId::CHEST
        | ItemId::FENCE
        | ItemId::LADDER
        | ItemId::DOOR
        | ItemId::TRAPDOOR
        | ItemId::BOOKSHELF
        | ItemId::BARREL => 15.0,
        ItemId::PLANKS_SLAB => 7.5,
        ItemId::STICK => 5.0,
        _ => return None,
    })
}

/// Что остаётся в слоте топлива, когда предмет сгорел: от ведра лавы — пустое ведро.
fn fuel_remainder(item: ItemId) -> Option<ItemId> {
    (item == ItemId::LAVA_BUCKET).then_some(ItemId::BUCKET)
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Furnace {
    pub slots: [Option<ItemStack>; 3],
    /// Сколько ещё гореть текущему топливу и сколько оно горело всего (для индикатора).
    pub burn_left: f32,
    pub burn_total: f32,
    /// Готовность текущего предмета, 0..1.
    pub progress: f32,
}

impl Furnace {
    pub fn is_burning(&self) -> bool {
        self.burn_left > 0.0
    }

    /// Результат переплавки входного предмета, если для него есть место в выходном слоте.
    fn pending_result(&self) -> Option<ItemId> {
        let result = smelting_result(self.slots[FURNACE_INPUT]?.item)?;
        match self.slots[FURNACE_OUTPUT] {
            None => Some(result),
            Some(out) if out.item == result && out.count < result.def().max_stack => Some(result),
            Some(_) => None,
        }
    }

    pub fn tick(&mut self, dt: f32) {
        let mut remaining = dt;
        while remaining > 0.0 {
            let result = self.pending_result();
            if !self.is_burning() {
                // Новое топливо поджигается, только если есть что плавить.
                let fuel = self.slots[FURNACE_FUEL]
                    .and_then(|stack| Some((stack.item, fuel_time(stack.item)?)));
                match (result, fuel) {
                    (Some(_), Some((item, time))) => {
                        let slot = &mut self.slots[FURNACE_FUEL];
                        take_one(slot);
                        // Остаток (ведро) — в опустевший слот; ведро лавы не стопкуется.
                        if slot.is_none() {
                            *slot = fuel_remainder(item).map(|rest| ItemStack::new(rest, 1));
                        }
                        self.burn_left = time;
                        self.burn_total = time;
                    }
                    _ => {
                        self.progress = 0.0;
                        return;
                    }
                }
            }

            let step = remaining.min(self.burn_left);
            self.burn_left -= step;
            remaining -= step;
            let Some(result) = result else {
                self.progress = 0.0;
                continue;
            };
            self.progress += step / SMELT_TIME;
            if self.progress >= 1.0 {
                // Остаток шага уходит на следующий предмет.
                remaining += (self.progress - 1.0) * SMELT_TIME;
                self.burn_left += (self.progress - 1.0) * SMELT_TIME;
                self.progress = 0.0;
                take_one(&mut self.slots[FURNACE_INPUT]);
                let out = &mut self.slots[FURNACE_OUTPUT];
                match out {
                    Some(stack) => stack.count += 1,
                    None => *out = Some(ItemStack::new(result, 1)),
                }
            }
        }
    }
}

fn take_one(slot: &mut Option<ItemStack>) {
    if let Some(stack) = slot {
        stack.count -= 1;
        if stack.count == 0 {
            *slot = None;
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Container {
    Chest(Box<[Option<ItemStack>; CHEST_SLOTS]>),
    Furnace(Furnace),
}

impl Container {
    fn for_block(block: BlockId) -> Option<Self> {
        match block {
            BlockId::CHEST | BlockId::BARREL => Some(Self::Chest(Box::new([None; CHEST_SLOTS]))),
            BlockId::FURNACE | BlockId::FURNACE_LIT => Some(Self::Furnace(Furnace::default())),
            _ => None,
        }
    }

    pub fn slots(&self) -> &[Option<ItemStack>] {
        match self {
            Self::Chest(slots) => &slots[..],
            Self::Furnace(furnace) => &furnace.slots,
        }
    }

    /// Клик по слоту. Из выхода печи можно только забрать — целиком или добрав к такому же
    /// предмету в руке.
    pub fn click(&mut self, slot: usize, cursor: &mut Option<ItemStack>, button: ClickButton) {
        let output_only = matches!(self, Container::Furnace(_)) && slot == FURNACE_OUTPUT;
        let Some(target) = self.slots_mut().get_mut(slot) else {
            return;
        };
        if output_only {
            let Some(stack) = *target else {
                return;
            };
            match cursor {
                None => {
                    *cursor = Some(stack);
                    *target = None;
                }
                Some(held) if held.item == stack.item => {
                    let space = held.item.def().max_stack - held.count;
                    let moved = space.min(stack.count);
                    held.count += moved;
                    *target = (stack.count > moved)
                        .then(|| ItemStack::new(stack.item, stack.count - moved));
                }
                Some(_) => {}
            }
            return;
        }
        click_slot(target, cursor, button);
    }

    fn slots_mut(&mut self) -> &mut [Option<ItemStack>] {
        match self {
            Self::Chest(slots) => &mut slots[..],
            Self::Furnace(furnace) => &mut furnace.slots,
        }
    }
}

/// Есть ли у блока содержимое (его ПКМ открывает, а не ставит блок рядом).
pub fn has_container(block: BlockId) -> bool {
    Container::for_block(block).is_some()
}

#[derive(Default)]
pub struct Containers {
    map: HashMap<IVec3, Container>,
    /// Клетки, где добыча постройки уже выдана: сундук, поставленный там заново, пуст.
    looted: HashSet<IVec3>,
}

/// Через столько слотов кладётся следующий предмет добычи: 11 взаимно просто с 27 слотами
/// сундука — обход проходит все слоты.
const LOOT_STRIDE: usize = 11;

impl Containers {
    /// Содержимое блока; создаётся пустым при первом обращении.
    #[cfg(test)]
    pub fn open(&mut self, pos: IVec3, block: BlockId) -> Option<&Container> {
        self.open_with_loot(pos, block, || None)
    }

    /// Как `open`, но новый сундук или бочка постройки получает добычу `loot` — один раз
    /// за мир для клетки.
    pub fn open_with_loot(
        &mut self,
        pos: IVec3,
        block: BlockId,
        loot: impl FnOnce() -> Option<Vec<ItemStack>>,
    ) -> Option<&Container> {
        match self.map.entry(pos) {
            Entry::Occupied(entry) => Some(entry.into_mut()),
            Entry::Vacant(entry) => {
                let mut container = Container::for_block(block)?;
                if let Container::Chest(slots) = &mut container
                    && !self.looted.contains(&pos)
                    && let Some(stacks) = loot()
                {
                    self.looted.insert(pos);
                    for (index, stack) in stacks.into_iter().take(CHEST_SLOTS).enumerate() {
                        slots[index * LOOT_STRIDE % CHEST_SLOTS] = Some(stack);
                    }
                }
                Some(entry.insert(container))
            }
        }
    }

    pub fn get(&self, pos: IVec3) -> Option<&Container> {
        self.map.get(&pos)
    }

    /// Блок сломан: содержимое вываливается.
    pub fn remove(&mut self, pos: IVec3) -> Vec<ItemStack> {
        self.map
            .remove(&pos)
            .map(|container| container.slots().iter().flatten().copied().collect())
            .unwrap_or_default()
    }

    /// Клик по слоту контейнера в `pos`.
    pub fn click(
        &mut self,
        pos: IVec3,
        slot: usize,
        cursor: &mut Option<ItemStack>,
        button: ClickButton,
    ) {
        if let Some(container) = self.map.get_mut(&pos) {
            container.click(slot, cursor, button);
        }
    }

    /// Печи горят и плавят, даже когда игрок далеко. Возвращает печи, у которых огонь
    /// зажёгся или погас: их блок нужно сменить.
    pub fn tick(&mut self, dt: f32) -> Vec<(IVec3, bool)> {
        let mut changed = Vec::new();
        for (&pos, container) in &mut self.map {
            if let Container::Furnace(furnace) = container {
                let was_burning = furnace.is_burning();
                furnace.tick(dt);
                if furnace.is_burning() != was_burning {
                    changed.push((pos, furnace.is_burning()));
                }
            }
        }
        changed
    }

    /// Строка на контейнер: `chest x y z слоты` или `furnace x y z слоты горит всего готово`;
    /// клетка с выданной добычей — `looted x y z`.
    pub fn serialize(&self) -> String {
        let mut text = String::new();
        for pos in &self.looted {
            text.push_str(&format!("looted {} {} {}\n", pos.x, pos.y, pos.z));
        }
        for (pos, container) in &self.map {
            let slots = serialize_slots(container.slots());
            let line = match container {
                Container::Chest(_) => format!("chest {} {} {} {slots}\n", pos.x, pos.y, pos.z),
                Container::Furnace(furnace) => format!(
                    "furnace {} {} {} {slots} {} {} {}\n",
                    pos.x, pos.y, pos.z, furnace.burn_left, furnace.burn_total, furnace.progress
                ),
            };
            text.push_str(&line);
        }
        text
    }

    /// Обратное к `serialize`. Повреждённые строки пропускаются с предупреждением.
    pub fn deserialize(text: &str) -> Self {
        let mut containers = Self::default();
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            if let Some(pos) = parse_looted(line) {
                containers.looted.insert(pos);
                continue;
            }
            match parse_line(line) {
                Some((pos, container)) => {
                    containers.map.insert(pos, container);
                }
                None => tracing::warn!("Повреждённая запись контейнера: {line}"),
            }
        }
        containers
    }
}

fn parse_looted(line: &str) -> Option<IVec3> {
    let mut parts = line.split_whitespace();
    if parts.next()? != "looted" {
        return None;
    }
    let mut coordinate = || parts.next()?.parse::<i32>().ok();
    Some(IVec3::new(coordinate()?, coordinate()?, coordinate()?))
}

fn parse_line(line: &str) -> Option<(IVec3, Container)> {
    let parts: Vec<&str> = line.split_whitespace().collect();
    let coordinate = |i: usize| parts.get(i)?.parse::<i32>().ok();
    let pos = IVec3::new(coordinate(1)?, coordinate(2)?, coordinate(3)?);
    let number = |i: usize| parts.get(i)?.parse::<f32>().ok();
    let container = match *parts.first()? {
        "chest" => {
            let slots = parse_slots(parts.get(4)?, CHEST_SLOTS)?;
            Container::Chest(Box::new(slots.try_into().ok()?))
        }
        "furnace" => Container::Furnace(Furnace {
            slots: parse_slots(parts.get(4)?, 3)?.try_into().ok()?,
            burn_left: number(5)?,
            burn_total: number(6)?,
            progress: number(7)?,
        }),
        _ => return None,
    };
    Some((pos, container))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::items::ToolKind;

    fn furnace(input: ItemStack, fuel: ItemStack) -> Furnace {
        Furnace {
            slots: [Some(input), Some(fuel), None],
            ..Furnace::default()
        }
    }

    #[test]
    fn coal_smelts_ore_into_ingots() {
        let mut furnace = furnace(
            ItemStack::new(ItemId::IRON_ORE, 3),
            ItemStack::new(ItemId::COAL, 1),
        );
        furnace.tick(25.0);
        assert_eq!(
            furnace.slots[FURNACE_OUTPUT],
            Some(ItemStack::new(ItemId::IRON_INGOT, 2))
        );
        assert_eq!(furnace.slots[FURNACE_FUEL], None);
        assert!(furnace.is_burning());

        // Руда кончилась — огонь догорает впустую, новое топливо не берётся.
        furnace.tick(100.0);
        assert_eq!(
            furnace.slots[FURNACE_OUTPUT],
            Some(ItemStack::new(ItemId::IRON_INGOT, 3))
        );
        assert!(!furnace.is_burning());
    }

    #[test]
    fn lava_bucket_burns_long_and_leaves_an_empty_bucket() {
        let mut furnace = furnace(
            ItemStack::new(ItemId::IRON_ORE, 64),
            ItemStack::new(ItemId::LAVA_BUCKET, 1),
        );
        furnace.tick(SMELT_TIME * 2.0);
        assert_eq!(
            furnace.slots[FURNACE_FUEL],
            Some(ItemStack::new(ItemId::BUCKET, 1))
        );
        assert!(furnace.burn_left > 900.0);
        // Пустое ведро — не топливо: догорев, печь гаснет.
        furnace.tick(1000.0);
        assert!(!furnace.is_burning());
        assert_eq!(
            furnace.slots[FURNACE_FUEL],
            Some(ItemStack::new(ItemId::BUCKET, 1))
        );
    }

    #[test]
    fn furnace_without_fuel_or_recipe_does_nothing() {
        let mut furnace = furnace(
            ItemStack::new(ItemId::DIRT, 3),
            ItemStack::new(ItemId::COAL, 1),
        );
        furnace.tick(20.0);
        assert_eq!(
            furnace.slots[FURNACE_FUEL],
            Some(ItemStack::new(ItemId::COAL, 1))
        );
        assert!(!furnace.is_burning());
    }

    #[test]
    fn wooden_things_burn_and_clay_bakes() {
        let clay = ItemId::for_block(BlockId::CLAY).unwrap();
        let mut furnace = furnace(
            ItemStack::new(clay, 1),
            ItemStack::new(ItemId::tool(ToolKind::Hoe, ToolTier::Wood), 1),
        );
        furnace.tick(SMELT_TIME);
        assert_eq!(
            furnace.slots[FURNACE_OUTPUT].map(|stack| stack.item),
            ItemId::for_block(BlockId::TERRACOTTA)
        );
        assert_eq!(fuel_time(ItemId::BARREL), Some(15.0));
        assert_eq!(fuel_time(ItemId::tool(ToolKind::Pickaxe, ToolTier::Stone)), None);
    }

    #[test]
    fn containers_survive_serialization() {
        let mut containers = Containers::default();
        let chest = IVec3::new(1, 64, -3);
        containers.open(chest, BlockId::CHEST);
        let mut cursor = Some(ItemStack::new(ItemId::DIAMOND, 5));
        containers.click(chest, 7, &mut cursor, ClickButton::Primary);
        let oven = IVec3::new(-10, 20, 4);
        containers.open(oven, BlockId::FURNACE);
        let mut cursor = Some(ItemStack::new(ItemId::RAW_PORKCHOP, 2));
        containers.click(oven, FURNACE_INPUT, &mut cursor, ClickButton::Primary);

        let restored = Containers::deserialize(&containers.serialize());
        assert_eq!(restored.get(chest), containers.get(chest));
        assert_eq!(restored.get(oven), containers.get(oven));
        assert_eq!(restored.get(chest).unwrap().slots()[7].unwrap().count, 5);
    }

    /// Добыча постройки — только в первый раз: сломанный и поставленный заново сундук пуст,
    /// и это переживает сохранение.
    #[test]
    fn structure_loot_is_given_once() {
        let mut containers = Containers::default();
        let chest = IVec3::new(5, 70, 5);
        let loot = || Some(vec![ItemStack::new(ItemId::BREAD, 2), ItemStack::new(ItemId::COAL, 4)]);
        let slots = containers.open_with_loot(chest, BlockId::CHEST, loot).unwrap().slots();
        assert_eq!(slots[0], Some(ItemStack::new(ItemId::BREAD, 2)));
        assert_eq!(slots[LOOT_STRIDE], Some(ItemStack::new(ItemId::COAL, 4)));
        assert_eq!(containers.remove(chest).len(), 2);

        let mut restored = Containers::deserialize(&containers.serialize());
        let again = restored.open_with_loot(chest, BlockId::CHEST, loot).unwrap();
        assert!(again.slots().iter().all(Option::is_none));
    }
}
