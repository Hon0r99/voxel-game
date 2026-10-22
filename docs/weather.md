# Погода: дождь, снег, гроза

Погода общая для мира, а что из неё видно и слышно, решает место, где стоит игрок: в пустыне
под тучами сухо, в снежных биомах и высоко в горах идёт снег.

**Файлы:** [`src/simulation/weather.rs`](../src/simulation/weather.rs) (состояние) ·
[`src/weather_view.rs`](../src/weather_view.rs) (у игрока: осадки, молнии, намокание, звук) ·
[`src/renderer/weather.rs`](../src/renderer/weather.rs) + [`shaders/weather.wgsl`](../shaders/weather.wgsl) (отрисовка) ·
`World::precipitation_height` ([`world/mod.rs`](../src/world/mod.rs)) ·
`Biome::precipitation` ([`generation/biomes.rs`](../src/world/generation/biomes.rs)) ·
`Audio::set_rain` / `play_thunder` ([`audio.rs`](../src/audio.rs)) ·
[`src/simulation/lightning.rs`](../src/simulation/lightning.rs) (удар молнии меняет мир) ·
[`src/simulation/rainfall.rs`](../src/simulation/rainfall.rs) (грибы после дождя) ·
[`src/simulation/phenomena.rs`](../src/simulation/phenomena.rs) (редкие явления, метеорит)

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

## Молния меняет мир (`simulation/lightning.rs`, сервер)

`Weather::update` даёт смещение удара; `Server::lightning` откладывает его от случайного
игрока вне паузы и получает столбец мира. Если столбец загружен (`precipitation_height`),
`lightning::strike(world, hit, rng)` для верхнего блока `hit` возвращает `StrikeEffect`:

- **`Felled`** — в сгенерированную листву (`Persistent(false)`) или древесину: под кроной
  ищется ствол (`find_trunk`, ±2 по горизонтали, до 24 вниз), его основание должно стоять на
  земле. Древесина выше пня (`STUMP` = 2 блока), связанная со стволом по 26 соседям (не
  дальше `TREE_REACH` = 8 от ствола, не больше `MAX_TREE_WOOD`), исчезает; верх ложится
  бревном того же блока в случайную сторону, пока земля ровная (не длиннее `MAX_FALLEN` = 7).
  Листва без древесины опадает сама ([simulation.md](simulation.md#опадание-листвы-leavesrs)).
- **`Fulgurite`** — песок крестом вокруг и до двух блоков вниз становится стеклом.
- **`Scorched`** — трава, подзол, сухая трава крестом (углы — через раз) выгорают до земли с
  растениями сверху; трава потом прорастает снова.
- Мобы ближе `MOB_RADIUS` = 3 получают `MOB_DAMAGE` = 8 и загораются (`Mob::strike`):
  погибший роняет жареное мясо.

`Event::Strike(column)` — абсолютный столбец; получают игроки ближе `STRIKE_RANGE` = 512.
У клиента `WeatherView::update` рисует молнию в столбце и считает задержку грома от камеры.

## Грибы после дождя (`simulation/rainfall.rs`, сервер)

`Rainfall::update` (каждый тик сервера, после снега): при силе дождя ≥ 0.3 проверяет
`SAMPLES_PER_SECOND` = 0.5 × сила случайных столбцов в квадрате ±48 вокруг каждого игрока в
лесах, джунглях, тайге и болоте. `mushroom_spot`: спуск от верха столбца сквозь
сгенерированную листву (поставленная игроком не считается) до травы или подзола со свободной
клеткой сверху; гриб растёт только под пологом и если в квадрате ±`CROWD_RADIUS` (±2 по
высоте) грибов меньше `MAX_NEARBY`. Бурый — 2 из 3, красный — 1 из 3.

## Редкие явления (`simulation/phenomena.rs`)

`Phenomena` — поле `Weather::phenomena`: сохраняется в `world.json` и уходит клиентам вместе
с погодой. Сервер зовёт `Phenomena::update(seconds, rain)` каждый тик; шансы бросаются раз в
сутки на ночь (доля суток ≥ 0.5) и раз на рассвет, без уведомлений:

| Явление | Условие и шанс | Что видно |
|---------|----------------|-----------|
| `Mist` — туман в низинах | рассвет, дождь (> 0.3) был не раньше полусуток назад, сейчас сухо; `MIST_CHANCE` = 40 % | `State::mist`: туман у земли вплотную (`haze_density` × до 0.2) ниже `SEA_LEVEL` + `MIST_LOW` = 14, к +`MIST_HIGH` = 40 над ним проходит — с холма видно ясно |
| `Aurora` — большое сияние | ночь, `AURORA_CHANCE` = 1/24 | `State::aurora`: к сиянию биома + `GREAT_AURORA` = 1 — видно во всех биомах, в снежных ярче |
| `Fireflies` — ночь светлячков | ночь, `FIREFLIES_CHANCE` = 1/16 | светлячков до `SWARM_FIREFLIES` = 5 раз больше × `Biome::fireflies` (болото и река — 1, леса и луга — 0.5, прочее — 0.15) |
| `Meteor` — метеорит | ночь, `METEOR_CHANCE` = 1/30, в случайный момент `METEOR_WINDOW` | след в небе, удар, кратер с рудой |

Окно явления — `Occurrence { start, end }` (секунды часов мира); `strength` нарастает и
угасает за минуту (туман — за две). Метеорит, не упавший за `METEOR_STALE` = 60 с после
`start` (сон, сервер стоял), отменяется. Дев-режим: `/event <mist|aurora|fireflies|meteor>`
— `Phenomena::order`, явление сейчас.

**Метеорит.** `update` отдаёт смещение 64–104 блока (`METEOR_DISTANCE`: дальше полосы, где
игроки меняют мир, но в загруженных на сервере столбцах). `Server::meteor` сразу шлёт
`Event::Meteor(column)` игрокам ближе `METEOR_RANGE` = 1024 и через `METEOR_FALL_SECONDS` =
2.5 с (`update_meteors`) бьёт в верхний блок столба, если загружены столбцы вокруг (±16):
`phenomena::crater` выбивает чашу радиусом `CRATER_RADIUS` = 4.5 (центр на `CRATER_LIFT` = 2
выше удара), дно спекается в базальт, на дне — ядро 3×2×3 из обсидиана, железной и золотой
руды и хотя бы одного алмаза, трава по краю выгорает. В воду и туда, где чанки уже
изменены (`World::is_modified`: постройки, шахты, правки), — без кратера. Мобы ближе
`METEOR_MOB_RADIUS` = 6 получают `METEOR_MOB_DAMAGE` = 10 и загораются. У клиента
`WeatherView::meteor` ведёт огненный хвост (`WeatherStrip::meteor`) с 260 блоков в стороне и
180 выше к точке удара; в момент удара — вспышка, гром (`play_thunder`) и клубы дыма
(`take_impacts` → `Particles::puff`).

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
- **Новое редкое явление** — вариант `Phenomenon` (+ `key`, `ALL`), шанс в `roll_night` или
  у рассвета в `Phenomena::update`, отрисовка по `strength` у клиента.

## Тесты

`simulation::lightning`: дерево валится с пнём и одним стволом рядом, бревенчатая стена в
стороне цела; песок — в стекло, трава — в землю, камень без изменений.
`simulation::rainfall::tests::mushrooms_grow_under_canopy_and_not_in_crowds`.
`simulation::phenomena`: ночные явления редки и только ночью, туман — на рассвете после дождя,
явление по команде и JSON, кратер с рудой и без кратера там, где мир менялся.
`server::tests::ordered_lightning_reaches_the_player_as_a_world_column`.
`simulation::weather`: смена погоды и плавный переход, молнии только в грозу и на заданном
расстоянии, JSON туда-обратно и старая строка (`weather_round_trips_and_old_text_is_read`). `world::tests::precipitation_stops_on_roofs_but_not_on_plants`.
`weather_view::tests::bolt_reaches_the_ground_from_the_clouds`. `audio`: петли дождя и гром
слышны, в границах, стык петли без щелчка. `clouds`: в ливень тучи — больше 85 % неба.
Картинка — `target/world-preview-8.png` (гроза: дождь, молния, мокрая земля).
