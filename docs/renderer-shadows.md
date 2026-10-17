# Тени: каскады

Прямой свет солнца (ночью — луны) затеняется четырьмя каскадами карт глубины вокруг игрока.
Ближние каскады рисуются каждый кадр, дальние — через кадр; дальний рельеф отбрасывает
тени в дальние каскады, мобы — в ближние.

**Файлы:** [`src/renderer/shadows.rs`](../src/renderer/shadows.rs) (`ShadowMap`, `light_view_projection`) ·
[`shaders/shadow.wgsl`](../shaders/shadow.wgsl) (выборка, дописывается к `block.wgsl` и `lod.wgsl`) ·
`vs_shadow`/`fs_shadow` в [`shaders/block.wgsl`](../shaders/block.wgsl) и [`lod.wgsl`](../shaders/lod.wgsl) ·
проходы — `Renderer::encode_frame` в [`src/renderer/frame.rs`](../src/renderer/frame.rs)

**Связано:** [renderer.md](renderer.md) · [lod.md](lod.md) · [renderer-atmosphere-post.md](renderer-atmosphere-post.md) · [shaders.md](shaders.md)

## Параметры

| Константа | Значение | Смысл |
|-----------|----------|-------|
| `CASCADE_COUNT` | 4 | Каскадов (дублируется в `shadow.wgsl`, сверяет тест) |
| `CASCADE_RADII` | `[32, 96, 288, 1024]` блоков | Полуширина области каскада; тексель ≈ 0.03 … 1 блок |
| `SHADOW_SIZE` | 2048 | Сторона слоя карты (`Depth32Float`, массив из 4 слоёв) |
| `MODEL_CASCADES` | 2 | Модели мобов — только в каскады 0–1 |
| `FIRST_LOD_CASCADE` | 2 | Дальний рельеф — только в каскады 2–3 |
| `DEPTH_MARGIN` | 384 | Запас глубины вдоль луча — высота мира |
| `FORWARD_SHIFT` | 0.4 | Центр каскада сдвинут вперёд по взгляду на 0.4 радиуса |
| `LIGHT_JUMP_COS` | 0.99996 | Поворот светила больше ≈ 0.5° за кадр — скачок, перерисовать все |

## Как работает

1. `direct_light(sun_angle)` (renderer/mod.rs): днём — солнце (к закату теплее), ночью —
   слабая голубоватая луна напротив; в сумерках сила → 0 (тогда теней нет).
2. `ShadowMap::plan(camera, forward, toward_light, casts)`:
   - нет светила → `None`, каскады не рисуются, карты считаются недействительными;
   - состояние расписания — `Schedule` (тестируется без GPU);
   - каскады 0 и 1 — каждый кадр с плавным направлением светила;
   - дальние (`FIRST_CACHED_CASCADE` = 2 и 3) **кэшируются**: светило для них — ступенями
     (`CACHED_LIGHT_STEP_COS`, ≈ 0.1°, раз в ~0.3 с при дне 20 мин), центр — на сетке с шагом
     `CACHED_CENTER_STEP` = 1/8 радиуса (каскад 3 — 128 блоков). Каскад перерисовывается,
     только если его матрица изменилась или в его коробке поменялись меши (`invalidate` —
     из `upload_chunk_mesh`/`release` для чанков с `casts_shadow` и из загрузки/удаления
     плиток LOD); не больше одного дальнего за кадр, при двух — по очереди
     (`cascade_updates`); после паузы или скачка направления — все сразу;
   - для обновляемых — новая матрица `light_view_projection(center, toward_light, radius)`:
     ортогональная коробка, центр **привязан к сетке текселей** (тени не дрожат при
     движении), глубина вмещает каскад и высоту мира.
   - `matrices()` — матрицы **последней отрисовки** каждого каскада: они идут в
     `FrameUniform::shadow_cascades`, поэтому каскад, не перерисованный в этом кадре, читается
     с той матрицей, с которой нарисован.
3. Для каждого обновляемого каскада — свой буфер кадра (`cascade_buffers`) с
   `shadow_view_proj` = матрица каскада, и проход `shadow-pass`:
   - чанки с `casts_shadow` (есть небесный свет на непрозрачных гранях), попавшие в коробку
     каскада (без frustum камеры — тени от невидимого тоже нужны; без ближней плоскости —
     `Frustum::without_near_plane`, затеняющее ближе к светилу, чем коробка, тоже рисуется):
     сначала сплошные грани **только сторон к светилу** (`sides_toward_light`) пайплайнами
     `solid_pipelines` (вершинные меши и упакованные квады) без фрагментного шейдера, затем вырезанное (листва, растения, стекло)
     пайплайном с `fs_shadow`;
   - LOD — если `cascade ≥ FIRST_LOD_CASCADE`;
   - модели — если `cascade < MODEL_CASCADES`.
4. Пайплайны теней: `pipeline` — `vs_shadow`/`fs_shadow` (альфа-вырез — ажурные тени),
   `solid_pipelines` (`PipelinePair`: вершины и квады) — только `vs_shadow`. Общие у чанков, LOD и моделей: `primitive(device)` —
   без отсечения граней и, при `DEPTH_CLIP_CONTROL`, с `unclipped_depth` (затеняющее перед
   ближней плоскостью прижимается к ней: далёкая гора под низким солнцем, сторона которой к
   солнцу вышла за коробку, всё равно даёт тень); `depth_state()`: `LessEqual`, смещение
   `constant 2, slope 2.0` против «прыщей». Глубина карт — **обычная** (очистка 1.0), не
   reversed-Z.

## Выборка (`shadow.wgsl`)

- `cascade_point(index, pos, normal)` — точка в карте каскада со сдвигом по нормали на
  2 текселя каскада; `w` — удалённость от центра (> 1 — снаружи).
- `cascade_light` — PCF из 4 выборок `textureSampleCompareLevel` по диагоналям через тексель:
  сэмплер сравнения билинейный (каждая выборка — 2×2 текселя), вместе — окно 4×4. Раньше
  было 9 выборок сеткой 3×3 — та же мягкость, вдвое дороже.
- `shadow(pos, normal)` — первый каскад, в который попала точка; у края (0.85–1.0) плавный
  переход к следующему; за последним — без тени (1.0).
- `block.wgsl` вызывает `shadow` только для освещённых солнцем граней под открытым небом
  (`smoothstep(0.55, 1.0, openness)`); `lod.wgsl` — по нормали стороны плитки.

## Как сделать

- **Изменить число/радиусы каскадов** — `CASCADE_COUNT`, `CASCADE_RADII` и в `shadow.wgsl`
  `CASCADE_COUNT`, размер массива `array<mat4x4<f32>, N>` в `struct Frame` (block.wgsl, lod.wgsl)
  и `shadow_radii: vec4` (при N ≠ 4 — тип); расписание `cascade_updates`; тест
  `shadow_constants_in_shader_match_cascades`.
- **Новый отбрасыватель теней** — `draw_shadow(pass)` в нужных каскадах внутри цикла
  `shadow_draws` в `encode_frame`; вершинный шейдер с `frame.shadow_view_proj`.

## Тесты

`center_lands_in_the_middle_of_the_map`, `far_cascade_holds_mountains_toward_a_low_sun`,
`far_cascades_alternate_and_restart_together`, `far_cascades_stay_cached_until_light_box_or_meshes_change`. Визуально — `world_preview` (`-2.png`: тени крон
утром) и `landscape_preview` (`LANDSCAPE_SUN=0.3` — длинные тени гор).
