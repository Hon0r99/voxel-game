# Приложение: запуск, режимы, цикл кадра

Точка входа, переходы между главным меню и миром, кадр игры и всё, что главный поток делает
за кадр. Игра в мире — клиент сервера ([multiplayer.md](multiplayer.md)): одиночная игра
запускает встроенный сервер, сетевая подключается к чужому.

**Файлы:** [`src/main.rs`](../src/main.rs) · [`src/app/mod.rs`](../src/app/mod.rs) (`App`, `State`, цикл кадра) ·
[`input.rs`](../src/app/input.rs) (ввод в мире) · [`menu_mode.rs`](../src/app/menu_mode.rs) (главное меню) ·
[`map_screen.rs`](../src/app/map_screen.rs) (экран карты) · [`chat.rs`](../src/app/chat.rs) ·
[`effects.rs`](../src/app/effects.rs) (руки, модели, частицы, звуки) · [`overlay.rs`](../src/app/overlay.rs) (F3) ·
[`src/app/remote.rs`](../src/app/remote.rs) (сообщения сервера) ·
[`src/input.rs`](../src/input.rs) · [`src/settings.rs`](../src/settings.rs) ·
[`src/frame_stats.rs`](../src/frame_stats.rs)

**Связано:** [architecture.md](architecture.md) · [streaming.md](streaming.md) ·
[renderer.md](renderer.md) · [ui.md](ui.md) · [simulation.md](simulation.md) ·
[gameplay.md](gameplay.md) · [storage.md](storage.md) · [multiplayer.md](multiplayer.md)

## Аргументы командной строки (`main.rs`)

| Аргумент | Действие |
|----------|----------|
| `--world <имя>` | Открыть `saves/<имя>` сразу, без меню (seed по умолчанию `DEFAULT_SEED` = 42) |
| `--seed <u64>` | Открыть мир сразу; без `--world` мир называется `seed-<seed>`. У существующего мира seed берётся из `world.json` (с предупреждением, если отличается) |
| `--creative` | Начать/продолжить в творческом режиме |
| `--connect <адрес>` | Сразу войти на сервер (`хост` или `хост:порт`, порт по умолчанию 24680); не вышло — меню «Сетевая игра» с причиной |
| `--name <имя>` | Имя игрока вместо `player_name` из настроек |
| `--server` | Выделенный сервер без окна (`run_dedicated_server`): `--world <имя>` (по умолчанию `server`), `--seed`, `--port`, `--creative`; остановка — `stop` или Ctrl-C |
| `--vsync on\|off` | Важнее значения из `settings.cfg` |
| `--log-frames` | Раз в секунду в лог: FPS и запас, CPU/GPU, GPU по участкам кадра, разбивка CPU по фазам, чанки, треугольники |
| `--exit-after <сек>` | Выйти (с сохранением) — для автоматических замеров |
| `--dev` | Режим разработчика: команды в чате; без `--world` — плоская мастерская `saves/workshop` в творческом ([structures.md](structures.md)) |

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
- `enter_world(launch)`: `MenuMode` отдаёт `Shell` в `State::new` (одиночная игра).
- `join_server(address, name)`: адрес и имя — в настройки, `State::connect`; ошибка —
  `MenuMode` с `Menu::show_join_error`.
- `leave_world()`: `State::save` → `State::into_shell` (мир, `TaskPool` закрываются при drop)
  → `MenuMode::new` (`Renderer::clear_world` — убрать меши, LOD, оттенки, предметы); если сервер
  отключил игрока (`NetSession::disconnected`) — меню показывает причину.
- `exiting` — `State::save` при закрытии окна.
- `device_event` — движение мыши (`MouseMotion`) в `InputState`, только при захваченном курсоре.

`MenuMode` рисует кадры только по `RedrawRequested`; время суток стоит (`DAY_LENGTH · 0.43`).
Подробно о меню — [ui.md](ui.md#главное-меню-menurs).

## Поля `State`

Часто нужное всем фазам кадра — прямо в `State`: `window`, `renderer`, `world`, `camera`,
`player`, `gameplay`, `screen`, `audio`, `settings`, погода, частицы, сущности, добыча.
Остальное сгруппировано, и группа описана в файле, который ею занимается:

| Поле | Тип (файл) | Что внутри |
|------|------------|------------|
| `streaming` | `Streaming` (`mod.rs`) | `ChunkStreamer`, планировщики света и мешей, `LodStreamer`, пул задач, декор, карта оттенков, начальная загрузка |
| `net` | `NetSession` (`remote.rs`) | `ClientLink`, свой номер и другие игроки, `seq`/`acked`/`predicted`, перенос, падение для сервера, `disconnected` |
| `chat` | `Chat` (`chat.rs`) | `messages`, набираемое `input` |
| `map` | `MapScreen` (`map_screen.rs`) | каталог PNG, масштаб, показанная и строящаяся картинка |
| `effects` | `Effects` (`effects.rs`) | случайность косметики, затемнение после сна, вспышка урона, шаги, всплеск, замахи и шаги других игроков, вспышки и покой мобов |
| `surroundings` | `Surroundings` (`effects.rs`) | дымка, звуковой фон и северное сияние биома под камерой |
| `debug` | `DebugToggles` (`overlay.rs`) | F3, F1, F5–F8, подсветка LOD |
| `stats` | `FrameTiming` (`overlay.rs`) | `FrameStats`, сводка, память мира, фазы кадра, статистика рендера |

Новое состояние клиента кладётся в подходящую группу (или новую группу в своём файле), а не
отдельным полем в `State`; состояние мира и игрока, которым распоряжается сервер, — в сервер
и протокол ([multiplayer.md](multiplayer.md)).

## Вход в мир

- `State::new(shell, launch)` — одиночная игра: `ServerHandle::start` (каталог мира, seed,
  `--creative`, хозяин — `settings.player_name`, `INTEGRATED_SERVER_THREADS` = 2 потока
  генерации), `connect_local`, `remote::handshake` → `Welcome`, затем `join`.
- Сетевая игра (меню или `--connect`): `App::connect` открывает меню с экраном
  «Подключение…» (`Menu::show_connecting`) и запускает `PendingJoin::start` — `tcp::connect`
  (до 5 с) и `handshake` (до 30 с) в потоке `net-connect`, окно не замирает. `about_to_wait`
  опрашивает `PendingJoin::poll` (свёрнутое меню просыпается раз в
  `OCCLUDED_NETWORK_PERIOD`); итог забирает `App::finish_join` → `State::enter_server`:
  сверка `TerrainGenerator::fingerprint` с сервером, затем `join`; ошибка — экран сетевой игры
  с причиной. «Отмена» или Esc (`MenuRequest::CancelJoin`) бросает `PendingJoin` — поток
  доделает своё, и соединение закроется вместе с его `ClientLink`.
- `State::join(shell, link, welcome, server, map_dir)`: `TerrainGenerator::new(seed)`,
  `spawn_world_tasks` (свой пул клиента), игрок, камера, режим, инвентарь, здоровье, время,
  погода — из `Welcome`; `ChunkStreamer::remote(view_distance)`, `LodStreamer`, планировщики;
  `apply_view_distance()` — радиусы streaming и рендера, затем `apply_lod()` (кольца LOD,
  полоса перехода, туман, `z_far`).

Seed, точку возрождения и сохранения мира ведёт сервер ([multiplayer.md](multiplayer.md)).
Картинки карты одиночной игры — в каталог мира, сетевой — в `maps/`.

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

| Фаза (`FrameTiming::phases`) | Что происходит |
|-----------------|----------------|
| симуляция | `apply_mouse_look`; `poll_server` (сообщения сервера, снимок сущностей на кадр); если не пауза: часы идут между снимками сервера (кроме `time_frozen`), `weather_view.update` (молния — из события сервера); в кровати — затемнение, движение просит сервер поднять (`leave_bed`); иначе, если столбец под игроком загружен и не смерть, — `player.update`, шаги, `land` (пыль, звук, высота падения для сервера); вспышка урона гаснет, сердечки над влюблёнными, частицы; `send_move_if_due`. `dt` ограничен `MAX_FRAME_DT` = 0.1 с |
| мир | камера = глаза игрока плюс покачивание шага (`Hand::view_bob`: вниз на каждую ногу и чуть вбок, в такт руке; в кровати — без него); под водой? (звук всплеска); `update_haze`; `set_atmosphere` (небо и свет с тучами — `sky_color()`, `daylight()`); `set_weather` (полосы осадков); `update_world` |
| интерфейс | `raycast` (`gameplay::REACH` = 6) → `target`; `update_mining`; трещины, выпавшие предметы и предметы в руках (`set_items`: `dropped_items`, `held_items`, `hand_items`), модели мобов и других игроков (`models`), контур; `build_ui` (имена над головами, чат) |
| отрисовка | `set_occlusion_enabled` (выключено, если камера внутри непрозрачного блока); `renderer.render(&camera)` без ожидания поверхности |

После кадра — `FrameStats::record` (раз в секунду `FrameSummary`), при `--log-frames` — строка
лога, обновление `stats.world_memory`.

## `update_world` — конвейер мира за кадр

```
streamer.update(world, tasks, camera.position)     // I/O-результаты, выгрузка, заказ столбцов
request_decor()                                    // радиус декора и пластин растений при смене столбца
request_foliage_tint()                             // карта оттенков при отходе на 1/4 стороны
lod.update(streamer.center(), tasks) → remove_lod_tile(...)   // только плитки, чьё место уже закрыто
streamer.take_edited() → lod.compress(...)                     // столбцы с правками — в дальний рельеф
renderer.set_lod_clip(центр, edge (или ∞ без LOD), blend)     // lod_blend(settings)
apply_task_results()                               // до RESULTS_BUDGET = 3 мс
send_column_requests()                             // RequestColumn / ForgetColumn серверу
light_scheduler.dispatch(..., LIGHT_DISPATCH_BUDGET = 1 мс)
mesh_scheduler.dispatch(..., MESH_DISPATCH_BUDGET = 2 мс) → remove_chunk_mesh + set_chunk_visibility
```

`apply_task_results` разбирает `WorldJobResult`:

| Результат | Куда |
|-----------|------|
| `Generated { column, chunks }` | `streamer.on_generated` |
| `Lit { column, revision, light }` | `light_scheduler.accept` и столбец загружен → `world.set_column_light` |
| `Meshed { pos, revision, mesh, decor }` | `mesh_scheduler.accept` → `renderer.upload_chunk_mesh` |
| `Lod { tile, revision, mesh }` | `lod.accept(tile, revision)` → `renderer.upload_lod_tile` |
| `LodEdit { column, revision, edit }` (и от `LodFar`) | `lod.accept_edit` → плитки на площади столбца заново |
| `FoliageTint { origin, pixels }` | если это последний заказанный угол → `renderer.set_biome_tint` |

Когда очередь столбцов, света и мешинга впервые пуста, в лог пишется «Начальная область
загружена» со временем загрузки.

## `apply_view_distance` и `apply_lod`

- `apply_view_distance` — при открытии мира и смене дальности: `streamer.set_view_distance`,
  `renderer.set_view_distance` (радиус обхода отсечения), затем `apply_lod`.
- `apply_lod` — также при смене `lod_horizon`/`lod_detail`/`lod_blend`:
  - `(edge, blend) = lod_blend(settings)`: край чанков `chunk_edge = (view_distance − 1.75) · 16`
    и полоса перехода `lod_blend · 16` (не больше `edge − 16`);
  - `lod.configure(LodReach::new(edge, blend, shadow_tiles), settings.lod_rings())` — плитки с
    начала полосы перехода, а с «Тени: высокие» и под чанками (`renderer.set_shadow_tiles`,
    [lod.md](lod.md#плитки-под-чанками-для-теней)); также при смене «Теней»;
  - туман: с дальним рельефом — до `horizon · 16 · 0.95`, начало с четверти; без него — от
    `0.6 · edge` до `edge + 8`; `camera.z_far = fog_end · 1.5`.

Подробно — [lod.md](lod.md).

## Ввод (`input.rs`, обработчики в `app/input.rs`)

`InputState` хранит нажатые WASD/Space/Shift/Control и накопленное движение мыши;
`movement()` → `MovementInput` (физика не знает о winit); `apply_mouse_look` поворачивает
камеру (`MOUSE_SENSITIVITY` 0.0025 × множитель настроек), `reset` — при потере фокуса.

`State::on_key` — глобальные клавиши по экрану (`Screen`):

| Клавиша | Экран | Действие |
|---------|-------|----------|
| WASD, Space, Control | Playing | движение, прыжок (в воде — всплыть), бег — через `InputState`, не `on_key` |
| Esc | Playing → Paused, другие → Playing (кроме Dead) |
| E | Playing ↔ Inventory |
| Enter | Playing → Chat (на экране чата: Enter — отправить, Backspace, Esc — отмена; ввод — `chat_key`) |
| F1 | любой | спрятать интерфейс, прицел и руку (в игре; паузу, инвентарь и чат — нет) |
| F3 | любой | отладочный оверлей |
| M | Playing / Map | открыть / закрыть карту мира (в выживании — только разведанное) |
| P | Map | сохранить карту в PNG в папку мира |
| 1–9, колесо | Playing | слот хотбара (Control + колесо в полёте — скорость полёта 2–200) |
| F | Playing, творческий | полёт |
| Q | Playing | выбросить предмет (`Action::Throw`) |
| F4 | Playing | выживание ↔ творческий (`Action::ToggleMode`, решает сервер) |
| F5 | любой | отладка: режим отображения чанков (`DebugView`: нормали с рельефом, AO, свет неба, свет блоков, освещение, материалы — гладкость красным и высота зелёным, чанки) |
| F6 | любой | отладка: каркас чанков (`renderer.set_wireframe`; нужна `POLYGON_MODE_LINE`) |
| F7 | любой | отладка: границы чанков вокруг камеры |
| F8 | любой | отладка: пауза загрузки мира (`ChunkStreamer`, LOD, декор, оттенки не обновляются) |

`creative_key` (только творческий): двойной пробел (`DOUBLE_TAP` 300 мс) — полёт, N — сквозь
стены, H — на поверхность, L — подсветка уровней дальнего рельефа
(`renderer.set_lod_highlight`) — у себя; T — следующая часть суток, G — остановить время,
R — следующая погода — команды серверу (`Action::Creative`), подсказку присылает он.

Мышь (`on_mouse_button`): в игре ЛКМ — удар моба (`attack_mob`, если моб ближе блока),
в творческом — мгновенное ломание, в выживании — удержание добычи (`attack_held` →
`update_mining`); ПКМ — `use_item` (кормление, `Action::Use`; по `gameplay::block_use` окно сундука или
верстака — сразу, обычный блок — сразу, `predict_place`); СКМ — взять блок. В инвентаре клик идёт в
`hud::inventory_target`, применяется у себя и уходит серверу. Правила —
[gameplay.md](gameplay.md), что решает сервер и как работает предсказание —
[multiplayer.md](multiplayer.md#действия-и-предсказание).

## Сохранение

Мир сохраняет сервер ([storage.md](storage.md#когда-пишется)). `State::save()` — при выходе в
меню и закрытии: закрыть инвентарь, отправить последнее положение, остановить встроенный
сервер (`ServerHandle::stop` ждёт записи мира). У сетевой игры сервер чужой — клиент только
отключается.

## Пауза и свёрнутое окно

`sync_pause` сообщает серверу паузу (`Screen::Paused` или окно закрыто): одиночная игра
стоит, сетевая — нет, пока в паузе не все. Свёрнутое окно кадры не рисует, но `about_to_wait`
раз в `OCCLUDED_NETWORK_PERIOD` = 100 мс зовёт `network_idle` (сообщения сервера, своё
положение). Меню паузы своего мира — кнопка «Открыть для сети» (`open_to_network`, адрес
для друзей — `tcp::local_address`), затем строка с адресом.

## Атмосфера и дымка

- `update_haze(dt)`: раз в `HAZE_SAMPLE_PERIOD` = 0.5 с берётся `generator.biome_at(камера)`,
  его `Biome::haze()` — цель; текущая дымка экспоненциально догоняет цель (несколько секунд).
  Там же — `Biome::precipitation()` для осадков у игрока ([weather.md](weather.md)).
- `Atmosphere`: цвет неба × цвет дымки, `daylight`, `time`, `sun_angle`, `underwater`,
  `haze_density`, `mist` (туманное утро), `held_light` (свечение блока в руке), `held_falloff` (фонарь светит дальше). См.
  [renderer-atmosphere-post.md](renderer-atmosphere-post.md).

## Карта мира

`open_map` → `request_map`: поток `map` строит `map::render(generator, MapView, fog)`
(`MAP_SIZE` = 512 пикселей, масштаб `MapScreen::scale` 1–32 блока на пиксель, колесо — ×2/÷2).
`poll_map` забирает готовую картинку в `renderer.set_map_image`. Раскладка —
`hud::map_rect`/`map_pixel`.

- Творческий режим: видно всё (`fog = None`), клик — телепорт (`teleport_on_map`, над
  рельефом +3, включается полёт).
- Выживание: `fog` — копия `MapScreen::exploration` (разведанное с сервера,
  `ServerMessage::Explored`, [multiplayer.md](multiplayer.md#разведка-карты)); неразведанное —
  туман, подпись под курсором — «не разведано» (`map_hover`). Пришли новые области при
  открытой карте — `MapScreen::stale`, картинка перестраивается, когда готова прежняя.
- Метки (`map_marks` → `hud::MapMark`): общие флажки и костры-стоянки (`MapScreen::marks`, из
  `ServerMessage::Marks`), кровать, стоянка спальника и место последней смерти — из
  `PlayerState::bed` / `camp` / `death` (`MapScreen::bed`, `camp`, `death`); значки
  построек — в самой картинке ([world-generation.md](world-generation.md#карта-мира-maprs)).
- ПКМ по карте (`toggle_map_flag`): флажок ближе `FLAG_PICK` = 5 пикселей картинки
  убирается (`Action::RemoveMark`), иначе ставится новый (`Action::AddMark`) — в любом режиме.
  Флажок виден и в мире — метка-столб из огоньков над его столбцом
  ([particles.md](particles.md#симуляция-particles)).
- Подпись флажка: новый флажок сразу открывает набор (`MapScreen::editing`), Enter над
  флажком (`edit_hovered_flag`) — правка прежней подписи. Пока идёт набор, клавиши идут в
  `map_label_key` (как в чате: буквы с глифом, до `MAX_MARK_LABEL` = 24 символов); Enter —
  `ClientMessage::LabelMark` (пустая подпись убирает прежнюю), Esc — бросить. Подписи
  (`map_labels` → `hud::MapLabel`) — справа от флажка на тёмной плашке, набираемая — жёлтая
  с курсором.

## Настройки (`settings.rs`)

| Поле | По умолчанию | Диапазон |
|------|--------------|----------|
| `view_distance` | 12 | 4–32 столбца |
| `fov` | 70 | 50–110° |
| `sensitivity` | 1.0 | 0.25–3.0, шаг 0.25 |
| `vsync` | true | |
| `lod_horizon` | 4 км | `LOD_HORIZONS` = 0 (выкл), 1, 2, 4, 8 |
| `lod_detail` | 2 | 1–3 (кольцо нулевого уровня 8/16/24 столбца) |
| `lod_blend` | 2 чанка | 0–4 (0 — резкий край) |
| `antialiasing` | false | FXAA (+0.7 мс в 5K) |
| `materials` | true | «Материалы»: рельеф пикселей у кладки, дерева и руд, блеск по гладкости и намокание по пористости, также у LOD (`RenderQuality::materials`, [renderer-textures.md](renderer-textures.md#карты-материалов-material_mapsrs)); ≈ +0.1 мс в 5K |
| `gi` | 0 | «Непрямой свет»: выкл / низкий / средний / высокий; экспериментальная локальная трассировка ([описание](renderer-atmosphere-post.md#локальное-непрямое-освещение-gi)) |
| `water_reflections` | 1 | «Отражения»: 0 — небо, 1 — экранные, 2 — мир (экранные, а при промахе — луч по сетке блоков вокруг камеры), 3 — лучи (то же аппаратными лучами по TLAS, дальше и точнее; без ray query — как «мир») → `RenderQuality::reflections` ([water.md](water.md#отражения-мир)) |
| `volumetric_light` | 0 | «Объёмный свет»: выкл / низкий / средний / высокий; рассеяние солнца в воздухе с тенями вместо экранных лучей, только при включённых тенях → `RenderQuality::volumetric_light` ([описание](renderer-atmosphere-post.md#объёмный-свет)) |
| `local_shadows` | 0 | «Тени факелов»: выкл / низкие / средние / высокие; свет блоков не обходит стены, мобы отбрасывают тень → `RenderQuality::local_shadows` ([описание](renderer-atmosphere-post.md#тени-от-факелов-и-фонарей)) |
| `hardware_rays` | false | «RT факелов»: лучи теней от факелов аппаратные (Metal RT через ray query wgpu) вместо сетки блоков; без поддержки GPU — «нет в GPU», кнопка неактивна → `RenderQuality::hardware_rays` ([описание](renderer-atmosphere-post.md#аппаратные-лучи)) |
| `metalfx` | false | «Апскейл»: обычный / MetalFX — апскейл кадра мира при «Разрешении 3D» меньше 100 %; без MetalFX — «нет MetalFX» → `RenderQuality::metalfx` ([описание](renderer-atmosphere-post.md#пост-обработка-postprocess)) |
| `shadows` | 3 | «Тени»: 0 — выкл, 1 — низкие, 2 — средние, 3 — высокие; каскадов `SHADOW_CASCADES` = 0/2/3/4 (`RenderQuality::shadow_cascades`, [renderer-shadows.md](renderer-shadows.md)) |
| `render_scale` | 100 % | «Разрешение 3D», 50–100 % шагом 10 (`RenderQuality::render_scale`): мир рисуется в уменьшенный кадр, интерфейс — в родном разрешении |
| `auto_render_scale` | выкл | «Разрешение 3D: авто» — шаг «+» за 100 %, «−» возвращает 100 %: доля подбирается по времени GPU под период монитора ([renderer-atmosphere-post.md](renderer-atmosphere-post.md), динамическое разрешение) |
| `color_grading` | true | цветокоррекция кадра ([renderer-atmosphere-post.md](renderer-atmosphere-post.md#пост-обработка-postprocess)) |
| `effects` | 2 | «Эффекты»: 2 — полные, 1 — средние (половина частиц), 0 — минимум (пятая часть частиц, без ветра в растительности): `particle_density` → `Particles::density`, `wind` → `RenderQuality::wind` (`FrameUniform::wind`) |
| `player_name` | `Игрок` | имя на сервере (`server::valid_name`, иначе — по умолчанию); в одиночной игре — хозяин мира |
| `server_address` | пусто | последний адрес «Сетевой игры» |

Файл `settings.cfg` — строки `ключ=значение` с именами полей `Settings`; запись и чтение —
через `serde` (`serialize` / `parse`): неизвестные ключи и значения не того типа пропускаются,
недостающие берутся из `Default`, затем значения зажимаются в `clamp` (горизонт — ближайший из
списка не меньше заданного). `lod_rings()` → `LodRings`.
Изменение — через `SettingChange` (`ViewDistance`, `Fov`, `Sensitivity`, `ToggleVsync`, `ToggleSsao`, `Gi`, `WaterReflections`, `VolumetricLight`, `LocalShadows`, `Shadows` (ещё и `apply_lod`), `ToggleClouds`, `ToggleGrading`, `ToggleAntialiasing`, `Effects` (густота частиц — каждый кадр), `RenderScale` — все графические → `renderer.set_quality(settings.render_quality())`,
`LodHorizon` (шаг по списку), `LodDetail`, `LodBlend`) из паузы или меню;
`State::apply_pause_action` применяет его (дальность → `apply_view_distance`, LOD →
`apply_lod`, vsync → `renderer.set_vsync`). Строки в интерфейсе — `hud::settings_rows`, страница
настроек в две колонки «Игра»/«Графика» — `hud::settings_page` (общая для паузы и меню).

## Отладочный оверлей (F3)

`State::overlay_lines`: мир, seed, число игроков; `generator.describe` (биом, высота, вода, климат);
FPS и запас (`FrameSummary::potential_fps`), кадр, CPU, GPU, ожидание поверхности, строка
«GPU:» с участками кадра (раз в секунду из `FrameSummary`); видимые/все
чанки, скрытые отсечением, время обхода, треугольники; столбцы загружено/в очереди, плиток
LOD; память блоков и света; меши на GPU (`PoolMemory`: занято/ёмкость, дыры, фрагментация); координаты, режим; погода (вид, до смены, дождь/снег/намокание
у игрока); блок под прицелом; строка «отладка», если включён любой из режимов F5–F8.

## Как сделать

- **Новое состояние клиента** — поле в группе из таблицы «Поля `State`», не в самом `State`.
- **Новая клавиша** — `State::on_key` (глобальная или по экрану) или `creative_key`;
  удерживаемая — в `InputState::process_key` + поле `MovementInput`.
- **Новая фаза кадра** — внутри `redraw`; тяжёлое — в `WorldJob` ([streaming.md](streaming.md)).
- **Новая настройка** — поле в `Settings` со значением в `Default` (и диапазоном в `clamp`;
  файл пишется и читается сам), вариант `SettingChange`;
  графическая — ещё поле `RenderQuality` и строка в `Settings::render_quality` (применяется
  везде одним `Renderer::set_quality`),
  строка в `hud::settings_rows`, применение в `apply_pause_action` и `MenuMode::window_event`.
- **Новое поле в сохранении** — мира: поле `WorldMeta`; игрока: поле `PlayerRecord` и `ServerPlayer::record`; новое поле — с `#[serde(default)]` ([storage.md](storage.md#файлы-мира-в-json), [multiplayer.md](multiplayer.md)).
