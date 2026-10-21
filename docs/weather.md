# Погода: дождь, снег, гроза

Погода общая для мира, а что из неё видно и слышно, решает место, где стоит игрок: в пустыне
под тучами сухо, в снежных биомах и высоко в горах идёт снег.

**Файлы:** [`src/simulation/weather.rs`](../src/simulation/weather.rs) (состояние) ·
[`src/weather_view.rs`](../src/weather_view.rs) (у игрока: осадки, молнии, намокание, звук) ·
[`src/renderer/weather.rs`](../src/renderer/weather.rs) + [`shaders/weather.wgsl`](../shaders/weather.wgsl) (отрисовка) ·
`World::precipitation_height` ([`world/mod.rs`](../src/world/mod.rs)) ·
`Biome::precipitation` ([`generation/biomes.rs`](../src/world/generation/biomes.rs)) ·
`Audio::set_rain` / `play_thunder` ([`audio.rs`](../src/audio.rs))

**Связано:** [renderer-atmosphere-post.md](renderer-atmosphere-post.md) (небо, облака, туман) ·
[renderer.md](renderer.md#порядок-кадра-encode_frame) · [shaders.md](shaders.md) ·
[app.md](app.md#атмосфера-и-дымка) · [storage.md](storage.md#worldmeta-worldmeta) ·
[simulation.md](simulation.md) (зомби и свет)

## Состояние (`Weather`)

- `Sky`: `Clear` → (`Rain` | `Thunder` с шансом `THUNDER_CHANCE` = 0.3) → `Clear`. Длительность —
  случайная: ясно `CLEAR_DURATION` = 10–40 мин, непогода `STORM_DURATION` = 4–12 мин
  (сутки — 20 мин). `remaining` — секунды до смены.
- `rain()` / `thunder()` — сила 0..1, идут к цели `Sky` за `FADE_SECONDS` = 25 с.
- `daylight_factor()` = `1 − 0.35·rain − 0.3·thunder`: множитель небесного света (дождь 0.65,
  гроза 0.35). Через `State::daylight()` его получают кадр, освещённость предметов и мобов и
  `MobContext` — в грозу появляются зомби, под дождём они не горят (порог `daylight > 0.7`).
- `update(dt)` возвращает смещение (x, z) удара молнии от игрока: только при
  `thunder ≥ 0.5`, пауза 3–14 с, расстояние 24–160 блоков.
- Свой `SplitMix64`; всё состояние (с генератором) — `WorldMeta::weather` в `world.json`
  (`serde`; старая строка `weather=` — `Weather::from_legacy_text`). Нет — `Weather::new(seed)` (ясно).
- Творческий режим: `R` — `cycle()` (ясно → дождь → гроза), сразу, без перехода.
- Меню паузы в творческом режиме — колонка «Погода» справа (`hud::weather_rows`,
  `WeatherHud`, `PauseAction::Weather(WeatherChange)` → `State::change_weather`): погода
  `cycle_by(±1)`; сила дождя `adjust_strength` (шаг 20 %, от `MIN_STRENGTH` = 20 %, умножает
  цель дождя; применяется сразу); осадки — `WeatherView::cycle_precipitation` (по биому /
  дождь / снег / нет, `precipitation_override`, не сохраняется; «дождь» отменяет снег выше
  `SNOW_HEIGHT`); «Смена погоды» — `locked` (таймер стоит); «До смены» — `adjust_remaining`
  (шаг минута); «Ударить молнией» — `request_strike` (молния в следующем кадре игры при любой
  погоде). `locked` и `strength` пишутся в `weather=` седьмым и восьмым полем (в старых
  строках их нет — значения по умолчанию).

## У игрока (`WeatherView`)

- `biome_precipitation` берётся вместе с дымкой биома (`State::update_haze`, раз в 0.5 с).
  `Precipitation::None` — пустыня, бедленды, саванна, вулканы; `Snow` — `Biome::freezes()`.
- `rain` / `snow` у игрока экспоненциально догоняют `weather.rain()` по типу биома (на границе
  пустыни дождь затихает за секунды). Намокание `wetness`: растёт за ~30 с дождя, сохнет за ~2 мин.
- Высоты осадков: `World::precipitation_height(x, z)` — над верхним блоком, кроме воздуха и
  «крестиков» (листва, вода, полублоки задерживают); `None`, пока у столбца нет света.
  Сетка `(2·RAIN_RADIUS+1)²` вокруг камеры перечитывается раз в `HEIGHTS_PERIOD` = 0.2 с или при
  смене блока камеры.
- `strips()`: столб на каждый блок в круге `RAIN_RADIUS` = 10 от `max(высота, камера − 10)` до
  `камера + 12`; снег, если в биоме снег или высота столба ≥ `SNOW_HEIGHT` = 190. Под водой
  осадков нет. Плюс отрезки молний.
- Молния (`Bolt`): ломаная от `BOLT_HEIGHT` = 110 блоков над точкой удара до земли (изломы
  стягиваются к точке у земли), ветви; живёт 0.7 с с мерцанием. Над незагруженной землёй —
  только вспышка. `flash()` подсвечивает небо (`State::sky_color`) и `daylight` (+0.6·flash).
- Звук (`update_sound`): доля столбцов в радиусе 4, где дождь доходит до камеры, —
  громкость «открытой» петли, остаток — глухой петли «через крышу»; глухая затихает, если над
  камерой больше 4–20 блоков (пещера). Снег беззвучен. Гром — `Audio::play_thunder(distance)`:
  задержка `distance / 343` с, ближний с треском, дальний — раскаты.
- Там же запоминаются `open_sky` (доля открытого неба) и `roof` (толща над камерой) — по ним
  `App::update_ambience` решает, пещера это или открытое место ([gameplay.md](gameplay.md)).

## Снег копится (`simulation/snowfall.rs`, сервер)

`Snowfall::update` (каждый тик сервера, после фермерства): при силе осадков `Weather::rain`
≥ 0.1 проверяет `SAMPLES_PER_SECOND` = 30 × сила случайных столбцов в квадрате ±48 блоков
вокруг каждого игрока. Если в столбце идёт снег (`Biome::freezes` или высота ≥ `SNOW_HEIGHT`
= 190, константа в `simulation::weather`), `settle` наращивает слой снега на верхнем блоке
(`World::precipitation_height`) до `MAX_EIGHTHS` = 4/8 или кладёт новый слой 2/16 на твёрдый
куб или крону (растение под ним пропадает). Изменения — обычные `set_block`: уходят
клиентам `BlockChanges` и сохраняются.

## Отрисовка

- `WeatherStrip` (48 байт, instance): начало + полуширина, конец + непрозрачность/яркость,
  `params` = (вид, случайное число столба, густота). Вершинный шейдер разворачивает полосу к
  камере вокруг её оси (6 вершин на instance, один `draw` на всё). Верх столба сдвинут
  против ветра облаков (+X): дождь наклонён на `RAIN_SLANT` = 0.2 блока на блок падения, снег —
  на `SNOW_SLANT` = 0.1.
- `weather.wgsl`: столб делится на `LANES` = 3 полосы; у каждой своя фаза и скорость. Капли —
  штрихи, падающие по **мировой** высоте (соседние столбы стыкуются), снежинки — точки с
  покачиванием. Густота < 1 гасит часть полос. У камеры (1–4 блока) и к верху столба —
  растворение; туман как у мира. Молния — `LIGHTNING_COLOR` в HDR (светится через bloom).
- Рисуется после воды (translucent), без записи глубины, с альфа-смешиванием, группы
  привязок мира уже установлены.
- `Atmosphere::overcast` (= `weather.rain()`): сила прямого света × `(1 − 0.85·overcast)` —
  тени и лучи почти пропадают; солнце, луна, зарево — × `(1 − overcast)`, звёзды — × куб;
  облака: порог шума ниже на `OVERCAST_THRESHOLD_DROP` = 0.55 (ступени `COVERAGE_STEPS` = 12 —
  геометрия пересобирается при смене ступени), цвет темнее (`drift.y`); туман ближе
  (`haze_density × (1 − 0.4·overcast)`); небо сереет (`State::sky_color`).
- `Atmosphere::wetness` → `FrameUniform::weather.x`: `wet_surface` в `block.wgsl` — открытые
  небу (`openness`) грани темнее на 25 %, верхние — пятна луж (`value_noise`), отражающие цвет
  неба сильнее под скользящим взглядом. Вода, растения и светящиеся текстуры не мокнут.

## Как сделать

- **Сделать дождь чаще/реже** — `CLEAR_DURATION`, `STORM_DURATION`, `THUNDER_CHANCE`.
- **Новый биом без осадков или со снегом** — `Biome::precipitation`.
- **Брызги капель на земле** — `WeatherView::splash_point` / `splash_rate` → `Particles::rain_splashes` ([particles.md](particles.md)).
- **Новый вид полосы** — вариант `WeatherKind`, ветка в `fs_main` (`params.x`).

## Тесты

`simulation::weather`: смена погоды и плавный переход, молнии только в грозу и на заданном
расстоянии, JSON туда-обратно и старая строка (`weather_round_trips_and_old_text_is_read`). `world::tests::precipitation_stops_on_roofs_but_not_on_plants`.
`weather_view::tests::bolt_reaches_the_ground_from_the_clouds`. `audio`: петли дождя и гром
слышны, в границах, стык петли без щелчка. `clouds`: в ливень тучи — больше 85 % неба.
Картинка — `target/world-preview-8.png` (гроза: дождь, молния, мокрая земля).
