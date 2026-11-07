# Streaming и пул задач

Загрузка и выгрузка столбцов вокруг камеры (у сервера — вокруг всех игроков), отправка
столбцов на свет и чанков на мешинг, приём результатов только последней ревизии, пул
рабочих потоков с приоритетами.

**Файлы:** [`src/streaming/mod.rs`](../src/streaming/mod.rs) (`ChunkStreamer`, ввод-вывод) ·
[`src/streaming/jobs.rs`](../src/streaming/jobs.rs) (`WorldJob`, `job_priority`, `spawn_world_tasks`) ·
[`src/streaming/light_scheduler.rs`](../src/streaming/light_scheduler.rs) ·
[`src/streaming/mesh_scheduler.rs`](../src/streaming/mesh_scheduler.rs) ·
[`src/streaming/lod.rs`](../src/streaming/lod.rs) (см. [lod.md](lod.md)) ·
[`src/tasks.rs`](../src/tasks.rs) (`TaskPool`)

**Связано:** [architecture.md](architecture.md) · [app.md](app.md#update_world--конвейер-мира-за-кадр) ·
[world-blocks-chunks.md](world-blocks-chunks.md) · [world-lighting.md](world-lighting.md) ·
[world-meshing.md](world-meshing.md) · [storage.md](storage.md) · [multiplayer.md](multiplayer.md)

## Задачи: `WorldJob` / `WorldJobResult` (`jobs.rs`)

| Задача | Вход | Работа в потоке | Результат |
|--------|------|-----------------|-----------|
| `Generate(column)` | `ColumnPos` | `generator.generate_column(cx, cz)` | `Generated { column, chunks }` |
| `Light { column, revision, region }` | `Box<LightRegion>` (ссылки `Arc<Chunk>` 3×3 столбцов) | `lighting::compute_column_light` | `Lit { column, revision, light }` |
| `Mesh { pos, revision, neighborhood, decor }` | `Box<NeighborhoodSnapshot>` (27 `Arc<Chunk>` + свет) | `snapshot.build()` → `build_chunk_mesh` (с масками `decor` — пластины растений); при `decor` — `build_decor`; `ChunkVisibility::of(center)` | `Meshed { pos, revision, mesh, decor }` |
| `Lod { tile, revision, edits }` | `LodTile`, сжатые правки на площади плитки | `lod::build_tile` | `Lod { tile, revision, mesh }` |
| `LodEdit { column, revision, chunks }` | все чанки столбца с правками (`Arc<Chunk>`) | `EditedColumn::from_chunks` | `LodEdit { column, revision, edit }` |
| `LodFar { column, revision, stored }` | изменённые чанки дальнего столбца с сервера | генерация столбца + `stored` → `EditedColumn::from_chunks` | `LodEdit { column, revision, edit }` |
| `FoliageTint(origin)` | угол карты (x, z) | `generator.climate_tint_maps(origin, 256, 4, 2.0)` (три слоя) | `FoliageTint { origin, pixels }` |

`WorldTasks = TaskPool<WorldJob, WorldJobResult>`. `spawn_world_tasks(generator)` — потоки
`world-N` по числу ядер минус одно (главному потоку нужно ядро).

### Приоритеты

`job_priority(job, center) = |column − center|² · 3 + rank` (меньше — раньше):
свет `rank 0` < мешинг `1` < генерация и LOD `2` на одном расстоянии — свет нужен мешу, меш
сразу даёт картинку. `FoliageTint` — расстояние 0, `rank 0`: без него трава нейтральная.
Для LOD расстояние считается от `tile.center_column()`.

## `TaskPool` (`tasks.rs`)

- Фиксированные потоки, общая очередь `BinaryHeap` под `Mutex` + `Condvar`; ключ
  `(priority, sequence)` — при равном приоритете FIFO.
- `submit(job, priority)`, `try_recv()` (не блокирует), `recv_timeout`.
- `reprioritize(|job| Option<u32>)` — пересчитать приоритеты ожидающих задач; `None` —
  отменить. Выполняющиеся задачи не трогаются.
- Рабочие потоки понижают себе QoS до «utility» (`pthread_set_qos_class_self_np`), иначе
  при занятых ядрах планировщик вытесняет главный поток посреди кадра.
- `Drop` — `shutdown`, очистка очереди, `join` всех потоков (выход из мира).

## `ChunkStreamer` (`mod.rs`)

Состояние: `loaded`, `requested` (заказано, не встроено), `centers` (первый — главный),
`awaiting_load` (сгенерировано, ждёт изменений игроков) и источник изменений `Source`:

- `Source::Disk` (сервер) — `saved_columns` (есть файл или запись в очереди),
  `pending_saves`, `reads` (прочитанное для клиентов) и свой `TaskPool<IoJob, IoResult>` из
  **одного** потока с одинаковым приоритетом — строгий FIFO: чтение после записи всегда
  видит записанное. `ChunkStreamer::new(view_distance, storage)`.
- `Source::Remote` (клиент сервера) — изменения приходят по сети, на диск ничего не пишется:
  `ChunkStreamer::remote(view_distance)`, очереди `requests` и `forgotten` для сообщений
  `RequestColumn`/`ForgetColumn` ([multiplayer.md](multiplayer.md#столбцы-генерация-у-клиента-изменения-с-сервера)).

### `update(world, tasks, camera_position)` — каждый кадр

`update` — это `update_around(world, tasks, &[camera_position])`; сервер зовёт
`update_around` с положениями всех игроков (пустой список выгружает всё).

1. `process_io` — встроить готовые чтения/записи.
2. Если столбцы центров не сменились — всё.
3. `unload_far_columns` — выгрузить столбцы дальше `view_distance + UNLOAD_MARGIN` (2) от
   **всех** центров:
   изменённые чанки всех выгружаемых столбцов уходят одной `IoJob::Save(Vec<…>)` (каждый
   регион перезаписывается один раз), свет столбца удаляется, соседние столбцы
   помечаются dirty (перестают быть отрисовываемыми — меши уберутся).
4. `tasks.reprioritize`: генерация вне предела выгрузки отменяется (и убирается из
   `requested`), свет и мешинг невыгруженных столбцов остаются, LOD и оттенки — всегда;
   приоритет — по ближайшему центру (`nearest_priority`).
5. Заказ `Generate` для всех столбцов кругов `dx² + dz² ≤ r²` вокруг центров, которых нет в
   `loaded` и `requested`.

### Загрузка столбца

```
WorldJobResult::Generated → on_generated(world, column, chunks)
  не заказан → выбросить
  Disk: есть файл (saved_columns) → awaiting_load; io: Load(column) → handle_io_result → finish_load
        нет файла → finish_load(generated, [])
  Remote: awaiting_load; requests ← column → (сервер) → on_remote_column → finish_load
finish_load:
  все центры ушли дальше предела выгрузки → выбросить (Remote: forgotten ← column)
  сгенерированные чанки, которых нет в сохранении → world.insert_chunk
  сохранённые → world.insert_modified_chunk  (чтобы попасть в следующую запись файла)
  Remote и сохранённые есть → edited ← все чанки столбца (world.chunk_arc), для LOD
  loaded.insert; mark_neighborhood_dirty (3×3 столбца)
```

Повреждённый файл — предупреждение и чистая генерация. Выгрузка столбца у `Remote` кладёт
его в `forgotten`, а изменённый (`World::remove_chunk` → признак правки) со всеми чанками — в
`edited`. `take_edited()` отдаёт их `LodStreamer::compress` ([lod.md](lod.md#lodstreamer));
у `Disk` (сервер) очереди нет.

### Чтение для клиентов сервера

`read_stored(column)`: нет в `saved_columns` — `false` (столбец как сгенерирован); иначе
`IoJob::Read` в ту же FIFO-очередь (после всех записей) и `true`; прочитанное отдаёт
`take_reads`. Сам столбец в мир сервера при этом не встраивается.

### Сохранение

- `save_loaded(world)` — одной пачкой поставить в очередь запись всех изменённых загруженных
  столбцов (автосохранение, без ожидания); `pending_saves` считает пачки.
- `WorldStorage::save_columns` пишет пачку, группируя по регионам ([storage.md](storage.md)).
- `flush(world)` — `save_loaded` и ждать все записи до `FLUSH_TIMEOUT` = 10 с (выход).
- Сохранение столбца перезаписывается **целиком** изменёнными чанками этого столбца — поэтому
  прочитанные с диска чанки вставляются как modified.

### Прочее

- `is_loaded(column)`; `is_renderable(column)` — загружены все 8 соседей (иначе на границе
  появились бы грани, которые закроет ещё не загруженный сосед).
- `center()` — главный центр, столбец камеры (по нему работают планировщики, LOD, декор).
- `set_view_distance` сбрасывает центры — следующий `update` пересчитает всё.
- `spawn_world_tasks_with(name, generator, threads)` — пул с заданным числом потоков
  (встроенный сервер — 2, `INTEGRATED_SERVER_THREADS`).

## `LightScheduler`

`dispatch(world, streamer, tasks, budget)`: сначала `world.apply_light_edits` — пошаговый
свет правок блоков в пределах того же бюджета ([world-lighting.md](world-lighting.md#пошаговое-обновление-relightrs));
затем столбцы из `world.light_dirty_by_distance(center,
1024)` (ближние первыми) → `mark_light_clean`; если столбец не `is_renderable` — пропуск
(загрузка соседа пометит его снова); иначе новая ревизия в `in_flight`,
`LightRegion::gather` (только `Arc`-ссылки — дёшево) и `submit`. Прерывается по бюджету.

`accept(column, revision)` — только если это последняя отправленная ревизия; `App`
дополнительно проверяет, что столбец всё ещё загружен.

## `MeshScheduler`

`dispatch(...) -> Vec<(ChunkPos, ChunkVisibility)>`: чанки из
`world.dirty_chunks_by_distance(center, 2048)` → `mark_clean`; затем:

- столбец не отрисовываемый или `meshing::has_no_faces` (воздух, замурованный камень) —
  меш не нужен: вернуть позицию для `remove_chunk_mesh` и связность для отсечения
  (`ChunkVisibility::of(chunk)` для отрисовываемого, иначе `ALL`);
- нет света столбца — пропуск: когда свет придёт, `set_column_light` пометит чанк снова;
- иначе ревизия, `NeighborhoodSnapshot::gather` (27 `Arc` + свет), маски пикселей
  `decor` (`Arc<PixelMasks>` из `MeshScheduler::new`) — только при
  `|column − center|² ≤ DECOR_RADIUS²`, `submit`.

`accept(pos, revision)` — как у света.

## Инварианты

- Только `LightScheduler` и `MeshScheduler` отправляют свет и мешинг; только `ChunkStreamer`
  заказывает генерацию; только `LodStreamer` — плитки.
- Меш строится только при посчитанном свете столбца и загруженных 8 соседях.
- Главный поток собирает только ссылки (`Arc<Chunk>`); копии 18³ и регионы строит рабочий поток.
  Запись блока при живой ссылке копирует чанк (`Arc::make_mut`) — снимки согласованы.
- Принимается только последняя ревизия; устаревшее отбрасывается без ошибок.

## Как сделать

- **Новый вид фоновой работы**: вариант в `WorldJob` и `WorldJobResult`, ветка в замыкании
  `spawn_world_tasks`, приоритет в `job_priority`, решение об отмене в
  `ChunkStreamer::update` (`reprioritize`), приём в `App::apply_task_results` и в
  `bench_streaming_frames` (там `match` по результатам).
- **Изменить радиус выгрузки** — `UNLOAD_MARGIN`; учесть `occlusion::GRID_SIDE` (кольцевая
  сетка 128 столбцов рассчитана на `VIEW_DISTANCE_RANGE.1 + UNLOAD_MARGIN` = 34).

## Тесты и замеры

- `loads_circle_around_camera`, `unloads_far_columns_and_their_chunks`,
  `player_edits_survive_unload_and_reload`, `edits_from_earlier_session_are_kept_with_new_edits`,
  `light_is_computed_only_for_columns_with_loaded_neighbors`, `mesh_results_follow_latest_revision`.
- `tasks.rs`: `runs_all_jobs`, `lower_priority_value_runs_first`, `reprioritize_reorders_and_cancels`.
- `cargo test --release bench_streaming_frames -- --ignored --nocapture` (`VIEW_DISTANCE=N`,
  по умолчанию 32) — загрузка мира по кадрам с теми же бюджетами, что в игре: время загрузки
  (цель ≤ 1.5 с), p99 главного потока (≤ 7 мс), память (≤ 100 МБ), догрузка после сдвига на 8 столбцов.
