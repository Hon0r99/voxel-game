# Приложение: запуск, режимы, цикл кадра

Точка входа, переходы между главным меню и миром, кадр игры и всё, что главный поток делает
за кадр.

**Файлы:** [`src/main.rs`](../src/main.rs) · [`src/app.rs`](../src/app.rs) ·
[`src/input.rs`](../src/input.rs) · [`src/settings.rs`](../src/settings.rs) ·
[`src/frame_stats.rs`](../src/frame_stats.rs)

**Связано:** [architecture.md](architecture.md) · [streaming.md](streaming.md) ·
[renderer.md](renderer.md) · [ui.md](ui.md) · [simulation.md](simulation.md) ·
[gameplay.md](gameplay.md) · [storage.md](storage.md)

## Аргументы командной строки (`main.rs`)

| Аргумент | Действие |
|----------|----------|
| `--world <имя>` | Открыть `saves/<имя>` сразу, без меню (seed по умолчанию `DEFAULT_SEED` = 42) |
| `--seed <u64>` | Открыть мир сразу; без `--world` мир называется `seed-<seed>`. У существующего мира seed берётся из `world.meta` (с предупреждением, если отличается) |
| `--creative` | Начать/продолжить в творческом режиме |
| `--vsync on\|off` | Важнее значения из `settings.cfg` |
| `--log-frames` | Раз в секунду в лог: FPS, CPU/GPU, разбивка CPU по фазам, чанки, треугольники |
| `--exit-after <сек>` | Выйти (с сохранением) — для автоматических замеров |

Без `--world`/`--seed` игра открывается главным меню. Каталог сохранений — `saves/`
(`SAVES_DIR`) относительно рабочего каталога; настройки — `settings.cfg` рядом.

## Структура `App`

```
App { options: AppOptions, mode: Option<Mode>, started }
Mode::Menu(Box<MenuMode>)  — главное меню над небом (камера медленно вращается)
Mode::Game(Box<State>)     — открытый мир
Shell { window, renderer, settings, audio, cursor_position, occluded }  — живёт всё время
```

- `ApplicationHandler::resumed` создаёт `Shell` (окно 1280×800, `Renderer::new` через
  `pollster::block_on`) и сразу `State::new` (если мир из командной строки) или `MenuMode::new`.
- `enter_world(launch)`: `MenuMode` отдаёт `Shell` в `State::new`.
- `leave_world()`: `State::save` → `State::into_shell` (мир, `TaskPool` и поток I/O
  закрываются при drop) → `MenuMode::new` (`Renderer::clear_world` — убрать меши, LOD,
  оттенки, спрайты).
- `exiting` — сохранение мира при закрытии окна.
- `device_event` — движение мыши (`MouseMotion`) в `InputState`, только при захваченном курсоре.

`MenuMode` рисует кадры только по `RedrawRequested`; время суток стоит (`DAY_LENGTH · 0.43`).
Подробно о меню — [ui.md](ui.md#главное-меню-menurs).

## `State::new` — открытие мира

1. `WorldStorage::open(dir)`, `Containers::deserialize(load_containers)`, `load_meta`.
2. Seed — из `world.meta`, если есть, иначе из `WorldLaunch`.
3. `TerrainGenerator::new(seed)` в `Arc`, `spawn_world_tasks(generator)` — пул рабочих потоков.
4. Игрок, камера, режим, инвентарь, здоровье, время, точка возрождения — из метаданных;
   для нового мира — `generator.spawn_point()` (ближайшая к началу суша не в горах).
5. `ChunkStreamer::new(view_distance, storage)`, `LodStreamer::new(0)`, планировщики.
6. `apply_view_distance()` — туман, `z_far`, радиусы streaming/рендера/LOD.
7. Новый мир сразу пишет `world.meta` (чтобы в списке миров был seed и режим).

## Цикл кадра

```
about_to_wait:
  exit_after истёк → exit
  окно закрыто (occluded) → ControlFlow::Wait, ничего не рисуем
  Game без vsync и без retry → state.redraw(); ControlFlow::Poll
  retry_at в будущем → WaitUntil(retry_at); наступил → request_redraw
  иначе → Wait
window_event(RedrawRequested) → redraw()
```

- С vsync кадры идут по `RedrawRequested` (на macOS его доставляет цикл отображения AppKit
  с частотой монитора); после успешного кадра `redraw` сам вызывает `request_redraw`.
- Без vsync — кадр прямо из `about_to_wait` (`PresentMode::AutoNoVsync`).
- `FrameOutcome::Unavailable` (поверхность недоступна, а `Occluded` не пришёл) — повтор через
  `UNAVAILABLE_RETRY` = 100 мс, без холостого цикла.
- **Нельзя** возвращать `ControlFlow::Poll` с безусловным `request_redraw`: при закрытом окне
  это 100 % ядра.

FPS в окне на macOS ограничен частотой монитора даже без vsync — нагрузку смотреть по
CPU/GPU-времени (F3 или `--log-frames`).

## `State::redraw` — один кадр

| Фаза (`phases`) | Что происходит |
|-----------------|----------------|
| симуляция | `apply_mouse_look`; если не пауза: часы (`clock.advance`, кроме `time_frozen`), печи (`update_containers`); если столбец под игроком загружен и не смерть — `player.update`, шаги, `update_vitals`; `update_entities`, `update_mobs`. `dt` ограничен `MAX_FRAME_DT` = 0.1 с |
| мир | камера = глаза игрока; под водой? (звук всплеска); `update_haze`; `set_atmosphere`; `update_world`; `autosave` |
| интерфейс | `raycast` (`REACH` = 6) → `target`; `update_mining`; спрайты предметов, модели мобов, контур; `build_ui` |
| отрисовка | `set_occlusion_enabled` (выключено, если камера внутри непрозрачного блока); `renderer.render(&camera)` без ожидания поверхности |

После кадра — `FrameStats::record` (раз в секунду `FrameSummary`), при `--log-frames` — строка
лога, обновление `world_memory`.

## `update_world` — конвейер мира за кадр

```
streamer.update(world, tasks, camera.position)     // I/O-результаты, выгрузка, заказ столбцов
request_decor()                                    // радиус травяного декора при смене столбца
request_foliage_tint()                             // карта оттенков при отходе на 1/4 стороны
lod.update(streamer.center(), tasks) → remove_lod_tile(...)
renderer.set_lod_clip(центр, (view_distance − 1.5) · 16)
apply_task_results()                               // до RESULTS_BUDGET = 3 мс
light_scheduler.dispatch(..., LIGHT_DISPATCH_BUDGET = 1 мс)
mesh_scheduler.dispatch(..., MESH_DISPATCH_BUDGET = 2 мс) → remove_chunk_mesh + set_chunk_visibility
```

`apply_task_results` разбирает `WorldJobResult`:

| Результат | Куда |
|-----------|------|
| `Generated { column, chunks }` | `streamer.on_generated` |
| `Lit { column, revision, light }` | `light_scheduler.accept` и столбец загружен → `world.set_column_light` |
| `Meshed { pos, revision, mesh, decor }` | `mesh_scheduler.accept` → `renderer.upload_chunk_mesh` |
| `Lod { tile, mesh }` | `lod.accept` → `renderer.upload_lod_tile` |
| `FoliageTint { origin, pixels }` | если это последний заказанный угол → `renderer.set_biome_tint` |

Когда очередь столбцов, света и мешинга впервые пуста, в лог пишется «Начальная область
загружена» со временем загрузки.

## `apply_view_distance`

Вызывается при открытии мира и смене дальности в настройках:

- туман: `fog_end = FAR_TERRAIN_RADIUS · 16 · 0.95` (край дальнего рельефа, ~3.9 км),
  `fog_start = fog_end / 4`; `camera.z_far = fog_end · 1.5`;
- `streamer.set_view_distance`, `renderer.set_view_distance` (радиус обхода отсечения),
  `lod.set_inner_radius(view_distance − 2)`.

## Ввод (`input.rs`, обработчики в `app.rs`)

`InputState` хранит нажатые WASD/Space/Shift/Control и накопленное движение мыши;
`movement()` → `MovementInput` (физика не знает о winit); `apply_mouse_look` поворачивает
камеру (`MOUSE_SENSITIVITY` 0.0025 × множитель настроек), `reset` — при потере фокуса.

`State::on_key` — глобальные клавиши по экрану (`Screen`):

| Клавиша | Экран | Действие |
|---------|-------|----------|
| Esc | Playing → Paused, другие → Playing (кроме Dead) |
| E | Playing ↔ Inventory |
| F3 | любой | отладочный оверлей |
| M | Playing (творческий) / Map | открыть / закрыть карту мира |
| P | Map | сохранить карту в PNG в папку мира |
| 1–9, колесо | Playing | слот хотбара (Control + колесо в полёте — скорость полёта 2–200) |
| F | Playing, творческий | полёт |
| Q | Playing | выбросить предмет |
| F4 | Playing | выживание ↔ творческий |

`creative_key` (только творческий): двойной пробел (`DOUBLE_TAP` 300 мс) — полёт, N — сквозь
стены, T — следующая часть суток, G — остановить время, H — на поверхность.

Мышь (`on_mouse_button`): в игре ЛКМ — удар моба (`attack_mob`, если моб ближе блока),
в творческом — мгновенное ломание, в выживании — удержание добычи (`attack_held` →
`update_mining`); ПКМ — `use_item` (кровать, сундук/печь, верстак, еда, иначе
`place_block`); СКМ — взять блок. В инвентаре клик идёт в `hud::inventory_target`.
Подробно о правилах — [gameplay.md](gameplay.md).

## Сохранение

- `save()` — при выходе в меню и закрытии: закрыть инвентарь (вернуть предметы),
  `streamer.flush(world)` (ждёт записи до 10 с), `save_meta()`.
- `autosave()` — каждые `AUTOSAVE_INTERVAL` = 60 с: `streamer.save_loaded` (без ожидания) и
  `save_meta()`.
- `save_meta()` пишет `WorldMeta` и `containers.txt`. Формат — [storage.md](storage.md).

## Атмосфера и дымка

- `update_haze(dt)`: раз в `HAZE_SAMPLE_PERIOD` = 0.5 с берётся `generator.biome_at(камера)`,
  его `Biome::haze()` — цель; текущая дымка экспоненциально догоняет цель (несколько секунд).
- `Atmosphere`: цвет неба × цвет дымки, `daylight`, `time`, `sun_angle`, `underwater`,
  `haze_density`, `held_light` (свечение блока в руке). См.
  [renderer-atmosphere-post.md](renderer-atmosphere-post.md).

## Карта мира (творческий режим)

`open_map` → `request_map`: поток `map` строит `map::render(generator, MapView)`
(`MAP_SIZE` = 512 пикселей, масштаб `map_scale` 1–32 блока на пиксель, колесо — ×2/÷2).
`poll_map` забирает готовую картинку в `renderer.set_map_image`. Клик — телепорт
(`teleport_on_map`, над рельефом +3, включается полёт). Раскладка — `hud::map_rect`/`map_pixel`.

## Настройки (`settings.rs`)

`Settings { view_distance (12; 4–32), fov (70; 50–110), sensitivity (1.0; 0.25–3.0, шаг 0.25), vsync (true) }`,
файл `settings.cfg` (`ключ=значение`, неизвестные ключи игнорируются). Изменение — через
`SettingChange` (`ViewDistance(±n)`, `Fov(±n)`, `Sensitivity(±n)`, `ToggleVsync`) из паузы или меню;
`State::apply_pause_action` применяет его (дальность → `apply_view_distance`, vsync →
`renderer.set_vsync`).

## Отладочный оверлей (F3)

`State::overlay_lines`: мир и seed; `generator.describe` (биом, высота, вода, климат);
FPS, кадр, CPU, GPU, ожидание поверхности (раз в секунду из `FrameSummary`); видимые/все
чанки, скрытые отсечением, время обхода, треугольники; столбцы загружено/в очереди, плиток
LOD; память блоков и света; координаты, режим; блок под прицелом.

## Как сделать

- **Новая клавиша** — `State::on_key` (глобальная или по экрану) или `creative_key`;
  удерживаемая — в `InputState::process_key` + поле `MovementInput`.
- **Новая фаза кадра** — внутри `redraw`; тяжёлое — в `WorldJob` ([streaming.md](streaming.md)).
- **Новая настройка** — поле в `Settings` (+ parse/serialize/clamp), вариант `SettingChange`,
  строка в `hud::settings_rows`, применение в `apply_pause_action` и `MenuMode::window_event`.
- **Новое поле в сохранении** — `WorldMeta` + `save_meta`/`parse_meta` ([storage.md](storage.md)).
