# Дальний рельеф (LOD)

За кругом загруженных чанков до горизонта (1–8 км, настройка) видна упрощённая поверхность:
плитки из «столбиков» с верхом и стенками, текстурированные как блоки (по мировым
координатам), освещённые и затенённые как блоки, с деревьями-коробками на ближних уровнях.
Плитки строятся в рабочих потоках напрямую из генератора (без чанков), рисуются одним
multi-draw, отбрасывают тени в дальние каскады и плавно переходят в чанки в полосе
перед их краем.

**Файлы:**
[`src/world/lod.rs`](../src/world/lod.rs) — `LodRings`, `LodTile`, меш плитки ·
[`src/streaming/lod.rs`](../src/streaming/lod.rs) — какие плитки нужны (`LodStreamer`, `tiles_around`) ·
[`src/renderer/terrain_lod.rs`](../src/renderer/terrain_lod.rs) — GPU (`LodRenderer`) ·
[`shaders/lod.wgsl`](../shaders/lod.wgsl) — шейдер плиток ·
[`shaders/surface.wgsl`](../shaders/surface.wgsl) — общий с `block.wgsl`: `far_terrain_here` (переход), `sample_crisp`, вода, `soak` и `gloss` (намокание и блеск по материалу) ·
настройки — `lod_horizon`, `lod_detail`, `lod_blend`, `Settings::lod_rings` в [`src/settings.rs`](../src/settings.rs) ·
связка — `chunk_edge`, `lod_blend`, `State::apply_lod`, `update_world`, `apply_task_results` в [`src/app/mod.rs`](../src/app/mod.rs), клавиша `L` — [`src/app/input.rs`](../src/app/input.rs) ·
задача — `WorldJob::Lod` в [`src/streaming/jobs.rs`](../src/streaming/jobs.rs)

**Связано:** [world-generation.md](world-generation.md) (`surface_sample`, `tree_boxes`, `structure_boxes`) ·
[streaming.md](streaming.md) (приоритеты, `TaskPool`) · [renderer.md](renderer.md) (`ChunkPool`, порядок проходов, `FrameUniform`) ·
[renderer-shadows.md](renderer-shadows.md) (`FIRST_LOD_CASCADE`) ·
[renderer-textures.md](renderer-textures.md) (texture array, карта оттенков) ·
[renderer-atmosphere-post.md](renderer-atmosphere-post.md) (туман, вода) · [shaders.md](shaders.md) ·
[app.md](app.md#настройки-settingsrs) (настройки) · [testing-and-tools.md](testing-and-tools.md) (`landscape_preview`, `bench_lod_tile`)

## Параметры

| Константа / настройка | Где | Значение | Смысл |
|-----------------------|-----|----------|-------|
| `CELLS` | `world/lod.rs` | 16 | Клеток вдоль стороны плитки на любом уровне |
| клетка уровня `l` | `LodTile::step` | `1 << l` блоков | Уровень 0 — блок в блок, как чанки |
| сторона плитки | `LodTile::blocks_at` | `16 << l` блоков | 16, 32, 64, … |
| `MAX_LEVELS` | `world/lod.rs` | 8 | Предел числа уровней |
| `TREE_LEVELS` | `world/lod.rs` | 4 | Деревья на уровнях `< 4` (клетка до 8 блоков) |
| `ROUND_CROWN_LEVELS` | `world/lod.rs` | 2 | На уровнях 0–1 крона — две коробки крестом, дальше — одна |
| `CROWN_SHRINK` | `world/lod.rs` | 0.85 | Крона меньше габаритов листвы (рыхлый край) |
| `SOIL_LAYERS` | `shaders/lod.wgsl` (копия в `world/lod.rs` для теста) | 3 | Слой почвы на стенке (как `SOIL_DEPTH` генератора) |
| `FINE_WALL_LEVELS` | `shaders/lod.wgsl` (копия в `world/lod.rs` для теста) | 2 | На уровнях 0–1 у стенки отдельная полоса верхнего блока |
| `TRUNK_LEVELS` | `world/lod.rs` | 3 | Стволы деревьев на уровнях `< 3` (дальше ствол меньше пикселя) |
| `lod_horizon` | настройки | `LOD_HORIZONS` = `[0, 1, 2, 4, 8]` км, по умолчанию 4 | 0 — дальний рельеф выключен |
| `lod_detail` | настройки | 1–3, по умолчанию 2 | Кольцо нулевого уровня `first` = 8 / 16 / 24 столбца |
| `lod_blend` | настройки | 0–4 чанка, по умолчанию 2 | Ширина полосы перехода чанки → LOD (0 — резкий край) |
| `FIRST_LOD_CASCADE` | `renderer/shadows.rs` | 2 | LOD рисуется в каскады теней 2 и 3 (288 и 1024 блока) |
| `SHADOW_TILES_FROM` | `renderer/shadows.rs` | 128 блоков | Плитки под чанками дальше этого — для каскада 3 (при «Тени: высокие») |

## Кольца уровней: `LodRings`

```rust
pub struct LodRings { pub first: i32, pub horizon: i32 }   // в столбцах (по 16 блоков)
```

Уровень `k` лежит до `first << k` столбцов от центра; последний — до `horizon`.
`levels()` — сколько уровней нужно, чтобы дойти до горизонта (не больше `MAX_LEVELS`),
`radius(level)` — внешний радиус кольца (у последнего — горизонт). Радиус растёт вдвое вместе
с клеткой — клетка на экране остаётся примерно одного размера.

`Settings::lod_rings()` → `Some(LodRings { first: [8,16,24][detail−1], horizon: km · 1024 / 16 })`
или `None` (горизонт выключен). Пример по умолчанию: `first = 16`, `horizon = 256` →
5 уровней с кольцами 16/32/64/128/256 столбцов (тест `rings_reach_the_horizon`).
Число плиток растёт как квадрат `first`.

## Поток данных

```
State::apply_lod (открытие мира, смена дальности или настроек LOD)
  (edge, blend) = lod_blend(settings); shadow_tiles = rings и RenderQuality::shadow_tiles()
  lod.configure(LodReach::new(edge, blend, shadow_tiles), settings.lod_rings())  ── сброс центра
  renderer.set_shadow_tiles(shadow_tiles)
  туман и z_far от горизонта (или от края чанков без LOD)
State::update_world (каждый кадр)
  lod.update(streamer.center(), tasks) → Vec<LodTile> → Renderer::remove_lod_tile
  renderer.set_lod_clip(центр столбца, edge (или ∞ без LOD), blend)
рабочий поток: WorldJob::Lod(tile) → lod::build_tile(&generator, tile) → WorldJobResult::Lod
App::apply_task_results: lod.accept(tile) → Renderer::upload_lod_tile
Renderer::render:
  LodRenderer::prepare(LodFrame) → аргументы multi-draw
  shadow-pass каскадов ≥ 2 → LodRenderer::draw_shadow
  world-pass: чанки → LodRenderer::draw → трещины → модели → предметы → облака → вода
```

Граница чанков (`app/mod.rs`):

- `chunk_edge(view_distance) = (view_distance − 1.75) · 16` блоков от середины центрального
  столбца — дальше меши последних столбцов могут ещё не появиться (меш строится только при
  загруженных соседях).
- `lod_blend(settings) -> (edge, blend)`: `blend = lod_blend · 16`, но не больше `edge − 16`.
- Плитки нужны с начала полосы перехода с запасом в полчанка: `LodReach::new` →
  `inner = edge − blend − 8`, с плитками для теней — `inner = SHADOW_TILES_FROM` (не дальше
  прежнего) и `fine = edge − blend` ([ниже](#плитки-под-чанками-для-теней)).

## Плитка: `LodTile`

```rust
pub struct LodTile { pub level: u8, pub pos: IVec2 }   // pos — в сетке плиток своего уровня
```

`step()` (клетка), `blocks()`/`blocks_at(level)` (сторона), `origin()` (угол x, z в блоках),
`center_column()` (для приоритета задачи), `children()` (четыре плитки уровня ниже),
`containing(level, block)`.

## Какие плитки нужны: `tiles_around(center, reach, rings)`

Квадродерево вокруг середины центрального столбца:

1. Плитки верхнего уровня (`rings.levels() − 1`), ближайшая точка которых ближе горизонта.
2. Плитка, **дальняя** точка которой не дальше `reach.inner`, отбрасывается — там чанки.
3. Плитка уровня `l > 0` делится на четыре, если её ближайшая точка ближе `rings.radius(l − 1)`
   или `reach.fine`; иначе берётся целиком.

Свойства (тест `tiles_cover_the_disk_once_and_get_coarser_outward`): плитки не перекрываются,
покрывают круг до горизонта кроме области чанков, уровень растёт наружу.

## `LodStreamer`

Состояние: `inner`, `rings`, `center`, `needed`, `requested` (заказано, не пришло),
`loaded` (на GPU и нужно), **`retiring`** (на GPU, но уже не нужно).

- `configure(reach, rings)` — при изменении сбрасывает `center`.
- `update(center, tasks)`: при смене центра — `retarget`: новый `needed`; плитки из
  `retiring`, снова ставшие нужными, возвращаются в `loaded` (не заказываются заново);
  недостающие заказываются (`job_priority`: `|center_column − центр|² · 3 + 2`; плитки
  целиком ближе `reach.fine` — только для теней — ещё на `(fine / 16)² · 3` позже); `requested`
  чистится; ненужные `loaded` переходят в `retiring`.
  Затем возвращает те `retiring`, чьё место уже **закрыто** (`replaced`): загружен нужный
  предок на их площади или все нужные потомки (`covered`), либо дальний рельеф выключен.
  Так при движении вдали не мелькают дыры.
- `accept(tile)` — только если плитка была заказана и всё ещё нужна.
- `loaded_tiles()` = `loaded + retiring` (строка F3).
- Отмены задач нет: при смене центра `ChunkStreamer::update` пересчитывает приоритеты
  ожидающих (`reprioritize`), включая `WorldJob::Lod`; ненужные потом отбросит `accept`.

## Построение меша: `build_tile`

Вход — только `TerrainGenerator` (чистые функции): плитка не видит правок игрока и не
зависит от загруженных чанков.

1. **Выборка клеток.** Сетка `(CELLS + 2)²` с рамкой (соседи по краю): `surface_sample` в
   центре клетки → `Cell { top, block, below, deep }`:
   - под водой — `top = water + 1`, все блоки `WATER`;
   - иначе `top = height + 1` (+0.5 с полублоком), `block` — верхний блок, `below` — блок под
     ним (глубина 1), `deep` — под слоем почвы (`SOIL_DEPTH + 1`).
2. **Верхние грани — жадное слияние**: соседние клетки с одинаковыми `top` и `block`
   сливаются в прямоугольники (сначала по x, потом по z).
3. **Стенки** к более низким соседям, от их верха до своего; одинаковые стенки вдоль линии
   сливаются. На краю плитки — **«юбка»**: стенка до `min(сосед, top) − (2 · step + 2)` —
   соседняя плитка другого уровня может лежать ниже, без юбки на стыке щели.
   Стенка — **один квад** (`LodMesh::wall`), окрашенный слоями: верхний блок (полоса в 1 блок
   только на уровнях `< FINE_WALL_LEVELS`), почва `below` (3 блока), глубже — `deep`. Полосу
   выбирает шейдер по высоте пикселя (`band_layer` в lod.wgsl): слои почвы и камня — в
   `data`, верх стенки — `@interpolate(flat)` от первой вершины квада, она всегда верхняя.
   Раньше стенка была 2–3 квадами: треугольников LOD на ~30 % меньше (кадр 4.19 → 3.51 млн,
   −0.3…−0.4 мс), картинка та же (тест `wall_bands_in_shader_match_tiles`).
4. **Постройки и деревья** (`level < TREE_LEVELS`): постройки на поверхности с углом в
   плитке — коробки `generator.structure_boxes` по карте высот шаблона над полом
   ([structures.md](structures.md#дальний-рельеф-и-превью)). Деревья —
   `generator.tree_boxes(origin, origin + blocks)` —
   те же клетки и породы, что вблизи, с основанием внутри плитки. Ствол — коробка (только на
   уровнях `< TRUNK_LEVELS`); крона по
   габаритам листвы × `CROWN_SHRINK` (не меньше 1³): на уровнях `< ROUND_CROWN_LEVELS` — крест
   из широкой низкой и узкой высокой коробок (силуэт ближе к шару), дальше — одна коробка.

Вершина:

```rust
#[repr(C)] pub struct LodVertex { position: [f32; 3], data: u32 }   // 16 байт
// data: биты 0–7 — слой texture array, 8–10 — сторона (Face), 11–14 — уровень плитки,
//       15–22 и 23–30 — слои почвы и камня стенки (у остального — те же, что 0–7)
```

UV в вершине нет: шейдер берёт текстуру по мировым координатам (`face_uv`), поэтому
слитые грани текстурированы блок в блок, как чанки. Индексы `u16` (тест проверяет предел
для всех уровней). Обход граней согласован: против часовой стрелки, если смотреть снаружи
(у стенок `+X` и `−Z` концы меняются местами в `LodMesh::wall`); тест
`tile_faces_wind_outward_and_lie_in_their_side_parts`.

**Порции по сторонам.** Квады копятся по сторонам и в `LodMesh::finish` выкладываются подряд в
порядке `SIDE_ORDER` (как сплошные грани чанков, [world-meshing.md](world-meshing.md));
`side_ends` — концы порций в индексах. Рендерер рисует только стороны, видимые из камеры, —
стенки, повёрнутые от камеры, не проходят даже вершинный шейдер (треугольников LOD 1.9 → 1.3 млн,
−0.4…−0.6 мс в 5K).

## GPU: `LodRenderer`

- Свой пул `ChunkPool::absolute(device, size_of::<LodVertex>())` — общие растущие буферы и
  free-list без буфера смещений (координаты мировые), см.
  [renderer.md](renderer.md#chunkpool-общие-буферы-и-multi-draw).
- `tiles: HashMap<LodTile, GpuTile>`; AABB плитки — по её вершинам (с кронами деревьев,
  выступающими за плитку).
- `upload` заменяет плитку, `remove` освобождает место, `clear` — выход из мира.
- `prepare(LodFrame)` — отбор по пирамиде видимости и по коробкам
  обновляемых каскадов `≥ FIRST_LOD_CASCADE` (`GpuTile::casts_into`); плитки с кронами целиком
  ближе полосы перехода (`under_chunks`) в основной проход и каскад 2 не идут — там чанки; в основной проход — стороны, повёрнутые к камере относительно коробки
  плитки (`GpuTile::sides_seen_from`), в тени — стороны к светилу (`sides_toward_light`, как у
  чанков); соседние порции сливаются (`MeshRange::push_parts`). Возвращает число треугольников.
  Видимые плитки сортируются от ближних к дальним и делятся по `lod_clip`: задевающие полосу
  перехода (ближайшая точка ближе `edge`) и целиком за краем чанков. `first_instance` их
  отрисовок — номер плитки кадра, коробки — в буфере `bounds`: по ним отсечение по глубине
  (`cull_target`, [renderer.md](renderer.md#отсечение-перекрытого-по-глубине-hzb)) убирает
  плитки за рельефом (сам LOD экземпляры не читает).
- `draw` — сначала плитки полосы `lod-pipeline` (`fs_main` с `discard`), затем остальные
  `lod-beyond-pipeline` (`fs_beyond` — та же `shade` без `discard`: на GPU Apple `discard`
  выключает отсечение перекрытого до шейдера, HSR). Оба — глубина `Greater` с записью, без
  смешивания, отсечение задних граней; «сверху» в 5K −0.9 мс;
  `draw_shadow(cascade)` — `lod-shadow-pipeline` (`vs_shadow`, без фрагментного шейдера);
  вода тени не отбрасывает (`vs_shadow` вырождает её треугольники: вблизи вода полупрозрачна
  и в карты не попадает, иначе затеняла бы дно).
- Шейдер — `concat!(lod.wgsl, shadow.wgsl, surface.wgsl)`; раскладки — общие с миром.

## Шейдер `lod.wgsl`

- Объявляет **самый длинный** префикс `struct Frame` — до `lod_view`.
- `vs_main` распаковывает `data` (слой, сторона, уровень); позиция — без сдвигов.
- `fs_main` — `far_terrain_here(pixel, xz)` ложно → `discard` (здесь рисует чанк), иначе
  `shade`; `fs_beyond` — сразу `shade` (плитки за краем чанков). `shade`:
  1. `sample_crisp(face_uv(pos, face) + течение воды, layer)` — текстура по мировым
     координатам (верх — `xz`, стенки — с вертикальным `y`).
  2. Оттенок травы/листвы по карте (`tint_rect`, флаг `LAYER_TINTED` в `layer_flags`).
  3. Свет как у блоков: `daylight · SKY_AMBIENT · FACE_SHADE[face]` + прямой свет по нормали
     стороны (`FACE_NORMAL`) × `shadow()`; минимум `MIN_BRIGHTNESS`. Небесного света
     (flood-fill) у плиток нет — всё под открытым небом.
  4. Светящиеся слои (лава) не темнеют и уходят в bloom.
  5. Вода (верх, `WATER_LAYER`) — `water_surface` как вблизи, но непрозрачная: вместо дна —
     затемнённый цвет воды (`WATER_FLOOR` = 0.3).
  6. Подсветка уровней (`frame.lod_view.x > 0`, клавиша `L` в творческом режиме) — цвет
     уровня из `LEVEL_COLORS`.
  7. Туман по горизонтальному расстоянию.

## Переход чанки → LOD (`surface.wgsl::far_terrain_here`)

`FrameUniform::lod = [центр x, центр z, edge, blend]` (`Renderer::set_lod_clip`). Для точки на
расстоянии `away` от центра доля дальнего рельефа `share` растёт от 0 (на `edge − blend`) до
1 (на `edge`); порог — шум по **пикселю экрана** (interleaved gradient noise), общий для
`block.wgsl` и `lod.wgsl`. Чанк отбрасывает пиксель, если `far_terrain_here` истинно, плитка —
если ложно: на одной поверхности пиксель рисует ровно один из них — без дыр и двойного слоя.
`blend = 0` — резкий круг. Без дальнего рельефа `edge = f32::MAX` — чанки не растворяются.

## Плитки под чанками для теней

С «Тени: высокие» и дальним рельефом (`RenderQuality::shadow_tiles`) плитки загружаются и под
чанками — от `SHADOW_TILES_FROM` (128 блоков) до полосы перехода, все нулевого уровня
(`LodReach::fine`): столбец в столбец с чанками, иначе неровности рельефа затеняли бы сами
себя. Их рисует только каскад теней 3 (`RING_CASCADE`), а чанки дальше `SHADOW_TILES_FROM` в
него не идут ([renderer-shadows.md](renderer-shadows.md#как-работает)): у плитки нет пещер,
руды и листвы поблочно — вершин во много раз меньше. Цена (дальность 32, детализация 3): +2.1
тыс. плиток к 6.3 тыс., +27 МБ GPU (188 → 215), заказываются после видимого.

## Связь с остальным кадром

- **Туман** (`apply_lod`): с LOD — `fog_end = horizon · 16 · 0.95`, начало с четверти;
  без LOD — от `0.6 · edge` до `edge + 8`. `camera.z_far = fog_end · 1.5`. Дымка биома
  масштабирует диапазон.
- **Тени**: плитки в каскадах 2 и 3 (горы затеняют долины), принимают тени через `shadow()`.
- **Reversed-Z** обязателен для точности на километрах.
- **Карта оттенков** покрывает 1024 блока вокруг игрока; дальше `ClampToEdge` повторяет края.
- **Отсечение пещер** к плиткам не применяется — только frustum.

## Как сделать

- **Изменить выбор горизонта/детализации** — `LOD_HORIZONS`, `LOD_DETAIL_RANGE` и таблица
  `first` в `Settings::lod_rings`; строки настроек — `hud::settings_rows`. Больше 8 км —
  поднять `MAX_LEVELS` и проверить последний каскад теней (`CASCADE_RADII[3] = 1024`).
- **Сделать плитку детальнее** — `CELLS` (стоимость ∝ CELLS²; следить за `u16`-индексами и
  за `done: [[bool; 16]; 16]` в жадном слиянии — размер зашит).
- **Деревья дальше / форма кроны** — `TREE_LEVELS`, `ROUND_CROWN_LEVELS` (дорого: `tree_boxes`
  выращивает чертёж каждого дерева).
- **Другой вид поверхности вдали** — `sample()` в `world/lod.rs` и поля `SurfaceSample`
  (`top`/`below`/`deep`), а не генератор.
- **Новое поле в шейдере** — дописать в конец `FrameUniform` и в `struct Frame` шейдеров,
  которым оно нужно (`lod.wgsl` объявляет всё); `cargo test`.
- **Изменить переход** — `far_terrain_here` в `surface.wgsl` (общий для чанков и плиток —
  менять синхронно для обоих), `chunk_edge`/`lod_blend` в `app/mod.rs`.

## Ограничения

- Правки игрока, пещеры, руды, навесы (3D-плотность) и декор вдали не видны.
- Стенка рисуется только к более низкому соседу (односторонняя, задняя сторона отсекается).
- Плитки уровня 0 нужны от `inner`, иначе в полосе перехода дыра; `inner` считается в
  `apply_lod` — при изменении формулы края проверить оба места (`chunk_edge`, `inner`).

## Отвергнутое

- **Стенки только при перепаде больше клетки** (уровни ≥ 1): перепад в блок без стенки — щель,
  сквозь которую видно небо и дальние склоны (на 800 блоках блок — 2–3 пикселя в 5K). И
  выигрыш мал: весь LOD — 0.4–1.4 мс кадра в 5K, детализация 2 вместо 3 срезает его
  треугольники вдвое и даёт 0.1–0.25 мс (2026-10-22).
- **Регионы отсечения для плиток** (как `cull_regions.rs` у чанков): CPU кадра не изменился в
  пределах шума, отбор видимых плиток остался ~0.1 мс (2026-10-22).

## Тесты и инструменты

- `tile_covers_its_area_with_tops_and_fits_u16` (все `MAX_LEVELS` уровней: площадь верхних
  граней = площадь плитки, индексы `u16`, кроны не дальше 10 блоков за плиткой),
  `rings_reach_the_horizon`, `tiles_cover_the_disk_once_and_get_coarser_outward`.
- `cargo test --release bench_lod_tile -- --ignored --nocapture` — время плитки каждого
  уровня (цель ≤ 6 мс) и средние вершины.
- `LANDSCAPE=x,z LANDSCAPE_SUN=0.3 cargo test --release landscape_preview -- --ignored` →
  `target/landscape-preview.png` (чанки радиусом 16 + все уровни, кольца как в игре —
  `PREVIEW_RINGS`; `LANDSCAPE_DISTANCE` — ближе/дальше камера).
- `cargo test world_preview -- --ignored` — с тремя ближними уровнями LOD.
- В игре: F3 → «дальний рельеф N»; `L` (творческий) — подсветка уровней; пауза — горизонт,
  детали, переход.
