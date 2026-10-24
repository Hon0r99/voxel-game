# Текстуры

Все текстуры блоков и иконки предметов — слои одного `texture_2d_array` 16×16 с мипмапами.
Источник — PNG текстурного пака (Pixel Perfection), отдельные текстуры — из unused-textures
(CC BY 4.0) и Minecraft-Textures (CC0); чего нет — процедурные заглушки.
Отдельно — карты оттенков травы, листвы и воды по климату.

**Файлы:** [`src/renderer/texture.rs`](../src/renderer/texture.rs) (`BlockTextures`, `DepthTexture`, `layer_flags`) ·
[`src/renderer/texture_pack.rs`](../src/renderer/texture_pack.rs) (таблица `TextureId` → файл) ·
[`src/renderer/placeholder_textures.rs`](../src/renderer/placeholder_textures.rs) (заглушки) ·
[`src/renderer/biome_tint.rs`](../src/renderer/biome_tint.rs) (карта оттенков) ·
`TextureId` — [`src/world/block.rs`](../src/world/block.rs) ·
[`assets/textures/`](../assets/textures) (PNG и `LICENSE.md` — **CC BY-SA 4.0 / CC BY 4.0 / CC0, авторство
сохранять; у каждого файла не из пака — строка в `LICENSE.md`**)

**Связано:** [world-blocks-chunks.md](world-blocks-chunks.md) · [renderer.md](renderer.md) ·
[renderer-atmosphere-post.md](renderer-atmosphere-post.md) · [lod.md](lod.md) · [ui.md](ui.md)

## Texture array (`BlockTextures`)

- Слой = `TextureId::layer()` (порядок вариантов enum; `TextureId::ALL` — 212 слоёв).
  В вершине блока под слой 8 бит — не больше `MAX_LAYERS` = 256 слоёв.
- Флаги слоёв `layer_flags()` — uniform-буфер рядом с массивом (группа 1, binding 2), по слову
  на слой: `LAYER_TINTED` и `LAYER_TINT_MASK` (по `TextureId::tint`), `LAYER_EMISSIVE`
  (`EMISSIVE_TEXTURES`), `LAYER_FLOWING` (лава течёт); в шейдерах — `layer_has` / `layer_flags[layer / 4][layer % 4]`
  (константы сверяет `layer_flags_in_shaders_match_textures`). Раньше это были 128-битные
  маски в `FrameUniform` — слоёв стало больше 128.
- `opaque_masks` — непрозрачные пиксели каждого слоя (объёмные модели предметов).
- `BLOCK_TEXTURE_SIZE` = 16, мипы до 1×1 (`ilog2 + 1` = 5 уровней). Дальний рельеф
  текстурируется так же, как блоки (`sample_crisp` по мировым координатам) — вдали работают мипы.
- Формат `Rgba8UnormSrgb`. Мипы строит CPU (`downsample`): цвет — среднее в линейном
  пространстве **только по непрозрачным** пикселям, альфа — максимальная (листва и стебли
  вдали не «тают» и не темнеют по краям). Перед этим `bleed_colors` красит прозрачные
  тексели в цвет соседей — без каймы на краях листвы при линейной фильтрации.
- Сэмплер — линейный, `anisotropy_clamp` 16, `Repeat` (повтор текстуры по слитым граням
  внутри слоя — без протечек соседей, как было бы в атласе); чёткие пиксели вблизи даёт
  `sample_crisp` в шейдере.
- Группа привязок 1 у всех пайплайнов мира; весь массив (`view`) нужен и интерфейсу для иконок.

## Текстурный пак (`texture_pack.rs`)

`TEXTURES_DIR = "assets/textures"`; `source(texture) -> Option<Source>` — откуда взять слой:

| Конструктор | Что делает |
|-------------|------------|
| `file("x.png")` | Файл как есть |
| `over("x.png", "under.png")` | Накладка поверх другой текстуры (руды на камне, бок травы на земле) |
| `tinted("x.png", [r, g, b])` | Тонирование (новые блоки фазы D/E получены так — своих файлов в паке нет) |
| `tinted_over(...)` | Накладка + тонирование |
| `tinted_at_least(..., min_alpha)`, `opaque_at_least(..., min_alpha)` | С минимальной альфой (вода) |
| `recolored("x.png", [r, g, b])` | Лепестки цветка (красного больше зелёного) — в другой цвет со светотенью (`recolor_petals`): василёк, ромашка, колокольчик, тюльпан |

`load(dir, texture, size)` — RGBA; нет файла → `placeholder_textures::generate(texture, size)`.

`source` → `None` — сразу процедурная. Так нарисованы трещины добычи `Crack0..Crack9`
(`TextureId::crack(stage)`, `placeholder_textures::crack`: ветви от центра растут со стадией;
альфа — сила затемнения), стекло и кровать (`Bed*`: верх, бока и
торцы изголовья и изножья, иконка `BedItem`; в паке кровать — одна половина в другом стиле),
кожа, смола, спальник, планер и броня (`Leather`, `Resin`, `Bedroll`, `Glider`,
`LeatherHelmet..DiamondBoots`, `DivingHelmet`, `ObsidianBoots`: силуэт по маске 16×16 —
`shaded_mask`). Оленина — тонированная говядина пака, утятина — тонированная свинина. Кирпич, глина, кости, костная мука,
черника и куст — файлы пака (спелый куст — накладка ягод `berry_overlay.png`); тропа —
тонированная земля; светящаяся метка — комок глины, тонированный в янтарь (в
`EMISSIVE_TEXTURES`); черничного пирога в паке нет — процедурный (`biome_item`). Мотыги, семена и
сноп пшеницы — пиксель-спрайты 16×16 с палитрой (`sprite`: `HOE_SPRITE` — контур, две грани
навершия цвета материала и рукоять в два тона, как инструменты пака; `SEEDS_SPRITE`,
`WHEAT_SPRITE`). Новую процедурную иконку предмета рисовать так же — спрайтом с контуром, а
не формулой.
Мох, лиана, натёчный камень, кальцит и аметист — тонированные трава, листва и камень пака;
пещерная лиана (с ягодами), светящиеся ягоды, натёчные шипы (сталактит — перевёрнутый спрайт
сталагмита) и друза аметиста — спрайты `cave_plant`; ягоды на лиане и друза — в
`EMISSIVE_TEXTURES`.
Текстуры кровати ориентированы от изголовья — см. `bed_uv` в [world-meshing.md](world-meshing.md).

## Карты оттенков травы, листвы и воды

Код — `biome_tint.rs`; размеры карты (`TINT_*`) — в `world/generation/biomes.rs`, где её
считают.

- Массив из `TINT_LAYERS` = 3 карт (трава, листва, вода) по `TINT_MAP_SIZE` = 256 текселей ×
  `TINT_TEXEL` = 4 блока = 1024×1024 блока вокруг игрока (весь загруженный мир), RGBA8,
  множитель хранится делённым на `TINT_SCALE` = 2 (оттенки до 2.0).
- Пиксели считает рабочий поток (`WorldJob::FoliageTint` → `TerrainGenerator::climate_tint_maps`
  — три слоя подряд — по `climate_tints(x, z)`: климат, а не биом, без резких границ). Веса
  саванны, джунглей, болота, холода и осени (полоса осеннего леса) — общие; у каждой карты
  свои цвета: листва темнее и спокойнее травы, в осеннем лесу трава и листва желтеют, вода в
  болоте мутно-зелёная, в холоде — синее.
- `App::request_foliage_tint` заказывает новую карту, когда камера отходит от центра на
  четверть стороны; угол привязан к сетке 64 блока. Принимается только последний заказ.
- Окраска задаётся у текстуры (`TextureId::tint` → `Tint`): `Whole` — вся текстура по карте
  травы (`GrassTop`, `Clover`, `TallGrass`, `Fern`; флаг `LAYER_TINTED`); `Masked` — только
  пиксели накладки (`GrassSide`: трава поверх земли; флаг `LAYER_TINT_MASK`); `Foliage` — по
  карте листвы (`Leaves`, `JungleLeaves`, `DarkOakLeaves`, `Vine`; `LAYER_TINT_FOLIAGE`; осенняя
  листва `RedLeaves`, `OrangeLeaves`, `YellowLeaves` — сильно тонированная `leaves.png` — не
  окрашивается); `Water` — по
  карте воды (`Water`; `LAYER_TINT_WATER`): окрашенная текстура входит и в цвет толщи воды
  `body` (`water_scene`). Слой карты по флагам выбирает `tint_layer` в шейдерах.
  У `Masked` текстура сплошная, а альфа — маска окраски: загрузчик кладёт в неё альфу накладки
  (`masked_over`), заглушка — 255 у травы и 0 у земли; цвет не растекается в «прозрачное»
  (`bleed_colors` пропущен), мипы — среднее всех текселей с альфой (`downsample_average`);
  шейдеры (`block.wgsl`, `lod.wgsl`, `items.wgsl`, `particles.wgsl`) не отбрасывают такие
  пиксели и смешивают оттенок по маске (`biome_tint(layer, position, alpha)`), а `Shaded::alpha`
  у неё — 1. Блок окрашивается, если окрашены его текстуры; новая тонируемая трава — та же
  маска. Карты — группа 0, binding 1–2 (`texture_2d_array`) у `block.wgsl`, `lod.wgsl`,
  `items.wgsl`, `particles.wgsl`;
  `tint_rect` — угол и сторона (0 — карты нет, оттенок нейтральный).
- Вне карты сэмплер `ClampToEdge` повторяет крайние тексели (важно для LOD дальше 512 блоков).

## Как сделать

- **Новая текстура**: вариант в конец `TextureId` + в `TextureId::ALL` (размер массива),
  строка в `texture_pack::source`, запасная процедурная в `placeholder_textures::generate`.
  Если тонируется по климату — ветка в `TextureId::tint` (`Whole` или `Masked` с
  `masked_over`); если светится — в `EMISSIVE_TEXTURES`.
  Проверка — тест `every_listed_texture_file_loads` и превью `textures_preview`.
- **Текстура из другого набора**: только CC0 / CC BY / CC BY-SA (не NC — например, Futureazoo
  TextureRepository под CC BY-NC-SA не подходит; Foreck's Textures и Kompy-Textures не берём:
  в их LICENSE.txt заявлена CC BY 4.0, а приложен текст CC BY-NC-SA 4.0); файл 16×16 под игровым именем, строка в
  `assets/textures/LICENSE.md` (автор, репозиторий, коммит, оригинальный путь) и в `CREDITS.md`.
- **Заменить пак** — заменить файлы в `assets/textures` с теми же именами (и лицензию).

## Отвергнутое

- **Повороты и отражения UV по блоку** (вариативность текстур) — сделаны и убраны
  (2026-10-12): в игре выглядели некрасиво. Не предлагать снова.
- **Новые текстуры своего стиля** — не делаем; только наборы под CC0 / BY / BY-SA.
- **Окраска по климату у блока, а не у текстуры** — не нужна: шейдер знает слой текстуры, а не
  блок, и одна текстура везде выглядит одинаково (`TextureId::tint`).

## Тесты и превью

`every_listed_texture_file_loads`, `overlay_keeps_opaque_pixels_and_fills_holes`, `recolored_flower_keeps_stem_and_shading`;
`layer_flags_in_shaders_match_textures` (флаги окраски травы, листвы и воды в четырёх шейдерах);
`cargo test textures_preview -- --ignored` → `target/textures-preview.png` (все слои).
