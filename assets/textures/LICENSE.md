# Текстуры

Файлы PNG в этой папке, кроме перечисленных ниже, взяты из текстурного пака **Pixel Perfection**
(автор — Hugh "XSSheep" Rutland; участники порта для Luanti: Toby109tt, tacotexmex,
devurandom), переименованы под имена текстур игры.

- Источник: https://github.com/minetest-texture-packs/Pixel-Perfection
  (релиз 2023-07-07 на https://content.luanti.org/packages/sofar/pixelperfection/)
- Оригинал: http://www.minecraftforum.net/forums/mapping-and-modding/resource-packs/1242533-pixel-perfection-full-1-8-support
- Лицензия: Creative Commons Attribution-ShareAlike 4.0 International (CC BY-SA 4.0),
  https://creativecommons.org/licenses/by-sa/4.0/

Изменённые версии этих текстур распространяются под той же лицензией.
Код игры под эту лицензию не подпадает.

Игра при загрузке перекрашивает лепестки `dandelion.png` и `rose.png` в цветы других
цветов (`src/renderer/texture_pack.rs`, `recolored`); такие изменённые версии — под той же
CC BY-SA 4.0.

Изменённые файлы пака: `door_upper.png` и `door_lower.png` — вырезанные 16×16 лицевые
половины из развёртки модели двери `doors/doors_door_wood.png` (верхняя с окном — пиксели
0–15 × 0–15, нижняя — 0–15 × 16–31). Без изменения пикселей: `ladder.png` ←
`default/default_ladder_wood.png`, `door_item.png` ← `doors/doors_item_wood.png`, `bricks.png` ←
`default/default_brick.png`, `brick.png` ← `default/default_clay_brick.png`, `clay_ball.png` ←
`default/default_clay_lump.png`, `bone.png` ← `fossils/fossils_bone.png`, `bone_meal.png` ←
`bonemeal/bonemeal_bonemeal.png`, `bone_block_side.png` ← `fossils/fossils_bone_block.png`,
`bone_block_top.png` ← `fossils/fossils_bone_block_top.png`, `berry_bush.png` ←
`default/default_blueberry_bush_leaves.png`, `berry_overlay.png` ← `default/default_blueberry_overlay.png`,
`blueberries.png` ← `default/default_blueberries.png` (коммит 7935d064fc6f993d1b5038ed5ec17a615600cf0a).

## Другие источники

Эти файлы взяты из других наборов без изменения пикселей и переименованы под имена
текстур игры.

**unused-textures** — Malcolm Riley, https://github.com/malcolmriley/unused-textures
(коммит 9218cb8997bf1dc83617bd7748acf44a16c19c42). Лицензия: Creative Commons Attribution
4.0 International (CC BY 4.0), https://creativecommons.org/licenses/by/4.0/

| Файл | Оригинал |
|---|---|
| `raw_porkchop.png` | `items/food_slab_pork_raw.png` |
| `cooked_porkchop.png` | `items/food_slab_pork_cooked.png` |
| `raw_beef.png` | `items/food_slab_beef_raw.png` |
| `cooked_beef.png` | `items/food_slab_beef_cooked.png` |
| `deepslate.png` | `blocks/slade_normal.png` |
| `mud.png` | `blocks/earth_loam.png` |
| `dead_bush.png` | `blocks/plant_dead_bush_3.png` |

Игра тонирует `raw_beef.png` и `cooked_beef.png` при загрузке в иконки баранины и гнилой
плоти (`src/renderer/texture_pack.rs`); такие изменённые версии — под той же CC BY 4.0.

**Minecraft-Textures** — Auseawesome, https://github.com/Auseawesome/Minecraft-Textures
(коммит 149e1b2a852de778841d85b0acc0fef9562538ba). Лицензия: CC0 1.0 Universal,
https://creativecommons.org/publicdomain/zero/1.0/

| Файл | Оригинал |
|---|---|
| `acacia_log.png` | `blocks/wood/baobab/log.png` |
