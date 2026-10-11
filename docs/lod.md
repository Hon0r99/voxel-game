# Дальний рельеф (LOD)

За кругом загруженных чанков до горизонта в 4 км видна упрощённая поверхность: плитки из
«столбиков» с верхом и стенками, раскрашенные средним цветом текстуры блока, с деревьями-
коробками на ближних уровнях. Плитки строятся в рабочих потоках напрямую из генератора
(без чанков), рисуются одним multi-draw и отбрасывают тени в дальние каскады.

**Файлы:**
[`src/world/lod.rs`](../src/world/lod.rs) — плитка и её меш ·
[`src/streaming/lod.rs`](../src/streaming/lod.rs) — какие плитки нужны (`LodStreamer`, `tiles_around`) ·
[`src/renderer/terrain_lod.rs`](../src/renderer/terrain_lod.rs) — GPU (`LodRenderer`) ·
[`shaders/lod.wgsl`](../shaders/lod.wgsl) — шейдер ·
связка — `State::update_world`, `apply_view_distance`, `apply_task_results` в [`src/app.rs`](../src/app.rs);
задача — `WorldJob::Lod` в [`src/streaming/jobs.rs`](../src/streaming/jobs.rs).

**Связано:** [world-generation.md](world-generation.md) (`surface_sample`, `tree_boxes`) ·
[streaming.md](streaming.md) (приоритеты, `TaskPool`) · [renderer.md](renderer.md) (`ChunkPool`, порядок проходов, `FrameUniform`) ·
[renderer-shadows.md](renderer-shadows.md) (`FIRST_LOD_CASCADE`) ·
[renderer-textures.md](renderer-textures.md) (средний цвет — последний мип, карта оттенков) ·
[renderer-atmosphere-post.md](renderer-atmosphere-post.md) (туман) ·
[testing-and-tools.md](testing-and-tools.md) (`landscape_preview`, `bench_lod_tile`)

## Сводка параметров

| Константа | Где | Значение | Смысл |
|-----------|-----|----------|-------|
| `LEVELS` | `world/lod.rs` | 3 | Число уровней детализации |
| `LEVEL_RADII` | `world/lod.rs` | `[64, 128, 256]` столбцов (1, 2, 4 км) | Внешний радиус кольца уровня от центра загрузки |
| `CELLS` | `world/lod.rs` | 16 | Клеток вдоль стороны плитки на любом уровне |
| `BASE_STEP` | `world/lod.rs` | 4 блока | Сторона клетки уровня 0; клетка уровня `l` — `4 << l` |
| `TREE_LEVELS` | `world/lod.rs` | 2 | Деревья рисуются на уровнях `< 2` (0 и 1) |
| `CROWN_SHRINK` | `world/lod.rs` | 0.8 | Крона-коробка меньше габаритов листвы (край кроны рыхлый) |
| `FAR_TERRAIN_RADIUS` | `app.rs` | `LEVEL_RADII[LEVELS-1]` = 256 столбцов | Горизонт: туман и `z_far` считаются от него |
| `SINK` | `lod.wgsl` | 0.75 блока | Плитки опущены: где они заходят под чанки, побеждают чанки |
| `AVERAGE_MIP` | `lod.wgsl` | 4.0 | Мип 1×1 текстуры 16×16 = средний цвет её непрозрачных пикселей |
| `FIRST_LOD_CASCADE` | `renderer/shadows.rs` | 2 | LOD рисуется в каскады теней 2 и 3 (288 и 1024 блока) |

Размеры плиток по уровням:

| Уровень | Клетка | Плитка | Кольцо (столбцов) | Деревья |
|---------|--------|--------|-------------------|---------|
| 0 | 4 блока | 64 блока | от края чанков до 64 | да |
| 1 | 8 блоков | 128 блоков | 64–128 | да |
| 2 | 16 блоков | 256 блоков | 128–256 | нет |

## Поток данных

```
App::update_world (каждый кадр)
  └─ LodStreamer::update(streamer.center(), tasks)          ── только при смене столбца центра
       ├─ tiles_around(center, inner) → needed
       ├─ недостающие → tasks.submit(WorldJob::Lod(tile), job_priority)
       └─ возвращает loaded − needed → Renderer::remove_lod_tile (сразу)
  └─ Renderer::set_lod_clip(центр столбца центра, (view_distance − 1.5) · 16)
рабочий поток: WorldJob::Lod(tile) → lod::build_tile(&generator, tile) → WorldJobResult::Lod
App::apply_task_results:
  WorldJobResult::Lod { tile, mesh } → if lod.accept(tile) → Renderer::upload_lod_tile
Renderer::render:
  LodRenderer::prepare(frustum, cascade_frustums)  → аргументы multi-draw
  проходы теней каскадов ≥ 2 → LodRenderer::draw_shadow
  world-pass: чанки (opaque) → LodRenderer::draw → спрайты → модели → облака → вода
```

## Плитка: `LodTile` ([`world/lod.rs`](../src/world/lod.rs))

```rust
pub struct LodTile { pub level: u8, pub pos: IVec2 }   // pos — в сетке плиток своего уровня
```

- `step()` — сторона клетки (`BASE_STEP << level`), `blocks()` / `blocks_at(level)` — сторона
  плитки (`CELLS * BASE_STEP << level` = 64, 128, 256).
- `origin()` — угол (x, z) в блоках = `pos * blocks()`.
- `center_column()` — столбец в середине плитки; по нему считается приоритет задачи.
- `children()` — четыре плитки уровня `level − 1` (квадродерево).
- `containing(level, block)` — плитка уровня, где лежит блок.

## Какие плитки нужны: `tiles_around` ([`streaming/lod.rs`](../src/streaming/lod.rs))

Квадродерево вокруг центра загрузки (`center` — столбец, `middle` — его центр в блоках):

1. Берутся все плитки верхнего уровня (2), ближайшая точка которых ближе
   `LEVEL_RADII[2] · 16` блоков.
2. Плитка уровня `l > 0` делится на четыре дочерние, если её ближайшая точка ближе внешнего
   радиуса предыдущего уровня (`LEVEL_RADII[l − 1]`); иначе берётся целиком.
3. Плитка уровня 0 нужна, только если её **дальняя** точка дальше `inner` (радиуса чанков):
   плитки целиком внутри чанков отбрасываются.

Свойства (тест `tiles_cover_the_disk_once_and_get_coarser_outward`): плитки не перекрываются,
покрывают весь круг кроме области чанков, уровень растёт наружу. При `inner` больше 64
столбцов плиток уровня 0 нет вообще.

`inner` задаёт `App::apply_view_distance`: `lod.set_inner_radius(view_distance − 2)` —
полоса перекрытия в 2 столбца прячет ступенчатый край круга чанков (последний столбец
радиуса не мешится, пока не загружены соседи). `set_inner_radius` сбрасывает `center`, и
следующий `update` пересчитывает набор.

## `LodStreamer`

Состояние: `needed` (что нужно для текущего центра), `requested` (заказано, ещё не пришло),
`loaded` (лежит на GPU).

- `update(center, tasks) -> Vec<LodTile>` работает только при смене центра. Заказывает
  `needed − loaded − requested`, чистит `requested` от ненужных, возвращает ненужные
  `loaded` — `App` сразу удаляет их с GPU.
- `accept(tile)` — плитка принимается, только если она была заказана и всё ещё нужна.
  Устаревшие результаты (центр ушёл) отбрасываются.
- Отмены задач нет: при смене центра `ChunkStreamer::update` пересчитывает приоритеты всех
  ожидающих задач (`reprioritize`), в том числе `WorldJob::Lod` — они остаются в очереди, но
  ненужные потом отбросит `accept`.

Приоритет задачи — `job_priority`: `|center_column − центр|² · 3 + 2` (как у генерации
столбца на том же расстоянии; меньше — раньше). Дальние плитки уступают ближней генерации.

## Построение меша: `build_tile`

Вход — только `TerrainGenerator` (чистые функции), поэтому плитка не видит правок игрока
и не зависит от загруженных чанков.

1. **Выборка клеток.** Сетка `(CELLS + 2)²` с рамкой в одну клетку (соседи по краю): для
   каждой клетки берётся `surface_sample` в её центре (`origin + c · step + step / 2`).
   `sample()` превращает его в `Cell { top, block }`:
   - под водой (`height < water`) — `top = water + 1`, блок `WATER`;
   - иначе `top = height + 1` (+0.5, если сверху полублок), блок — `surface.top`
     (лёд на замёрзшей воде, иначе `ground_block` поверхности).
2. **Верх клетки** — квад на высоте `top` с текстурой `PosY` блока, `shade = 1.0`.
3. **Стенки** к более низким соседям: от верха соседа до своего; `shade` 0.6 для ±X и 0.8
   для ±Z. На краю плитки — **«юбка»**: стенка опускается до `min(сосед, top) − step`,
   потому что соседняя плитка может быть другого уровня и лежать ниже — без юбки на стыке
   уровней видны щели.
4. **Деревья** (только `level < TREE_LEVELS`): `generator.tree_boxes(origin, origin + blocks)` —
   те же клетки деревьев и породы, что вблизи (`tree_in_cell`), с основанием внутри плитки.
   Ствол — коробка от основания до верхней древесины над ним (2×2 у толстых стволов),
   крона — коробка по габаритам листвы чертежа, сжатая на `CROWN_SHRINK` (не меньше 1×1×1).
   `push_box` даёт шесть граней с затенением как у блоков (верх 1.0, низ 0.5, X 0.6, Z 0.8).

Вершина:

```rust
#[repr(C)] pub struct LodVertex { position: [f32; 3], layer: u32, shade: f32 }  // 20 байт
```

`layer` — слой texture array (`TextureId` грани блока), `shade` — затенение грани; оно же
кодирует ориентацию для прямого света в шейдере (см. ниже). Индексы `u16`: тест проверяет,
что вершин меньше `u16::MAX`. Обход граней не согласован — пайплайн без отсечения задних граней.

## GPU: `LodRenderer` ([`renderer/terrain_lod.rs`](../src/renderer/terrain_lod.rs))

- Свой пул `ChunkPool::absolute(device, size_of::<LodVertex>())`: те же общие растущие буферы
  и free-list, но без буфера смещений (координаты мировые) — см.
  [renderer.md](renderer.md#chunkpool-общие-буферы-и-multi-draw).
- `tiles: HashMap<LodTile, GpuTile>`; AABB плитки — от `WORLD_MIN_Y` на всю высоту мира.
- `upload` заменяет плитку (сначала `remove`), `remove` освобождает место в пуле, `clear` —
  при выходе из мира (`Renderer::clear_world`).
- `prepare(frustum, cascades)` — отбор по пирамиде видимости и по коробкам обновляемых в этом
  кадре каскадов с индексом `≥ FIRST_LOD_CASCADE`; пишет все аргументы одним
  `prepare_draws` и возвращает число треугольников (идёт в статистику F3).
- `draw` — пайплайн `lod-pipeline` (глубина `Greater`, запись глубины, без смешивания,
  без отсечения граней); `draw_shadow(cascade)` — `lod-shadow-pipeline` (`vs_shadow`, без
  фрагментного шейдера, `shadows::depth_state()`).
- Шейдер — `concat!(lod.wgsl, shadow.wgsl)`; раскладки — общие с миром
  (`WorldPipelines::layout` и `shadow_layout`).

Порядок в основном проходе: непрозрачные чанки → **LOD** → спрайты → модели → облака →
полупрозрачные чанки. LOD после чанков: ближний мир уже закрыл часть пикселей (меньше
перерисовки).

## Шейдер `lod.wgsl`

- Объявляет **полную** `struct Frame` (в отличие от других шейдеров, ему нужно поле `lod`):
  `frame.lod.xy` — центр загруженного мира (x, z), `frame.lod.z` — радиус чанков.
- `vs_main`: позиция опускается на `SINK`; прямой свет — по модулю проекции направления
  света на ось грани, ось угадывается по `shade` (`> 0.9` — верх, `< 0.7` — стенка X, иначе
  стенка Z): знак нормали не хранится. Рассеянный свет — `shade · daylight · SKY_AMBIENT`.
- `fs_main`:
  1. `discard`, если пиксель ближе `frame.lod.z` к центру — там рисуют чанки (резкая граница
     по кругу, совпадает с `set_lod_clip`).
  2. Цвет — `textureSampleLevel(..., AVERAGE_MIP)` — средний цвет текстуры.
  3. Оттенок травы/листвы по `tint_layers` и `tint_rect` (как в `block.wgsl`).
  4. Тени: `shadow(world_position, light_direction)` из `shadow.wgsl` — сдвиг против
     самозатенения к светилу (нормаль неизвестна).
  5. Светящиеся слои (лава) не темнеют ночью и уходят выше порога bloom.
  6. Вода (`WATER_LAYER = 10`) — отражение неба по Френелю, как вблизи.
  7. Туман по горизонтальному расстоянию (`fog_start..fog_end`).

## Связь с остальным кадром

- **Туман и дальность** (`App::apply_view_distance`): `fog_end = FAR_TERRAIN_RADIUS · 16 · 0.95`,
  туман начинается с четверти этого пути; `camera.z_far = fog_end · 1.5`. Туман прячет край
  LOD, а не край чанков. Дымка биома масштабирует диапазон (`haze_density`).
- **Тени**: дальний рельеф — в каскады 2 и 3 (288 и 1024 блока), горы затеняют долины;
  принимает тени через `shadow()`. Ближние каскады LOD не получают.
- **Reversed-Z**: обязателен для точности глубины на километрах (`Camera::projection`).
- **Оттенки травы**: карта `TINT_MAP_SIZE · TINT_TEXEL` = 1024 блока вокруг игрока; дальше
  её края сэмплер `ClampToEdge` повторяет крайние тексели.
- **Отсечение пещер** (`OcclusionCuller`) к плиткам не применяется — только frustum.

## Как сделать

- **Изменить дальность горизонта.** Поменять последний элемент `LEVEL_RADII`. Туман, `z_far`
  и `FAR_TERRAIN_RADIUS` пересчитаются сами; проверить, что последний каскад теней
  (`CASCADE_RADII[3] = 1024`) всё ещё разумен, и прогнать `tiles_cover_the_disk_once...`
  (у теста жёсткие координаты 3500 и 5000 блоков).
- **Добавить уровень.** Увеличить `LEVELS` и дописать радиус в `LEVEL_RADII`. Клетка уровня
  `l` — `4 << l`; проверить тест покрытия, `bench_lod_tile` (цель ≤ 6 мс на плитку) и
  предел вершин `u16` (растёт только при изменении `CELLS` или деревьях).
- **Сделать плитку детальнее.** `CELLS` — клеток на плитку (стоимость ∝ CELLS², выборки —
  `surface_sample` на каждую клетку с рамкой). Следить за `u16`-индексами.
- **Деревья на дальнем уровне.** `TREE_LEVELS`; дорого — `tree_boxes` выращивает чертёж
  каждого дерева.
- **Новый вид поверхности вдали.** Цвет берётся из текстуры `surface.top`, которую возвращает
  `TerrainGenerator::surface_sample` → `ground_block(..., depth 0, surface)`. Чтобы вдали
  было иначе — менять `sample()` в `world/lod.rs`, а не генератор.
- **Новое поле в шейдере LOD.** Дописать в конец `FrameUniform` (renderer/mod.rs) и в
  `struct Frame` в `lod.wgsl` и `block.wgsl`; `cargo test` проверит раскладки.

## Ограничения и подводные камни

- Правки игрока вдали не видны (плитки — из генератора). Пещеры, руды, навесы (3D-плотность)
  и декор в LOD не попадают.
- Ненужные плитки удаляются сразу при смене центра, новые приходят позже — на стыке колец
  возможен кадр-другой без плитки.
- Стенка между клетками рисуется только к более низкому соседу; ориентация стенок не
  согласована — отсечение задних граней выключено.
- Граница чанки/LOD — круг `(view_distance − 1.5) · 16` блоков (`set_lod_clip`), а плитки
  уровня 0 нужны от `view_distance − 2`: полоса перекрытия обязательна, иначе дыра.
- `SINK` прячет LOD под ближними чанками при перекрытии; если поднять плитки, на границе
  появится z-fighting.
- Климат в генераторе кэшируется по потоку (`climate_node`); на грубых уровнях выборки
  редкие и кэш почти не помогает — стоимость плитки уровня 2 ≈ уровня 0.

## Тесты и инструменты

- `tile_covers_its_area_with_tops_and_fits_u16` (world/lod.rs) — у каждой клетки есть верх,
  индексы влезают в `u16`, кроны не выходят за плитку дальше 10 блоков.
- `tiles_cover_the_disk_once_and_get_coarser_outward` (streaming/lod.rs).
- `cargo test --release bench_lod_tile -- --ignored --nocapture` — время плитки каждого
  уровня (цель ≤ 6 мс) и средние вершины.
- `LANDSCAPE=x,z LANDSCAPE_SUN=0.3 cargo test --release landscape_preview -- --ignored` →
  `target/landscape-preview.png`: чанки радиусом 16 столбцов + все уровни LOD
  (`LANDSCAPE_DISTANCE` — ближе/дальше камера).
- `cargo test world_preview -- --ignored` → `target/world-preview.png` с ближним уровнем LOD.
- В игре: F3 → строка «дальний рельеф N» (`LodStreamer::loaded_tiles`).
