# Блоки, чанки и `World`

Как хранятся блоки: компактные ID, таблица свойств, палитровый чанк 16³, загруженный мир с
пометками «пересчитать меш/свет», формы неполных блоков и raycast.

**Файлы:** [`src/world/block.rs`](../src/world/block.rs) · [`src/world/chunk.rs`](../src/world/chunk.rs) ·
[`src/world/mod.rs`](../src/world/mod.rs) · [`src/world/shape.rs`](../src/world/shape.rs) ·
[`src/world/raycast.rs`](../src/world/raycast.rs) · [`src/world/fixtures.rs`](../src/world/fixtures.rs)

**Связано:** [world-lighting.md](world-lighting.md) · [world-meshing.md](world-meshing.md) ·
[streaming.md](streaming.md) · [storage.md](storage.md) · [renderer-textures.md](renderer-textures.md)

## Высота мира (`world/mod.rs`)

```rust
WORLD_MIN_Y = -64; WORLD_MAX_Y = 320; WORLD_HEIGHT = 384
MIN_CHUNK_Y = -4;  MAX_CHUNK_Y = 20;  WORLD_HEIGHT_CHUNKS = 24
```

Циклы по высоте — только через эти константы. Блоки вне диапазона не хранятся
(`set_block` их игнорирует).

## Блоки (`block.rs`)

- `BlockId(pub u16)` — индекс в `static BLOCKS` (289 блоков): строки `BASE_BLOCKS`, за ними формы
  строительных материалов (см. ниже). Константы `BlockId::STONE` и т. д.
  На диск идёт не ID, а ключ (`BlockId::key`: имя константы, у состояний — с
  свойствами, у форм материалов — ключ целого блока с формой, `granite_stairs[facing=1]`,
  [storage.md](storage.md#ключи-блоков-и-предметов-registryrs)): порядок таблицы
  можно менять, константы не переименовываются. `from_raw` проверяет границу (сеть).
- `BlockDef`: `shape`, `name` (русское, для F3/интерфейса), `opaque` (закрывает грани соседей),
  `solid` (коллизии), `targetable` (прицел), `light_filter` (ослабление света сверх 1 за шаг;
  ≥ 15 — непроницаем), `light_emission` (0–15), `layer` (`Opaque`/`Translucent`),
  `textures: Option<[TextureId; 6]>` (по `Face::index`; `None` — невидим), `waves` (качается),
  `wood` (к нему тянутся отростки брусьев) и игровые свойства — см. ниже.
- Конструкторы-шаблоны (все от `BlockDef::base`): `invisible`, `uniform`, `column`
  (верх/бока/низ), `slab` (с материалом и добычей полного блока), `bed`, `post`, `trunk`
  (тонкий ствол → бревно), `branch` (ветвь → 2 палки), `log`, `foliage` (не opaque,
  `light_filter 1`, качается, ничего не роняет), `plant` (крестик, ломается сразу),
  `grass_plant` (трава: заменяемая, семена 1/8), `crop`, `lava` (свет 15, не solid, обжигает),
  `torch` (свет 14), `furnace_lit` (свет 13), `glass`, `ice` (полупрозрачный), `liquid` (вода),
  `fence`, `ladder` (не solid), `door` (дверь на широких сторонах пластины, доски на торцах),
  `campfire`, `snow_layer`, `lantern`, `chain`, `trapdoor`.
- `slab_full()` — какой целый блок дают два одинаковых полублока.
- Варианты одного блока (стороны, открыт, стадия) — семейства состояний, см. ниже;
  `BlockId::bed`, `ladder`, `door`, `trapdoor`, `wheat`, `snow_layer` и `*_part` — короткие
  записи через `with`/`get`. `FENCE` (101) — без состояний.
- `is_replaceable()` — `BlockDef::replaceable`.
- `Facing` — `North` (−Z), `South`, `West`, `East` (порядок = смещение в ID кровати,
  лестницы, двери): `face()`, `opposite()`, `left()` (петли двери), `from_face()`,
  `from_direction(x, z)` (по взгляду).
- `Face` — `PosX, NegX, PosY, NegY, PosZ, NegZ`; порядок = индекс текстуры и бит в масках;
  `normal()`, `opposite()`, `axis()`.
- `TextureId` — номер слоя texture array (`layer()`), `ALL: [TextureId; 212]`. Включает и иконки
  неблочных предметов. Новые — в конец (+ `ALL`, `texture_pack::source`, заглушка), см.
  [renderer-textures.md](renderer-textures.md).

### Семейства состояний

`BlockFamily { base, props, states }` — варианты одного блока, различающиеся свойствами
(`Prop`). `states` перечисляет ID (могут идти не подряд: сохранённые ID не меняются); индекс в
нём — число в смешанной системе счисления по `props`, первое свойство — младший разряд.
Блок знает своё семейство (`BlockDef::family`, метод `.family(&F)` в строке таблицы).

- Типизированный доступ: `block.get::<Facing>()`, `block.with(Open(true))` — у блока без
  свойства или вне диапазона значение не меняется. Свойства — `State`: `Facing`, флаги `Open`,
  `Upper`, `Head`, `Lit`, `Wet`, `Hanging`, числа `Stage` (от 0), `Layers` (от 1).
- `base()` — основа семейства: им ставится блок, через него идёт предмет (`Loot::Itself`),
  выбор блока в творческом.

| Семейство | Основа | Свойства | ID |
|-----------|--------|----------|----|
| кровать | `BED` | `Facing`, `Head` | 34, 84–90 |
| лестница | `LADDER` | `Facing` | 102–105 |
| лиана | `VINE` | `Facing` (`BlockId::vine`) | 203–206 |
| дверь | `DOOR` | `Facing`, `Open`, `Upper` | 106–121 |
| люк | `TRAPDOOR` | `Facing`, `Open` | 140–147 |
| пшеница | `WHEAT_SEEDLING` | `Stage` (`WHEAT_STAGES` = 8) | 93–100 |
| слой снега | `SNOW_LAYER` | `Layers` (1–`SNOW_LAYERS` = 7; 8 восьмых — `SNOW`) | 130–136 |
| печь | `FURNACE` | `Lit` | 30, 31 |
| костёр | `CAMPFIRE` | `Lit` | 129, 128 |
| фонарь | `LANTERN` | `Hanging` | 137, 138 |
| натёчный шип | `STALAGMITE` | `Hanging` (`STALACTITE` — под потолком) | 210, 211 |
| пашня | `FARMLAND` | `Wet` | 91, 92 |
| вода | `WATER` | `Level` (0 — источник, `LIQUID_LEVELS` = 8), `Falling` | 9, 150–164 |
| лава | `LAVA` | `Level`, `Falling` | 24, 165–179 |
| черничный куст | `BERRY_BUSH` | `Stage` (0 — зелёный, 1 — с ягодами, `BERRY_BUSH_RIPE`) | 191, 192 |
| ступеньки (12 материалов) | `BuildingForms::stairs` | `Facing` (ступень — в сторону взгляда) | 234–281, по 4 подряд |
| листва (7 пород) | `OAK_LEAVES` … `PALM_LEAVES` | `Persistent` — поставлена игроком, не опадает (`placed_variant`) | старые ID, 181–187 |
| осенняя листва | `RED_LEAVES`, `ORANGE_LEAVES`, `YELLOW_LEAVES` | `Persistent` | 196–198, 199–201 |

Новое семейство: ID в `BLOCKS` по строке на состояние (обычно подряд — `consecutive`),
константа `BlockFamily`, `.family(..)` у каждого состояния; новое свойство — вариант `Prop` и
тип `State`. Тест `families_round_trip_and_match_shapes` проверяет число состояний, обратимость
`with` и совпадение со свойствами формы (`BlockShape::Door { .. }` и т. п.).

### Свойства блока

Игровые свойства — тоже в строке `BLOCKS`, цепочкой поверх шаблона:
`BlockDef::uniform("Камень", TextureId::Stone).of(Material::Stone, MINE_STONE).drops(..)`.
Отдельных таблиц по ID для них нет.

| Поле | Метод | Что значит | Кто читает |
|------|-------|-----------|-----------|
| `material: Option<Material>` | `.sound(m)`, `.of(m, mining)` | Звук шагов, ударов, установки, поломки (`Material`: камень, земля, трава, песок, снег, дерево, растение, стекло, шерсть) | `audio.rs`, частицы шагов |
| `mining: Option<Mining>` | `.mined(m)`, `.of(..)` | Прочность, ускоряющий инструмент, нужный уровень (`pickaxe`, `pickaxe_optional`, `axe`, `shovel`, `by_hand`, `INSTANT`; общие `MINE_*` — для полного блока и полублока, `Mining::half`); `None` — не ломается | `gameplay::break_time`, `harvestable`, `block_wear` |
| `loot: [Loot; 2]` | `.drops(l)`, `.drops_two(a, b)` | До двух независимых выпадений: `Itself` (предмет `base()`), `Nothing`, `Item { item, min, max }`, `Rare { item, one_in }` | `items::block_loot` |
| `replaceable: bool` | `.replaceable()` | Установка вытесняет: воздух, высокая и низкая трава, папоротник, сухой куст, тонкий снег, вода, лава | `gameplay::placement`, кровать, дверь, лестница |
| `contact: Option<Contact>` | `.contact(damage, interval, fire)` | Урон касанием: лава 4 за 0.5 с, горящий костёр 1 за 1 с (огонь — жарит добычу мобов), кактус 1 за 0.5 с (вплотную) | `body_contact` → `Vitals`, мобы |
| `spread: Option<Spread>` | `.spreads_on_dirt()` | Покров: разрастается на `onto` при свете, гибнет в `decays_to` под непрозрачным или водой (трава, сухая трава) | `simulation::random_ticks` |
| `friction`, `walk_speed: f32` | `.surface(friction, walk_speed)` | Поверхность под ногами: множитель разгона и торможения (лёд, плотный лёд — `ICE_FRICTION` = 0.125, скользят) и скорости ходьбы (ил — 0.6; дорога — гравий, булыжник, замшелый булыжник, полублоки гравия и булыжника, тропа `DIRT_PATH` — `ROAD_SPEED` = 1.3) | физика игрока |
| `falls: bool` | `.falls()` | Сыпучий: без опоры падает (песок, красный песок, гравий) | `simulation::falling` |
| `liquid: Option<&LiquidDef>` | шаблоны `water`, `lava` | Жидкость: в ней плавают, она растекается | `is_water`, `is_lava`, `World::liquid_at`, физика |

### Жидкости

Вода и лава — семейства по 16 состояний (`Level` 0–7 × `Falling`); источник — старый ID
(`WATER`, `LAVA`), течение добавлено в конец таблицы. `LiquidDef` — параметры одной логики:
`reach` (на сколько клеток течёт: вода 7, лава 3), `tick_delay` (тиков между шагами: вода 5,
лава 30), `slope_find` (на сколько клеток по ровному ищет обрыв: вода 4, лава 2), `infinite`
(два источника рождают третий — вода). `WATER_LIQUID`, `LAVA_LIQUID`.

- `LiquidDef::height(block)` — высота поверхности в 1/16: источник и стекающая — 16, течение
  уровня `L` — `14·(reach + 1 − L) / reach` (вода 14 … 2).
- `World::liquid_at(point)` — жидкость в точке с учётом высоты (камера под водой, голова
  в воде, пузырьки); `is_liquid_source`, `is_water`, `is_lava` — любой уровень.
- Течение лавы ниже клетки — не `opaque` (соседей не закрывает); все уровни лавы светят и
  обжигают (`contact`).
- `OBSIDIAN` (180) — застывшая лава-источник, алмазная кирка, прочность 50.

Тесты `block.rs`: у каждого видимого блока, кроме бедрока и жидкостей, есть звук, добыча и
существующий предмет для `Loot::Itself`; заменяемое не твёрдое (кроме тонкого снега).

### Формы (`BlockShape`, `shape.rs`)

| Форма | Геометрия | `covers(face)` |
|-------|-----------|----------------|
| `Cube` | целый блок | `opaque` |
| `Cross` | две диагональные плоскости (растения) | нет |
| `Slab` | нижняя половина `[0,16)×[0,8)×[0,16)` | только `NegY` |
| `Post { radius }` | брус `2·radius`/16 + отростки к соседям | нет |
| `Bed { head, facing }` | матрас `[3,9)/16` по высоте + две ножки 3×3 у внешнего торца | нет |
| `Fence` | столб 4×4 (`FENCE_POST`) + по две перекладины 2×3 (`FENCE_RAILS`) к заборам и непрозрачным кубам | нет |
| `Ladder { facing }` | пластина 1/16 у стены за лестницей (лицо — в `facing`) | нет |
| `Door { upper, facing, open }` | пластина 3/16: закрытая — у края со стороны игрока (`facing.opposite()`), открытая — у петель слева (`facing.left()`) | нет |
| `Tufts` | низкая трава: пучки строит `build_decor` только у чанков рядом с игроком, в основном меше нет | нет |
| `Parts(&[Cuboid])` | неподвижный набор параллелепипедов: камешки, веточки, клевер | нет |
| `Campfire { lit }` | брёвна колодцем `CAMPFIRE_LOGS` (твёрдые); у горящего мешер добавляет пламя-«крестик» | нет |
| `Layer { height }` | слой во всю клетку высотой `height`/16 (снег; бока закрыты соседним слоем не ниже) | только `NegY` |
| `Fixture(&[Cuboid])` | набор параллелепипедов, держится за соседа (фонарь, цепь; не мелочь на земле) | нет |
| `Trapdoor { facing, open }` | люк 3/16: закрытый — на полу клетки, открытый — у петель со стороны игрока | нет |
| `Stairs { facing }` | нижняя половина + ступень `[8,16)` по высоте у стороны `facing` | `NegY` и `facing` |

Декоративные блоки (ID 137–149): `LANTERN` (на полу) и `LANTERN_HANGING` (под потолком, вариант
по грани установки — `BlockId::placed_variant`), свет 15, светящаяся текстура; `CHAIN`;
`BlockId::trapdoor(facing, open)` — 8 люков (`base()` — `TRAPDOOR`); `BOOKSHELF`; `BARREL` —
хранилище, как сундук (`Container::for_block`, заголовок окна — название блока).

Убранство обычных пещер и болот (ID 215–221, ставит генератор —
[world-generation.md](world-generation.md#убранство-обычных-пещер-cave_decorrs)): `ICICLE`
(сосулька под сводом, ничего не роняет, держится за блок над собой); `GLOW_MUSHROOM` — гриб
со светом 10 и светящейся текстурой; кувшинка `LILY_PAD` — плоская мелочь (`Parts`) на воде
болота; цветы `CORNFLOWER`, `DAISY`, `BELLFLOWER`, `TULIP` — растения-«крестики», как
одуванчик и мак (текстуры — цветы пака с перекрашенными лепестками).

Слои снега — ID 130–136 (`BlockId::snow_layer(eighths)`: 1–7 восьмых, 8 — целый `SNOW`;
`snow_layer_eighths`). Твёрдые (игрок заходит, как на ступеньку), свет не задерживают; тонкий
`SNOW_LAYER` вытесняется при установке блока. `BlockId::stack_onto` — слой на слой (и
полублок на полублок) при установке.

### Строительные материалы и формы

`BUILDING_FORMS` — таблица «материал → формы» (`BuildingForms { full, slab, post, stairs,
names }`): камень, булыжник, замшелый булыжник, доски, песчаник, гранит, диорит, андезит,
глубинный сланец, базальт, терракота, кирпич. У каждого — полублок (`Slab`; у камня,
булыжника, досок, песчаника и кирпича — свои константы, у остальных — 222–228), брус (`Post`
радиуса `BUILDING_POST_RADIUS` = 4, 229–240) и ступеньки (`Stairs`, семейство по `Facing`,
241–288). Ключи сохранений — от ключа целого блока: `granite_slab`, `granite_post`,
`granite_stairs[facing=..]`.
Строки форм не пишутся руками: `with_building_forms` (при компиляции) копирует строку целого
блока (`BlockDef::form`) — те же текстуры, звук и инструмент; свет проходит, соседей не
закрывает, роняет себя; полублок и брус добываются вдвое быстрее (`Mining::half`), ступеньки —
как целый блок. `BlockId::building_forms` — строка материала по любой его форме;
`slab_full` для этих полублоков — из таблицы. Брус — та же форма, что тонкий ствол: тянется
отростками к брусьям, древесине и к опоре снизу. Ступеньки ставятся ступенью в сторону
взгляда (`placed_variant`); соседние одинаковые ступеньки закрывают друг другу бока поперёк
подъёма.

`BlockShape::is_ground_cover` (`Cross`, `Tufts`, `Parts`) — мелкое на земле: ломается с
опорой снизу (`Server::break_block`) и не считается поверхностью для осадков (`World::precipitation_height`).
Мелочь на земле (ID 122–127): `SHORT_GRASS` (`Tufts`, заменяет прежний декор на всей траве —
всё в мире добываемо), `PEBBLES`, `TWIGS`, `CLOVER` (`Parts`), `BROWN_MUSHROOM`,
`RED_MUSHROOM` (`Cross`).

Формы задаются параллелепипедами в 1/16 (`Cuboid`, `SUB = 16`), `cuboids(shape, arms)` —
до 9 частей без аллокаций. `connections(block, cell, get)` — отростки бруса: к другому брусу —
по более тонкому (`arm_toward`, ствол сужается в ветвь без ступеньки), к древесине — своей
толщины, вниз к непрозрачной опоре — корень. Одна геометрия для меша (`push_cuboid`),
коллизий (`solid_boxes`) и прицела (`target_boxes`; у растения — коробка вокруг стеблей,
на полублоке ниже; у лестницы — пластина толщиной 3/16, легче попасть). Радиусы: ствол
`TRUNK_RADIUS = 4`, ветвь `BRANCH_RADIUS = 2`. У забора `connections` — 1 у горизонтальных
сторон с соседним забором или непрозрачным кубом; в `solid_boxes` все его части — от 0 до
`FENCE_COLLISION_HEIGHT` = 24/16 (полтора блока), поэтому `move_body` перебирает клетки и
на одну ниже тела.

### Блоки старой тайги и подземных биомов

ID 202–214, генерация — [world-generation.md](world-generation.md): `MOSS_BLOCK` (мох, лопата);
`VINE` — лиана формы `Ladder` (по ней лазят, ставится на бок куба или листвы, ломается со
стеной; текстура окрашивается как листва); `CAVE_VINE`, `CAVE_VINE_BERRIES` — свисающие
«крестики», с ягодами светят на `CAVE_BERRY_LIGHT` = 14 и роняют светящиеся ягоды (еда);
`DRIPSTONE_BLOCK`; натёчный шип (`STALAGMITE`, под потолок — `STALACTITE`, `placed_variant`,
кирка не обязательна); `CALCITE`, `AMETHYST_BLOCK`; `AMETHYST_CLUSTER` — «крестик», свет
`AMETHYST_LIGHT` = 5. Сталактит и пещерная лиана висят на блоке над собой, сталагмит стоит на
блоке под собой (`supported_by`).

### Двери и лестницы (`fixtures.rs`)

`door_at(world, cell)` → `Door { lower, facing, open }` по любой половине (без пары — `None`),
`can_place_door` (обе клетки `is_replaceable`, внизу solid), `place_door`, `toggle_door`
(обе половины). `ladder_for(world, block, wall, cell)` — какое состояние лестницы или лианы
`block` встанет в `cell` у бока `wall` (стена — непрозрачный куб, лиане — и листва;
сверху/снизу нельзя). `supported_by(world, pos)` — лестницы и лианы на боках `pos` (любой
блок формы `Ladder` лицом от него), дверь, фонарь и сталагмит на нём, подвесной фонарь,
цепь, сталактит, сосулька, лиана и пещерная лиана под ним: ломаются вместе с ним
(`Server::break_unsupported`, рекурсивно — цепь из звеньев падает целиком).

## Чанк (`chunk.rs`)

`CHUNK_SIZE = 16`, `CHUNK_VOLUME = 4096`. `ChunkPos(IVec3)` — координаты в чанках;
`split(block) -> (ChunkPos, local)`, `origin()`, `offset()`, `column()`.

`Chunk` — палитровое сжатие:

```rust
pub struct Chunk { palette: Vec<BlockId>, bits: u32, words: Box<[u64]> }
```

- Индексы в палитре по `bits` ∈ {0, 1, 2, 4, 8, 16} — индекс не пересекает границу слова.
- Однородная секция (весь воздух, весь камень) — `bits = 0`, `words` пуст.
- Порядок блоков — `(y · 16 + z) · 16 + x` (`iter`, `for_each_index`).
- `set` дописывает новый ID в палитру и удваивает `bits` (`grow`), если не хватает; ставшие
  ненужными ID **остаются** до пересборки (`from_blocks`). Поэтому проверки по палитре
  (`all`, `palette()`, `is_empty`) консервативны: `all` сначала смотрит палитру, затем блоки.
- `from_blocks(&[BlockId])` — минимальная палитра (генерация пишет плоские массивы и сжимает
  в конце). `uniform(block)`, `uniform_block()`.
- Быстрый обход — `for_each_index(|i, palette_index|)`: слово распаковывается целиком;
  свойства блоков удобно считать один раз на запись палитры. `map_palette(values, out)` —
  байт на блок по таблице значений записей палитры (ширины 1–8 бит — через таблицу на 256
  значений без проверок границ; свет так распаковывает фильтры секции).
- `heap_bytes()` — для замера памяти (`World::memory_usage`, F3).

## `World` (`world/mod.rs`)

```rust
pub struct World {
    chunks: CoordMap<ChunkPos, Arc<Chunk>>,   // источник истины
    dirty: CoordSet<ChunkPos>,                // меш пересчитать (отсутствующий чанк → убрать меш)
    modified: CoordSet<ChunkPos>,             // изменены игроком — писать на диск
    light: CoordMap<IVec2, Arc<ColumnLight>>, // свет столбцов (производное)
    light_dirty: CoordSet<IVec2>,
}
```

`CoordMap`/`CoordSet` — `HashMap`/`HashSet` с `CoordHasher` (сложение и умножение на слово,
как FxHash, вместо SipHash): таблицы по координатам опрашиваются тысячи раз за кадр, SipHash
был заметной долей главного потока при загрузке. Те же таблицы — у планировщиков света и
мешинга, стримера и индекса мешей рендерера. Порядок обхода таблиц ни на что не влияет
(у `HashMap` по умолчанию он и так случаен).

`Arc` позволяет отдавать чанки рабочим потокам без копирования; запись — через
`Arc::make_mut` (копия, только если на чанк ссылается задача).

| Метод | Что делает |
|-------|-----------|
| `block(pos)` | Блок; в незагруженных чанках — воздух |
| `set_block(pos, block)` | Изменение игроком: создаёт чанк при необходимости, помечает `modified`, `dirty` чанка и соседей, у которых блок попадает в рамку (по каждой оси 0 и ±1 на краю — включая диагонали для AO), свет 3×3 столбцов |
| `insert_chunk(pos, chunk)` | Новый чанк из генерации: dirty весь куб 3×3×3 загруженных, свет 3×3 |
| `insert_modified_chunk` | То же + `modified` (прочитан с диска — должен попасть в следующую запись) |
| `remove_chunk(pos)` | Убрать (выгрузка); возвращает чанк и признак `modified`; помечает dirty (меш уберётся) |
| `mark_column_dirty`, `mark_dirty_if_loaded` | Пометить меши (смена загруженности соседей, декор) |
| `dirty_chunks_by_distance(center, limit)`, `light_dirty_by_distance` | Ближайшие помеченные (`nearest_first`: `select_nth_unstable` + сортировка только `limit` элементов) |
| `light_at(pos)` | Упакованный свет (`lighting::pack`); без посчитанного света — полный день |
| `precipitation_height(x, z)` | Куда падают осадки: над верхним блоком, кроме воздуха и «крестиков»; `None` без света столбца ([weather.md](weather.md)) |
| `set_column_light(column, light)` | Принять свет; помечает только секции, где свет, видимый мешу, изменился (`ColumnLight::section_equals`) |
| `modified_chunks_in_column`, `modified_columns` | Что писать на диск |
| `memory_usage()` | Блоки и свет, байт (обходит всё — не каждый кадр) |

## Raycast (`raycast.rs`)

`raycast(world, origin, direction, max_distance) -> Option<RayHit { block, normal }>` — обход
сетки Amanatides–Woo; пропускает не-`targetable` блоки (воздух, вода, лава). `raycast_through`
с `sources` останавливается и на источнике жидкости (пустое ведро). Для неполных
форм проверяется попадание в `target_boxes` (иначе луч идёт дальше). Нулевая нормаль — луч
начался внутри блока (ставить некуда). `ray_box` — пересечение с AABB (мобы, сравнение с
блоком в `attack_mob`).

## Как сделать

- **Новый блок**: строка в конец `BASE_BLOCKS` (+1 к `FIRST_FORM`; формы материалов сдвинутся —
  их ID не сохраняются) со
  свойствами (`.of(материал, добыча)`, при нужде `.drops`, `.replaceable`, `.contact`),
  константа `X = N` в `named_ids!` (имя — ключ в сохранениях), текстуры (возможно новые
  `TextureId`), предмет в `items.rs`. Забытое свойство ловит тест `every_visible_block_has_sound_mining_and_loot`. Светящийся — 
  `light_emission`; светящаяся текстура — `EMISSIVE_TEXTURES` в renderer/mod.rs.
- **Новый строительный материал**: строка в конец `building_forms!` (номер, целый блок,
  полублок — старый ID или `BlockId(FIRST_FORM + n)`, три названия), +1 к
  `BUILDING_MATERIALS` (и к `NEW_SLABS`, если полублок новый). ID форм сдвинутся — на диске
  ключи; пропуск или повтор ID — ошибка компиляции в `with_building_forms`. Предметы,
  рецепты и ключи появятся сами.
- **Новая форма**: вариант `BlockShape`, ветки в `shape::cuboids`/`covers`, мешинг
  (`build_chunk_mesh` — какой цикл её строит), коллизии и прицел работают через `shape`.

## Тесты

`world/mod.rs`: координаты с отрицательными чанками, создание чанка в `set_block`, какие
соседи помечаются, `modified` при удалении, границы высоты, разброс хешей соседних координат
по корзинам (`coordinate_hashes_spread_over_buckets`). `chunk.rs`: однородный чанк без
данных, круговая упаковка для всех ширин индекса, рост палитры, проверки через палитру.
`raycast.rs`: грань входа, отрицательные координаты, сквозь воду, дальность. `shape.rs`: отростки,
перекладины и высота коллизии забора, пластины лестницы и двери. `fixtures.rs`: дверь
открывается целиком, лестницы и дверь падают с опорой. `block.rs`: полнота свойств
(`every_visible_block_has_sound_mining_and_loot`), заменяемые и обжигающие блоки
(`replaceable_and_contact_blocks_are_passable`), семейства (`families_round_trip_and_match_shapes`).
