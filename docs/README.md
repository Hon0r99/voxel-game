# Документация движка

Карта документации. Правила работы и порядок чтения — в [../AGENTS.md](../AGENTS.md).

- **Код реализован так, как описано в документах подсистем.** Планы — только в
  [plans/](plans/), состояние проекта — только в [status.md](status.md).
- Каждый документ подсистемы: назначение · **Файлы** · **Связано** · модель и поток данных ·
  инварианты · «Как сделать» · тесты · (опц.) отвергнутое.
- Нашёл расхождение с кодом — прав код; исправь документ в том же изменении.

## Обзор

| Документ | О чём |
|----------|-------|
| [status.md](status.md) | Что сделано, что отложено, известные ограничения, что дальше, версии форматов |
| [architecture.md](architecture.md) | Слои, потоки, путь данных от генерации до кадра, бюджеты кадра, **все инварианты**, координаты |
| [app.md](app.md) | `main.rs`, `app/*`: меню и мир, вход в мир, цикл кадра, `update_world`, ввод, пауза, настройки, творческие клавиши, карта |
| [multiplayer.md](multiplayer.md) | Сервер и клиент: кто чем владеет, цикл сервера, протокол, предсказание, снимки сущностей, TCP, выделенный сервер, решения |
| [testing-and-tools.md](testing-and-tools.md) | Все тесты, замеры с целями, превью-картинки, переменные окружения, замеры в живой игре |

## Мир (данные)

| Документ | О чём |
|----------|-------|
| [world-blocks-chunks.md](world-blocks-chunks.md) | `BlockId`/`BlockDef`/`TextureId`, формы блоков, палитровый `Chunk`, `World` и пометки dirty, raycast |
| [world-lighting.md](world-lighting.md) | Два канала света, расчёт столбца по региону 3×3, `ColumnLight` по секциям |
| [world-meshing.md](world-meshing.md) | Greedy meshing, `BlockVertex`, `PackedQuad`, AO, листва, формы, связность сторон чанка |
| [world-generation.md](world-generation.md) | `TerrainGenerator`: климат → рельеф → реки/озёра → биомы → поверхность → пещеры/руды/деревья; чистые функции |
| [structures.md](structures.md) | Шаблоны построек (`Template`, поворот, файл), дев-режим `--dev`: плоский мир, команды в чате |

## Потоки и диск

| Документ | О чём |
|----------|-------|
| [streaming.md](streaming.md) | `ChunkStreamer`, `LightScheduler`, `MeshScheduler`, `WorldJob`, приоритеты, ревизии, `TaskPool`, поток ввода-вывода |
| [storage.md](storage.md) | Каталог мира, ключи блоков и предметов, JSON-файлы мира, регионы 32×32 столбца (RLE + zstd), старые форматы, список миров |
| [lod.md](lod.md) | Дальний рельеф: кольца уровней, квадродерево, меш плиток, `lod.wgsl`, переход от чанков (`surface.wgsl`), тени, туман |

## Рендерер

| Документ | О чём |
|----------|-------|
| [renderer.md](renderer.md) | `Renderer`: порядок проходов, `FrameUniform`, группы привязок, `ChunkPool` и multi-draw, камера и reversed-Z, отсечение, рука |
| [shaders.md](shaders.md) | Все WGSL-шейдеры, контракт префикса `Frame`, константы, которые сверяют тесты |
| [renderer-shadows.md](renderer-shadows.md) | Каскады теней, расписание обновления, `shadow.wgsl` |
| [renderer-atmosphere-post.md](renderer-atmosphere-post.md) | Время суток → `Atmosphere`, небо, плоские облака, туман и дымка, свечение, HDR, bloom, лучи, цветокоррекция, FXAA, разрешение 3D |
| [renderer-textures.md](renderer-textures.md) | Texture array, текстурный пак и заглушки, флаги слоёв, карта оттенков, лицензии |
| [clouds.md](clouds.md) | Объёмные облака, наложение, тени облаков, настройка «Облака» |
| [ssao.md](ssao.md) | Проход глубины, SSAO, контактные тени, настройка «Затенение» |
| [water.md](water.md) | Вода: копия кадра, преломление, глубина, пена, SSR, круги от дождя |
| [particles.md](particles.md) | Частицы: крошки, дым, искры, брызги, пыль, листья, светлячки |
| [weather.md](weather.md) | Погода: состояние, осадки по биому, молнии, намокание, шум дождя, полосы |
| [ui.md](ui.md) | `UiBuilder`, шрифт, `hud.rs`, `menu.rs`, прицел, контур, экран карты |

## Игра

| Документ | О чём |
|----------|-------|
| [simulation.md](simulation.md) | Физика игрока, время, здоровье/голод, выпавшие предметы, мобы, A*, модели мобов, фермерство, сон |
| [gameplay.md](gameplay.md) | Режимы, добыча, предметы и инвентарь, крафт, контейнеры, звук |

## Планы (`plans/`)

Только активные планы; сделанный этап переносится в документ подсистемы и [status.md](status.md),
выполненный план удаляется (история — в git).

| Документ | О чём |
|----------|-------|
| [plans/performance.md](plans/performance.md) | Замеры кадра по участкам, узкие места, этапы оптимизации, результаты, отрицательные опыты |
| [plans/advanced-lighting.md](plans/advanced-lighting.md) | Поэтапные GI, отражения мира и объёмный свет на Apple Silicon; настройки качества, дальнейшие опыты с аппаратными лучами |
| [plans/reference-ideas.md](plans/reference-ideas.md) | Идеи из сторонних движков: открытое по условию и отвергнутое с причинами |
| [plans/blocks.md](plans/blocks.md) | Система блоков: открытое по желанию (формы материалов) |
| [plans/structures.md](plans/structures.md) | Постройки: открытое по желанию (жители) |
| [plans/engagement.md](plans/engagement.md) | Игра на сотни часов: фильтр механик, направления E1–E7 (карта разведки, сценарии находок, живой мир, функциональные постройки), вопросы |

## Задача → документы

Для сквозных задач — что прочитать (по порядку). Для правки одного файла хватит таблицы ниже.

| Задача | Документы |
|--------|-----------|
| Новый блок | [world-blocks-chunks.md](world-blocks-chunks.md#свойства-блока) → [renderer-textures.md](renderer-textures.md#как-сделать) → [gameplay.md](gameplay.md) (добыча, предмет, крафт); форма — [world-meshing.md](world-meshing.md); в генерации — [world-generation.md](world-generation.md) |
| Новый предмет, рецепт, контейнер | [gameplay.md](gameplay.md) → [multiplayer.md](multiplayer.md#как-сделать) (если меняется протокол) |
| Новое действие игрока, сообщение, состояние | [multiplayer.md](multiplayer.md#как-сделать) → [gameplay.md](gameplay.md) или [simulation.md](simulation.md) |
| Новый моб или сущность | [simulation.md](simulation.md) → [multiplayer.md](multiplayer.md) (снимки) → [renderer.md](renderer.md) (модели) |
| Биом, рельеф, структура генерации | [world-generation.md](world-generation.md) → [lod.md](lod.md) (LOD повторяет генератор) → [multiplayer.md](multiplayer.md#столбцы-генерация-у-клиента-изменения-с-сервера) (`libm`, отпечаток) |
| Новая настройка | [app.md](app.md) (`Settings`) → [ui.md](ui.md) (меню) → документ подсистемы |
| Новый проход рендера или эффект | [renderer.md](renderer.md) → [shaders.md](shaders.md) → [plans/performance.md](plans/performance.md#как-мерить) (замер до/после) |
| Правка шейдера, `FrameUniform`, раскладки вершин | [shaders.md](shaders.md) → [renderer.md](renderer.md#frameuniform--struct-frame) |
| Формат сохранений | [storage.md](storage.md) |
| Постройка, шаблон, команда дев-режима | [structures.md](structures.md) → [world-generation.md](world-generation.md) |
| Экран или элемент интерфейса | [ui.md](ui.md) → [app.md](app.md) (ввод) |
| Оптимизация | [plans/performance.md](plans/performance.md) → [testing-and-tools.md](testing-and-tools.md) → документ подсистемы |
| Выбор следующей задачи | [status.md](status.md) → [plans/engagement.md](plans/engagement.md) (новые механики) |

## Файл → документ

Каждый файл `src/` и `shaders/` должен быть здесь — это проверяет тест `docs_check`.

| Файл | Документ |
|------|----------|
| `src/main.rs`, `src/app/mod.rs`, `input.rs`, `chat.rs`, `effects.rs`, `map_screen.rs`, `menu_mode.rs`, `overlay.rs`, `src/input.rs`, `src/settings.rs`, `src/frame_stats.rs` | [app.md](app.md) |
| `src/app/remote.rs`, `src/server/*`, `src/net/*` | [multiplayer.md](multiplayer.md) |
| `src/bench.rs`, `src/docs_check.rs` | [testing-and-tools.md](testing-and-tools.md) |
| `src/tasks.rs`, `src/streaming/mod.rs`, `jobs.rs`, `light_scheduler.rs`, `mesh_scheduler.rs` | [streaming.md](streaming.md) |
| `src/streaming/lod.rs`, `src/world/lod.rs`, `src/world/lod/edits.rs`, `src/renderer/terrain_lod.rs`, `shaders/lod.wgsl`, `shaders/surface.wgsl` | [lod.md](lod.md) |
| `src/storage/mod.rs`, `src/storage/format.rs`, `src/storage/legacy.rs`, `src/registry.rs` | [storage.md](storage.md) |
| `src/world/mod.rs`, `block.rs`, `chunk.rs`, `shape.rs`, `raycast.rs`, `fixtures.rs` | [world-blocks-chunks.md](world-blocks-chunks.md), [gameplay.md](gameplay.md) |
| `src/world/lighting.rs`, `src/world/relight.rs` | [world-lighting.md](world-lighting.md) |
| `src/world/meshing.rs`, `src/world/visibility.rs`, `src/world/pixel_plate.rs` | [world-meshing.md](world-meshing.md) |
| `src/world/generation/*`, `src/world/noise.rs`, `src/world/map.rs` | [world-generation.md](world-generation.md) |
| `src/world/structure.rs`, `src/server/dev.rs`, `assets/structures/` | [structures.md](structures.md) |
| `src/renderer/mod.rs`, `frame.rs`, `pipelines.rs`, `tests.rs`, `camera.rs`, `chunk_pool.rs`, `cull_regions.rs`, `occlusion.rs`, `hzb.rs`, `gpu_timer.rs`, `cracks.rs`, `shaders/cracks.wgsl`, `shaders/hzb.wgsl` | [renderer.md](renderer.md) |
| `src/renderer/render_bench.rs` | [testing-and-tools.md](testing-and-tools.md), [plans/performance.md](plans/performance.md) |
| `src/renderer/shadows.rs`, `shaders/shadow.wgsl` | [renderer-shadows.md](renderer-shadows.md) |
| `src/renderer/atmosphere.rs`, `sky.rs`, `clouds.rs`, `post.rs`, `metalfx.rs`, `shafts.rs`, `dynamic_resolution.rs`, `src/simulation/time.rs`, `shaders/atmosphere.wgsl`, `shaders/frame.wgsl`, `shaders/volume.wgsl` | [renderer-atmosphere-post.md](renderer-atmosphere-post.md) |
| `src/renderer/texture.rs`, `texture_pack.rs`, `placeholder_textures.rs`, `material_maps.rs`, `palette.rs`, `biome_tint.rs`, `assets/textures/` | [renderer-textures.md](renderer-textures.md) |
| `shaders/*.wgsl` | [shaders.md](shaders.md) |
| `src/renderer/ui.rs`, `font.rs`, `crosshair.rs`, `outline.rs`, `map_view.rs`, `src/hud.rs`, `src/menu.rs` | [ui.md](ui.md) |
| `src/renderer/cloud_volume.rs`, `shaders/cloud_volume.wgsl`, `shaders/cloud_composite.wgsl` | [clouds.md](clouds.md) |
| `src/renderer/gi.rs`, `src/renderer/local_light.rs`, `src/renderer/ray_tracing.rs`, `shaders/gi.wgsl`, `shaders/local_light.wgsl`, `shaders/local_light_grid.wgsl`, `shaders/local_light_rt.wgsl`, `shaders/rt_geometry.wgsl`, `shaders/rt_mesh.wgsl`, `shaders/voxel_trace.wgsl` | [renderer-atmosphere-post.md](renderer-atmosphere-post.md) |
| `src/renderer/ssao.rs`, `shaders/ssao.wgsl` | [ssao.md](ssao.md) |
| `src/renderer/water.rs`, `src/renderer/reflection_rays.rs`, `shaders/water.wgsl`, `shaders/water_rays.wgsl` | [water.md](water.md) |
| `src/simulation/particles.rs`, `src/renderer/particles.rs`, `shaders/particles.wgsl` | [particles.md](particles.md) |
| `src/simulation/weather.rs`, `src/simulation/snowfall.rs`, `src/simulation/lightning.rs`, `src/simulation/rainfall.rs`, `src/simulation/phenomena.rs`, `src/weather_view.rs`, `src/renderer/weather.rs`, `shaders/weather.wgsl` | [weather.md](weather.md) |
| `src/simulation/*`, `src/mob_models/*`, `src/renderer/models.rs` | [simulation.md](simulation.md) |
| `src/hand.rs`, `src/renderer/items.rs`, `shaders/items.wgsl` | [renderer.md](renderer.md#как-сделать), [simulation.md](simulation.md) |
| `src/gameplay.rs`, `src/items.rs`, `src/crafting.rs`, `src/containers.rs`, `src/audio.rs`, `src/sound.rs` | [gameplay.md](gameplay.md) |
