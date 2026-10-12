# План: идеи из сторонних воксельных движков

Разбор Minerust, NyraCraft, binary greedy meshing, shrubbery, bevy_sky_gradient и
worley_biomes (2026-10-11) против нашего кода. Большая часть идей у нас **уже есть**, часто в
более сильном виде (таблица ниже). В план вошло только то, что даёт заметный выигрыш или
улучшает уже сделанное. Порядок — сначала дешёвое (замеры, ощущение от картинки),
затем оптимизации по замерам; спорное и сложное помечено ⚠️ и требует решения перед стартом.

Оптимизации кадра ведутся по [performance-plan.md](performance-plan.md) (тени, проход глубины,
масштаб 3D-разрешения, вода, SSAO). Этот план их не дублирует: фазы S и R здесь — дополнения
к его этапам 2 и 5, делать после них (те же файлы: мешер, `ChunkPool`, `block.wgsl`).

**Решение пользователя (2026-10-11):** T, U, V не делаем.

**Как пользоваться (для агента):** перед фазой прочитай её блок, открой ссылки «Источник» —
это код сторонних проектов на зафиксированном коммите (ссылки не уедут), затем наши файлы из
«Где у нас» и документы подсистем ([README.md](README.md)). Код не копировать дословно —
переносить принцип под наши инварианты ([../CLAUDE.md](../CLAUDE.md)). После фазы —
обновить документ подсистемы и отметить фазу здесь ✅.

## Источники

| Проект | Коммит | Лицензия | Что смотреть |
|--------|--------|----------|--------------|
| [B4rtekk1/Minerust](https://github.com/B4rtekk1/Minerust) | `fb0f09b` | MIT | Тот же стек (`wgpu 30.0.1`): GPU-профайлер, композит, небо, packed quads, GPU-culling, Hi-Z |
| [ASecondOne/NyraCraft](https://github.com/ASecondOne/NyraCraft) | `993356c` | MIT | Отладочные режимы, консоль команд |
| [cgerikj/binary-greedy-meshing](https://github.com/cgerikj/binary-greedy-meshing) | `af8c688` | MIT | Битовый greedy-мешер, квад 8 байт, vertex pulling (C++/GLSL) |
| [TanTanDev/binary_greedy_mesher_demo](https://github.com/TanTanDev/binary_greedy_mesher_demo) | `c205532` | MIT/Apache | Тот же мешер на Rust с AO |
| [TanTanDev/shrubbery](https://github.com/TanTanDev/shrubbery) | `6852523` | MIT/Apache | Деревья space colonization |
| [TanTanDev/bevy_sky_gradient](https://github.com/TanTanDev/bevy_sky_gradient) | `5d9f1b2` | MIT/Apache | Звёзды, северное сияние |
| [TanTanDev/worley_biomes](https://github.com/TanTanDev/worley_biomes) | `94b16d1` | **нет лицензии** | Только идея, код не брать |
| [bevyengine/bevy](https://github.com/bevyengine/bevy) — `bevy_anti_alias` | `main` | MIT/Apache | FXAA |

Сокращения ссылок ниже: **MR** = Minerust, **NC** = NyraCraft, **BGM** = binary-greedy-meshing,
**TT** = binary_greedy_mesher_demo, **SH** = shrubbery, **SG** = bevy_sky_gradient.

## Что уже есть (сверено с кодом)

| Идея из обзоров | У нас | Вывод |
|-----------------|-------|-------|
| Greedy meshing | [`meshing.rs`](../src/world/meshing.rs) — слияние по `FaceKey` с AO и светом 4 углов; 0.15 мс на чанк | Есть; упакованные квады — фаза S ✅ |
| Vertex AO, мягкий свет, факелы | `corner_light`, два канала света flood-fill ([world-lighting.md](world-lighting.md)) | Есть, сильнее Minerust (там только AO и одна «видимость неба» над камерой) |
| Frustum culling | `Frustum` в [`camera.rs`](../src/renderer/camera.rs) + BFS-отсечение пещер [`occlusion.rs`](../src/renderer/occlusion.rs) | Есть |
| Общий растущий GPU-буфер | `ChunkPool` + `RangeAllocator` в [`chunk_pool.rs`](../src/renderer/chunk_pool.rs), multi-draw indirect | Есть; нет дефрагментации — фаза R |
| Асинхронные меши с версиями | `MeshScheduler`/`LightScheduler`, `accept(revision)` ([streaming.md](streaming.md)) | Есть, тот же принцип, что в MR `mesh_loader.rs` |
| Приоритеты и бюджет на кадр | `job_priority`, `reprioritize`, бюджеты `MESH_DISPATCH_BUDGET`/`RESULTS_BUDGET` в [`app/mod.rs`](../src/app/mod.rs) | Есть |
| Dirty subchunks | Чанк и есть 16³; `set_block` метит соседей | Есть |
| LOD | Квадродерево плиток ([lod.md](lod.md)) | Есть |
| Независимые дистанции | `view_distance`, `UNLOAD_MARGIN`, `DECOR_RADIUS`, кольца LOD | Есть |
| Детерминированная генерация | Чистая функция `(seed, координаты)`, тесты | Есть |
| Биомы по нескольким полям | Климат → биомы в стиле Terralith ([world-generation.md](world-generation.md)) | Есть, богаче worley_biomes |
| Texture array | [`texture.rs`](../src/renderer/texture.rs), мипы, анизотропия 16 | Есть |
| Небо, день/ночь, туман | [`sky.wgsl`](../shaders/sky.wgsl), `Atmosphere`, туман цвета неба, дымка биома | Есть; ночное небо беднее — фаза O |
| Вода отдельным проходом | Френель, SSR, преломление, пена, цвет по глубине ([water.md](water.md)) | Есть, не хуже MR |
| Частицы | Крошки, дым, искры, брызги, пыль ([particles.md](particles.md)) | Есть; нет листьев и светлячков — фаза O |
| Единый uniform окружения | `FrameUniform` + `Atmosphere` | Есть |
| Профилирование | F3, `--log-frames`, GPU по участкам кадра, `bench_render` | Есть (фаза M ✅) |
| Композит / пост | [`post.wgsl`](../shaders/post.wgsl): только тональная кривая + bloom + лучи | Частично — фаза N |
| GPU-мешинг (MR `gpu_mesher.rs`) | — | **Не берём**: нужен свет и AO из CPU-данных, мешинг и так 0.15 мс в потоках |
| Кэш мешей в RAM (NC) | — | **Не берём**: выгрузка с запасом `UNLOAD_MARGIN`, повторный мешинг дешёвый |

---

## Приоритет 1 — дёшево, сразу видно

### M. Профайлер GPU по проходам ✅

Сделано в ветке производительности (коммит `8f90f8a`, [performance-plan.md](performance-plan.md)):
метки `gpu_timer::Mark` на концах проходов, разбивка в F3 и `--log-frames`, замер без окна
`bench_render` в 5K и 1440p. Исходный замер: **19–27 мс GPU в 5K** — кадр упирается в GPU,
CPU 3–4 мс. Отсюда правило для фаз ниже: каждый визуальный эффект мерить `bench_render`
до/после, в 5K прибавка не больше ~0.1–0.3 мс на эффект. Минерастовские идеи по метрикам
(память `ChunkPool`, p99) — в фазе R.

### N. Цветокоррекция в финальном проходе ✅

**Зачем.** Сейчас пост — только тональная кривая. Дешёвый способ сделать картинку цельнее:
небо и туман 8-бит с sRGB дают полосы (banding) на градиентах заката; ночью и днём одна
палитра.

**Что сделать** (всё в `post.wgsl`, параметры — в uniform `Settings` прохода, **не** в `FrameUniform`):
1. Дизеринг ±0.5 LSB перед записью в поверхность — убирает полосы неба (MR `screen_hash`).
2. Лёгкая насыщенность/контраст, холодные тени и тёплые света (split toning).
3. Экспозиция и оттенок по времени суток: ночью чуть синее и менее насыщенно, на закате
   теплее (из `Atmosphere::sun_angle`/`daylight` → `PostProcess`).
4. Мягкая виньетка (≤ 5%).
5. Под водой — слабая хроматическая аберрация к краям и голубой сдвиг (дополнение к
   нашему подводному туману).
6. Настройка «Цветокоррекция» вкл/выкл в меню графики (по образцу «Затенение»/«Облака»).

**Источник.** MR `color_grade` (насыщенность, контраст, split toning, виньетка):
[composite.wgsl#L68-L112](https://github.com/B4rtekk1/Minerust/blob/fb0f09bf638b1f23a334ca3855028a0f4c90cb74/src/shaders/composite.wgsl#L68-L112);
подводная аберрация [#L134-L143](https://github.com/B4rtekk1/Minerust/blob/fb0f09bf638b1f23a334ca3855028a0f4c90cb74/src/shaders/composite.wgsl#L134-L143);
дизеринг [#L172-L178](https://github.com/B4rtekk1/Minerust/blob/fb0f09bf638b1f23a334ca3855028a0f4c90cb74/src/shaders/composite.wgsl#L177-L181).
Внимание: у MR композит работает в LDR, у нас — после HDR-кривой `shoulder`; грейдинг
ставить **после** `shoulder`, дизеринг — последним.

**Где у нас.** [`post.wgsl`](../shaders/post.wgsl), [`post.rs`](../src/renderer/post.rs),
[`settings.rs`](../src/settings.rs), меню — [`menu.rs`](../src/menu.rs).

**Готово, когда** превью `world_preview` (`-3` закат, `-6` ночь) без полос на небе, тест
валидации шейдеров проходит, GPU-стоимость по фазе M < 0.1 мс. Документ:
[renderer-atmosphere-post.md](renderer-atmosphere-post.md).

### O. Цветной рассеянный свет, ночное небо, атмосферные частицы ✅

Три независимых пункта — можно делать по одному.

**O1. Полусферический рассеянный свет ✅.** Сейчас `ambient` в `shade` — серый скаляр ×
`FACE_SHADE`. Сделать: верх граней — цвет неба (`sky_color` из `Atmosphere`), низ — тёплый/
зеленоватый отражённый от земли, бока — слабый тёплый отскок со стороны, противоположной
солнцу; ночью — нейтрализация к серому. Множитель — наша `openness` (flood-fill), а не
одна «видимость неба» над камерой, как у MR. **Инвариант:** та же функция в `lod.wgsl`,
иначе на стыке чанков и LOD будет шов по цвету ([lod.md](lod.md)) — вынести в общий кусок
(как `surface.wgsl`).
Источник: MR `fast_global_illumination`
[terrain.wgsl#L27-L79](https://github.com/B4rtekk1/Minerust/blob/fb0f09bf638b1f23a334ca3855028a0f4c90cb74/src/shaders/terrain.wgsl#L27-L79).
Где у нас: `shade` в [`block.wgsl`](../shaders/block.wgsl) (≈ строка 281), [`lod.wgsl`](../shaders/lod.wgsl), `FrameUniform` — новое поле
только в конец ([shaders.md](shaders.md)).

**O2. Ночное небо ✅.** Мерцание звёзд (сейчас статичные точки из `generate_stars`),
редкие падающие звёзды, северное сияние в холодных биомах (по биому камеры, как дымка),
радуга после дождя напротив солнца (у нас есть погода — `overcast` падает → радуга на минуту).
Источник: MR `star_field`, `shooting_stars`, `aurora`, `rainbow` —
[sky.wgsl#L270-L445](https://github.com/B4rtekk1/Minerust/blob/fb0f09bf638b1f23a334ca3855028a0f4c90cb74/src/shaders/sky.wgsl#L270-L445);
SG сияние и звёзды — [aurora.wgsl](https://github.com/TanTanDev/bevy_sky_gradient/blob/5d9f1b258815251d47edaeac219b80aadf8eab9e/assets/shaders/aurora.wgsl),
[stars.wgsl](https://github.com/TanTanDev/bevy_sky_gradient/blob/5d9f1b258815251d47edaeac219b80aadf8eab9e/assets/shaders/stars.wgsl),
управление по времени — [cycle.rs](https://github.com/TanTanDev/bevy_sky_gradient/blob/5d9f1b258815251d47edaeac219b80aadf8eab9e/src/cycle.rs).
Где у нас: [`sky.wgsl`](../shaders/sky.wgsl) `fs_gradient`, [`sky.rs`](../src/renderer/sky.rs) (`generate_stars`, `prepare`).
Отражение в воде берёт небо из SSR-запаски — проверить, что сияние видно и там ([water.md](water.md)).

**O3. Атмосферные частицы ✅** (листья и светлячки; пыльцу не делали — днём на открытом месте мелкие точки выглядят как снег, та же причина, по которой пыль только в пещерах). Падающие листья под листвой (особенно ветер/дождь), светлячки
ночью над травой и в болотах, пыльца днём на лугах. Это новые `Emitter`/`ParticleKind` по
образцу `Dust` — источники вокруг камеры уже собираются. Внешний код не нужен: в
обозреваемых проектах этого нет; образец — наш `Dust` и `Emitter::Torch`.
Где у нас: [`simulation/particles.rs`](../src/simulation/particles.rs) (`ParticleKind`, `Emitter`),
[`particles.wgsl`](../shaders/particles.wgsl) — светлячки через светящийся мягкий спрайт.

**Готово, когда** превью ночи/заката показывают новое, `cargo test` зелёный, стоимость по фазе M
записана. Документы: [renderer-atmosphere-post.md](renderer-atmosphere-post.md), [particles.md](particles.md).

### P. Отладочные режимы и консоль ✅ (кроме консоли)

**Зачем.** Быстрее ловить дыры между чанками, ошибки AO/света и LOD (у нас уже есть
прецедент — подсветка уровней `lod_view`).

**Что сделать.**
1. Поле `debug_view` в конец `FrameUniform` и режимы в `fs_main`: нормали, AO,
   небесный свет, свет блоков, освещение, чанки. Сделано: клавиша F5 (F6 каркас, F7 границы
   чанков, F8 пауза загрузки), превью `world-preview-12`.
2. Каркас (wireframe): второй opaque-пайплайн с `PolygonMode::Line` — фича
   `POLYGON_MODE_LINE` на Metal есть; запрашивать её как `TIMESTAMP_QUERY` (если доступна).
3. Границы чанков линиями вокруг камеры (как контур блока, `outline.rs`).
4. Пауза стриминга (заморозить `ChunkStreamer::update`) — смотреть отсечение со стороны.
5. ⚠️ Консоль команд (`/tp`, `/time`, `/weather`, `/give`, `/gamemode`) — удобно для
   тестов выживания, но это новый экран ввода текста; делать, если творческих клавиш мало.

**Источник.** NC клавиши отладки — [controls.rs](https://github.com/ASecondOne/NyraCraft/blob/993356ca55049c0171c0fb597ea4c6cee856643d/src/app/controls.rs),
каркас чанка линиями — [gpu.rs#L2062-L2124](https://github.com/ASecondOne/NyraCraft/blob/993356ca55049c0171c0fb597ea4c6cee856643d/src/render/gpu.rs#L2062-L2130),
консоль — [console.rs](https://github.com/ASecondOne/NyraCraft/blob/993356ca55049c0171c0fb597ea4c6cee856643d/src/app/console.rs).

**Где у нас.** `lod_view`/`set_lod_highlight` в [`renderer/mod.rs`](../src/renderer/mod.rs),
[`outline.rs`](../src/renderer/outline.rs), `State::on_key` в [`app/mod.rs`](../src/app/mod.rs).
Документы: [app.md](app.md), [renderer.md](renderer.md), [shaders.md](shaders.md).

---

## Приоритет 2 — качество и оптимизация по замерам фазы M

### Q. Сглаживание FXAA (настройка) ✅

Сделано: `fxaa.wgsl`, настройка «Сглаживание». Замер `bench_render` 5K: +0.7 мс к участку
«пост+UI» — больше цели, поэтому по умолчанию выключено. Цветокоррекция (фаза N) — около
+0.1–0.15 мс.

**Зачем.** Сглаживания нет совсем (`sample_count` везде 1): лесенки на краях блоков и
листвы. MSAA, как у MR, нам дорог: depth-prepass, SSAO, копия кадра для воды, HDR-цели —
всё пришлось бы делать мультисэмплом и резолвить.

**Что сделать.** FXAA отдельным полноэкранным проходом после `post` (по яркости LDR-цвета),
настройка «Сглаживание» вкл/выкл. На 5K-мониторе проверить стоимость по фазе M (цель ≤ 0.3 мс).

**Источник.** Bevy FXAA (MIT/Apache, WESL ≈ WGSL):
[fxaa.wesl](https://github.com/bevyengine/bevy/blob/main/crates/bevy_anti_alias/src/fxaa/fxaa.wesl);
MSAA-вариант с резолвом глубины (для сравнения, не брать) — MR
[depth_resolve.wgsl](https://github.com/B4rtekk1/Minerust/blob/fb0f09bf638b1f23a334ca3855028a0f4c90cb74/src/shaders/depth_resolve.wgsl).
⚠️ TAA (в дорожной карте MR) — не делать: дрожание камеры ломает пиксельные текстуры и
вода/частицы дают шлейфы.

**Где у нас.** [`post.rs`](../src/renderer/post.rs), [`post.wgsl`](../shaders/post.wgsl). Документ: [renderer-atmosphere-post.md](renderer-atmosphere-post.md).

### R. Статистика и дефрагментация `ChunkPool` — метрики ✅, дефрагментация отложена

Сделано: `ChunkPool::memory()` → `PoolMemory` (занято/ёмкость, дыры, фрагментация) в F3 и
`bench_render`. Замер (дальность 32, сразу после загрузки): **410 из 576 МБ**, дыр 1,
фрагментация 0%. Дефрагментацию делать, если в F3 после долгой игры с перемещением
фрагментация держится выше ~25%. 410 МБ на меши — сильный довод за фазу S (×5 меньше).

**Зачем.** `RangeAllocator` — first-fit со слиянием соседей, буферы только растут. За долгую
игру с перемещением возможна фрагментация и рост памяти. Делать **только если** метрики фазы M
показывают > 25% «дыр» после 30 минут полёта.

**Что сделать.** При нехватке места, когда свободного в сумме хватает — упаковать живые
диапазоны в новый буфер копиями `copy_buffer_to_buffer` и обновить `MeshRange` у
`GpuChunkMesh` (слоты смещений не меняются). Тест в стиле `chunk_pool_grows_and_draws`.

**Источник.** MR `upload_subchunk` → решение рост/уплотнение и `compact_quad_arena`:
[indirect.rs#L494-L690](https://github.com/B4rtekk1/Minerust/blob/fb0f09bf638b1f23a334ca3855028a0f4c90cb74/src/render/indirect.rs#L494-L690),
слияние свободных блоков [#L837-L914](https://github.com/B4rtekk1/Minerust/blob/fb0f09bf638b1f23a334ca3855028a0f4c90cb74/src/render/indirect.rs#L837-L914).

**Где у нас.** [`chunk_pool.rs`](../src/renderer/chunk_pool.rs). Документ: [renderer.md](renderer.md#chunkpool-общие-буферы-и-multi-draw).

### S. ✅ Упакованные квады + vertex pulling (сделано 2026-10-11)

**Итог.** `PackedQuad` 12 Б для сплошных граней кубов
([world-meshing.md](world-meshing.md#упакованный-квад-packedquad-12-байт)), storage-буфер в
`ChunkPool`, `vs_quad`/`vs_shadow_quad`. Отличие от плана: отрисовка не `draw` без индексов
(6 вызовов шейдера на квад), а индексированная с общим статическим буфером индексов и
`base_vertex = 4 · квад` — 4 вызова на квад, как раньше, и те же аргументы multi-draw.
Меши на дальности 32: 410/576 → 236/336 МБ; кадр в 1440p −7…−9 %, в 5K без изменений
(упор в пиксели).

**Зачем.** Сейчас квад = 4 `BlockVertex` × 12 Б + 6 индексов `u16` = **60 Б**. Квад одним
описанием — **12 Б** (в 5 раз меньше памяти и загрузки на GPU; меньше выборки вершин в
проходах теней и глубины, которые рисуют те же чанки по нескольку раз). Замер фазы M это
подтверждает: меши чанков на дальности 32 занимают 410 МБ (фаза R), а ~7 мс кадра в 5K не зависят от разрешения — тени и вершины 5 M треугольников
([performance-plan.md](performance-plan.md#что-из-этого-следует)). Делать **после** этапов 1–2
того плана (раздел `opaque`/`cutout`, грани по сторонам): они меняют те же диапазоны меша, а
упакованные квады ложатся поверх уже разделённых порций.

**Что сделать.**
1. Только для кубических граней из greedy-цикла; листва, формы, растения, декор и вода
   остаются на `BlockVertex` (у MR так же: `vs_legacy` для неквадовой геометрии).
2. Раскладка 3×`u32`: `x,y,z` по 5 бит (0–16), сторона 3, `w-1`,`h-1` по 4, `sway`,
   диагональ разбиения (наше «через светлую пару углов») — слово 0; слой 8 + AO 4×2 + небо
   4×4 — слово 1; свет блоков 4×4 — слово 2. Тест упаковки, как `vertex_packing_round_trips`.
3. Storage-буфер квадов в `ChunkPool`, `draw` без индексов: `vertex_index / 6` → квад,
   `% 6` → угол; `first_instance` по-прежнему слот смещения чанка → multi-draw сохраняется
   (`multi_draw_indirect` вместо `_indexed`).
4. Те же функции распаковки в `vs_main`, `vs_shadow`, `fs_depth`-пути (SSAO): иначе дыры в
   глубине ([ssao.md](ssao.md)). Совпадение с `BlockVertex` — до пикселя (превью до/после).

**Источник.** MR `PackedQuad` из 4 вершин: [core/quad.rs](https://github.com/B4rtekk1/Minerust/blob/fb0f09bf638b1f23a334ca3855028a0f4c90cb74/src/core/quad.rs),
выпуск квадов мешером [render/quad.rs#L101-L206](https://github.com/B4rtekk1/Minerust/blob/fb0f09bf638b1f23a334ca3855028a0f4c90cb74/src/render/quad.rs#L101-L206),
восстановление вершины и выбор диагонали [terrain.wgsl#L134-L190](https://github.com/B4rtekk1/Minerust/blob/fb0f09bf638b1f23a334ca3855028a0f4c90cb74/src/shaders/terrain.wgsl#L134-L190);
BGM квад 8 Б и шейдер — [README](https://github.com/cgerikj/binary-greedy-meshing/blob/af8c688ed3af63e98f9631c05774f30e1350a021/README.md),
[main.vs](https://github.com/cgerikj/binary-greedy-meshing/blob/af8c688ed3af63e98f9631c05774f30e1350a021/src/shaders/main.vs),
[chunk_renderer.h](https://github.com/cgerikj/binary-greedy-meshing/blob/af8c688ed3af63e98f9631c05774f30e1350a021/src/rendering/chunk_renderer.h).

**Где у нас.** `push_quad`/greedy-цикл в [`meshing.rs`](../src/world/meshing.rs),
[`chunk_pool.rs`](../src/renderer/chunk_pool.rs), [`block.wgsl`](../shaders/block.wgsl), [`shadow.wgsl`](../shaders/shadow.wgsl).
Документы: [world-meshing.md](world-meshing.md), [renderer.md](renderer.md), [shaders.md](shaders.md).

**Риск.** Затрагивает все проходы мира; большой дифф. Делать отдельной веткой, с превью
`world_preview` до/после.

---

## Приоритет 3 — спорное и сложное (решить, делать ли)

### T. ❌ Не делаем (решение 2026-10-11) — GPU-culling и Hi-Z occlusion (очень сложно)

**Суть.** Compute-шейдер проверяет AABB каждого чанка по frustum и пирамиде глубины прошлого
кадра и сам пишет indirect-команды; невидимое за горами не рисуется.

**Почему спорно.** CPU кадра ≈ 1–1.4 мс, отрисовка уже сведена к нескольким multi-draw; пещеры
уже отсекает BFS. Выигрыш только на GPU и только если фаза M покажет, что world/тени
дороги из-за скрытой геометрии гор. Риски: мигание чанков (Hi-Z прошлого кадра при повороте),
**reversed-Z** — пирамида должна брать `min` (дальнее), а не `max`, как у MR; проходы теней
Hi-Z не используют; на Apple нет `MULTI_DRAW_INDIRECT_COUNT` — придётся рисовать максимум
команд с нулевыми.

**Источник.** MR [cull.wgsl](https://github.com/B4rtekk1/Minerust/blob/fb0f09bf638b1f23a334ca3855028a0f4c90cb74/src/shaders/cull.wgsl) (frustum + Hi-Z в одном проходе),
[hiz.wgsl](https://github.com/B4rtekk1/Minerust/blob/fb0f09bf638b1f23a334ca3855028a0f4c90cb74/src/shaders/hiz.wgsl) (понижение пирамиды, нечётные размеры),
[indirect.rs#L947-L1056](https://github.com/B4rtekk1/Minerust/blob/fb0f09bf638b1f23a334ca3855028a0f4c90cb74/src/render/indirect.rs#L947-L1056) (`dispatch_culling`),
тесты глубины [tests/gpu_depth.rs](https://github.com/B4rtekk1/Minerust/blob/fb0f09bf638b1f23a334ca3855028a0f4c90cb74/tests/gpu_depth.rs).
Где у нас: [`occlusion.rs`](../src/renderer/occlusion.rs), `prepare_draws` в [`chunk_pool.rs`](../src/renderer/chunk_pool.rs).

### U. ❌ Не делаем — Битовый greedy-мешер (средне, выигрыш спорный)

**Суть.** Маски занятости `u32`/`u64` по столбцам, отсечение граней сдвигами, слияние
сразу 32 граней. У авторов 50–200 мкс на чанк 64³.

**Почему спорно.** Наш мешер уже 0.15 мс на 16³ (цель 0.25) и не узкое место загрузки.
Слияние у нас зависит от света и AO 4 углов (`FaceKey`) — битовые маски дают только
«видимость», ключи всё равно сравнивать. Брать имеет смысл только часть «маска
видимых граней» (отсечь пустые срезы до цикла по `FaceKey`), если `bench_meshing` станет
узким местом (например, после роста дальности).

**Источник.** BGM [mesher.h](https://github.com/cgerikj/binary-greedy-meshing/blob/af8c688ed3af63e98f9631c05774f30e1350a021/src/mesher.h);
TT на Rust с AO по ключам: [greedy_mesher_optimized.rs#L17-L213](https://github.com/TanTanDev/binary_greedy_mesher_demo/blob/c2055321b99f5f17096bab606e3fef755ac3a392/src/greedy_mesher_optimized.rs#L17-L213),
слияние плоскости [#L307-L347](https://github.com/TanTanDev/binary_greedy_mesher_demo/blob/c2055321b99f5f17096bab606e3fef755ac3a392/src/greedy_mesher_optimized.rs#L307-L347),
бенчи [benches/meshing.rs](https://github.com/TanTanDev/binary_greedy_mesher_demo/blob/c2055321b99f5f17096bab606e3fef755ac3a392/benches/meshing.rs).
Где у нас: [`meshing.rs`](../src/world/meshing.rs) (`build_chunk_mesh`), тест `greedy_mesh_covers_same_area_as_naive_faces`.

### V. ❌ Не делаем — Редкие большие деревья space colonization (сложно)

**Суть.** Дерево растёт к облаку «аттракторов» (форма кроны), ветви — отрезки, затем
вокселизация. Даёт уникальные раскидистые дубы и «древние» деревья, которых шаблонами
(`trees.rs`, 8 пород) не сделать.

**Почему спорно.** Генерация столбца должна оставаться ≤ 0.7 мс и чистой функцией
координат; дерево шире 3×3 столбцов ломает текущую схему «дерево, пересекающее границу
столбца» (тест `trees_crossing_column_border_match_on_both_sides`). Реально — как редкая
структура (1 на несколько чанков) с радиусом ≤ 12 блоков и кэшем `Blueprint` по семени.

**Источник.** SH алгоритм — [shrubbery.rs](https://github.com/TanTanDev/shrubbery/blob/6852523fd11bec5b3ac041f5f220bdfc1c360b36/src/shrubbery.rs),
[attractor.rs](https://github.com/TanTanDev/shrubbery/blob/6852523fd11bec5b3ac041f5f220bdfc1c360b36/src/attractor.rs),
[shape.rs](https://github.com/TanTanDev/shrubbery/blob/6852523fd11bec5b3ac041f5f220bdfc1c360b36/src/shape.rs),
вокселизация — [voxel.rs](https://github.com/TanTanDev/shrubbery/blob/6852523fd11bec5b3ac041f5f220bdfc1c360b36/src/voxel.rs),
детерминизм — [tests/golden_hash_verify.rs](https://github.com/TanTanDev/shrubbery/blob/6852523fd11bec5b3ac041f5f220bdfc1c360b36/tests/golden_hash_verify.rs).
Можно взять крейт `shrubbery` зависимостью (MIT/Apache), но он тянет `rand_chacha` и опц. Bevy — проверить фичи.
Где у нас: [`generation/trees.rs`](../src/world/generation/trees.rs) (`TreeKind`, `grow`, `Blueprint`), превью `trees_preview`.

### Отклонено

| Идея | Почему нет |
|------|------------|
| GPU-мешинг (MR [`gpu_mesher.rs`](https://github.com/B4rtekk1/Minerust/blob/fb0f09bf638b1f23a334ca3855028a0f4c90cb74/src/render/gpu_mesher.rs), [`face_extract.wgsl`](https://github.com/B4rtekk1/Minerust/blob/fb0f09bf638b1f23a334ca3855028a0f4c90cb74/src/shaders/face_extract.wgsl)) | Нет слияния, света и AO; наш CPU-мешинг в потоках быстрее нужного |
| Worley-биомы | Наш климатический подход богаче; у репозитория нет лицензии |
| Кэш мешей/LOD на диске (NC) | Мешинг 0.15 мс, плитка LOD ≤ 6 мс в потоках; инвалидация по версии алгоритма — лишняя сложность |
| Горячая перезагрузка шейдеров/контента (NC `F1+R`) | Противоречит правилу `include_str!`; выигрыш только при долгой настройке графики |
| TAA, MSAA | См. фазу Q |

## Порядок

M ✅ → N → O (O1, O2, O3) → P → Q → R (метрики пула) → S после этапов 1–2 [performance-plan.md](performance-plan.md). T, U, V — нет.
