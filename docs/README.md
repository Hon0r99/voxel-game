# Документация движка

Карта документации по подсистемам. Каждый файл описывает одну часть проекта: какие файлы
кода к ней относятся, ключевые типы и функции, поток данных, инварианты, типичные изменения
(«как сделать X») и тесты/инструменты проверки.

**Как пользоваться (для агента):** перед работой над подсистемой прочитай этот индекс,
затем файл подсистемы и файлы из его раздела «Связано». Пример: задача про дальний
рельеф → [lod.md](lod.md) → по ссылкам [world-generation.md](world-generation.md)
(откуда берётся высота), [renderer.md](renderer.md) (как устроен кадр),
[renderer-shadows.md](renderer-shadows.md) (тени от LOD). После изменения кода — обнови
соответствующий документ (имена, константы, инварианты), иначе он начнёт врать.

Общие правила работы с кодом — в [../CLAUDE.md](../CLAUDE.md), план и история этапов —
в [../README.md](../README.md).

## Обзор

| Документ | О чём |
|----------|-------|
| [architecture.md](architecture.md) | Слои движка, потоки, путь данных от генерации до кадра, главные инварианты |
| [app.md](app.md) | `main.rs`, `app/mod.rs`: режимы меню/мир, вход в мир, цикл кадра, `update_world`, ввод, пауза, настройки, творческие клавиши, карта |
| [multiplayer.md](multiplayer.md) | Сервер и клиент: кто чем владеет, цикл сервера, протокол, столбцы с изменениями, предсказание, снимки сущностей, TCP, выделенный сервер |
| [multiplayer-plan.md](multiplayer-plan.md) | План сетевой игры: решения, этапы MP1–MP8, что дальше |
| [testing-and-tools.md](testing-and-tools.md) | Все тесты, замеры, превью-картинки, переменные окружения, замеры в живой игре |
| [performance-plan.md](performance-plan.md) | Замеры кадра по участкам, узкие места производительности и план оптимизаций по этапам |
| [visual-plan.md](visual-plan.md) | План: визуальный backlog — трещины, рука, объёмные предметы, повороты текстур, добываемая трава и мелочь, костёр, снег, декоративные блоки |
| [reference-ideas.md](reference-ideas.md) | План: идеи из сторонних движков (Minerust и др.) со ссылками на их код, приоритеты, спорное |

## Мир (данные)

| Документ | О чём |
|----------|-------|
| [world-blocks-chunks.md](world-blocks-chunks.md) | `BlockId`/`BlockDef`/`TextureId`, формы блоков, палитровый `Chunk`, `World` и пометки dirty, raycast |
| [world-lighting.md](world-lighting.md) | Два канала света, расчёт столбца по региону 3×3, `ColumnLight` по секциям |
| [world-meshing.md](world-meshing.md) | Greedy meshing, `BlockVertex` (12 байт), AO, листва, формы, травяной декор, связность сторон чанка |
| [world-generation.md](world-generation.md) | `TerrainGenerator`: климат → рельеф → реки/озёра → биомы → поверхность → пещеры/руды/деревья; чистые функции |

## Потоки и диск

| Документ | О чём |
|----------|-------|
| [streaming.md](streaming.md) | `ChunkStreamer`, `LightScheduler`, `MeshScheduler`, `WorldJob`, приоритеты, ревизии, `TaskPool`, поток ввода-вывода |
| [storage.md](storage.md) | Каталог мира, `world.meta`, регионы 32×32 столбца (RLE + zstd), перенос старого формата, список миров |

## Дальний рельеф

| Документ | О чём |
|----------|-------|
| [lod.md](lod.md) | Весь конвейер LOD: кольца уровней из настроек, квадродерево, жадный меш плиток, загрузка на GPU, `lod.wgsl`, плавный переход от чанков (`surface.wgsl`), тени, туман; как менять |

## Рендерер

| Документ | О чём |
|----------|-------|
| [renderer.md](renderer.md) | `Renderer`: порядок проходов кадра, `FrameUniform`, группы привязок, `ChunkPool` и multi-draw, камера и reversed-Z, frustum и отсечение пещер |
| [renderer-shadows.md](renderer-shadows.md) | Каскады теней, расписание обновления, `shadow.wgsl` |
| [renderer-atmosphere-post.md](renderer-atmosphere-post.md) | Время суток → `Atmosphere`, небо, облака, туман и дымка биома, вода, свечение, свет в руке, HDR, bloom, солнечные лучи |
| [renderer-textures.md](renderer-textures.md) | Texture array, текстурный пак и процедурные заглушки, карта оттенков травы и листвы |
| [shaders.md](shaders.md) | Все WGSL-шейдеры, контракт префикса `Frame`, константы, которые сверяют тесты |
| [ui.md](ui.md) | `UiBuilder`, шрифт, `hud.rs` (экраны в игре), `menu.rs` (главное меню), прицел, контур, экран карты |

## Игра

| Документ | О чём |
|----------|-------|
| [simulation.md](simulation.md) | Физика игрока, время суток, здоровье/голод, выпавшие предметы, мобы, A*, модели мобов |
| [clouds.md](clouds.md) | Объёмные облака (луч, шум, свет), наложение, тени облаков, настройка «Облака» |
| [ssao.md](ssao.md) | Проход глубины, затенение углов (SSAO), контактные тени, настройка «Затенение» |
| [water.md](water.md) | Вода: копия кадра под водой, преломление, глубина, пена, отражения SSR, круги от дождя |
| [particles.md](particles.md) | Частицы: крошки блоков, дым, искры, брызги, пыль; источники вокруг камеры |
| [weather.md](weather.md) | Погода: состояние, осадки по биому, молнии, намокание, шум дождя, отрисовка полос |
| [gameplay.md](gameplay.md) | Режимы, добыча, предметы и инвентарь, крафт, сундуки и печи, звук |

## Где что лежит (файл → документ)

| Файл | Документ |
|------|----------|
| `src/main.rs`, `src/app/mod.rs`, `src/input.rs`, `src/settings.rs`, `src/frame_stats.rs` | [app.md](app.md) |
| `src/app/remote.rs`, `src/server/*`, `src/net/*` | [multiplayer.md](multiplayer.md) |
| `src/bench.rs` | [testing-and-tools.md](testing-and-tools.md) |
| `src/tasks.rs`, `src/streaming/mod.rs`, `jobs.rs`, `light_scheduler.rs`, `mesh_scheduler.rs` | [streaming.md](streaming.md) |
| `src/streaming/lod.rs`, `src/world/lod.rs`, `src/renderer/terrain_lod.rs`, `shaders/lod.wgsl`, `shaders/surface.wgsl` | [lod.md](lod.md) |
| `src/storage/mod.rs`, `src/storage/format.rs` | [storage.md](storage.md) |
| `src/world/mod.rs`, `block.rs`, `chunk.rs`, `shape.rs`, `raycast.rs`, `fixtures.rs` | [world-blocks-chunks.md](world-blocks-chunks.md), [gameplay.md](gameplay.md) |
| `src/world/lighting.rs` | [world-lighting.md](world-lighting.md) |
| `src/world/meshing.rs`, `src/world/visibility.rs` | [world-meshing.md](world-meshing.md) |
| `src/world/generation/*`, `src/world/noise.rs`, `src/world/map.rs` | [world-generation.md](world-generation.md) |
| `src/renderer/mod.rs`, `camera.rs`, `chunk_pool.rs`, `occlusion.rs`, `gpu_timer.rs`, `cracks.rs`, `shaders/cracks.wgsl` | [renderer.md](renderer.md) |
| `src/renderer/render_bench.rs` | [testing-and-tools.md](testing-and-tools.md), [performance-plan.md](performance-plan.md) |
| `src/renderer/shadows.rs`, `shaders/shadow.wgsl` | [renderer-shadows.md](renderer-shadows.md) |
| `src/renderer/sky.rs`, `clouds.rs`, `post.rs`, `shafts.rs`, `dynamic_resolution.rs`, `src/simulation/time.rs` | [renderer-atmosphere-post.md](renderer-atmosphere-post.md) |
| `src/renderer/texture.rs`, `texture_pack.rs`, `placeholder_textures.rs`, `biome_tint.rs`, `assets/textures/` | [renderer-textures.md](renderer-textures.md) |
| `shaders/*.wgsl` | [shaders.md](shaders.md) |
| `src/renderer/ui.rs`, `font.rs`, `crosshair.rs`, `outline.rs`, `map_view.rs`, `src/hud.rs`, `src/menu.rs` | [ui.md](ui.md) |
| `src/renderer/cloud_volume.rs`, `shaders/cloud_volume.wgsl`, `shaders/cloud_composite.wgsl` | [clouds.md](clouds.md) |
| `src/renderer/ssao.rs`, `shaders/ssao.wgsl` | [ssao.md](ssao.md) |
| `src/renderer/water.rs`, `shaders/water.wgsl` | [water.md](water.md) |
| `src/simulation/particles.rs`, `src/renderer/particles.rs`, `shaders/particles.wgsl` | [particles.md](particles.md) |
| `src/simulation/weather.rs`, `src/simulation/snowfall.rs`, `src/weather_view.rs`, `src/renderer/weather.rs`, `shaders/weather.wgsl` | [weather.md](weather.md) |
| `src/simulation/*`, `src/mob_models.rs`, `src/renderer/models.rs` | [simulation.md](simulation.md) |
| `src/hand.rs`, `src/renderer/items.rs`, `shaders/items.wgsl` | [renderer.md](renderer.md#как-сделать), [simulation.md](simulation.md) |
| `src/gameplay.rs`, `src/items.rs`, `src/crafting.rs`, `src/containers.rs`, `src/audio.rs` | [gameplay.md](gameplay.md) |

## Главные инварианты (коротко)

Подробности — в [architecture.md](architecture.md#инварианты).

1. Данные блоков (`World::chunks`) — источник истины; меши, свет, плитки LOD — производные.
2. Блоки меняются только через `World::set_block` / `insert_chunk` / `insert_modified_chunk`.
3. Генерация — чистая функция `(seed, координаты)`; никакой зависимости от порядка или загруженных чанков.
4. Главный поток не генерирует, не мешит, не считает свет и не пишет файлы.
5. Результаты рабочих потоков принимаются только для последней ревизии (`accept`).
6. Высота мира — только через `WORLD_MIN_Y..WORLD_MAX_Y` и `MIN_CHUNK_Y..MAX_CHUNK_Y`.
7. Новые блоки, текстуры и предметы — только в конец таблиц (ID на диске).
8. `FrameUniform` растёт только дописыванием в конец; раскладка `BlockVertex` совпадает с `block.wgsl`.
9. После правки шейдеров — `cargo test` (валидация пайплайнов на настоящем GPU).
