# Сохранения

На диск пишется только то, что не выводится из seed: изменённые игроком чанки, состояние
игроков и мира, сундуки и печи. Процедурная основа восстанавливается генерацией. Пишет
только сервер (встроенный или выделенный, [multiplayer.md](multiplayer.md)); клиент
сетевой игры на диск не пишет ничего, кроме картинок карты (`maps/`).

**Файлы:** [`src/storage/mod.rs`](../src/storage/mod.rs) · [`src/storage/format.rs`](../src/storage/format.rs) ·
[`src/storage/legacy.rs`](../src/storage/legacy.rs) (старые форматы) · ключи — [`src/registry.rs`](../src/registry.rs) ·
очередь чтения/записи — `ChunkStreamer` в [`src/streaming/mod.rs`](../src/streaming/mod.rs) ·
сундуки — [`src/containers.rs`](../src/containers.rs) · настройки — [`src/settings.rs`](../src/settings.rs)

**Связано:** [streaming.md](streaming.md#загрузка-столбца) · [app.md](app.md#сохранение) ·
[gameplay.md](gameplay.md) · [ui.md](ui.md#главное-меню-menurs)

## Раскладка на диске

```
settings.cfg                 настройки (общие для всех миров; рядом с saves/)
saves/
  <мир>/                     имя каталога = название мира
    world.json               WorldMeta: seed, время, спавн, погода, игрок-хозяин (owner)
    players/<имя>.json       остальные игроки сервера (PlayerRecord)
    containers.json          сундуки и печи всего мира, клетки с выданной добычей построек
    mobs.json                прирученные животные (SavedMob)
    regions/r.<rx>.<rz>.bin  изменённые чанки столбцов региона 32×32 (VXRG, zstd, ключи блоков)
    marks.txt                метки карты: «flag x 0 z» / «camp x y z» (Marks::serialize)
    explored.txt             разведанная карта: «rx rz w0 w1 w2 w3», 256 бит на область (Exploration::serialize)
    map_<x>_<z>_x<scale>.png карты, сохранённые клавишей P
    старые форматы (только чтение, при записи переезжают): world.meta, players/<имя>.meta,
    containers.txt, mobs.txt (текст), columns/<cx>_<cz>.bin (VXCL), регионы версии 2
```

## Ключи блоков и предметов (`registry.rs`)

Числовые `BlockId` и `ItemId` — индексы в таблицах `BLOCKS` и `ITEMS`; их порядок можно
менять. На диск идут **ключи** — устойчивые имена:

- имя константы строчными (`BlockId::OAK_LOG` → `oak_log`): константы объявляет макрос
  `named_ids`, он же собирает таблицы имён `BLOCK_NAMES` / `ITEM_NAMES`;
- состояние семейства без своей константы — ключ основы и свойства:
  `door[facing=2,open=1,upper=0]`, `water[level=3,falling=0]`;
- предмет без константы — по виду: `iron_pickaxe`, `gold_head` (броня), у блочного — ключ блока.

`BlockId::key` / `from_key` / `keys`, `ItemId::key` / `from_key`; повтор ключа роняет
`Keys::new` (тест `every_block_and_item_has_a_unique_key`). **Константы `BlockId` и `ItemId`
не переименовывать** — старые миры перестанут узнавать блок или предмет.

Где ключи: в JSON `ItemId` пишется ключом (`Serialize` смотрит `is_human_readable`), в сети
(postcard) — числом: клиент и сервер одной версии. Регион хранит таблицу ключей блоков, по
которой записаны ID в нём; шаблон постройки — палитру ключей.

## `WorldStorage`

Каталог одного мира, делится между потоками (`Arc`): столбцы читает и пишет поток
ввода-вывода, метаданные — сервер.

- `regions: Mutex<HashMap<IVec2, Region>>` — прочитанные регионы держатся в памяти
  **сжатыми** (килобайты на изменённый столбец): файл региона перезаписывается целиком.
  В кэше — всегда текущие ID: регион с другой таблицей ключей при чтении переводится
  (`current_ids` → `remap_column`).
- `keyless` — перевод для данных без своей таблицы (регионы версии 2, столбцы версии 1) по
  `legacy::BLOCK_KEYS`; `None`, пока порядок блоков не менялся.
- `open(root)` создаёт `regions/`.
- `saved_columns()` — столбцы с изменениями: все столбцы всех файлов регионов (регионы при
  этом читаются в кэш; повреждённый — ошибка в лог) плюс старые `columns/*.bin`.
- `load_column(column)` — из региона (`decompress_column`), иначе из старого файла
  (`decode_legacy_column`).
- `save_columns(&[(column, chunks)])` — пачка столбцов: группировка по регионам, каждый
  затронутый регион перезаписывается **один раз**; пустой список чанков удаляет столбец
  (пустой регион — удаляет файл). Только после записи региона удаляются старые файлы этих
  столбцов — переезд из версии 1.
- `load_meta` (`None` — нет файла) / `save_meta`, `load_containers` / `save_containers`
  (`SavedContainers`), `load_mobs` / `save_mobs` (`SavedMob`).
- `load_player(name)` / `save_player(name, &PlayerRecord)` — `players/<имя>.json`; имя
  проверяет сервер (`server::valid_name`: буквы, цифры, `_`, `-`).
- `encode_column` / `decode_column` — изменённые чанки столбца в формате сохранений: так их
  получает клиент сервера (`ServerMessage::Column`).
- Любая запись — `write_atomically` (временный файл, `sync_all`, `rename`): при сбое
  остаётся старая или новая версия, а не обрезанная.

## Файлы мира в JSON

`read_world_file` читает JSON, а если его нет — старый текстовый файл (`legacy.rs`);
`write_world_file` пишет JSON (`serde_json`, с отступами) и удаляет старый файл.

- `WorldMeta` (`world.json`): `seed`, `flat` (мастерская дев-режима), `world_time`, `spawn`,
  `weather` (`Weather` целиком, с редкими явлениями), `farms_away` (поля без игроков —
  [gameplay.md](gameplay.md#фермерство-simulationfarmingrs)), `owner` — игрок-хозяин (тот, кто играет в одиночную игру;
  его имя не важно).
- `PlayerRecord` (`world.json` → `owner`, `players/<имя>.json`): положение, взгляд, полёт,
  режим, `Inventory` (слоты, выбранный, броня), здоровье, сытость, кровать, стоянка
  спальника `camp`.
  `PlayerRecord::new(position, creative)` — новый игрок.
- `SavedContainers` (`containers.json`): `containers` — `(клетка, Container)` по порядку
  клеток, `looted`.
- `SavedMob` (`mobs.json`): вид, положение, здоровье, возраст.

**Новое поле** — с `#[serde(default)]` (или `default = "…"`): файлы без него читаются.
`skip_serializing_if` не ставить — эти же типы идут в сеть через postcard
(`Inventory`, `Weather`, `Container`). Повреждённый `world.json` — мир начинается заново с
ошибкой в логе.

## Форматы (`format.rs`)

Little-endian. **Файл региона** (`REGION_SIZE` = 32 → 32×32 столбца, `region_of(column)` —
регион и координаты внутри, корректно для отрицательных):

```
magic "VXRG" · version u16 (FORMAT_VERSION = 3)
keys u16 · ключ × keys: длина u8 + UTF-8 — таблица ключей блоков, ID в столбцах — индексы в ней
count u16 · столбец × count (по возрастанию z, затем x):
  x, z u8, u8 · length u32 · data — кадр zstd (уровень 9, с контрольной суммой)
```

`decode_region` возвращает регион и его таблицу; `BlockRemap::new(keys)` — перевод в
текущие ID (`None`, если таблица совпадает; блока больше нет — воздух и предупреждение).

**Чанки столбца** (внутри кадра zstd; так же — после заголовка старого файла):
`count u16`, затем для каждого чанка `cy i32`, `runs u32` и серии `(length u16, block u16)` в
порядке `Chunk::iter` (RLE). zstd поверх RLE убирает повторы между сериями и чанками:
настоящий столбец рельефа целиком — ~4.8× меньше, чем RLE.

**Версия 2** — регион без таблицы ключей (`KEYLESS_VERSION`), **версия 1**
(`columns/<cx>_<cz>.bin`, magic `"VXCL"`, затем чанки без сжатия): ID — по
`legacy::BLOCK_KEYS`, при записи переезжают в версию 3.

Проверки при чтении: сигнатура, версия, контрольная сумма zstd, предел распакованного
размера (`MAX_COLUMN_BYTES`), высота чанка, длины серий, ID блоков.

API: `region_of`, `compress_column`/`decompress_column`, `remap_column`,
`encode_region`/`decode_region`, `decode_legacy_column`, `BlockRemap`.

**Любое изменение формата — новая `FORMAT_VERSION` и тест совместимости** (чтение старых
файлов, как `reads_legacy_column_files` / `keyless_regions_are_read_and_rewritten_with_keys`).

## Старые форматы (`legacy.rs`)

Всё, что писали версии до ключей, — только чтение: `BLOCK_KEYS` / `ITEM_KEYS` — таблицы
ключей на момент перехода (до него ID только дописывались, поэтому любое старое сохранение
пользуется их началом), `block_remap`, `block` (шаблоны версии 1), разбор текстовых
`world.meta` и `players/<имя>.meta` (`parse_meta`, `parse_player`: `ключ=значение`,
инвентарь `id:количество[:износ]` через запятую), `containers.txt` (`parse_containers`),
`mobs.txt` (`parse_mobs`), строка погоды (`Weather::from_legacy_text`). Файл удаляется
целиком, когда старых миров не останется.

## Когда пишется

- Выгрузка столбцов с изменёнными чанками (сервер) → одна `IoJob::Save(Vec<столбцов>)`.
- Автосохранение сервера раз в 60 с (`Server::save(false)`): все изменённые загруженные
  столбцы, игроки, сундуки, мобы, `world.json`.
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
`keyless_regions_are_read_and_rewritten_with_keys`, `meta_round_trips_and_is_optional` (и файл
игрока, ключи предметов в JSON, поля по умолчанию), `legacy_text_files_are_read_and_replaced`,
`worlds_are_listed_and_new_names_do_not_collide`. `format.rs`: `round_trips_random_chunks`,
`reads_legacy_column_files`, `compression_beats_rle`, `generated_column_compresses_well`,
`region_round_trips_and_region_of_wraps_negative_columns`,
`regions_from_another_block_table_are_remapped`, `rejects_corrupted_data`. `legacy.rs`:
`frozen_tables_match_current_ids_until_reordered`, `slots_keep_wear_and_reject_garbage`,
`old_world_meta_is_read`, `old_containers_and_mobs_are_read`. `registry.rs`:
`every_block_and_item_has_a_unique_key`, `keys_come_from_constants_states_and_kinds`,
`item_ids_are_keys_in_json_and_numbers_on_the_wire`.
`storage::tests::TempDir` — временный каталог для тестов (используется и в streaming).
