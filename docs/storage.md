# Сохранения

На диск пишется только то, что не выводится из seed: изменённые игроком чанки, состояние
игрока и мира, сундуки и печи. Процедурная основа восстанавливается генерацией.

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
    world.meta               ключ=значение: seed, игрок, режим, инвентарь, время, здоровье, сытость, спавн
    containers.txt           сундуки и печи всего мира (текст)
    columns/<cx>_<cz>.bin    изменённые чанки столбца (бинарный формат VXCL)
    map_<x>_<z>_x<scale>.png карты, сохранённые клавишей P
```

## `WorldStorage`

Каталог одного мира без состояния — безопасно делится между потоками (`Arc`).
`open(root)` создаёт `columns/`; `saved_columns()` — какие файлы столбцов есть;
`load_column`/`save_column`; `load_meta` (`None` — нет файла) / `save_meta`;
`load_containers`/`save_containers`. Любая запись — `write_atomically` (временный файл,
`sync_all`, `rename`): при сбое остаётся старая или новая версия, а не обрезанная.

## `WorldMeta` (`world.meta`)

```
seed=42
player=x,y,z
look=yaw,pitch
flying=false
mode=survival|creative
selected=<слот>
inventory=<items::serialize_slots>
time=<секунды мира>
health=20
food=20
spawn=x,y,z
```

Без `seed` файл отвергается (тест `meta_without_seed_is_rejected`); повреждённые метаданные —
мир начинается заново с ошибкой в логе.

## Формат столбца (`format.rs`)

Little-endian: `"VXCL"`, `FORMAT_VERSION: u16` (сейчас 1), `count: u16`, затем для каждого
чанка `cy: i32`, `runs: u32` и серии `(length: u16, block: u16)` в порядке `Chunk::iter` (RLE).
`decode_column` проверяет сигнатуру, версию, высоту чанка, длину серий и ID блоков
(`BlockId::from_raw`).

**Любое изменение формата — новая `FORMAT_VERSION` и тест совместимости** (чтение старых
файлов).

## Когда пишется

- Выгрузка столбца с изменёнными чанками → `IoJob::Save`.
- Автосохранение раз в 60 с (`State::autosave`): все изменённые загруженные столбцы + meta.
- Выход в меню / закрытие окна: `ChunkStreamer::flush` ждёт записи (до 10 с) + meta.

Файл столбца перезаписывается целиком изменёнными чанками этого столбца — поэтому
прочитанные с диска чанки вставляются через `World::insert_modified_chunk`.

## Список миров (главное меню)

- `list_worlds(saves) -> Vec<WorldSummary { name, dir, meta, last_played }>` — недавние первыми;
  скрытые каталоги пропускаются.
- `new_world_dir_name(saves, title)` — имя каталога без недопустимых символов; при совпадении
  (macOS не различает регистр) — с номером.
- `delete_world(dir)` — удалить мир целиком.

## Тесты

Круговая запись столбца на диск, метаданные необязательны и проходят круг, список миров и
неповторяющиеся имена, отказ без seed; `format.rs` — круговая упаковка случайных чанков, RLE
сжимает однородный чанк, повреждённые файлы отвергаются. `storage::tests::TempDir` —
временный каталог для тестов (используется и в streaming).
