# Архитектура

Обзор того, как части движка связаны между собой. Детали каждой части — в документах,
на которые ведут ссылки.

**Связано:** [app.md](app.md) · [streaming.md](streaming.md) · [renderer.md](renderer.md) ·
[world-blocks-chunks.md](world-blocks-chunks.md) · [lod.md](lod.md) · [multiplayer.md](multiplayer.md)

## Слои

```
main.rs ─ разбор аргументов → App (winit ApplicationHandler) или выделенный сервер (--server)
app/      ─ Mode::Menu(MenuMode) | Mode::Game(State); Shell = окно + Renderer + Settings + Audio
          │  State — клиент: свой мир для отрисовки, физика своего игрока, предсказание
          ├─ app/remote.rs  сообщения сервера, подтверждения, события
          ├─ net/           протокол, ClientLink (каналы или TCP), интерполяция сущностей
          ├─ streaming/     что загружать, что пересчитывать (главный поток раздаёт задачи)
          │    └─ tasks.rs TaskPool → рабочие потоки: генерация, свет, мешинг, LOD, оттенки
          ├─ world/         данные блоков, свет, мешер, генератор (чистые функции)
          └─ renderer/      GPU: пулы мешей, проходы, тени, небо, пост-обработка, интерфейс
server/   ─ Server (поток server): правила игры, свой World вокруг игроков, тик 20 Гц
          ├─ simulation/   время, здоровье, предметы на земле, мобы, фермерство, сон
          ├─ gameplay.rs, items.rs, crafting.rs, containers.rs — правила игры
          └─ storage/      чтение/запись столбцов и игроков (поток ввода-вывода ChunkStreamer)
hud.rs, menu.rs — раскладка и отрисовка интерфейса через renderer::UiBuilder
```

Одиночная игра — встроенный сервер в том же процессе (`ServerHandle`, каналы), сетевая —
тот же сервер у друга или выделенный (TCP). Подробно — [multiplayer.md](multiplayer.md).

Модули верхнего уровня объявлены в [`src/main.rs`](../src/main.rs). Отдельных crates нет.

## Потоки

| Поток | Кто создаёт | Что делает |
|-------|-------------|------------|
| Главный | winit | События окна, ввод, симуляция, раздача задач, встраивание результатов (с бюджетом), запись команд GPU |
| `world-N` (ядра − 1) | `streaming::spawn_world_tasks` → `TaskPool` | `WorldJob`: генерация столбца, свет столбца, мешинг чанка, плитка LOD, карта оттенков. QoS «utility» на macOS |
| `server` | `ServerHandle::start` | Сервер: сообщения клиентов, тик 20 Гц, рассылка ([multiplayer.md](multiplayer.md)) |
| `server-N` (2 у встроенного) | `spawn_world_tasks_with` | Генерация и свет мира сервера |
| `io-0` (1 поток) | `ChunkStreamer::new` (сервер) → `TaskPool` | Чтение и запись файлов столбцов строго по очереди (FIFO), чтения для клиентов |
| `net-*` | `net/tcp.rs` | Приём подключений, чтение и запись сокета на подключение |
| `map` | `State::request_map` | Картинка карты мира (`map::render`, внутри — scoped-потоки по строкам) |
| поток `rodio` | `Audio::new` | Вывод звука |

Главный поток никогда не ждёт рабочие потоки во время игры (кроме остановки встроенного
сервера при выходе — он ждёт записи мира). Нельзя создавать поток на чанк.

## Путь данных: от столбца до пикселя

```
ChunkStreamer::update ──WorldJob::Generate(column)──▶ TerrainGenerator::generate_column
        ▲                                                   │ Vec<(ChunkPos, Chunk)>
        │                                                   ▼
        │                         ChunkStreamer::on_generated ─(есть файл?)─▶ io: load_column
        │                                                   ▼
        │                         World::insert_chunk / insert_modified_chunk
        │                         (помечает dirty меши 3×3×3 и свет 3×3 столбцов)
        │                                                   ▼
LightScheduler::dispatch ──WorldJob::Light{LightRegion}──▶ lighting::compute_column_light
        │                                                   ▼ (accept по ревизии)
        │                         World::set_column_light (помечает чанки с изменившимся светом)
        │                                                   ▼
MeshScheduler::dispatch ──WorldJob::Mesh{NeighborhoodSnapshot}──▶ meshing::build_chunk_mesh
                                                            ▼ (accept по ревизии)
                                  Renderer::upload_chunk_mesh → ChunkPool (общие буферы)
                                                            ▼
                                  Renderer::render: frustum + occlusion → multi-draw
```

У клиента сгенерированный столбец сначала ждёт изменений игроков с сервера
(`RequestColumn` → `Column`, [multiplayer.md](multiplayer.md#столбцы-генерация-у-клиента-изменения-с-сервера)),
у сервера — с диска; изменения блоков потом приходят клиенту `BlockChanges`.

Параллельно: `LodStreamer` → `WorldJob::Lod(tile)` → `lod::build_tile` →
`Renderer::upload_lod_tile` ([lod.md](lod.md)); `WorldJob::FoliageTint` → карта оттенков
([renderer-textures.md](renderer-textures.md#карты-оттенков-травы-листвы-и-воды)).

Порядок внутри кадра — `State::update_world` в [`src/app/mod.rs`](../src/app/mod.rs), см.
[app.md](app.md#update_world--конвейер-мира-за-кадр).

## Бюджеты главного потока за кадр

| Константа (`app/mod.rs`) | Значение | Что ограничивает |
|----------------------|----------|------------------|
| `RESULTS_BUDGET` | 3 мс | Встраивание результатов `TaskPool` (`apply_task_results`) |
| `LIGHT_DISPATCH_BUDGET` | 1 мс | Пошаговый свет правок, сбор `LightRegion` и отправка света |
| `MESH_DISPATCH_BUDGET` | 2 мс | Сбор `NeighborhoodSnapshot` и отправка мешинга |

Плюс лимиты числа элементов за кадр: `DISPATCH_LIMIT` 1024 столбца света и 2048 чанков
мешинга (`nearest_first` отбирает ближайшие без полной сортировки).

## Инварианты

1. **Данные блоков — источник истины.** `World::chunks` (`Arc<Chunk>`) — единственное
   хранилище блоков. Меши (`ChunkMesh` → GPU), свет (`ColumnLight`), связность
   (`ChunkVisibility`), плитки LOD и карта — производные и пересоздаются.
2. **Изменение блоков — только через `World`.** `set_block`, `insert_chunk`,
   `insert_modified_chunk` сами помечают меши всех затронутых соседей (включая диагональные —
   AO) и свет: загрузка — 3×3 столбцов, правка — пошагово (`LightEdit`). Прямая запись в
   `Chunk` в обход `World` ломает пересчёт.
3. **Генерация — чистая функция.** `TerrainGenerator` зависит только от seed и координат;
   всё, что выступает за столбец (кроны, жилы, декор), считается и для соседей теми же
   чистыми функциями. На этом держится streaming, LOD и генерация у клиентов сервера —
   поэтому результат одинаков на всех платформах: `sin`/`cos`/`powf` только через `libm`
   (при входе клиент сверяет `TerrainGenerator::fingerprint`).
4. **Ревизии.** У каждой отправки света/мешинга — номер ревизии; принимается только
   последняя (`LightScheduler::accept`, `MeshScheduler::accept`). Устаревшие результаты
   отбрасываются молча.
5. **Меш — только при загруженных 8 соседях** (`ChunkStreamer::is_renderable`) и посчитанном
   свете столбца.
6. **Высота мира** — `WORLD_MIN_Y = -64 … WORLD_MAX_Y = 320` (384 блока, 24 секции).
   Циклы по высоте — через `WORLD_MIN_Y..WORLD_MAX_Y` или `MIN_CHUNK_Y..MAX_CHUNK_Y`.
7. **Ключи на диске.** В сохранения и шаблоны идут ключи блоков и предметов (имена
   констант, `registry.rs`), а не числовые ID: порядок `BLOCKS` и `ITEMS` можно менять,
   константы `BlockId` / `ItemId` — не переименовывать. Новые `TextureId` (слои) — только в
   конец. Изменение формата региона — новая `FORMAT_VERSION` и тест совместимости
   ([storage.md](storage.md)).
8. **GPU-контракты.** `FrameUniform` ↔ `struct Frame` в `frame.wgsl` (только дописывать в конец);
   `BlockVertex` ↔ распаковка в `block.wgsl`; константы, продублированные в WGSL, сверяют
   тесты ([shaders.md](shaders.md)).
9. **Цикл кадра без холостого хода.** С vsync — `ControlFlow::Wait` и `RedrawRequested`;
   без vsync — кадр из `about_to_wait`. При `Occluded` не рисовать
   ([app.md](app.md#цикл-кадра)).
10. **Правила игры — только на сервере.** Клиент меняет свой мир предсказанием и по
    сообщениям сервера; новая механика — в сервер и протокол (`PROTOCOL_VERSION` растёт при
    несовместимом изменении), не в `app::State` ([multiplayer.md](multiplayer.md#инварианты)).
    Сервер, протокол и общие правила не импортируют клиентские модули (`app`, `hud`, `menu`,
    `audio`, `renderer`, `settings`).
11. **Главный поток не генерирует, не мешит, не считает свет и не пишет файлы** — только
    раздаёт задачи `TaskPool` и встраивает результаты в пределах бюджетов (выше). Исключение —
    пошаговый свет правок блоков (доли миллисекунды на правку, в бюджете
    `LIGHT_DISPATCH_BUDGET`, остальное — в потоки). Поток на чанк не создавать.
12. **Флаги слоёв текстур** (оттенок, свечение, течение) — в `layer_flags` (группа 1,
    binding 2, до 256 слоёв), не в `FrameUniform` ([renderer-textures.md](renderer-textures.md)).
    Всё в мире добываемо: мелочь и трава — настоящие блоки, неломаемого декора нет.
13. **Меш чанка.** Непрозрачное — порции по сторонам (`SIDE_ORDER`) + вырезанное; сплошные
    грани кубов — упакованные квады (`PackedQuad` ↔ `quad_vertex` в `block.wgsl`). Текстура с
    прозрачными пикселями — в `TextureId::has_holes`, иначе просветы станут сплошными в тенях
    ([world-meshing.md](world-meshing.md)).
14. **Глубина и проходы мира.** Reversed-Z: очистка 0, сравнение `Greater`. Полупрозрачное —
    вторым проходом после копии кадра, с глубиной только для чтения; ничто во втором проходе
    не пишет глубину ([water.md](water.md)). С SSAO перед ними — проход глубины; отбрасывание
    пикселей чанков — только через `surface_color` (общая для `fs_depth` и `fs_main`)
    ([ssao.md](ssao.md)).
15. **Раскладка интерфейса** — одни функции для отрисовки и попадания клика (`hud.rs`,
    `menu.rs`, [ui.md](ui.md)).
16. **Лицензии ассетов.** Текстуры — Pixel Perfection (CC BY-SA 4.0), `assets/textures/LICENSE.md`
    сохранять; новые ассеты — только CC0 / CC BY / CC BY-SA ([renderer-textures.md](renderer-textures.md)).
17. **Производительность — по времени CPU/GPU** (F3, `--log-frames`, `bench_render`), а не по
    FPS: в окне macOS он упирается в частоту монитора ([testing-and-tools.md](testing-and-tools.md)).

## Координаты и единицы

- Блок — `IVec3` мировых координат. Чанк (секция 16³) — `ChunkPos(IVec3)` в чанках;
  `ChunkPos::split(block) -> (ChunkPos, local)` — с `div_euclid`, отрицательные координаты
  корректны.
- Столбец — `ColumnPos = IVec2 (cx, cz)`; `column_of(ChunkPos)`.
- Порядок блоков в чанке: индекс `(y * 16 + z) * 16 + x`.
- Вершины чанка — в 1/16 блока (`meshing::SUB`), относительно угла чанка; мировое смещение —
  per-instance атрибут из слота `ChunkPool`.
- Плитка LOD — `LodTile { level, pos }`, координаты вершин мировые (`f32`).
- Камера: `yaw = 0` смотрит вдоль −Z, положительный yaw — вправо; глубина обратная (reversed-Z).

## Версии зависимостей

`wgpu 30.0.1`, `winit 0.30.13`, `glam 0.34.1` — код пишется под эти версии
(см. [../AGENTS.md](../AGENTS.md)). В `glam 0.34` функции камеры — в
`glam::camera::rh::{view, proj::directx}`.
