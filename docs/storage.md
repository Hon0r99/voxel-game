# Сохранения

На диск пишется только то, что не выводится из seed: изменённые игроком чанки, состояние
игроков и мира, сундуки и печи. Процедурная основа восстанавливается генерацией. Пишет
только сервер (встроенный или выделенный, [multiplayer.md](multiplayer.md)); клиент
сетевой игры на диск не пишет ничего, кроме картинок карты (`maps/`).

**Файлы:** [`src/storage/mod.rs`](../src/storage/mod.rs) · [`src/storage/format.rs`](../src/storage/format.rs) ·
очередь чтения/записи — `ChunkStreamer` в [`src/streaming/mod.rs`](../src/streaming/mod.rs) ·
сундуки — [`src/containers.rs`](../src/containers.rs) · настройки — [`src/settings.rs`](../src/settings.rs)

**Связано:** [streaming.md](streaming.md#загрузка-столбца) · [app.md](app.md#сохранение) ·
[gameplay.md](gameplay.md) · [ui.md](ui.md#главное-меню-menurs)

## Раскладка на диске

```
settings.cfg                 настройки (общие для всех миров; рядом с saves/)
saves/
  <мир>/                     имя каталога = название мира
    world.meta               ключ=значение: seed, игрок-хозяин, режим, инвентарь, время, здоровье, сытость, спавн
    players/<имя>.meta       остальные игроки сервера: те же ключи игрока (PlayerRecord)
    containers.txt           сундуки и печи всего мира, клетки с выданной добычей построек (текст)
    mobs.txt                 прирученные животные: «вид x y z здоровье возраст» (Mobs::serialize)
    marks.txt                метки карты: «flag x 0 z» / «camp x y z» (Marks::serialize)
    explored.txt             разведанная карта: «rx rz w0 w1 w2 w3», 256 бит на область (Exploration::serialize)
    regions/r.<rx>.<rz>.bin  изменённые чанки столбцов региона 32×32 (формат VXRG, zstd)
    columns/<cx>_<cz>.bin    старый формат версии 1 (VXCL, файл на столбец) — только чтение
    map_<x>_<z>_x<scale>.png карты, сохранённые клавишей P
```

## `WorldStorage`

Каталог одного мира, делится между потоками (`Arc`): столбцы читает и пишет поток
ввода-вывода, метаданные — главный поток.

- `regions: Mutex<HashMap<IVec2, Region>>` — прочитанные регионы держатся в памяти
  **сжатыми** (килобайты на изменённый столбец): файл региона перезаписывается целиком.
- `open(root)` создаёт `regions/`.
- `saved_columns()` — столбцы с изменениями: все столбцы всех файлов регионов (регионы при
  этом читаются в кэш; повреждённый — ошибка в лог) плюс старые `columns/*.bin`.
- `load_column(column)` — из региона (`decompress_column`), иначе из старого файла
  (`decode_legacy_column`).
- `save_columns(&[(column, chunks)])` — пачка столбцов: группировка по регионам, каждый
  затронутый регион перезаписывается **один раз**; пустой список чанков удаляет столбец
  (пустой регион — удаляет файл). Только после записи региона удаляются старые файлы этих
  столбцов — переезд из версии 1.
- `load_meta` (`None` — нет файла) / `save_meta`, `load_containers`/`save_containers`.
- `load_player(name)` / `save_player(name, &PlayerRecord)` — `players/<имя>.meta`; имя
  проверяет сервер (`server::valid_name`: буквы, цифры, `_`, `-`).
- `encode_column` / `decode_column` — изменённые чанки столбца в формате сохранений: так их
  получает клиент сервера (`ServerMessage::Column`).
- Любая запись — `write_atomically` (временный файл, `sync_all`, `rename`): при сбое
  остаётся старая или новая версия, а не обрезанная.

## `WorldMeta` (`world.meta`)

```
seed=42
player=x,y,z
look=yaw,pitch
flying=false
mode=survival|creative
selected=<слот>
inventory=<items::serialize_slots: id:количество[:износ] через запятую, - — пусто>
time=<секунды мира>
health=20
food=20
spawn=x,y,z
armor=<serialize_slots 4 слотов брони> (необязательно: только если что-то надето)
bed=x,y,z            (необязательно: изголовье кровати возрождения)
weather=<Weather::serialize: погода, остаток, силы, пауза до молнии, генератор>
kind=flat            (необязательно: плоский мир дев-режима, `WorldMeta::flat`)
```

Ключа `weather` нет (старый мир) — погода начинается ясной.

Поля игрока — `PlayerRecord` (`WorldMeta::player`/`set_player`, общий `player_text`): в
`world.meta` — хозяин мира (тот, кто играет в одиночную игру; его имя не важно), у
`players/<имя>.meta` — те же строки без `seed`, `time`, `spawn`, `weather`
(`parse_fields(text, false)`).

Без `seed` файл отвергается (тест `meta_without_seed_is_rejected`); повреждённые метаданные —
мир начинается заново с ошибкой в логе.

## Форматы (`format.rs`)

Little-endian. **Файл региона** (`REGION_SIZE` = 32 → 32×32 столбца, `region_of(column)` —
регион и координаты внутри, корректно для отрицательных):

```
magic "VXRG" · version u16 (FORMAT_VERSION = 2) · count u16
столбец × count (по возрастанию z, затем x):
  x, z u8, u8 · length u32 · data — кадр zstd (уровень 9, с контрольной суммой)
```

**Чанки столбца** (внутри кадра zstd; так же — после заголовка старого файла):
`count u16`, затем для каждого чанка `cy i32`, `runs u32` и серии `(length u16, block u16)` в
порядке `Chunk::iter` (RLE). zstd поверх RLE убирает повторы между сериями и чанками:
настоящий столбец рельефа целиком — ~4.8× меньше, чем RLE.

**Версия 1** (`columns/<cx>_<cz>.bin`, magic `"VXCL"`, version 1, затем чанки без сжатия) —
читается и переезжает в регион при следующей записи столбца.

Проверки при чтении: сигнатура, версия, контрольная сумма zstd, предел распакованного
размера (`MAX_COLUMN_BYTES`), высота чанка, длины серий, ID блоков (`BlockId::from_raw`).

API: `region_of`, `compress_column`/`decompress_column`, `encode_region`/`decode_region`,
`decode_legacy_column`.

**Любое изменение формата — новая `FORMAT_VERSION` и тест совместимости** (чтение старых
файлов, как `reads_legacy_column_files` / `legacy_column_files_are_read_and_migrated`).

## Когда пишется

- Выгрузка столбцов с изменёнными чанками (сервер) → одна `IoJob::Save(Vec<столбцов>)`.
- Автосохранение сервера раз в 60 с (`Server::save(false)`): все изменённые загруженные
  столбцы, игроки, сундуки, мобы, meta.
- Игрок вышел — его данные (`Server::store_player`).
- Остановка сервера (выход в меню из одиночной игры, закрытие окна, `stop`/Ctrl-C у
  выделенного): `Server::shutdown` → `ChunkStreamer::flush` ждёт записи (до 10 с) + meta.

Сохранение столбца перезаписывается целиком изменёнными чанками этого столбца — поэтому
прочитанные с диска чанки вставляются через `World::insert_modified_chunk`.

## Список миров (главное меню)

- `list_worlds(saves) -> Vec<WorldSummary { name, dir, meta, last_played }>` — недавние первыми;
  скрытые каталоги пропускаются.
- `new_world_dir_name(saves, title)` — имя каталога без недопустимых символов; при совпадении
  (macOS не различает регистр) — с номером.
- `delete_world(dir)` — удалить мир целиком.

## Тесты

`storage/mod.rs`: `column_round_trips_through_disk`, `legacy_column_files_are_read_and_migrated`,
`meta_round_trips_and_is_optional` (и файл игрока), `worlds_are_listed_and_new_names_do_not_collide`,
`meta_without_seed_is_rejected`. `format.rs`: `round_trips_random_chunks`,
`reads_legacy_column_files`, `compression_beats_rle`, `generated_column_compresses_well`,
`region_round_trips_and_region_of_wraps_negative_columns`, `rejects_corrupted_data`.
`storage::tests::TempDir` — временный каталог для тестов (используется и в streaming).
