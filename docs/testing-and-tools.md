# Тесты, замеры и инструменты

Как проверять изменения без запуска игры и как мерить производительность. Принятый порядок
после каждого изменения: `cargo check` → `cargo clippy` → `cargo test` (и `cargo run --release`,
если нужен живой запуск).

**Связано:** [README.md](README.md) · [../AGENTS.md](../AGENTS.md) · [plans/performance.md](plans/performance.md)

## Обычные тесты

```bash
cargo test
```

Юнит-тесты лежат в `#[cfg(test)] mod tests` рядом с кодом. Важные «контрактные»:

| Тест | Что ловит |
|------|-----------|
| `renderer::tests::shaders_and_pipelines_pass_validation` | Несовместимость шейдеров с раскладками (настоящий GPU без окна; без GPU пропускается) |
| `renderer::tests::gi_changes_offscreen_lighting_and_switches_cleanly` | GI от источника за камерой, обновление после правки, переключение, resize и очистка мира |
| `renderer::tests::chunk_pool_grows_and_draws` | Рост общих буферов и multi-draw |
| `renderer::tests::occlusion_culling_keeps_the_image` | Отсечение по глубине не меняет кадр (у земли, сверху, в пещере); в пещере LOD отсекается |
| `water_layer_in_shader_matches_texture_table`, `decor_constants_in_shader_match_mesher`, `shadow_constants_in_shader_match_cascades` | Константы, продублированные в WGSL |
| `meshing::tests::vertex_packing_round_trips`, `greedy_mesh_covers_same_area_as_naive_faces` | Упаковка вершины и корректность жадного мешера |
| `lighting::tests::matches_reference_on_generated_terrain`, `bounded_height_matches_reference`, `region_of_three_columns_is_exact` | Оптимизации света против эталона |
| `features::tests::point_cave_query_matches_column_field` | Точечный `is_cave` = `carve` по решётке |
| `terrain::tests::lake_and_river_water_does_not_hang`, `features::tests::cave_lake_water_is_enclosed` | Вода не висит |
| `generation::tests::same_seed_generates_identical_columns`, `trees_crossing_column_border_match_on_both_sides`, `fingerprint_depends_only_on_seed` | Детерминизм и независимость столбцов, отпечаток генератора |
| `streaming::tests::*` | Загрузка/выгрузка, правки через сессии, ревизии мешей, свет только с соседями |
| `lod::tests::*`, `streaming::lod::tests::*` | Кольца доходят до горизонта, плитки LOD покрывают круг без перекрытий, верх плитки закрыт, индексы `u16` |
| `storage::tests::legacy_column_files_are_read_and_migrated`, `format::tests::reads_legacy_column_files` | Совместимость со старым форматом сохранений |
| `menu::tests::every_button_of_every_page_is_clickable`, `hud::tests::*` | Раскладка совпадает с попаданием клика |
| `server::tests::*` | Вход, подписки на столбцы и чужие правки, отказ двойнику, перезапуск сервера с игроками, телепорт в выживании; `threaded_server_serves_a_generating_client` — настоящий поток сервера и клиент, генерирующий мир сам |
| `net::protocol::tests::*`, `net::tcp::tests::*`, `net::snapshots::tests::*` | Сообщения туда-обратно, отказ от несуществующих ID, настоящий сокет, интерполяция ([multiplayer.md](multiplayer.md#тесты)) |
| `docs_check::*` | Документация разошлась с кодом: файл без строки в карте `docs/README.md`, битая ссылка, имя в обратных кавычках, которого нет в коде (внешние — в `EXTERNAL`) |

Проверить сетевую игру на одной машине: в одном терминале выделенный сервер, в другом — два
окна игры с разными именами:

```bash
cargo run --release -- --server --world net-test
```

```bash
cargo run --release -- --connect 127.0.0.1 --name Первый
```

```bash
cargo run --release -- --connect 127.0.0.1 --name Второй
```

## Замеры (`#[ignore]`)

Цели и печать `✓`/`✗` — [`src/bench.rs`](../src/bench.rs) (`report`, `report_time`). Замеры не
падают при превышении. Параллельные шумят, если машина занята, — сверять однопоточные:

```bash
cargo test --release bench_ -- --ignored --nocapture --test-threads=1
```

| Замер | Где | Цель | Последний замер (M4 Pro) |
|-------|-----|------|--------------------------|
| `bench_streaming_frames` (`VIEW_DISTANCE=N`, по умолчанию 32) | streaming/mod.rs | загрузка ≤ 1.5 с, p99 главного потока ≤ 7 мс, память блоков+света ≤ 100 МБ | 1.0 с, 3.6 мс, 50 + 32 МБ (2026-10-18; до — 1.7 с, 5.2 мс) |
| `bench_generation` | world/generation/mod.rs | ≤ 0.7 мс на столбец (+ разбивка по фазам), 1024 столбца после прогрева | 0.57 мс (2026-10-18: рельеф 0.11, блоки и пещеры 0.32; прежние 0.94 — замер 64 столбцов без прогрева) |
| `bench_generated_column_light` | world/lighting.rs | ≤ 0.8 мс на столбец | 0.50 мс (2026-10-18; до — 1.1 мс) |
| `bench_meshing` | world/meshing.rs | ≤ 0.25 мс на чанк с копией окрестности | 0.12 мс, ближний чанк с пластинами и пучками — +0.10 мс (2026-10-28) |
| `bench_occlusion` | renderer/occlusion.rs | ≤ 0.5 мс обход | 0.26 мс с поверхности, 0.007 мс из пещеры |
| `bench_lod_tile` | world/lod.rs | ≤ 6 мс на плитку каждого уровня | — |
| `bench_lod_edits` | world/lod/edits.rs | сжатие изменённого столбца ≤ 0.4 мс; плитка, где изменены все столбцы, ≤ 6 мс | 0.32 мс; плитка уровней 0–3 — 0.06 / 0.17 / 0.52 / 1.98 мс, 3.3–18.4 тыс. вершин (2026-11-07) |
| `bench_render` | renderer/render_bench.rs | кадр без окна: время GPU по участкам, CPU, треугольники — см. ниже | [plans/performance.md](plans/performance.md#результаты-по-этапам) |

Значения «последний замер» устаревают — при заметном изменении подсистемы перемерить и обновить.
Если машина занята (сборки в соседних каталогах), средние плавают на десятки процентов:
сравнивать «до/после» попеременными прогонами двух сборок и брать минимум.

### Кадр без окна: `bench_render`

```bash
cargo test --release bench_render -- --ignored --nocapture
```

Мир seed 42 с настройками максимума (дальность 32, LOD 8 км, детализация 3, полоса 4), загружен
в круге как в игре; сцены «горизонт», «сверху», «вода», «пещера»; варианты «максимум», «3d-70»
(любое `3d-N` — разрешение 3D N %), «облака», «без-ssao», «тени» (дальние каскады теней
перерисовываются каждый кадр, как при ходьбе и подгрузке — со стоящей камерой они в кэше),
«gi-1», «gi-2», «gi-3» (ступени GI; загрузка данных мира включена во время CPU), «отражения-небо», «отражения-мир» (режимы отражений воды), «объём-1», «объём-2», «объём-3» (ступени объёмного света), «факелы-1», «факелы-2», «факелы-3» (ступени теней от факелов; «факелы-N-rt» — с аппаратными лучами), «mfx-N» (разрешение 3D N % с апскейлом MetalFX),
«без-lod» (последний — всегда в конце: плитки выгружаются); размеры 5120×2880 и
2560×1440. Кадры идут подряд (не больше 2 в работе у GPU) в текстуру — без компоновщика macOS и
ограничения частотой монитора. Переменные: `BENCH_SIZES=5120x2880,2560x1440`, `BENCH_VARIANTS`,
`BENCH_VIEW`, `BENCH_LOD_KM`, `BENCH_LOD_DETAIL`, `BENCH_LOD_BLEND`, `BENCH_FRAMES` (120),
`BENCH_SHADOWS` (каскадов теней, 4; меньше трёх — и без плиток под чанками). В заголовке —
число плиток и их память на GPU. Итог
дописывается в `target/bench-render.txt`. Главный инструмент для «до/после» оптимизаций —
[plans/performance.md](plans/performance.md); гонять на простаивающей машине.

## Картинки без запуска игры (`#[ignore]`)

Рендер-превью используют настоящий рендерер без окна (`Renderer::headless`) и пишут PNG в `target/`.

| Команда | Результат |
|---------|-----------|
| `cargo test world_preview -- --ignored` (`PREVIEW_RENDER_SCALE=0.7` — с уменьшенным разрешением 3D) | `target/world-preview.png` (берег с мобами + три ближних уровня LOD), `-2` (лес утром, тени), `-3` (закат, блики на воде), `-4` (склон: полублоки, деревья), `-5` (экран карты), `-6` (ночь: лава, факелы, печь, частицы — дым, искры, крошки), `-7` (стена при факеле в руке), `-8` (гроза: дождь, молния, мокрая земля, круги на воде), `-9` (низко над водой: отражения, пена), `-10` (ночное небо: северное сияние, падающая звезда), `-11` (радуга после дождя), `-12` (отладка: чанки цветами, каркас, границы чанков), `-13` (днём у постройки: закрытая и открытая дверь, лестница, забор с углом, книжная полка, бочка, люки, фонари, цепь; снимается после `-4`), `-13` ещё и окно из стекла без внутренних рамок; `-14` и `-15` (там же: кирка и блок в руке, другой игрок с мечом в замахе, выпавшие предметы на траве) |
| `LANDSCAPE=x,z LANDSCAPE_SUN=0.3 LANDSCAPE_DISTANCE=1 cargo test --release landscape_preview -- --ignored` | `target/landscape-preview.png`: чанки радиусом 16 + все уровни LOD с кольцами по умолчанию (по умолчанию x,z = 224,1024, солнце 0.9); `LANDSCAPE_EDIT=N` — правки дальнего рельефа в N блоках за целью: башня, карьер, висящая площадка (`preview_edits`; хороший вид — `LANDSCAPE=0,0 LANDSCAPE_EDIT=350`) |
| `cargo test --release atmosphere_preview -- --ignored` (`ATMOSPHERE_SPOTS` — какие места) | `target/atmosphere-preview.png` — лист: места × рассвет, утро, полдень, закат, сумерки, ночь; `target/atmosphere-{место}-{время}.png` — кадры по отдельности. Смотреть при правке неба, дымки, света и цветокоррекции |
| `cargo test --release animation_preview -- --ignored` | `target/animation-preview.png` — лист кадров анимаций мобов: строки — виды и детёныш свиньи, столбцы — покой, шаг, бег, моргание, удар, действие, прыжок; `-2.png` — другой игрок: покой, шаг, замах, добыча, прыжок, падение, в воде, спит; `-3.png` — морды крупно ([simulation.md](simulation.md#модели-мобов-mob_models--renderermodelsrs)) |
| `cargo test --release trees_preview -- --ignored` | `target/trees-preview-1.png` … `-4.png` — все породы деревьев по четыре; `-close`, `-edge` — крона дуба вблизи и вдоль грани; `-flat` — те же кадры без пятен листвы (как вдали) |
| `cargo test --release structures_preview -- --ignored` | `target/structures-preview.png` — все шаблоны построек в два ряда, поставленные как в генерации ([structures.md](structures.md)) |
| `cargo test water_reflection_preview -- --ignored --nocapture` | `target/reflection-{down,low}-{0,1,2}.png` — отражения «небо», «экранные», «мир» у бассейна под потолком вне кадра |
| `cargo test torch_shadow_preview -- --ignored --nocapture` | `target/torch-{behind,near,gap}-{0,1,3}.png` — комната с факелом, перегородкой и мобом: без теней, низкое и высокое качество |
| `cargo test volume_preview -- --ignored --nocapture` | `target/volume-{room,side,outside}-{0,1,3}.png` — комната с окном: без объёмного света, низкое и высокое качество |
| `cargo test gi_preview -- --ignored --nocapture` | `target/gi-{lava,window}-{0,1,2,3}.png` — без GI и три качества; `gi-{lava,window}-move-NN.png` — последовательности движения |
| `cargo test hud_preview -- --ignored` | `target/hud-preview-N.png` — экраны интерфейса и меню (`-2` — пауза, `-6` — страница погоды, `-7` — настройки в паузе, `-10..-13` — меню) |
| `cargo test --release plants_preview -- --ignored` | `target/plants-preview-{side,grazing,above}.png` — луг (трава, папоротник, цветы, пучки) и поле пшеницы всех стадий сбоку, под острым углом и сверху; `-flat` — те же кадры «крестиками» вдали от игрока |
| `cargo test --release snow_preview -- --ignored` | `target/snow-preview-{slope,wall,edge}.png` — поле слоёв снега разной глубины с бугром, снег у стены и на краю обрыва; `-flat` — те же кадры ровными слоями (как вдали) |
| `cargo test --release frames_preview -- --ignored` | `target/frames-preview-{front,ladder,doors,glass}.png` — стена с лестницей, дверями, люками, окном из стекла 3 × 2 и одиночным стеклом; `-flat` — прежними формами (как вдали) |
| `cargo test --release hand_preview -- --ignored` (`HAND_SWING=0.4` — кадр замаха) | `target/hand-preview.png` — сетка 4 × 2: кирка, меч, топор, лопата, палка, факел, яблоко, земля в своей руке |
| `cargo test textures_preview -- --ignored` | `target/textures-preview.png` — все слои текстур, как в игре; `-raw` — без единой палитры; `target/palette-preview.png` — изменённые палитрой слои «до \| после» |
| `cargo test materials_preview -- --ignored` | `target/materials-preview.png` — карты материалов всех слоёв: цвет, рельеф, гладкость и высота |
| `cargo test --release materials_scene_preview -- --ignored` | `target/materials-scene-{low,low-off,high}-{1,2}.png` — стенка и пол из кладки, дерева, руд и камня при низком солнце (с материалами и без) и высоком; `-glare`, `-glare-off` — против низкого солнца (блики); `-wet`, `-wet-off` — то же после дождя (мокрое, лужи) |
| `cargo test --release relief_map -- --ignored` (`MAP_SCALE=n`, по умолчанию 8) | `target/relief-map.png` — гипсометрическая карта 1024² |
| `cargo test --release world_map -- --ignored` (`MAP_CENTER=x,z`, `MAP_SCALE=n`) | `target/world-map.png` — карта мира как в игре |
| `cargo test --release terrain_histogram -- --ignored --nocapture` | распределение высот 8×8 км |
| `BIOME_SPOTS=1 cargo test --release terrain_zones -- --ignored --nocapture` | доли биомов и особых зон, ближайшие места каждого биома, ущелья, подземные озёра, месы |

## Замеры в живой игре

```bash
cargo run --release -- --world perf-bench --log-frames --exit-after 40
```

Раз в секунду в лог: FPS, запас (1000 / max(CPU, GPU) — сколько кадров дал бы этот темп без
ограничения окна), кадр (среднее и худшее), CPU (без ожидания поверхности), GPU всего кадра и
по участкам (timestamp queries, [renderer.md](renderer.md#время-gpu-gpu_timerrs)), разбивка CPU
(симуляция, мир, интерфейс, отрисовка), чанки
видимые/все/скрытые отсечением, время обхода, треугольники. Отдельный мир `perf-bench` — не
трогать сохранения пользователя. `--vsync off` — реальный запас (в окне macOS FPS всё равно
упирается в частоту монитора — смотреть CPU/GPU).

В игре: F3 — оверлей ([app.md](app.md#отладочный-оверлей-f3)).

## Сборка

`Cargo.toml`: dev-профиль `opt-level = 1`, зависимости — `3` (без этого отладочная сборка
давала 20–30 FPS). Пользователь может играть через обычный `cargo run` — FPS в отладочной
сборке ниже release.
