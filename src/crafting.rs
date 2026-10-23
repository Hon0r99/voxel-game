//! Рецепты крафта и их распознавание в сетке 2×2 или 3×3.

use std::sync::OnceLock;

use crate::{
    items::{ArmorSlot, ArmorTier, ItemId, ItemStack, ToolKind, ToolTier},
    world::block::BUILDING_FORMS,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ingredient {
    Item(ItemId),
    /// Бревно любой породы.
    AnyLog,
}

impl Ingredient {
    fn matches(self, item: ItemId) -> bool {
        match self {
            Self::Item(wanted) => wanted == item,
            Self::AnyLog => matches!(
                item,
                ItemId::OAK_LOG
                    | ItemId::BIRCH_LOG
                    | ItemId::SPRUCE_LOG
                    | ItemId::ACACIA_LOG
                    | ItemId::DARK_OAK_LOG
                    | ItemId::JUNGLE_LOG
            ),
        }
    }
}

struct Recipe {
    /// Строки формы; пробел — пустая клетка. Для бесформенного рецепта — пусто.
    pattern: Vec<&'static str>,
    key: Vec<(char, Ingredient)>,
    /// Ингредиенты бесформенного рецепта (порядок не важен).
    shapeless: Vec<Ingredient>,
    result: ItemStack,
}

fn shaped(pattern: &[&'static str], key: &[(char, Ingredient)], item: ItemId, count: u8) -> Recipe {
    Recipe {
        pattern: pattern.to_vec(),
        key: key.to_vec(),
        shapeless: Vec::new(),
        result: ItemStack::new(item, count),
    }
}

fn shapeless(ingredients: &[Ingredient], item: ItemId, count: u8) -> Recipe {
    Recipe {
        pattern: Vec::new(),
        key: Vec::new(),
        shapeless: ingredients.to_vec(),
        result: ItemStack::new(item, count),
    }
}

fn recipes() -> &'static [Recipe] {
    static RECIPES: OnceLock<Vec<Recipe>> = OnceLock::new();
    RECIPES.get_or_init(|| {
        use Ingredient::{AnyLog, Item};
        let planks = Item(ItemId::PLANKS);
        let stick = Item(ItemId::STICK);
        let glass = Item(ItemId::GLASS);
        let obsidian = Item(ItemId::OBSIDIAN);

        let mut recipes = vec![
            shapeless(&[AnyLog], ItemId::PLANKS, 4),
            shaped(&["P", "P"], &[('P', planks)], ItemId::STICK, 4),
            shaped(&["PP", "PP"], &[('P', planks)], ItemId::CRAFTING_TABLE, 1),
            shaped(
                &["C", "S"],
                &[('C', Item(ItemId::COAL)), ('S', stick)],
                ItemId::TORCH,
                4,
            ),
            // Снаряжение, открывающее новые места: водолазный шлем (железо и стекло),
            // обсидиановые сапоги, планер (кожаное крыло на палках).
            shaped(
                &["III", "IGI"],
                &[('I', Item(ItemId::IRON_INGOT)), ('G', glass)],
                ItemId::DIVING_HELMET,
                1,
            ),
            shaped(
                &["O O", "O O"],
                &[('O', obsidian)],
                ItemId::OBSIDIAN_BOOTS,
                1,
            ),
            shaped(
                &["LLL", "S S"],
                &[('L', Item(ItemId::LEATHER)), ('S', stick)],
                ItemId::GLIDER,
                1,
            ),
            // Спальник для походов: шерсть на коже.
            shaped(
                &["WW", "LL"],
                &[('W', Item(ItemId::WOOL)), ('L', Item(ItemId::LEATHER))],
                ItemId::BEDROLL,
                1,
            ),
            // Смола тайги — факелы без угля.
            shaped(
                &["R", "S"],
                &[('R', Item(ItemId::RESIN)), ('S', stick)],
                ItemId::TORCH,
                4,
            ),
            // Светящиеся метки для шахт: смола или костная мука с углём.
            shapeless(&[Item(ItemId::RESIN), Item(ItemId::COAL)], ItemId::GLOW_MARK, 4),
            shapeless(&[Item(ItemId::BONE_MEAL), Item(ItemId::COAL)], ItemId::GLOW_MARK, 2),
            // Глина болот и рек: комки — обратно в блок, обожжённые — кирпичи.
            shaped(&["CC", "CC"], &[('C', Item(ItemId::CLAY_BALL))], ItemId::CLAY, 1),
            shaped(&["BB", "BB"], &[('B', Item(ItemId::BRICK))], ItemId::BRICKS, 1),
            // Кости: мука для роста, блок из муки и обратно.
            shapeless(&[Item(ItemId::BONE)], ItemId::BONE_MEAL, 3),
            shaped(
                &["MMM", "MMM", "MMM"],
                &[('M', Item(ItemId::BONE_MEAL))],
                ItemId::BONE_BLOCK,
                1,
            ),
            shapeless(&[Item(ItemId::BONE_BLOCK)], ItemId::BONE_MEAL, 9),
            // Черника тайги: пирог сытнее хлеба.
            shaped(
                &["BBB", "WWW"],
                &[('B', Item(ItemId::BLUEBERRIES)), ('W', Item(ItemId::WHEAT))],
                ItemId::BERRY_PIE,
                1,
            ),
            shaped(&["PPP", "P P", "PPP"], &[('P', planks)], ItemId::CHEST, 1),
            shaped(
                &["WWW", "PPP"],
                &[('W', Item(ItemId::WOOL)), ('P', planks)],
                ItemId::BED,
                1,
            ),
            shaped(&["WWW"], &[('W', Item(ItemId::WHEAT))], ItemId::BREAD, 1),
            shaped(&["PP", "PP", "PP"], &[('P', planks)], ItemId::DOOR, 3),
            shaped(&["S S", "SSS", "S S"], &[('S', stick)], ItemId::LADDER, 3),
            shaped(
                &["PSP", "PSP"],
                &[('P', planks), ('S', stick)],
                ItemId::FENCE,
                3,
            ),
            shaped(
                &["CCC", "C C", "CCC"],
                &[('C', Item(ItemId::COBBLESTONE))],
                ItemId::FURNACE,
                1,
            ),
            shapeless(&[Item(ItemId::SNOW_SLAB)], ItemId::SNOW_LAYER, 4),
            shaped(
                &[" I ", "ITI", " I "],
                &[('I', Item(ItemId::IRON_INGOT)), ('T', Item(ItemId::TORCH))],
                ItemId::LANTERN,
                1,
            ),
            shaped(&["I", "I"], &[('I', Item(ItemId::IRON_INGOT))], ItemId::CHAIN, 3),
            shaped(&["I I", " I "], &[('I', Item(ItemId::IRON_INGOT))], ItemId::BUCKET, 1),
            shaped(&["PPP", "PPP"], &[('P', planks)], ItemId::TRAPDOOR, 2),
            shaped(
                &["PPP", "SSS", "PPP"],
                &[('P', planks), ('S', stick)],
                ItemId::BOOKSHELF,
                1,
            ),
            shaped(
                &["PSP", "P P", "PSP"],
                &[('P', planks), ('S', Item(ItemId::PLANKS_SLAB))],
                ItemId::BARREL,
                1,
            ),
            shaped(
                &[" S ", "SCS", "LLL"],
                &[('S', stick), ('C', Item(ItemId::COAL)), ('L', AnyLog)],
                ItemId::CAMPFIRE,
                1,
            ),
        ];

        // Формы строительных материалов: три блока в ряд — шесть полублоков, три в столбик —
        // шесть брусьев, лесенкой из шести — четыре ступеньки.
        recipes.push(shaped(&["MMM"], &[('M', Item(ItemId::SNOW))], ItemId::SNOW_SLAB, 6));
        for forms in &BUILDING_FORMS {
            let item = |block| ItemId::for_block(block).expect("у формы есть предмет");
            let key = [('M', Item(item(forms.full)))];
            recipes.push(shaped(&["MMM"], &key, item(forms.slab), 6));
            recipes.push(shaped(&["M", "M", "M"], &key, item(forms.post), 6));
            recipes.push(shaped(&["M  ", "MM ", "MMM"], &key, item(forms.stairs), 4));
        }

        for (material, tier) in [
            (ItemId::PLANKS, ToolTier::Wood),
            (ItemId::COBBLESTONE, ToolTier::Stone),
            (ItemId::IRON_INGOT, ToolTier::Iron),
            (ItemId::DIAMOND, ToolTier::Diamond),
        ] {
            let key = [('M', Item(material)), ('S', stick)];
            let tools: [(&[&'static str], ToolKind); 5] = [
                (&["MMM", " S ", " S "], ToolKind::Pickaxe),
                (&["MM", "MS", " S"], ToolKind::Axe),
                (&["M", "S", "S"], ToolKind::Shovel),
                (&["M", "M", "S"], ToolKind::Sword),
                (&["MM", " S", " S"], ToolKind::Hoe),
            ];
            for (pattern, kind) in tools {
                recipes.push(shaped(pattern, &key, ItemId::tool(kind, tier), 1));
            }
        }

        for tier in ArmorTier::ALL {
            let key = [('M', Item(tier.material()))];
            let pieces: [(&[&'static str], ArmorSlot); 4] = [
                (&["MMM", "M M"], ArmorSlot::Head),
                (&["M M", "MMM", "MMM"], ArmorSlot::Chest),
                (&["MMM", "M M", "M M"], ArmorSlot::Legs),
                (&["M M", "M M"], ArmorSlot::Feet),
            ];
            for (pattern, slot) in pieces {
                recipes.push(shaped(pattern, &key, ItemId::armor(slot, tier), 1));
            }
        }
        recipes
    })
}

/// Результат крафта для квадратной сетки `side × side` (построчно).
/// Ремонт в мастерской даёт сверх суммы прочностей такую долю полной прочности.
pub const REPAIR_BONUS: f32 = 0.1;

/// Ремонт в мастерской: в сетке ровно два одинаковых предмета с прочностью (инструменты,
/// броня), хотя бы один изношен, — один предмет с их общей прочностью плюс `REPAIR_BONUS`.
pub fn repair(grid: &[Option<ItemStack>]) -> Option<ItemStack> {
    let mut filled = grid.iter().flatten();
    let (a, b) = (filled.next()?, filled.next()?);
    if filled.next().is_some() || a.item != b.item || a.count != 1 || b.count != 1 {
        return None;
    }
    let max = a.item.def().durability()?;
    if a.wear == 0 && b.wear == 0 {
        return None;
    }
    let left = u32::from(max - a.wear.min(max)) + u32::from(max - b.wear.min(max))
        + (f32::from(max) * REPAIR_BONUS) as u32;
    let mut repaired = ItemStack::new(a.item, 1);
    repaired.wear = max - left.min(u32::from(max)) as u16;
    Some(repaired)
}

pub fn craft(grid: &[Option<ItemId>], side: usize) -> Option<ItemStack> {
    debug_assert_eq!(grid.len(), side * side);
    let filled: Vec<(usize, usize, ItemId)> = (0..side * side)
        .filter_map(|i| grid[i].map(|item| (i % side, i / side, item)))
        .collect();
    if filled.is_empty() {
        return None;
    }

    // Обрезка до занятой области: форма не зависит от положения в сетке.
    let min_x = filled.iter().map(|c| c.0).min()?;
    let max_x = filled.iter().map(|c| c.0).max()?;
    let min_y = filled.iter().map(|c| c.1).min()?;
    let max_y = filled.iter().map(|c| c.1).max()?;
    let (width, height) = (max_x - min_x + 1, max_y - min_y + 1);
    let cell = |x: usize, y: usize| grid[(min_y + y) * side + min_x + x];

    recipes()
        .iter()
        .find(|recipe| {
            if recipe.pattern.is_empty() {
                matches_shapeless(recipe, &filled)
            } else {
                matches_shaped(recipe, width, height, &cell)
            }
        })
        .map(|recipe| recipe.result)
}

fn matches_shaped(
    recipe: &Recipe,
    width: usize,
    height: usize,
    cell: &dyn Fn(usize, usize) -> Option<ItemId>,
) -> bool {
    let pattern_width = recipe.pattern[0].len();
    if recipe.pattern.len() != height || pattern_width != width {
        return false;
    }
    // Форма подходит и в зеркальном виде (топор левый и правый).
    [false, true].into_iter().any(|mirror| {
        recipe.pattern.iter().enumerate().all(|(y, row)| {
            row.chars().enumerate().all(|(x, symbol)| {
                let x = if mirror { width - 1 - x } else { x };
                let wanted = recipe
                    .key
                    .iter()
                    .find(|(key, _)| *key == symbol)
                    .map(|(_, ingredient)| *ingredient);
                match (wanted, cell(x, y)) {
                    (None, None) => true,
                    (Some(ingredient), Some(item)) => ingredient.matches(item),
                    _ => false,
                }
            })
        })
    })
}

fn matches_shapeless(recipe: &Recipe, filled: &[(usize, usize, ItemId)]) -> bool {
    if recipe.shapeless.len() != filled.len() {
        return false;
    }
    let mut used = vec![false; filled.len()];
    recipe.shapeless.iter().all(|ingredient| {
        let found = filled
            .iter()
            .enumerate()
            .find(|(index, (_, _, item))| !used[*index] && ingredient.matches(*item));
        if let Some((index, _)) = found {
            used[index] = true;
            true
        } else {
            false
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid3(cells: [Option<ItemId>; 9]) -> Option<ItemStack> {
        craft(&cells, 3)
    }

    const P: Option<ItemId> = Some(ItemId::PLANKS);
    const S: Option<ItemId> = Some(ItemId::STICK);
    const C: Option<ItemId> = Some(ItemId::COBBLESTONE);
    const N: Option<ItemId> = None;

    #[test]
    fn workshop_repairs_two_worn_tools_with_a_bonus() {
        let pickaxe = ItemId::tool(ToolKind::Pickaxe, ToolTier::Iron);
        let max = pickaxe.def().durability().unwrap();
        let worn = |wear: u16| {
            let mut stack = ItemStack::new(pickaxe, 1);
            stack.wear = wear;
            Some(stack)
        };
        let mut grid = [None; 9];
        grid[0] = worn(200);
        grid[7] = worn(150);
        let repaired = repair(&grid).unwrap();
        let expected = (max - 200) + (max - 150) + (f32::from(max) * REPAIR_BONUS) as u16;
        assert_eq!(repaired.wear, max - expected);
        // Почти новые — не больше полной прочности.
        grid[0] = worn(5);
        grid[7] = worn(0);
        assert_eq!(repair(&grid).unwrap().wear, 0);
        // Оба новые, разные предметы, третий предмет — не ремонт.
        grid[0] = worn(0);
        assert_eq!(repair(&grid), None);
        grid[0] = Some(ItemStack::new(ItemId::tool(ToolKind::Axe, ToolTier::Iron), 1));
        assert_eq!(repair(&grid), None);
        grid[0] = worn(10);
        grid[4] = Some(ItemStack::new(ItemId::STICK, 1));
        assert_eq!(repair(&grid), None);
    }

    #[test]
    fn gear_for_new_places_is_craftable() {
        let i = Some(ItemId::IRON_INGOT);
        let g = Some(ItemId::GLASS);
        let o = Some(ItemId::OBSIDIAN);
        let l = Some(ItemId::LEATHER);
        assert_eq!(
            grid3([i, i, i, i, g, i, N, N, N]).map(|s| s.item),
            Some(ItemId::DIVING_HELMET)
        );
        assert_eq!(
            grid3([o, N, o, o, N, o, N, N, N]).map(|s| s.item),
            Some(ItemId::OBSIDIAN_BOOTS)
        );
        assert_eq!(
            grid3([l, l, l, S, N, S, N, N, N]).map(|s| s.item),
            Some(ItemId::GLIDER)
        );
        assert_eq!(
            ItemId::DIVING_HELMET.def().kind,
            crate::items::ItemKind::Armor(ArmorSlot::Head, ArmorTier::Iron)
        );
    }

    #[test]
    fn taiga_resin_makes_torches_burns_and_venison_cooks() {
        assert_eq!(
            grid3([N, Some(ItemId::RESIN), N, N, S, N, N, N, N]),
            Some(ItemStack::new(ItemId::TORCH, 4))
        );
        assert!(crate::containers::fuel_time(ItemId::RESIN).is_some());
        assert_eq!(
            crate::containers::smelting_result(ItemId::RAW_VENISON),
            Some(ItemId::COOKED_VENISON)
        );
        // Смолу роняет ствол сгенерированной ели, а не бревно игрока.
        let resin = |block: crate::world::block::BlockId| {
            (0..64u64).any(|roll| {
                crate::items::block_loot(block, roll.wrapping_mul(0x9e37_79b9_7f4a_7c15))
                    .any(|(item, _)| item == ItemId::RESIN)
            })
        };
        assert!(resin(crate::world::block::BlockId::SPRUCE_TRUNK));
        assert!(!resin(crate::world::block::BlockId::SPRUCE_LOG));
    }

    #[test]
    fn clay_bones_and_berries_have_several_uses() {
        use crate::containers::smelting_result;
        let clay = Some(ItemId::CLAY_BALL);
        // Глина роняет комки; комок обжигается в кирпич, четыре кирпича — блок.
        let loot: Vec<_> = crate::items::block_loot(crate::world::block::BlockId::CLAY, 0).collect();
        assert_eq!(loot, vec![(ItemId::CLAY_BALL, 4)]);
        assert_eq!(grid3([clay, clay, N, clay, clay, N, N, N, N]), Some(ItemStack::new(ItemId::CLAY, 1)));
        assert_eq!(smelting_result(ItemId::CLAY_BALL), Some(ItemId::BRICK));
        let brick = Some(ItemId::BRICK);
        assert_eq!(
            grid3([brick, brick, N, brick, brick, N, N, N, N]),
            Some(ItemStack::new(ItemId::BRICKS, 1))
        );
        let bricks = Some(ItemId::BRICKS);
        assert_eq!(
            grid3([bricks, bricks, bricks, N, N, N, N, N, N]),
            Some(ItemStack::new(ItemId::BRICK_SLAB, 6))
        );
        // Кость — мука, мука — блок и обратно.
        assert_eq!(
            grid3([Some(ItemId::BONE), N, N, N, N, N, N, N, N]),
            Some(ItemStack::new(ItemId::BONE_MEAL, 3))
        );
        assert_eq!(
            grid3([Some(ItemId::BONE_MEAL); 9]),
            Some(ItemStack::new(ItemId::BONE_BLOCK, 1))
        );
        assert_eq!(
            grid3([Some(ItemId::BONE_BLOCK), N, N, N, N, N, N, N, N]),
            Some(ItemStack::new(ItemId::BONE_MEAL, 9))
        );
        // Светящиеся метки: смола или мука с углём; метка светит, но слабее факела.
        let coal = Some(ItemId::COAL);
        assert_eq!(
            grid3([Some(ItemId::RESIN), coal, N, N, N, N, N, N, N]),
            Some(ItemStack::new(ItemId::GLOW_MARK, 4))
        );
        assert_eq!(
            grid3([N, N, N, coal, Some(ItemId::BONE_MEAL), N, N, N, N]),
            Some(ItemStack::new(ItemId::GLOW_MARK, 2))
        );
        let mark = crate::world::block::BlockId::GLOW_MARK.def();
        assert!(mark.light_emission > 0 && mark.light_emission < 14);
        // Черника — еда и пирог.
        let berry = Some(ItemId::BLUEBERRIES);
        let wheat = Some(ItemId::WHEAT);
        assert_eq!(
            grid3([berry, berry, berry, wheat, wheat, wheat, N, N, N]),
            Some(ItemStack::new(ItemId::BERRY_PIE, 1))
        );
    }

    #[test]
    fn log_becomes_planks_anywhere_in_grid() {
        let mut cells = [None; 4];
        cells[3] = Some(ItemId::BIRCH_LOG);
        assert_eq!(craft(&cells, 2), Some(ItemStack::new(ItemId::PLANKS, 4)));
    }

    #[test]
    fn shaped_recipes_ignore_offset_and_accept_mirror() {
        // Палки в правом столбце.
        assert_eq!(
            grid3([N, N, P, N, N, P, N, N, N]),
            Some(ItemStack::new(ItemId::STICK, 4))
        );
        let pickaxe = ItemId::tool(ToolKind::Pickaxe, ToolTier::Stone);
        assert_eq!(
            grid3([C, C, C, N, S, N, N, S, N]).map(|s| s.item),
            Some(pickaxe)
        );

        let axe = ItemId::tool(ToolKind::Axe, ToolTier::Wood);
        assert_eq!(
            grid3([P, P, N, P, S, N, N, S, N]).map(|s| s.item),
            Some(axe)
        );
        assert_eq!(
            grid3([N, P, P, N, S, P, N, S, N]).map(|s| s.item),
            Some(axe)
        );
    }

    #[test]
    fn wrong_shapes_and_extra_items_do_not_craft() {
        assert_eq!(grid3([P, P, P, N, S, N, N, N, N]), None);
        assert_eq!(grid3([P, P, P, N, S, N, N, S, S]), None);
        assert_eq!(craft(&[None; 4], 2), None);
    }

    #[test]
    fn building_blocks_make_slabs_posts_and_stairs() {
        let g = Some(ItemId::for_block(crate::world::block::BlockId::GRANITE).unwrap());
        let forms = crate::world::block::BlockId::GRANITE.building_forms().unwrap();
        let item = |block| ItemId::for_block(block).unwrap();
        assert_eq!(
            grid3([N, N, N, N, N, N, g, g, g]),
            Some(ItemStack::new(item(forms.slab), 6))
        );
        assert_eq!(
            grid3([N, g, N, N, g, N, N, g, N]),
            Some(ItemStack::new(item(forms.post), 6))
        );
        // Лесенка в любую сторону.
        let stairs = Some(ItemStack::new(item(forms.stairs), 4));
        assert_eq!(grid3([g, N, N, g, g, N, g, g, g]), stairs);
        assert_eq!(grid3([N, N, g, N, g, g, g, g, g]), stairs);
        // Две доски в столбик — по-прежнему палки, три — брус.
        assert_eq!(grid3([P, N, N, P, N, N, N, N, N]).map(|s| s.item), Some(ItemId::STICK));
        let planks_post = item(crate::world::block::BlockId::PLANKS.building_forms().unwrap().post);
        assert_eq!(grid3([P, N, N, P, N, N, P, N, N]).map(|s| s.item), Some(planks_post));
    }

    #[test]
    fn ring_of_cobblestone_makes_furnace() {
        let c = Some(ItemId::COBBLESTONE);
        let cells = [c, c, c, c, None, c, c, c, c];
        assert_eq!(craft(&cells, 3), Some(ItemStack::new(ItemId::FURNACE, 1)));
    }

    #[test]
    fn iron_and_torch_make_lantern_and_planks_make_barrel() {
        let (i, t) = (Some(ItemId::IRON_INGOT), Some(ItemId::TORCH));
        let cells = [None, i, None, i, t, i, None, i, None];
        assert_eq!(craft(&cells, 3), Some(ItemStack::new(ItemId::LANTERN, 1)));
        // Три слитка уголком — ведро.
        let cells = [i, None, i, None, i, None, None, None, None];
        assert_eq!(craft(&cells, 3), Some(ItemStack::new(ItemId::BUCKET, 1)));
        let (p, s) = (Some(ItemId::PLANKS), Some(ItemId::PLANKS_SLAB));
        let cells = [p, s, p, p, None, p, p, s, p];
        assert_eq!(craft(&cells, 3), Some(ItemStack::new(ItemId::BARREL, 1)));
    }

    #[test]
    fn sticks_coal_and_logs_make_campfire() {
        let (s, c, l) = (
            Some(ItemId::STICK),
            Some(ItemId::COAL),
            Some(ItemId::OAK_LOG),
        );
        let cells = [None, s, None, s, c, s, l, l, l];
        assert_eq!(craft(&cells, 3), Some(ItemStack::new(ItemId::CAMPFIRE, 1)));
    }

    #[test]
    fn planks_and_sticks_make_door_ladder_and_fence() {
        assert_eq!(
            grid3([P, P, N, P, P, N, P, P, N]),
            Some(ItemStack::new(ItemId::DOOR, 3))
        );
        // Верстак — 2 × 2, не путается с дверью.
        assert_eq!(
            grid3([P, P, N, P, P, N, N, N, N]).map(|s| s.item),
            Some(ItemId::CRAFTING_TABLE)
        );
        assert_eq!(
            grid3([S, N, S, S, S, S, S, N, S]),
            Some(ItemStack::new(ItemId::LADDER, 3))
        );
        assert_eq!(
            grid3([N, N, N, P, S, P, P, S, P]),
            Some(ItemStack::new(ItemId::FENCE, 3))
        );
    }

    #[test]
    fn armor_pieces_craft_from_their_material() {
        let piece = |cells, slot, tier| {
            assert_eq!(
                grid3(cells),
                Some(ItemStack::new(ItemId::armor(slot, tier), 1))
            );
        };
        let l = Some(ItemId::LEATHER);
        piece(
            [l, l, l, l, N, l, N, N, N],
            ArmorSlot::Head,
            ArmorTier::Leather,
        );
        let g = Some(ItemId::GOLD_INGOT);
        piece(
            [g, N, g, g, g, g, g, g, g],
            ArmorSlot::Chest,
            ArmorTier::Gold,
        );
        let d = Some(ItemId::DIAMOND);
        piece(
            [d, d, d, d, N, d, d, N, d],
            ArmorSlot::Legs,
            ArmorTier::Diamond,
        );
        // Ботинки внизу сетки; уголок из трёх слитков — по-прежнему ведро.
        let i = Some(ItemId::IRON_INGOT);
        piece(
            [N, N, N, i, N, i, i, N, i],
            ArmorSlot::Feet,
            ArmorTier::Iron,
        );
        assert_eq!(
            grid3([i, N, i, N, i, N, N, N, N]).map(|s| s.item),
            Some(ItemId::BUCKET)
        );
    }
}
