# Текстуры

Все текстуры блоков и иконки предметов — слои одного `texture_2d_array` 16×16 с мипмапами.
Источник — PNG текстурного пака (Pixel Perfection), отдельные текстуры — из unused-textures
(CC BY 4.0) и Minecraft-Textures (CC0); чего нет — процедурные заглушки.
Отдельно — карта оттенков травы и листвы по климату.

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

- Слой = `TextureId::layer()` (порядок вариантов enum; `TextureId::ALL` — 97 слоёв).
  В вершине блока под слой 8 бит — не больше `MAX_LAYERS` = 256 слоёв.
- Флаги слоёв `layer_flags()` — uniform-буфер рядом с массивом (группа 1, binding 2), по слову
  на слой: `LAYER_TINTED` (`TINTED_TEXTURES`), `LAYER_EMISSIVE` (`EMISSIVE_TEXTURES`),
  `LAYER_VARIED` (`VARIED_TEXTURES`); в шейдерах — `layer_has` / `layer_flags[layer / 4][layer % 4]`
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

`load(dir, texture, size)` — RGBA; нет файла → `placeholder_textures::generate(texture, size)`.

`source` → `None` — сразу процедурная. Так нарисованы трещины добычи `Crack0..Crack9`
(`TextureId::crack(stage)`, `placeholder_textures::crack`: ветви от центра растут со стадией;
альфа — сила затемнения), стекло и кровать (`Bed*`: верх, бока и
торцы изголовья и изножья, иконка `BedItem`; в паке кровать — одна половина в другом стиле).
Текстуры кровати ориентированы от изголовья — см. `bed_uv` в [world-meshing.md](world-meshing.md).

## Карта оттенков травы и листвы

Код — `biome_tint.rs`.

- `TINT_MAP_SIZE` = 256 текселей × `TINT_TEXEL` = 4 блока = 1024×1024 блока вокруг игрока
  (весь загруженный мир), RGBA8, множитель хранится делённым на `TINT_SCALE` = 2 (оттенки до 2.0).
- Пиксели считает рабочий поток (`WorldJob::FoliageTint` → `TerrainGenerator::foliage_tint_map`
  по `foliage_tint(x, z)` — климат, а не биом: без резких границ).
- `App::request_foliage_tint` заказывает новую карту, когда камера отходит от центра на
  четверть стороны; угол привязан к сетке 64 блока. Принимается только последний заказ.
- `TINTED_TEXTURES`: `GrassTop`, `TallGrass`, `Fern`, `Leaves`, `JungleLeaves`, `DarkOakLeaves`;
  флаг `LAYER_TINTED` в `layer_flags`. Карта — группа 0, binding 1–2 у `block.wgsl` и `lod.wgsl`;
  `tint_rect` — угол и сторона (0 — карты нет, оттенок нейтральный).
- Вне карты сэмплер `ClampToEdge` повторяет крайние тексели (важно для LOD дальше 512 блоков).

## Повороты текстур по блоку

`VARIED_TEXTURES` (renderer/mod.rs) → флаг `LAYER_VARIED` в `layer_flags`. В `block.wgsl`
`surface_texture` (общая для прохода глубины и основного) берёт хеш клетки блока (`cell_hash`)
и отражает текстуру по u, у верха и низа ещё поворачивает на 0–3 четверти — повторяющийся
узор пропадает, мешер не меняется (работает и на слитых гранях, и на упакованных квадах).
Клетка ищется по середине клетки текстуры (UV целые на границах блоков; знак оси UV в мире —
по производным), а не по самой точке: на границе блока и вдали (точность `f32`) не путается.
Производные UV берутся до поворота и поворачиваются вместе с UV (`sample_crisp_grad` в
`surface.wgsl`) — иначе разрыв UV на границе блока дал бы шов из размытых мипов. В тенях и
LOD текстуры не поворачиваются (в списке только непрозрачные; вдали разница не видна).
Оси UV и нормаль — из номера стороны через `select`, без индексации векторов и массивов:
первый вариант с ней стоил миру 0.4–0.7 мс в 5K, нынешний — 0.16–0.29 мс (`bench_render`,
«максимум», 2026-10-12).

## Как сделать

- **Новая текстура**: вариант в конец `TextureId` + в `TextureId::ALL` (размер массива),
  строка в `texture_pack::source`, запасная процедурная в `placeholder_textures::generate`.
  Если тонируется по климату — в `TINTED_TEXTURES`; если светится — в `EMISSIVE_TEXTURES`;
  если у неё нет направления (камень, земля, песок) — в `VARIED_TEXTURES`.
  Проверка — тест `every_listed_texture_file_loads` и превью `textures_preview`.
- **Текстура из другого набора**: только CC0 / CC BY / CC BY-SA (не NC — например, Futureazoo
  TextureRepository под CC BY-NC-SA не подходит; Foreck's Textures и Kompy-Textures не берём:
  в их LICENSE.txt заявлена CC BY 4.0, а приложен текст CC BY-NC-SA 4.0); файл 16×16 под игровым именем, строка в
  `assets/textures/LICENSE.md` (автор, репозиторий, коммит, оригинальный путь) и в `CREDITS.md`.
- **Заменить пак** — заменить файлы в `assets/textures` с теми же именами (и лицензию).

## Тесты и превью

`every_listed_texture_file_loads`, `overlay_keeps_opaque_pixels_and_fills_holes`;
`cargo test textures_preview -- --ignored` → `target/textures-preview.png` (все слои).
