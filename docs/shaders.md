# Шейдеры (WGSL)

Все шейдеры — в [`shaders/`](../shaders), подключаются через `include_str!` (иногда
`concat!` двух файлов). Валидация на настоящем GPU — тест
`renderer::tests::shaders_and_pipelines_pass_validation`: **после любой правки шейдеров или
раскладок запускать `cargo test`**.

**Связано:** [renderer.md](renderer.md) · [renderer-shadows.md](renderer-shadows.md) ·
[renderer-atmosphere-post.md](renderer-atmosphere-post.md) · [lod.md](lod.md) · [world-meshing.md](world-meshing.md) · [ui.md](ui.md)

## Список

| Шейдер | Rust | Точки входа | Привязки |
|--------|------|-------------|----------|
| `atmosphere.wgsl` | дописывается ко всем шейдерам мира, `sky.wgsl`, `cloud_volume.wgsl` | `SkyLook`, `sky_radiance` (цвет неба по направлению) | — |
| `frame.wgsl` | дописывается после `atmosphere.wgsl` ко всем шейдерам мира | `struct Frame`, `haze_amount`, `apply_haze` | 0: `Frame` (binding 0) |
| `block.wgsl` + `shadow.wgsl` + `surface.wgsl` + `water.wgsl` + `volume.wgsl` + `voxel_trace.wgsl` | `renderer/pipelines.rs` (`WorldPipelines`), `shadows.rs` | `vs_main`, `vs_quad` (упакованные квады), `fs_depth` (проход глубины), `fs_main` (opaque), `fs_main_prepassed` (после прохода глубины), `fs_translucent` (вода с кадром под ней), `vs_shadow`/`vs_shadow_quad`/`fs_shadow`, `vs_volume`/`fs_volume` (объёмный свет, раскладка translucent, [renderer-atmosphere-post.md](renderer-atmosphere-post.md#объёмный-свет)) | 0: `Frame` + `tint_map` + сэмплер + результат GI (binding 6) + тени от факелов (binding 7); 1: texture array + сэмплер + `layer_flags` + карты материалов (binding 3, только `block.wgsl`); 2: карты теней + сэмплер сравнения; 3: binding 0–1 (только translucent) — копия кадра + глубина ([water.md](water.md)), 3–5 (только translucent) — сетка блоков, формы блоков и кэш света GI (`Gi::world_buffers`), binding 2 (только квады) — `quads`, storage `PackedQuad` ([world-meshing.md](world-meshing.md#упакованный-квад-packedquad-12-байт)) |
| `lod.wgsl` + `shadow.wgsl` + `surface.wgsl` | `renderer/terrain_lod.rs` | `vs_main`/`fs_main`, `vs_shadow` | как у `block.wgsl` |
| `shadow.wgsl` | дописывается к двум выше | `shadow()`, `cascade_point`, `cascade_light` | группа 2 |
| `surface.wgsl` | дописывается к `block.wgsl` и `lod.wgsl` | `sample_crisp`, `crisp_uv`, `far_terrain_here` (переход чанки → LOD), `water_normal`, `water_surface`, `layer_smoothness`, `value_noise`, `soak` (намокание), `gloss` (блеск), `foliage_glow` (просвет листвы) | `frame`, `block_textures` шейдера-хозяина |
| `sky.wgsl` | `renderer/sky.rs` | `vs_gradient`/`fs_gradient` (полноэкранный), `vs_main`/`fs_main` (солнце, луна, звёзды) | 0: `Sky` |
| `clouds.wgsl` | `renderer/clouds.rs` | `vs_main`/`fs_main` | 0: `Frame`; 1: `drift` — x: дробный сдвиг, y: облачность |
| `cloud_volume.wgsl` | `renderer/cloud_volume.rs` | `vs_main`, `fs_march` | 0: `Clouds` + глубина + 3D-шум + сэмплер |
| `cloud_composite.wgsl` | `renderer/cloud_volume.rs` | `vs_composite`/`fs_composite` | 0: картинка облаков + сэмплер |
| `local_light.wgsl` + `voxel_trace.wgsl` | `renderer/local_light.rs` | `local_light` (тени от факелов и фонарей, compute) | 0: параметры камеры, руки и счётчики, сетка блоков, формы и материалы, глубина, текстуры блоков, результат, источники, коробки моделей |
| `gi.wgsl` + `voxel_trace.wgsl` | `renderer/gi.rs` | `update` (кэш света по клеткам), `apply` (свет для пикселей) (compute) | 0: параметры камеры/света и кадра, сетка блоков, формы и материалы, глубина, текстуры блоков, результат, кэш света (storage, чтение и запись) |
| `ssao.wgsl` | `renderer/ssao.rs` | `vs_main`, `fs_ao`, `fs_blur` | 0: `Ssao` + глубина + сырое затенение |
| `hzb.wgsl` | `renderer/hzb.rs` | `vs_main`, `fs_first`/`fs_down` (уровни пирамиды), `fs_cull` (отсечение, пиксель — отрисовка) | 0: глубина или уровень; `Cull` + аргументы отрисовок + коробки + пирамида + итог + счётчики LOD |
| `particles.wgsl` | `renderer/particles.rs` | `vs_main`, `fs_solid` (крошки), `fs_pixel` (пиксельные пятна) | 0: `Frame` + карта оттенков; 1: texture array + `layer_flags` |
| `weather.wgsl` | `renderer/weather.rs` | `vs_main`/`fs_main` (полосы-instance к камере) | 0: `Frame` |
| `models.wgsl` | `renderer/models.rs` | `vs_main`/`fs_main`, `vs_shadow` | 0: `Frame` |
| `outline.wgsl` | `renderer/outline.rs` | `vs_main`/`fs_main` | 0: `Frame` |
| `cracks.wgsl` | `renderer/cracks.rs` | `vs_main`/`fs_main` | 0: `Frame`; 1: texture array |
| `items.wgsl` | `renderer/items.rs` | `vs_main`/`fs_main` | 0: `Frame` + карта оттенков; 1: texture array + `layer_flags` |
| `bloom.wgsl` | `renderer/post.rs` (`Bloom`) | `vs_main`, `fs_prefilter`/`fs_downsample`/`fs_upsample` | 0: источник + сэмплер |
| `shafts.wgsl` | `renderer/shafts.rs` | `vs_main`/`fs_main` | 0: глубина кадра + `Shafts` |
| `post.wgsl` | `renderer/post.rs` | `vs_main`/`fs_main` (полноэкранный треугольник) | 0: HDR, настройки, bloom, сэмплер, лучи |
| `ui.wgsl` | `renderer/ui.rs` | `vs_main`/`fs_main` | 0: `Screen`, атлас шрифта, texture array, сэмплер |
| `map.wgsl` | `renderer/map_view.rs` | `vs_main`/`fs_main` | 0: прямоугольник NDC, текстура карты, сэмплер |
| `crosshair.wgsl` | `renderer/crosshair.rs` | `vs_main`/`fs_main` | — |

## Контракт `struct Frame` ↔ `FrameUniform`

`FrameUniform` ([`renderer/mod.rs`](../src/renderer/mod.rs)) растёт **только дописыванием
полей в конец**. `struct Frame` и привязка `frame` — одни на все шейдеры мира, в
[`frame.wgsl`](../shaders/frame.wgsl); он подключается через `concat!` сразу после
`atmosphere.wgsl` (оттуда `SkyLook`). Свою копию структуры в шейдере не заводить.

Добавляя поле: дописать в конец `FrameUniform` (с выравниванием WGSL — `vec4`/`mat4`
удобнее всего), в конец `struct Frame` и
заполнить в `prepare_frame` (`frame.rs`). `min_binding_size` раскладки равен размеру `FrameUniform`.

Свои uniform-структуры, которые должны совпадать с Rust: `SkyLook` (atmosphere.rs), `Sky` ↔ `SkyUniform` (sky.rs),
`Shafts` (shafts.rs), `Settings` (post.rs), `Screen` (ui.rs).

## Вершины

- `block.wgsl`: `position`, `uv`, `lighting` (`u32`, раскладка `BlockVertex` —
  [world-meshing.md](world-meshing.md#вершина-blockvertex-12-байт)) + `chunk_origin`
  (per-instance, location 3). `decode()` общий для основного прохода и теней; `joins`
  (биты 20–23 `uv`) идут во фрагментный шейдер варьингом location 5. Упакованные
  квады (`vs_quad`, `vs_shadow_quad`): из вершинных буферов только `chunk_origin`, остальное —
  `quad_vertex` из storage `quads` (раскладка `PackedQuad`) собирает ту же упаковку
  `BlockVertex` и передаёт в общий `block_vertex`/`shadow_vertex`.
- `lod.wgsl`: `position: vec3<f32>`, `data: u32` (слой, сторона, уровень — `LodVertex`);
  UV считаются по мировым координатам (`face_uv`).
- `models.wgsl`: инстанс коробки (`ModelInstance`) — столбцы матрицы (location 0–3) и уже
  освещённый цвет (4); вершину куба по `vertex_index` строит `cube_corner`, затенение граней —
  в шейдере.
- `cracks.wgsl`: позиция, UV, слой трещины (`TextureId::crack`).
- `items.wgsl`: позиция, UV, слой (`NO_TEXTURE` = `u32::MAX` — только цвет), освещённый цвет.

## Константы, продублированные в WGSL

| Константа WGSL | Источник истины | Сверяет тест |
|----------------|-----------------|--------------|
| `WATER_LAYER = 10u` (block, lod) | `TextureId::Water.layer()` | `water_layer_in_shader_matches_texture_table` |
| `DECOR_FACE = 7u`, `DECOR_DISTANCE = 64.0` (block) | `meshing::DECOR_FACE`, `DECOR_DISTANCE` | `decor_constants_in_shader_match_mesher` |
| `CASCADE_COUNT = 4`, `SHADOW_SIZE = 2048.0`, `array<mat4x4<f32>, 4>` | `shadows::CASCADE_COUNT`, `SHADOW_SIZE` | `shadow_constants_in_shader_match_cascades` |
| `SUB = 16.0` (block) | `meshing::SUB` | — |
| `TEXTURE_SIZE = 16.0` (surface, items, cracks) | `BLOCK_TEXTURE_SIZE` | — |
| `MAX_CLOUD_RADIUS = 512.0` (clouds) | `renderer::MAX_CLOUD_RADIUS` | — |
| `FONT_LAYER = 0xffffffffu` (ui) | `ui::FONT_LAYER` | — |
| `FACE_SHADE`, `FACE_NORMAL` порядок | `Face` + `CROSS_FACE`(6), `DECOR_FACE`(7) | — |

Без теста — менять синхронно вручную.

## Общие приёмы

- **Reversed-Z:** основной проход сравнивает `Greater`, глубина очищается 0; карты теней —
  обычная глубина (`LessEqual`, очистка 1).
- `sample_crisp` (surface.wgsl — для блоков и LOD; своя копия в items) — пиксельная чёткость при линейном анизотропном сэмплере.
- Туман и дымка — только `apply_haze(rgb, position, openness)` из `frame.wgsl`; цвет неба —
  только `sky_radiance` ([renderer-atmosphere-post.md](renderer-atmosphere-post.md#туман-и-дымка)).
- Альфа-вырез `< 0.5 → discard` (листва, растения) и в проходе теней.
- Флаги слоёв — не в `Frame`, а в `layer_flags` (группа 1, binding 2, `array<vec4<u32>, 64>`, слово на слой; [renderer-textures.md](renderer-textures.md)).
