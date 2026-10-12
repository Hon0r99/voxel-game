# Симуляция: игрок, время, здоровье, предметы, мобы

Всё, что меняется со временем по правилам игры. Время, здоровье, предметы на земле, мобы,
фермерство и сон ведёт сервер в своём потоке (тик 50 мс, [multiplayer.md](multiplayer.md)),
вокруг всех игроков сразу; физику своего игрока (`player.rs`) считает клиент. Не зависит от
winit (ввод приходит как `MovementInput`).

**Файлы:** [`src/simulation/player.rs`](../src/simulation/player.rs) ·
[`time.rs`](../src/simulation/time.rs) · [`vitals.rs`](../src/simulation/vitals.rs) ·
[`entities.rs`](../src/simulation/entities.rs) · [`mobs.rs`](../src/simulation/mobs.rs) ·
[`pathfinding.rs`](../src/simulation/pathfinding.rs) ·
[`farming.rs`](../src/simulation/farming.rs) (рост пшеницы, см. [gameplay.md](gameplay.md#фермерство-simulationfarmingrs)) ·
[`sleep.rs`](../src/simulation/sleep.rs) (кровать и сон, см. [gameplay.md](gameplay.md#кровать-и-сон-simulationsleeprs)) · [`src/mob_models.rs`](../src/mob_models.rs) ·
отрисовка — [`renderer/models.rs`](../src/renderer/models.rs), [`renderer/items.rs`](../src/renderer/items.rs)

**Связано:** [app.md](app.md#stateredraw--один-кадр) · [gameplay.md](gameplay.md) ·
[world-blocks-chunks.md](world-blocks-chunks.md) (формы и коллизии) ·
[renderer-atmosphere-post.md](renderer-atmosphere-post.md#время-суток-worldclock) ·
[weather.md](weather.md) (погода, `simulation/weather.rs`)

## Игрок (`player.rs`)

- AABB 0.6 × 1.8, глаза на 1.62; `position` — центр ступней.
- Ходьба 4.3, бег 5.6 блока/с; разгон на земле 60, в воздухе 12; гравитация 32, прыжок 9
  (~1.25 блока); предельная скорость 60; в воде — замедление 0.6, слабая гравитация,
  всплытие пробелом.
- `STEP_HEIGHT` = 0.6 — заход на ступеньку (полублок) без прыжка.
- Полёт (`flying`, `fly_speed` 2–200, с бегом ×4), `noclip` — сквозь блоки.
- Интегрирование шагами `MAX_STEP` = 1/120 с — при предельной скорости за шаг меньше блока.
- `move_body(world, position, velocity, size, ...)` — **общая физика тела игрока и мобов**:
  сдвиг по одной оси и выталкивание из твёрдых параллелепипедов (`shape::solid_boxes` —
  учитывает полублоки, брусья, двери; забор — высотой 1.5, поэтому перебираются и клетки
  на одну ниже тела). `body_touches(world, pos, size, kind)` — вода; `body_contact(world, pos,
  size)` — самое сильное обжигающее касание (`BlockDef::contact`: лава, горящий костёр).
- Лестница (`on_ladder` — тело в клетке лестницы, не в воде): прыжок или шаг вперёд в стену
  (`against_wall` — в прошлом шаге упёрся сбоку) — подъём `CLIMB_SPEED` = 2.4 блока/с,
  приседание — держится на месте, иначе скользит вниз не быстрее 2.4; падение на лестнице
  не копится (урона нет).
- `take_fall_distance` — высота завершённого падения (урон в `vitals`); `teleport`,
  `intersects_block` (нельзя ставить блок в себя), `head_in_water`, `Player::contact`.
- Физика ждёт загрузки столбца под игроком (проверка в `App::redraw`).

## Время (`time.rs`)

`WorldClock { seconds }` — сутки 20 мин; см.
[renderer-atmosphere-post.md](renderer-atmosphere-post.md#время-суток-worldclock).

## Здоровье, сытость, воздух (`vitals.rs`)

Единицы — половинки значков, 0–20. `tick(dt, Exposure { moving, sprinting, head_in_water,
contact }) -> урон`: усталость (покой/ходьба/бег) тратит сытость порциями; регенерация при
сытости ≥ 18; голод бьёт при нуле; воздух 10 с, затем 2 урона/с; касание (`Contact` блока:
лава — 4 урона за 0.5 с, горящий костёр, и стоя на нём, — 1 в секунду) обжигает сразу, затем
раз в `interval`; из нескольких действует самое сильное (`Contact::rate`).
`land(distance)` — урон 1 за блок падения сверх 3. `eat`, `is_hungry`, `is_dead`.
В творческом режиме не тикает.

## Выпавшие предметы (`entities.rs`)

`ItemEntity` — маленький куб с гравитацией (столкновения по осям), не подбирается 1 с после
появления, тянется к ближайшему игроку с 2 блоков, подбирается с 0.9, исчезает через 5 минут;
`id` выдаёт `Entities::spawn_item` (для снимков клиентам).
`Entities::update(world, dt, collectors) -> (индекс предмета, индекс игрока)` — сервер
кладёт подобранное в инвентарь игрока (остаток остаётся лежать). На диск не сохраняются.
Клиент рисует их по снимкам (`ItemView`: предмет, число в стопке, положение, возраст)
объёмными моделями (`hand::dropped_item`: блок — кубиком 0.25, остальное — стоячей объёмной
иконкой 0.4; вращение с фазой от `id`, покачивание; стопка — 2 копии, от 16 — 3), освещение —
`State::brightness_at`. Тени не отбрасывают.

## Мобы (`mobs.rs`)

- `MobKind`: `Pig`, `Sheep`, `Cow` (мирные) и `Zombie`; `size()`, здоровье, добыча (`drop`).
- `Mobs::update(world, dt, MobContext { players, daylight }) -> MobEvents { hits, drops, births }`:
  `players` — центры ступней игроков и можно ли их бить; раз в секунду `try_spawn` около
  каждого игрока; для каждого моба — `think` (ИИ) и физика шагами 1/60 с (`move_body`);
  касание (`body_contact`: лава, горящий костёр) ранит — `Contact::rate` в секунду; мёртвые роняют добычу; дальше 96 блоков от **всех** игроков или выпавшие из
  мира (ниже `WORLD_MIN_Y − 16`) — исчезают. `hits` — `(индекс игрока, урон, направление)`.
- Номер `Mob::id` выдаёт `Mobs::add` (`index_of(id)` — найти); клиент видит мобов как
  `MobView` (`Mob::view`) и бьёт или кормит по номеру.
- Появление на кольце 24–56 блоков от игрока: животные группами на траве (≤ 12 на игрока),
  зомби (≤ 12 на игрока) — где эффективный свет < 7 (`can_spawn_zombie`: ночью на
  поверхности, днём в пещерах; высота проверки — около игрока ±24 в пределах мира); только у
  столбцов с посчитанным светом.
- ИИ: мирные бродят и убегают от удара; зомби видят ближайшего игрока, которого можно бить,
  с 24 блоков, идут по A*, бьют на 3 с отбрасыванием (раз в секунду, вплотную 1.3), горят на
  солнце.
- `Mob::hurt(damage, from)` — красная вспышка 0.5 с и неуязвимость; удар игрока ищет моба
  лучом по `MobView::aabb` у клиента (сравнивается с расстоянием до блока), сервер проверяет
  дальность (`Mobs::raycast` — только в тестах).
- Игрок в творческом режиме или мёртвый (`false` в `players`) — зомби его не атакуют.
- Моб в столбце без посчитанного света (`light_ready` — столбец не загружен) замирает.
- Размножение: `Mobs::feed(index, WHEAT)` — взрослое мирное животное на `LOVE_TIME` = 30 с
  ищет пару (`partners`: ближайший влюблённый того же вида в 8 блоках, идёт к нему по A*),
  детёныш взрослеет на 10 % быстрее. Сошедшиеся ближе `BREED_DISTANCE` = 1.4 рождают
  детёныша (`breed`, `MobEvents::births`), у родителей пауза `BREED_COOLDOWN` = 300 с.
  Детёныш (`age < 0`, `BABY_TIME` = 1200 с) вдвое меньше (`Mob::scale`, `size`, модель),
  добычи не роняет.
- Прирученные (`persistent`: кормленые и рождённые) не исчезают вдали, не входят в предел
  `MAX_ANIMALS` и сохраняются в `mobs.txt` (`serialize` / `load`, вызывает `Server::save`).

## Поиск пути (`pathfinding.rs`)

`find_path(world, start, goal, max_nodes) -> Option<Vec<IVec3>>` — A* по клеткам ног для
мобов ростом до 2 блоков: шаги по 4 направлениям, подъём на блок, спуск до `MAX_DROP` = 3;
полублок и кровать — пол, а не стена; клетка над забором занята (он в полтора блока —
мобы его не перепрыгивают). Двери (и открытые) — стена: мобы их не открывают. Если цель недостижима за `max_nodes` — путь к ближайшей
достигнутой клетке.

## Модели мобов (`mob_models.rs` → `renderer/models.rs`)

Моб — набор цветных параллелепипедов (`Part`: центр, размер, цвет, качание `Swing`: ноги,
вытянутые руки зомби, голова за взглядом).
`mob_boxes(&MobView, brightness, Idle, &mut Vec<ModelBox>)` — коробки с освещением и вспышкой
удара. Голова (`Swing::Head`) поворачивается вокруг шеи модели (`PIG_NECK`, `SHEEP_NECK`,
`COW_NECK`, `ZOMBIE_NECK`): на месте (`Idle::still` — секунд без шага, считает
`State::entity_effects` по `walk_phase`) моб оглядывается, овца и корова каждые ~10 с на 2–3 с
опускают голову пастись, свинья роется (`idle_head`, фаза по `id`, только у клиента);
`player_boxes(&PlayerView, …)` — другой игрок: человечек с рубашкой цвета по номеру игрока
(`SHIRTS`), голова наклоняется по `pitch` вокруг шеи (`NECK`), руки качаются навстречу ногам;
правая (`Swing::RightArm`) с предметом чуть вынесена вперёд и машет при замахе (доля замаха —
по счётчику `PlayerView::swings`, `State::remote_swings`); предмет в ней —
`player_item` (объёмная модель, [renderer.md](renderer.md#как-сделать));
`ModelRenderer` собирает геометрию на CPU каждый кадр (мобов немного), рисует в проходе мира
и в ближние каскады теней (`MODEL_CASCADES`).

## Как сделать

- **Новый моб**: вариант `MobKind` (размер, здоровье, добыча, `is_passive`), правило
  появления в `try_spawn`, поведение в `think`/`desired_velocity`, детали в `mob_models.rs`.
- **Изменить физику игрока** — константы `player.rs`; общая часть с мобами — `move_body`.

## Тесты

- `player.rs`: `falls_and_lands_on_floor`, `walks_onto_slab_without_jumping_but_not_onto_block`,
  `wall_stops_horizontal_movement`, `jump_reaches_about_one_and_a_quarter_blocks`,
  `can_jump_onto_one_block_step`, `ceiling_stops_jump`, `flying_ignores_gravity`,
  `sinks_slowly_in_water`, `reports_fall_height_on_landing`, `player_cell_blocks_placement`,
  `fence_cannot_be_jumped_over`, `climbs_ladder_holds_on_and_slides_down_softly`.
- `vitals.rs`: падение сверх 3 блоков, утопление, регенерация и голод, лава.
- `entities.rs`: падение и покой на земле, полёт к игроку после задержки.
- `mobs.rs`: `zombies_spawn_only_in_darkness`, `zombie_walks_to_player_and_attacks`,
  `killed_pig_drops_meat_and_disappears`, `fed_animals_pair_up_and_have_a_baby_that_grows`,
  `tamed_animals_stay_and_are_saved` (тестовый мир освещён — иначе мобы замирают).
- `pathfinding.rs`: обход стены, ступенька и спуск, путь к ближайшей клетке при недостижимой цели,
  забор — не ступенька (`fence_is_not_a_step`).
- `time.rs`: сон до утра, полдень/полночь, тёплый закат.
- `farming.rs`: вспашка и влажность, посадка только на пашню, рост от света и влаги до спелой,
  высыхание без воды.
- `sleep.rs`: две половины находятся по любой, у каждой половины свой блок, место и пол для
  кровати, выход рядом или на кровать, монстры рядом, засыпание после затемнения.
