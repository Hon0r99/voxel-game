# Игровые правила: режимы, добыча, предметы, крафт, контейнеры, звук

Правила поверх мира: что выпадает из блоков и сколько их добывать, предметы и инвентарь,
рецепты, сундуки и печи, синтезированный звук.

**Файлы:** [`src/gameplay.rs`](../src/gameplay.rs) (`Gameplay`, режим, добыча) ·
[`src/items.rs`](../src/items.rs) (реестр предметов, стеки, инвентарь, клики) ·
[`src/crafting.rs`](../src/crafting.rs) (рецепты) · [`src/containers.rs`](../src/containers.rs) (сундуки, печи) ·
[`src/audio.rs`](../src/audio.rs) (звук) · обработка ввода — `State::use_item`, `break_block`,
`update_mining`, `attack_mob` в [`src/app.rs`](../src/app.rs)

**Связано:** [app.md](app.md#ввод-inputrs-обработчики-в-apprs) · [ui.md](ui.md) ·
[simulation.md](simulation.md) · [world-blocks-chunks.md](world-blocks-chunks.md) · [storage.md](storage.md)

## Режимы (`GameMode`)

- **Выживание**: добыча за время с выпадением, блоки тратятся, нет полёта, здоровье и голод,
  мобы атакуют.
- **Творческий**: мгновенное ломание без добычи, бесконечные блоки, полёт, палитра всех
  предметов в инвентаре, СКМ — взять блок, тестовые клавиши (`creative_key`), карта мира.

Переключение — F4 или пауза; `--creative` при запуске. Режим хранится в `world.meta`.

## Добыча (`gameplay.rs`)

- `mining(block) -> Option<Mining { hardness, tool, required }>`: `None` — не добывается
  (бедрок, жидкости, воздух). Полублок — как полный блок, вдвое быстрее.
- `break_time(block, held)`: `hardness × множитель`: нужный инструмент — `1.5 / скорость
  материала`, без требуемого материала — ×5, просто рукой — ×1.5. `hardness == 0` — 0.05 с.
- `harvestable(block, held)` — роняет ли блок добычу (камень и руды без нужной кирки — нет).
- `Gameplay::on_block_broken(block, pos)` → `items::block_drop(block, roll)` (`roll` — хеш
  места; яблоко из дубовой листвы 1/20; трава → земля, камень → булыжник, ствол-брус →
  бревно, ветвь → 2 палки; листва, стекло, лёд — ничего).
- `attack_damage(held)`: рука 1, инструменты 2–3.5, мечи 4–7.
- `App::update_mining` — прогресс растёт, пока ЛКМ зажата и прицел на том же блоке; смена
  блока сбрасывает. Сломанный сундук/печь вываливают содержимое (`Containers::remove`).

## Предметы и инвентарь (`items.rs`)

- `ItemId(u16)` — индекс в `static ITEMS: [ItemDef; 93]`. **Новые — только в конец** (ID
  сохраняются в `world.meta` и `containers.txt`).
- `ItemDef { name, kind, max_stack, icon }` (`icon` у блочного — своя иконка вместо боковой
грани, `block_with_icon`); `ItemKind`: `Block(BlockId)`, `Material`,
  `Tool(ToolKind, ToolTier)`, `Food(nourishment)`. `ToolKind`: кирка, топор, лопата, меч;
  `ToolTier`: дерево < камень < железо < алмаз.
- `ItemId::for_block`, `block()`, `icon_layer()` (у блока — его боковая текстура), `all()`.
- `ItemStack { item, count, wear }`; `Inventory` — 36 слотов (первые 9 — хотбар), `selected`;
  `add` (сначала в существующие стеки), `selected_stack`, `take_selected`, `click`,
  `serialize`/`deserialize`.
- `click_slot(slot, cursor, ClickButton)` — правила кликов как в Minecraft: ЛКМ — взять,
  положить, объединить, поменять; ПКМ — половину или один.

`Gameplay` хранит `mode`, `inventory`, `cursor_stack` (стек «в руке» в окне), `craft_grid`
(9 клеток) и `craft_size` (2 — инвентарь, 3 — верстак). `inventory_click(InventoryTarget, button)`
разбирает клик (палитра, сетка, результат крафта); `close_inventory` возвращает руку и сетку
в инвентарь; `take_all_items` — всё рассыпается при смерти.

## Прочность инструментов

- `ItemDef::durability()`: дерево 60, камень 132, железо 251, алмаз 1562 использований;
  у прочих предметов `None`. Износ — `ItemStack::wear`, `wear_out(amount)` → сломался ли,
  `durability_left()` — доля для полоски в слоте.
- Тратится только в выживании (`Gameplay::wear_held`): за сломанный блок (`block_wear`) —
  1, мечом 2, мгновенно ломаемые (трава, факел) — 0; за удар по мобу (`attack_wear`) — мечом 1,
  другим инструментом 2. Сломанный исчезает со звуком `Sound::ToolBreak` (`App::wear_held`).
- Износ сохраняется в слотах (`id:количество:износ`, старый формат читается), в выпавших
  предметах и при перекладывании (`Inventory::add_stack`); одинаковые инструменты в слоте
  не сливаются, а меняются местами.

## Крафт (`crafting.rs`)

`craft(grid, side) -> Option<ItemStack>` — рецепты с формой (`pattern` + `key`, смещение в
сетке не важно, зеркальное отражение допустимо) и бесформенные; `Ingredient::AnyLog` — бревно
любой породы. Рецепты: доски, палки, верстак, факелы, 16 инструментов, печь (кольцо
булыжника), сундук, кровать (3 шерсти + 3 доски), полублоки (камень, булыжник, доски,
песчаник, снег). Результат забирается по одному
предмету из каждой клетки.

## Сундуки и печи (`containers.rs`)

- Хранятся **вне чанков** (`Containers` по координатам блока) — чанк хранит только ID.
  Сохраняются одним текстовым файлом `containers.txt` (`serialize`/`deserialize`).
- `Container::Chest(27 слотов)` и `Container::Furnace(Furnace)` (вход, топливо, результат,
  `burn_left/burn_total`, `progress`).
- Плавка: `SMELT_TIME` = 10 с; `smelting_result`: руды → слитки, сырое мясо → жареное,
  песок → стекло, булыжник → камень. Топливо `fuel_time`: уголь 80 с, бревна/доски/верстак/
  сундук 15 с, палка 5 с.
- `Containers::tick(dt)` — печи горят всегда (и в паузе инвентаря, и когда игрок далеко);
  возвращает смены огня → `App::update_containers` меняет блок `FURNACE` ↔ `FURNACE_LIT`
  (светится, `light_emission` 13).
- `has_container(block)`, `open(pos, block)` (создаёт при первом открытии), `click`, `remove`.

## Кровать и сон (`simulation/sleep.rs`)

- Кровать — две половины (`BlockId::bed(head, facing)`, форма `Bed` высотой 9/16 на ножках).
  Предмет «Кровать» (стек 1, своя иконка `BedItem`) ставится изножьем в клетку у грани,
  изголовьем по взгляду (`App::place_bed`): обе клетки — воздух или трава
  (`can_place_bed`), под обеими твёрдый блок, клетки загружены и не заняты игроком; иначе подсказка.
- `bed_at(world, cell)` — обе половины по любой; половина без пары кроватью не считается.
  Сломанная половина убирает вторую (`break_block`), выпадает одна кровать.
- ПКМ по кровати (`App::use_bed`) — точка возрождения (`State::bed`, ключ `bed` в `world.meta`).
  Спать можно ночью (`is_night`) или в грозу (`thunder > 0`) и если в выживании нет монстров
  ближе 8 блоков по горизонтали и 5 по вертикали (`monsters_near`).
- Сон (`Sleep`): камера над подушкой (`Sleep::eye`), игрок не двигается, голод не тикает,
  экран темнеет за `FALL_ASLEEP` = 2.5 с (+0.6 с в темноте), затем утро
  (`sleep_until_morning`), дождь сменяется ясной погодой, и экран светлеет (`wake_fade`).
  Шаг или прыжок — встать раньше; удар моба будит. Встаёт игрок рядом с кроватью
  (`bed_exit`: бока, торцы, ярус выше/ниже, иначе на кровать).
- Возрождение (`bed_spawn`): у целой кровати; столбец не загружен — на кровать; кровать
  сломана — подсказка, `bed` сбрасывается, возрождение в точке мира (`spawn`).

## Звук (`audio.rs`)

Звуки — файлы из `assets/sounds/` (`blocks/`, `player/`, `items/`, `ui/`, `environment/`; Ogg
Vorbis, все CC0, авторы — в [CREDITS.md](../CREDITS.md)). `assets/sounds/sound_manifest.json`
(`SOUND_MANIFEST`): события (`block.stone.break`, `player.step.grass`, `ui.inventory.open`,
`env.cave.loop`…) → файлы, флаг `loop`, у каждого файла `gain_db` (выравнивание вариантов) и
источник. Файлы декодирует поток `sound-loader` при `Audio::new` (`load_bank`, `serde_json`,
у `rodio` — фича `vorbis`); `Audio::update` / `play` забирают результат. Пока файлов нет (или
нет события), звук синтезируется на лету, как раньше: шум с огибающей и фильтром, тембр по
материалу. Пик файла после `gain_db` — не выше `MAX_CLIP_PEAK` (у Vorbis выбросы за ±1).

- `Material::of(block)` — камень, земля, трава (блок травы, подзол), песок, снег, дерево,
  растение, стекло (и лёд), шерсть; полублок — как полный. `Material::step_event` /
  `break_event` / `place_event` — события манифеста.
- `Sound` → `Sound::event()` (событие и громкость): `Step`, `Break`, `Place`, `Hit` (удар при
  добыче — шаг, у дерева свой), `Splash`, `Pickup`, `Hurt`, `HurtHeavy` (урон от падения),
  `Jump`, `Land`, `Throw`, `Eat`, `Click`, `InventoryOpen` / `InventoryClose`, `SlotSwitch`,
`ToolBreak` (своего файла нет — треск стекла).
  Вариант — случайный, не повторяет предыдущий; у звуков мира разброс высоты ±6 %, у интерфейса — нет.
- Где звучат: шаг — каждые 1.7 блока по земле (`App::play_footsteps`); удар — каждые
  `MINING_HIT_INTERVAL` = 0.25 с добычи (`update_mining`); прыжок — отрыв от земли со скоростью
  вверх; приземление — с высоты больше `LANDING_SOUND_HEIGHT` = 1.5; инвентарь — в `set_screen`;
  кнопки — пауза, экран смерти и главное меню (`Menu::is_button` — та же раскладка, что у `click`).
- Фон (`Ambient`): пещера, ветер, под водой — бесконечные петли, громкость плавно (`AMBIENT_FADE`)
  идёт к уровню. Уровни пещеры и ветра ставит `WeatherView::update_sound` (`Audio::set_ambience`),
  под водой — `App` (`set_underwater`). При выходе в меню `stop_world_loops`.
- Дождь — две бесконечные синтезированные петли (`rodio::Player`, открытая и глухая), громкости
  ставит `Audio::set_rain` каждый кадр; гром — `Audio::play_thunder(distance)` с задержкой по
  расстоянию ([weather.md](weather.md)).
- Новые звуки — только CC0/совместимые, с записью в манифесте и CREDITS.md.

## Как сделать

- **Новый предмет**: строка в конец `ITEMS` (+ размер), константа `ItemId`, иконка
  (`TextureId`) для неблочных, рецепт в `crafting::recipes`, при нужде — `fuel_time`,
  `smelting_result`, урон/скорость в `gameplay`.
- **Новый блок, который добывается**: `gameplay::mining` (прочность, инструмент), `block_drop`,
  `audio::Material::of`.
- **Новый контейнер**: вариант `Container`, `has_container`, `Station`/`StationView` и
  раскладка в `hud.rs`.

## Тесты

`gameplay.rs`: добыча и трата блоков в выживании, бесконечные блоки и палитра в творческом,
инструменты ускоряют добычу и ограничивают выпадение, крафт тратит по одному, хотбар по кругу;
`items.rs`: заполнение стеков, правила кликов, сериализация, блочные предметы ↔ блоки,
износ (`tool_wear_survives_saving_moving_and_breaks_at_limit`); `gameplay.rs` — ещё
`tools_wear_out_in_survival_only`;
`crafting.rs`: бревно → доски, формы со смещением и зеркалом, неверные формы, печь;
`containers.rs`: плавка, печь без топлива, сериализация; `audio.rs`: звуки слышимы и ограничены,
у каждого `Sound` и `Ambient` есть файлы в манифесте (`manifest_has_files_for_every_sound_and_ambience`).
