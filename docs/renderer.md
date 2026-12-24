# Рендерер: устройство кадра

`Renderer` владеет всем GPU-состоянием: пайплайнами, общими буферами мешей, текстурами,
тенями, небом, пост-обработкой и интерфейсом. Приложение только загружает меши и задаёт
состояние кадра, затем вызывает `render(&camera)`.

**Файлы:** [`src/renderer/mod.rs`](../src/renderer/mod.rs) (`Renderer`, `FrameUniform`) ·
[`frame.rs`](../src/renderer/frame.rs) (`encode_frame`: порядок проходов) ·
[`pipelines.rs`](../src/renderer/pipelines.rs) (`WorldPipelines`, `ChunkDraws`) ·
[`tests.rs`](../src/renderer/tests.rs) (проверки пайплайнов, превью) ·
[`camera.rs`](../src/renderer/camera.rs) (`Camera`, `Frustum`) ·
[`chunk_pool.rs`](../src/renderer/chunk_pool.rs) (общие буферы, multi-draw) ·
[`cull_regions.rs`](../src/renderer/cull_regions.rs) (регионы отсечения пирамидой) ·
[`occlusion.rs`](../src/renderer/occlusion.rs) (отсечение пещер) ·
[`gpu_timer.rs`](../src/renderer/gpu_timer.rs) (время GPU)

**Связано:** [shaders.md](shaders.md) · [renderer-shadows.md](renderer-shadows.md) ·
[renderer-atmosphere-post.md](renderer-atmosphere-post.md) · [renderer-textures.md](renderer-textures.md) ·
[lod.md](lod.md) · [ui.md](ui.md) · [world-meshing.md](world-meshing.md)

## API для приложения

| Метод | Назначение |
|-------|-----------|
| `new(display, window, vsync)` | Адаптер HighPerformance, устройство с фичами `TIMESTAMP_QUERY` и `INDIRECT_FIRST_INSTANCE` (если есть) и **лимитами адаптера** (буферы мешей больше лимитов WebGPU по умолчанию) |
| `resize`, `set_vsync` | Поверхность, глубина, HDR-цели, интерфейс |
| `set_quality(RenderQuality)` | Всё, что меняют настройки графики: SSAO, объёмные облака, цветокоррекция, FXAA, ветер, материалы, разрешение 3D (`None` — «авто»), число каскадов теней; собирает `Settings::render_quality` |
| `upload_chunk_mesh(pos, mesh, with_decor)` / `remove_chunk_mesh(pos)` | Меш чанка в пул (заменяет прежний); пустой меш — удаление |
| `set_chunk_visibility(pos, vis)` | Связность чанка без меша — для отсечения |
| `needs_decor(pos)` | Меш есть, но построен без травы |
| `decor_chunks_outside(center, radius)` | Чанки с декором дальше `radius` столбцов — перестроить без него (`App::request_decor`) |
| `pixel_masks()` | Маски непрозрачных пикселей слоёв для задач мешинга (`PixelMasks`) |
| `upload_lod_tile`, `remove_lod_tile`, `set_lod_clip(center, edge, blend)`, `set_lod_highlight` | Дальний рельеф и переход от чанков ([lod.md](lod.md)) |
| `set_shadow_tiles(from)` | Плитки загружены и под чанками дальше `from` — дальний каскад теней берёт рельеф ими ([renderer-shadows.md](renderer-shadows.md)) |
| `set_atmosphere(Atmosphere)` | Небо, свет, время, вода, дымка, свет в руке |
| `set_fog_range(start, end)`, `set_view_distance`, `set_occlusion_enabled` | Туман, радиус обхода отсечения, вкл/выкл отсечения |
| `set_biome_tint(origin, pixels)` | Карта оттенков травы |
| `set_items`, `set_cracks`, `set_models`, `set_outline`, `set_crosshair_visible` | Предметы на земле и в руках, трещины, мобы, контур блока, прицел |
| `ui_begin()` → `UiBuilder`, `set_ui(&ui)`, `set_map_image`, `set_map_rect` | Интерфейс и карта ([ui.md](ui.md)) |
| `clear_world()` | Выход из мира: меши, отсечение, LOD, оттенки, предметы, трещины, модели (пайплайны остаются) |
| `render(&camera) -> RenderStats` | Кадр; `outcome` (`Presented`/`Retry`/`Unavailable`), чанки, треугольники, отрисовки теней, ожидание поверхности, время GPU по участкам |

## Порядок кадра (`encode_frame`)

`encode_frame` — только порядок: `prepare_frame` (данные кадра, `FrameSetup`) →
`collect_draws` (списки отрисовок, `FrameDraws`) → по методу на проход: `encode_shadows`,
`encode_depth_prepass` (с SSAO), `encode_world`, `encode_clouds`, `encode_translucent`,
`encode_hand`, `encode_post`. Метки времени GPU прохода — `marks`.

```
подготовка (CPU):
  frustum из view_proj; туман (под водой — свой синий, иначе × дымка биома)
  direct_light(sun_angle) → направление, сила, цвет; prepare_shafts
  shadows.plan(...) → какие каскады перерисовать; запись FrameUniform (+ буферы каскадов)
  sky.prepare, items.prepare (и hand_buffer), weather.prepare, particles.prepare, models.prepare, clouds.prepare
  cull_regions.classify(frustum и каждый перерисовываемый каскад) → положение регионов
  occlusion.update(чанк камеры) → frustum ∩ reachable → visible (порядок чанков — порядок
      `chunk_meshes`, проверка по региону, поштучно — только в регионах на границе)
  аргументы отрисовки (подряд в одном буфере): основной проход (видимые стороны + вырезанное
  и стенки пластин растений, декор), проход глубины (сплошное вне полосы LOD | остальное), translucent (от дальних к
  ближним), тени каскадов (стороны к светилу | вырезанное)
  lod.prepare(LodFrame); chunk_pool.prepare_draws(draws)
проходы GPU:
  shadow-pass × каскад (только обновляемые): чанки с casts_shadow (сплошное — shadow-solid без
      фрагментного шейдера, вырезанное — fs_shadow; в каскад 3 — без закрытых кольцом и
      дальних, [renderer-shadows.md](renderer-shadows.md)), LOD (каскады ≥ 2), модели (каскады < 2)
  depth-prepass (если SSAO включено): непрозрачные чанки только в глубину — сплошное вне полосы
      перехода к LOD без фрагментного шейдера (depth_plain), остальное с fs_depth; у чанков
      дальше PREPASS_DISTANCE сюда не идут сплошное и полоса, а вырезанное — только в кадрах
      без отсечения по глубине ([ssao.md](ssao.md#кадр))
  hzb (если SSAO включено и отсечение выгодно — `Hzb::wanted`): пирамида глубины и проход
      отсечения → отрисовки основного прохода из буфера после отсечения
      ([ниже](#отсечение-перекрытого-по-глубине-hzb))
  ssao + ssao-blur: затенение и контактные тени в половинном разрешении ([ssao.md](ssao.md))
  world-pass → HDR (Rgba16Float), глубина очищается 0 (с SSAO — Load, чанки Equal без записи):
      небо (без глубины; не под водой)
      группы 0/1/2 = кадр / текстуры блоков / тени
      с SSAO и отсечением по глубине: depth_in_world — глубина вырезанного дальних чанков
      opaque-пайплайн (с SSAO — opaque_prepassed): чанки + декор; с SSAO затем opaque_plain —
          дальние сплошные грани без прохода глубины, и opaque — полоса перехода дальних
      LOD
      трещины добычи (cracks.rs: умножение цвета, глубина только для чтения),
      модели, предметы на земле и в руках других игроков (items.draw_world), крошки
      плоские облака (не под водой, если объёмные выключены)
  cloud-march + cloud-composite: объёмные облака по глубине кадра ([clouds.md](clouds.md))
  scene.copy: HDR-кадр → копия для воды (water.rs)
  world-translucent-pass (цвет Load, глубина только для чтения):
      translucent-пайплайн (fs_translucent, группа 3 = копия кадра + глубина): вода, лёд
      осадки и молнии (weather.rs, после воды, без записи глубины)
      пиксельные частицы: дым, искры, капли, пыль (particles.draw_soft)
      контур блока
  hand-pass (цвет и глубина Load/Store, группа 0 = hand_bind_group): рука от первого лица
      (items.draw_hand) со своей матрицей `hand_projection` — свой угол обзора 70°, глубина
      сжата в [HAND_DEPTH_MIN = 0.7, 1]: ближе любой геометрии мира дальше 0.14 блока, рука
      не уходит в стены; глубина пишется — лучи солнца её видят; bloom — по кадру с рукой
  post.encode_effects: bloom, солнечные лучи
  post-pass → поверхность (sRGB): тональная кривая + bloom + лучи, прицел, карта, интерфейс
```

`render` получает текстуру поверхности (время ожидания — `surface_wait`), разрешает метки
GPU прошлого кадра, отправляет команды и показывает кадр.

## `FrameUniform` ↔ `struct Frame`

Данные кадра (группа 0, binding 0) — одна структура для всех шейдеров мира:

| Поле | Смысл |
|------|-------|
| `view_proj`, `camera_position` | Камера |
| `fog_color`, `fog_start`, `fog_end` | Граница видимости по горизонтальному расстоянию; цвет — только под водой |
| `daylight`, `time` | Множитель неба (1 днём, ~0.2 ночью); секунды по модулю `ANIMATION_PERIOD` = 3600 |
| `lod` | Центр (x, z), край чанков, ширина полосы перехода — `far_terrain_here` в `block.wgsl` и `lod.wgsl` |
| `shadow_view_proj` | Матрица прохода теней (в буфере каскада — своя) |
| `light_direction`, `light_color` | На светило + сила; цвет + радиус последнего каскада |
| `tint_rect` | Карта оттенков (тонируемые слои — `layer_flags` в группе 1) |
| `shadow_cascades`, `shadow_radii` | Матрицы и полуширины каскадов |
| `held_light` | x — уровень света в руке, y — его ослабление за блок (`held_falloff`) |
| `lod_view` | x = 1 — подсветка уровней LOD (только `lod.wgsl`) |
| `weather` | x — намокание открытых поверхностей, y — облачность, z — дождь у игрока ([weather.md](weather.md)) |
| `inverse_view_proj` | Мировая точка по пикселю и глубине (вода, [water.md](water.md)) |
| `screen` | Размер кадра; z = 1 — затенение SSAO посчитано ([ssao.md](ssao.md)) |
| `clouds` | Ветер, облачность, z = 1 — объёмные облака и их тени ([clouds.md](clouds.md)) |
| `debug_view` | x — отладочный режим `DebugView` (F5): `debug_color` в `block.wgsl` |
| `underwater` | x = 1 — камера под водой, y — высота поверхности воды над ней (`Atmosphere::water_surface`, каустика) |
| `wind` | x — сила ветра в растительности (`RenderQuality::wind`, «Эффекты: минимум» — 0) |
| `materials` | x = 1 — рельеф карт материалов (`RenderQuality::materials`, [renderer-textures.md](renderer-textures.md#карты-материалов-material_mapsrs)) |
| `ambient_sky`, `ambient_ground`, `ambient_bounce` | Оттенки рассеянного света сверху/снизу и тёплый отскок на боках (`ambient_tints`, [renderer-atmosphere-post.md](renderer-atmosphere-post.md#яркость-пикселя-блока-blockwgslfs_main)) |

**Правило:** поля только дописываются в конец; `struct Frame` — одна на все шейдеры, в
`frame.wgsl` ([shaders.md](shaders.md)). `min_binding_size` = размер `FrameUniform`.
Последние поля — `sky` (`SkyLook`) и `haze`
([renderer-atmosphere-post.md](renderer-atmosphere-post.md#туман-и-дымка)).

Группы привязок пайплайнов мира: 0 — кадр + карта оттенков + затенение SSAO + шум облаков (`frame_layout`), 1 — texture
array блоков, 2 — карты теней + сэмплер сравнения. Проходы теней — группы 0 и 1
(`shadow_layout`). Предметы и трещины используют `layout` мира.

## Пайплайны мира (`WorldPipelines`)

- Шейдер — `concat!` из `atmosphere.wgsl`, `frame.wgsl`, `block.wgsl`, `shadow.wgsl`, `surface.wgsl` и других ([shaders.md](shaders.md)); `fs_main` отбрасывает пиксели, которые
  рисует дальний рельеф (`far_terrain_here`, [lod.md](lod.md#переход-чанки--lod-surfacewgslfar_terrain_here)).
- Вершины: `BlockVertex` (3 × `Uint32`, locations 0–2) + per-instance смещение чанка
  (`Float32x3`, location 3).
- `wireframe` (если есть `POLYGON_MODE_LINE`, запрашивается при создании устройства):
  `PolygonMode::Line`, `fs_wire`, без записи глубины, `GreaterEqual` — рисуется в
  world-pass после LOD при включённом каркасе (F6). Границы чанков (F7) — `ChunkBorders`
  в `outline.rs` (тот же пайплайн линий, что у контура блока, цвет `fs_chunk`); рамка
  выделения дев-режима — `SelectionBox` там же (`fs_selection`, `set_selection`).
- Пайплайны чанков — пары `PipelinePair` (вершинные меши / упакованные квады с раскладкой
  `quad_pipeline_layout` = группы 0–2 + квады): `depth_prepass`, `depth_plain`,
  `depth_in_world`, `opaque`, `opaque_prepassed`, `opaque_plain`, `wireframe`; тени —
  `ShadowMap::solid_pipelines`.
- `opaque` (без прохода глубины; с ним — полоса перехода дальних чанков): back-face culling,
  запись глубины, `GreaterEqual`, `fs_main`.
- `depth_in_world` (`BlockPass::DepthInWorld`): `fs_depth` внутри world-pass — цель цвета
  объявлена с пустой маской записи; запись глубины, `Greater`.
- `depth_prepass` (`fs_depth`) и `depth_plain` (без фрагментного шейдера — только для
  сплошных граней чанков вне полосы перехода к LOD, где `surface_color` ничего не отбрасывает):
  запись глубины, `Greater`.
- `opaque_prepassed` (после прохода глубины): `Equal`, **без записи глубины**,
  `fs_main_prepassed` — та же `opaque_color`, но цвет текстуры без `discard`: пиксели,
  отброшенные в проходе глубины, не совпадут с готовой глубиной, а перекрытое тайловый GPU
  отбрасывает до шейдера. Равенство держится на `@invariant` позиции в `vs_main` (общем для
  всех трёх пайплайнов).
- `opaque_plain` (с SSAO, сплошные грани вне полосы у чанков дальше `PREPASS_DISTANCE`):
  `fs_main_prepassed`, запись глубины, `GreaterEqual`.
- `translucent`: альфа-смешивание, без отсечения граней (поверхность воды видна снизу), без
  записи глубины.
- Цвет — `HDR_FORMAT` (`Rgba16Float`).

## Камера и глубина (`camera.rs`)

- `Camera { position, yaw, pitch, fov_y, z_near = 0.1, z_far }`; `yaw = 0` смотрит вдоль −Z;
  `MAX_PITCH` чуть меньше 90°; `forward()`, `looking_at`.
- **Reversed-Z:** `directx::perspective(fov, aspect, z_far, z_near)` (плоскости переставлены) —
  ближняя 1, дальняя 0. Буфер `Depth32Float` очищается **0**, все пайплайны сравнивают
  `Greater`/`GreaterEqual`. Точность почти равномерная до 4 км.
- `sky_view_projection` — только поворот (небо не приближается).
- `Frustum::from_view_projection` (Gribb–Hartmann для глубины `[0, w]`),
  `intersects_aabb` — консервативно. `without_near_plane` — для каскадов теней: затеняющее
  перед коробкой света тоже рисуется (его глубина прижата, `shadows::primitive`).
- `classify_aabb` → `Cull` (`Outside` / `Partial` / `Inside`) по тем же плоскостям и
  сравнениям: `Outside` и `Inside` верны для любой вложенной коробки, `Cull::admits` берёт
  поштучную проверку только у `Partial`.

## Регионы отсечения (`cull_regions.rs`)

Каждый кадр чанки проверяются пирамидой камеры и каждым перерисовываемым каскадом теней —
до пяти проверок 23 тыс. чанков при дальности 32. `CullRegions` группирует меши чанков в
квадраты `CULL_REGION` = 8 × 8 столбцов с общей коробкой по высоте (секции с мешами;
коробка только растёт, пока регион не опустеет; опустевшие номера переиспользуются).
`GpuChunkMesh::region` — номер региона, `classify` пишет положение всех регионов
относительно пирамиды в `Renderer::region_cull` ([0] — камера, [1 + k] — каскад k), и
`is_visible_in` проверяет чанк сам, только если его регион пересекает границу. Ответ тот же,
что у поштучной проверки, обход идёт по `chunk_meshes` в прежнем порядке — списки отрисовок
не меняются (`regions_match_per_chunk_test`).

## `ChunkPool`: общие буферы и multi-draw

- Вершины и индексы **всех** чанков — в двух больших `GrowableBuffer` (рост удвоением с
  копированием на GPU; начальная ёмкость ≈ мир с дальностью 12), места — `RangeAllocator`
  (first-fit, слияние соседних свободных участков).
- Смещение чанка — слот в буфере `chunk-origins` (`allocate_slot`/`release_slot`), он же
  `first_instance` отрисовки.
- `prepare_draws(Vec<DrawIndexedIndirectArgs>)` пишет аргументы кадра одним куском; проходы
  рисуют диапазоны (`draw(pass, range)`) одним `multi_draw_indexed_indirect`. Без фичи
  `INDIRECT_FIRST_INSTANCE` — по одному `draw_indexed`.
- `memory()` → `PoolMemory`: занято/ёмкость байт, свободные участки, фрагментация (доля
  свободного вне самого большого участка) — в F3 и `bench_render`. Дальность 32 после
  загрузки: 410/576 МБ.
- `ChunkPool::absolute` — вариант без буфера смещений для мировых координат (LOD).
- **Упакованные квады** (`QuadStore`, только у пула чанков): storage-буфер `PackedQuad`
  (`upload_quads`/`release_quads`, свой `RangeAllocator`, рост удвоением — группа привязок
  пересоздаётся), привязка — группа `QUAD_GROUP` = 3, binding 2 (`quad_layout`; binding 0–1
  группы 3 — копия кадра воды). Рисуются **индексированно** с общим статическим буфером
  индексов `4q + [0, 1, 2, 0, 2, 3]` на `MAX_QUADS_PER_DRAW` = 16 384 квада и
  `base_vertex = 4 · первый квад`: шейдер берёт квад `vertex_index / 4`, угол — `% 4` (со
  сдвигом на один для другой диагонали), кэш вершин GPU работает как с обычными квадами, а
  аргументы — те же `DrawIndexedIndirectArgs` в общем буфере (`draw_quads`). Дальность 32:
  меши 410/576 МБ → 236/336 МБ.

Стоимость CPU отрисовки — в числе команд прохода (wgpu проигрывает их в `encoder.finish()`),
поэтому всё сведено к нескольким multi-draw.

Проверка аргументов непрямых отрисовок wgpu (`VALIDATION_INDIRECT_CALL`, по умолчанию включена
и в release) в игре и `bench_render` выключена (`instance_flags`): она добавляла вычислительный
проход перед проходами отрисовки и работу CPU на каждую отрисовку, а аргументы пишет только
сам рендерер (`ChunkPool`, плитки LOD, отсечение по глубине лишь обнуляет `instance_count`) и
они всегда в границах буферов. Тесты (`headless_device`) проверяют их по-прежнему, в игре
проверку возвращает `WGPU_VALIDATION_INDIRECT_CALL=1`.

## `GpuChunkMesh`

`pos`, `region` (регион отсечения), `slot`, `origin`, диапазоны `opaque`/`translucent`/`decor`, `opaque_parts` (концы
порций непрозрачного меша, [world-meshing.md](world-meshing.md#порции-непрозрачного-меша)),
`decor_built`, `casts_shadow` — есть ли небесный свет на непрозрачных гранях. Чанки без него
(глубоко под землёй) в проходы теней не идут: без этого дальний каскад рисовал все пещеры мира.

## Отрисовки чанков по порциям

- `sides_seen_from(eye)` — маска порций, видимых из точки: сторона +X — если `eye.x` больше
  левой стенки чанка (хоть одна грань +X повёрнута к камере), и так по всем осям; вырезанное и
  стенки пластин растений (`DETAIL_PART`) — всегда. Камера в пределах чанка по оси — видны обе стороны этой оси.
- `sides_toward_light(toward_light)` — стороны с `normal · toward_light > 0`. Ближайшая к
  светилу поверхность замкнутого тела — всегда такая сторона, поэтому карта глубины та же,
  что со всеми гранями, а вершин вдвое меньше. Исключение — край мешей мира (в игре — за
  полосой LOD, там тень дают плитки; в превью с маленьким радиусом видно у края).
- `inside_lod_clip(lod_clip)` — чанк целиком ближе начала полосы перехода к дальнему рельефу:
  его сплошные грани идут в проход глубины без фрагментного шейдера.
- `MeshRange::push_parts(draws, slot, ends, mask)` и `QuadRange::push_parts` — отрисовки
  отмеченных порций: подряд идущие сливаются, невыбранные между ними — тоже, если в них не
  больше `MERGE_GAP` = 192 индексов (32 квада): лишняя отрисовка дороже.
- `ChunkDraws::collect(draws, [(чанк, маска)], декор)` — список прохода: вершинные порции
  (и декор), затем квады — два диапазона; `draw(pool, pass, PipelinePair)` рисует их своими
  пайплайнами (`vertices` — `vs_main`, `quads` — `vs_quad`).

### Отвергнутое в отрисовках чанков

- **Склейка соседних чанков в одну отрисовку** (2×2×2, столбец секций): на GPU упор в
  вершины, а не в команды — 10 тыс. отрисовок дальнего каскада без геометрии стоят 0.2–0.3 мс
  из ~2.8; на CPU `encoder.finish()` ≤ ~1 мс при запасе в 4–8 мс до GPU. Позиции в
  `BlockVertex` и `PackedQuad` упакованы внутри чанка — склейка потребовала бы другого формата
  вершин (2026-10-22).
- **Все стороны чанка одной отрисовкой** в проходе глубины: +0.15 мс — вершины дороже отрисовок.

## Отсечение невидимого под землёй

`OcclusionCuller` ([`occlusion.rs`](../src/renderer/occlusion.rs)):

- Кольцевая сетка `GRID_SIDE` = 128 × 128 столбцов × 24 секции, `visibility: u16` на ячейку
  (связность сторон чанка, неизвестное — `ALL`).
- `update(camera_chunk, enabled)` — обход в ширину от чанка камеры: переход в соседа, только
  если сторона входа соединена со стороной выхода, и никогда назад по уже пройденной оси
  (луч зрения монотонен). Небо (открытые чанки над самым высоким закрытым в столбце)
  помечается целиком. Пересчёт — при смене чанка камеры или изменении связности (не чаще
  50 мс).
- `is_reachable(pos)`; выключено (всё видно), если камера внутри непрозрачного блока (noclip)
  или вне мира по высоте.
- Тени не отсекаются; к LOD не применяется (для него — [HZB](#отсечение-перекрытого-по-глубине-hzb)).

## Отсечение перекрытого по глубине (HZB)

[`hzb.rs`](../src/renderer/hzb.rs) + [`hzb.wgsl`](../shaders/hzb.wgsl), только при SSAO (нужна
глубина до основного прохода), сразу после прохода глубины — до SSAO:

- Пирамида `hzb` (`R32Float`, уровень 0 — половина кадра с округлением вверх, последний —
  1×1): в текселе самая дальняя глубина квадрата 2×2 уровня ниже (`fs_first` по глубине,
  `fs_down` по уровню). Нечётный край повторяется — каждый пиксель попадает в тексель.
- Проход отсечения (`fs_cull`): цель `CULL_WIDTH` × `CULL_ROWS`, пиксель — отрисовка,
  ничего не рисует. Коробка: у чанков — слот (`first_instance`) → смещение в
  `chunk-origins` + `CHUNK_MARGIN` (колыхание, растения на полублоке), у LOD — `first_instance`
  = номер плитки кадра → min/max вершин плитки (`LodRenderer::cull_target`). Углы → экран;
  угол у камеры — видно. Уровень, где тексель не меньше прямоугольника, 2×2 текселя; закрыто,
  если их самая дальняя глубина ближе ближайшего угла (с запасом `DEPTH_MARGIN`).
- Итог — копия аргументов в отдельный буфер пула (`culled`), у закрытых
  `instance_count` = 0; диапазоны основного прохода чанков (`far_plain` → полупрозрачное) и
  плиток LOD рисуются из него (`ChunkPool::use_culled`). Не больше `MAX_DRAWS` на пул.
- Точность: основной проход только добавляет глубину поверх прохода глубины, поэтому
  закрытое по ней не нарисовалось бы и так (тест `occlusion_culling_keeps_the_image`: кадры
  с отсечением и без совпадают до пикселя).
- Обратная связь (`Feedback`): шейдер считает треугольники LOD — всего и закрытых
  (`lod_triangles`), CPU читает их через 2–3 кадра (`after_submit`, `collect`). Отсечение
  включено, пока закрыто ≥ `WORTH_CULLING` = 50 %; выключенное пробует раз в
  `PROBE_INTERVAL` = 30 кадров. Цена отсечения 0.3–1 мс в 5K: пирамида и, главное, основной
  проход ждёт буфер, записанный на GPU в этом кадре. Окупается, только когда закрыт дальний
  рельеф (закрытые чанки и так дёшевы — сравнение `Equal` отбрасывает их рано): пещера
  8.05 → 7.45 мс, вода у берега 13.9 → 13.5 мс; у поверхности и сверху само выключается.

Отвергнутое:

- Двухфазное отсечение (видимое в прошлом кадре → пирамида → остальное в проход глубины):
  экономит только вершины закрытого в проходе глубины — не больше 0.45 мс в 5K, а вторая
  пирамида стоит 0.3–1 мс (2026-10-22).
- Отсечение вычислительным шейдером и запись прямо в общий буфер аргументов — то же время,
  что и фрагментный проход (дело не в переключении на вычисления).
- Отсечение после SSAO: основной проход терял параллельность с SSAO — +1.4 мс.
- Всегда включённое отсечение: у поверхности и сверху +0.6…1.0 мс (выигрыша от чанков нет).

## Время GPU (`gpu_timer.rs`)

Timestamp queries по всему кадру: метки `Mark` — начало первого прохода (`Start`) и концы
проходов: последний каскад теней, проход глубины, размытие SSAO, мир, наложение облаков,
полупрозрачное, лучи, пост (`End`). Участок (`SECTION_NAMES`: тени, глубина, SSAO, мир, облака,
копия+вода, bloom+лучи, пост+UI) — от предыдущей записанной метки; участка нет в кадре — ноль.
Метки только по концам: начало прохода на тайловом GPU отмечается раньше конца предыдущего
(проходы перекрываются), разбивка приблизительная, сумма точная. Отметки внутри прохода и
между проходами (копии) Apple не поддерживает. `RenderStats::gpu_time` — `GpuFrameTime { total,
sections }`.

4 слота, у каждого свой query set; разрешение — только в **следующем** кадре: на тайловых GPU
Apple отметка конца прохода записывается позже resolve того же кадра. Кадр никогда не ждёт GPU;
результат запаздывает на 1–2 кадра. `Renderer::submit_frame` — запись, отправка и замер кадра
(общий для окна и `bench_render`).

## Как сделать

- **Новый проход/эффект** — метод `encode_*` в `frame.rs` и его вызов в `encode_frame` на
  нужном месте; данные для него — в `FrameSetup` / `FrameDraws`; если нужен кадр —
  `frame_bind_group`; если новое поле — дописать `FrameUniform` (заполняется в
  `prepare_frame`) и префиксы шейдеров.
- **Новая настройка графики** — поле `RenderQuality` (и `Default`), строка в
  `Settings::render_quality`; рендер читает `self.quality`.
- **Новый объект мира** — свой `*Renderer` с `prepare`/`draw` по образцу `ItemRenderer`/
  `ModelRenderer`/`LodRenderer`, вызов в world-pass в правильном месте (непрозрачное до
  облаков, полупрозрачное — после).
- **Предмет в руке** — модель по `ItemId` выбирает `hand::item_shape` (`ItemShape::Block` —
  куб/полублок/брус текстурами блока, `ItemShape::Stairs` — ступеньки двумя параллелепипедами, `Flat` — объёмная иконка: пластина толщиной в тексель
  из непрозрачных пикселей `BlockTextures::opaque_masks` (`pixel_plate`, [world-meshing.md](world-meshing.md#пластина-из-пикселей-pixel_platers)), кэш по
  слою в `ItemRenderer`). Поза и анимации своей руки — `hand::Hand` (замах `SWING_TIME`,
  покачивание шага (та же фаза шага качает камеру — `Hand::view_bob`) и дыхание на месте, опускание при смене слота с плавным разгоном;
  отставание при повороте камеры — пружины `Hand::follow_view`, просадка при приземлении —
  `Hand::land`), другого игрока — `mob_models::player_item`.
  Иконка держится за точку хвата (`hand::icon_grip`): инструменты и палка — за нижний левый
  конец рукояти (у иконок рукоять идёт из нижнего левого угла к навершию), остальное — под
  серединой, мельче. Своя рука: хват в `HAND_POINT` у правого нижнего края, иконка повёрнута
  наискось к взгляду (навершие вперёд-вверх к центру), замах вращает вокруг хвата. Позу
  подбирать по `hand_preview` ([testing-and-tools.md](testing-and-tools.md)).
- После любых правок шейдеров/раскладок — `cargo test` (`shaders_and_pipelines_pass_validation`).

## Тесты и превью

`chunk_pool_grows_and_draws` (рост пула и multi-draw на GPU, проход отсечения),
`occlusion_culling_keeps_the_image` (кадры с отсечением по глубине и без совпадают; в пещере
LOD отсекается), сверка констант WGSL
(`water_layer_in_shader_matches_texture_table`, `decor_constants_in_shader_match_mesher`,
`shadow_constants_in_shader_match_cascades`), `shaders_and_pipelines_pass_validation`,
frustum (`without_near_plane_keeps_boxes_before_it`), регионы отсечения
(`regions_match_per_chunk_test`, `emptied_regions_are_reused`), аллокатор, слияние порций
(`parts_merge_across_small_gaps_only`), выбор сторон (`chunk_sides_face_the_viewer_and_the_light`),
`bench_occlusion` (≤ 0.5 мс). `Renderer::headless` (тесты) рисует в
текстуру — превью `world_preview`, `landscape_preview`, `trees_preview`, `structures_preview`, `hud_preview`, `animation_preview`,
`textures_preview` ([testing-and-tools.md](testing-and-tools.md)).

## GI в конвейере кадра

При `RenderQuality::gi` > 0 клиент передаёт мир через `update_gi_world`.
Если локальная сетка подготовлена, проход глубины выполняется независимо от SSAO,
затем идут вычислительные обновление кэша света и чтение кэша для пикселей, после них —
основной проход мира. Результат — binding 6 группы кадра; собственная рука его
не читает. `FrameUniform::gi` дописан после `materials` (y — дальность чтения, `REACH`),
за ним `FrameUniform::reflections` — режим отражений воды и угол сетки блоков, затем
`FrameUniform::volume` — сила, плотность, шаги и дальность объёмного света, за ним
`FrameUniform::local_light` — посчитаны ли тени от факелов (`local_light.rs`, binding 7
группы кадра; проходу тоже нужен проход глубины). Таймер отмечает начало обновления как
`GiStart`, конец чтения — `GiEnd`, участок «GI» включает оба вычислительных прохода и проход
теней от факелов. SSAO и GI после прохода глубины GPU выполняет одновременно:
их общий отрезок делится по собственным длительностям (`CONCURRENT` в `gpu_timer.rs`,
метки `SsaoStart`/`GiStart`); пока они идут вместе, каждый растягивается, поэтому
цену GI сравнивать по полному времени кадра.
Алгоритм, настройки, ограничения и проверки —
[непрямое освещение](renderer-atmosphere-post.md#локальное-непрямое-освещение-gi).
