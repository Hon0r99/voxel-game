# Интерфейс

2D-интерфейс поверх мира: один пайплайн для текста, прямоугольников и иконок; экраны в игре
(`hud.rs`) и главное меню (`menu.rs`) с раскладкой, общей для отрисовки и попадания курсора;
прицел, контур блока, экран карты.

**Файлы:** [`src/renderer/ui.rs`](../src/renderer/ui.rs) (`UiBuilder`, `UiRenderer`) ·
[`src/renderer/font.rs`](../src/renderer/font.rs) (шрифт 5×7) · [`src/hud.rs`](../src/hud.rs) ·
[`src/menu.rs`](../src/menu.rs) · [`src/renderer/crosshair.rs`](../src/renderer/crosshair.rs) ·
[`src/renderer/outline.rs`](../src/renderer/outline.rs) · [`src/renderer/map_view.rs`](../src/renderer/map_view.rs) ·
шейдеры `ui.wgsl`, `crosshair.wgsl`, `outline.wgsl`, `map.wgsl`

**Связано:** [app.md](app.md) · [gameplay.md](gameplay.md) · [renderer.md](renderer.md) · [shaders.md](shaders.md)

## `UiBuilder` / `UiRenderer` (`renderer/ui.rs`)

- Координаты — «пиксели интерфейса» (пиксель шрифта); в физические переводятся целым
  множителем (`UI_SCALE` = 2 × scale factor окна) — пиксельный стиль не размывается.
- `Renderer::ui_begin()` → пустой `UiBuilder` под размер окна; `size()`,
  `physical_to_ui(x, y)` (курсор).
- Рисование: `rect`, `frame`, `text`, `text_scaled`, `text_width`, `icon(x, y, size, layer)` —
  иконка = слой texture array блоков. Текст — с тенью.
- `Renderer::set_ui(&ui)` загружает вершины; рисуются в финальном проходе поверх кадра.
- Цвета (`Color = [f32; 4]`) — в sRGB.
- `FONT_LAYER = u32::MAX` в вершине — выборка из атласа шрифта, иначе — из массива блоков.

## Шрифт (`font.rs`)

Встроенный пиксельный шрифт 5×7: цифры, знаки, латиница, кириллица; строчные рисуются
прописными. Атлас строится в коде (`build_atlas`). **Символ без глифа рисуется как `?` —
новые символы добавлять в `GLYPHS`.** `has_glyph(c)` — проверка (тексты меню).

## Экраны в игре (`hud.rs`)

`Screen`: `Playing`, `Inventory`, `Paused`, `Dead`, `Map`, `Chat`. `hud::draw(ui, &HudView)`
рисует всё по `HudView` (экран, режим, инвентарь, стек в руке, мышь, строки F3, настройки,
подпись выбранного предмета, подсказка, карта, здоровье/сытость, защита брони над сердцами
(`draw_defense`, только если что-то надето), неполные запасы над сытостью снизу вверх —
воздух, вода, тепло (`draw_need`), красная вспышка
урона, затемнение сна `sleep_fade`, станция, прогресс добычи, сеть в паузе `network`, чат
`Chat::messages`/`Chat::input`, имена над игроками `name_tags`). Имена (`draw_name_tag`) — по точкам,
которые клиент проецирует камерой (`State::name_tags`, не дальше 48 блоков); чат
(`draw_chat`) — снизу слева над хотбаром: свежие строки гаснут за 10 с, на экране чата
видны последние 12 и поле ввода. У изношенного инструмента
под иконкой — полоска прочности от зелёного к красному (`draw_stack`).

**Главный принцип:** раскладка задаётся функциями, общими для отрисовки и для попадания
курсора — клик всегда там, где элемент нарисован. Менять раскладку только в этих функциях:

| Функция | Для чего |
|---------|----------|
| `hotbar_slot`, `inventory_layout`, `slot_at` | Хотбар и окно инвентаря |
| `inventory_target(size, station, point) -> InventoryTarget` | Куда кликнули: `Slot`, `Palette(item)`, `CraftGrid`, `CraftOutput`, `Container(slot)`, `Panel`, `Outside` |
| `pause_buttons` / `pause_action(size, settings, creative, weather, network, point)` | Меню паузы → `PauseAction` (`Resume`, `ToMenu`, `ToggleMode`, `Setting(SettingChange)`, `Weather(WeatherChange)`, `OpenToNetwork`); при `weather: Some` (творческий) справа — колонка погоды `weather_rows` ([weather.md](weather.md)); `network`: `None` — игра на чужом сервере, `""` — кнопка «Открыть для сети», иначе строка «Сервер: адрес» |
| `respawn_button` / `respawn_clicked` | Экран смерти |
| `map_rect` / `map_pixel` | Экран карты |

Верх окна инвентаря — `Station`: крафт (2×2 в инвентаре — слева колонка из 4 слотов брони
`armor_cell`, подсказка пустого слота — `ArmorSlot::name`, у брони в подсказке очки защиты;
3×3 у верстака), сундук (27
слотов), печь (вход, топливо, результат, огонь и прогресс) — `StationView`. В творческом
режиме вместо крафта — палитра всех предметов.

Общие кнопки (и для меню): `Button<A>`, `button_column`, `settings_rows` (строки «−/+» и
переключатели настроек), `button_at`, `draw_buttons`, `draw_centered`.

## Главное меню (`menu.rs`)

`Menu` — страницы: главная, выбор мира (список `storage::list_worlds`: seed, режим, когда
играли; двойной клик или Enter — войти, Delete — удалить с подтверждением), создание
(название → `new_world_dir_name`, seed — `parse_seed`: число (в том числе отрицательное),
любой текст — FNV-1a хеш (один текст — один мир на любой машине), пусто — случайный; режим), удаление, настройки, сетевая игра (адрес и имя из настроек — `set_network`; Enter или «Подключиться» → `Join`; пока идёт вход — экран «Подключение к …» с бегущими точками и «Отмена»/Esc → `CancelJoin`; ошибка входа или причина отключения — `show_join_error`). `click`/`key`/`scroll` возвращают `MenuRequest`
(`Play(WorldLaunch)`, `Join { address, name }`, `CancelJoin`, `Quit`, `Setting(change)`, `None`), `draw` — отрисовка; раскладка каждой
страницы — одна функция для отрисовки и клика (тест `every_button_of_every_page_is_clickable`).
Кадры меню — только по `RedrawRequested`.

## Прицел, контур, карта

- `Crosshair` — крест в центре, в финальном проходе; скрыт в меню (`set_crosshair_visible`).
- `BlockOutline` — 12 рёбер куба под прицелом (раздут на 0.003), в проходе мира с глубиной.
- `MapOverlay` (`map_view.rs`): текстура `MAP_SIZE` = 512² в прямоугольнике экрана, в
  финальном проходе под интерфейсом; рамка, подписи, метки, подписи флажков (`MapLabel`) и метка игрока — в `hud.rs` (`draw_map`).
  Картинку строит поток `map` ([app.md](app.md#карта-мира)); поверх неё `draw_map` рисует метки `MapMark` (кровать — синий
  квадрат, смерть — крест, флажок — красное полотнище на древке, костёр — оранжевый
  огонёк, спальник — зелёный прямоугольник) и игрока в центре.

## Как сделать

- **Новый экран** — вариант `Screen`, ветка в `hud::draw`, функция раскладки с попаданием,
  переходы в `State::on_key`/`on_mouse_button`/`set_screen`.
- **Новая кнопка паузы** — `pause_buttons` + вариант `PauseAction` + `apply_pause_action`.
- **Новый текст с необычными символами** — проверить `has_glyph`, при нужде добавить глиф.

## Тесты и превью

`ui.rs`: тень и глиф на символ, целые физические пиксели; `font.rs`: размеры и уникальность
глифов, покрытие цифр/латиницы/кириллицы, строчные → прописные; `hud.rs`: попадание в центр
каждого слота, клетки и результат крафта, палитра, слоты контейнеров, слоты брони
(`armor_slots_are_hit_only_in_survival_inventory`), кнопки паузы;
`menu.rs`: `every_button_of_every_page_is_clickable`, строки миров и двойной клик, ввод в поле,
стабильный seed из текста.
`cargo test hud_preview -- --ignored` → `target/hud-preview-N.png` (инвентарь, палитра, пауза,
игра, …; `-6` — пауза творческого режима с колонкой погоды; меню — `-10..-13`), `world_preview` `-5.png` — экран карты поверх игры.
