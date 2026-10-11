# Частицы

Только для вида: на диск не пишутся, на игру не влияют.

**Файлы:** [`src/simulation/particles.rs`](../src/simulation/particles.rs) (симуляция, источники) ·
[`src/renderer/particles.rs`](../src/renderer/particles.rs) + [`shaders/particles.wgsl`](../shaders/particles.wgsl) (отрисовка) ·
вызовы — [`app.rs`](../src/app.rs) (`update_particles`, `particle_instances`, `break_block`, `update_mining`, `update_vitals`, `update_mobs`)

**Связано:** [weather.md](weather.md) (брызги дождя) · [renderer.md](renderer.md#порядок-кадра-encode_frame) ·
[shaders.md](shaders.md) · [simulation.md](simulation.md)

## Симуляция (`Particles`)

- `Particle`: вид, положение, скорость, возраст, срок жизни, половина стороны. Не больше
  `MAX_PARTICLES` = 4000 — новые не появляются.
- Виды (`ParticleKind`) и физика (`physics()` → тяжесть, сопротивление):
  `Crumb { texture, uv }` — кусочек 4×4 текселя текстуры блока (сторона `textures[0]`);
  `Smoke` (поднимается, растёт, тает); `Spark` (светится сам); `Droplet` (гаснет при ударе);
  `Dust` (медленно блуждает); `Puff` (облачко гибели моба);
  `Heart` (розовое пятно над накормленным животным и новорождённым, `Particles::hearts`).
- Столкновения — с твёрдыми блоками (`is_solid`) как с целыми кубами: крошки и искры
  останавливаются по оси удара и скользят (трение 0.6 по полу), остальные гаснут.
- События: `break_block` (24 крошки), `mining` (с грани под прицелом, app — ~12/с),
  `landing(feet, block, fall)` (`(fall − 1.5)·4` крошек, до 30), `splash` (погружение),
  `puff` (на месте выпавшей добычи моба), `rain_splashes(dt, rate, point)` (капли по точкам
  `WeatherView::splash_point`, `splash_rate` = 90·дождь в секунду).
- Источники (`read_emitters`, раз в `EMITTER_PERIOD` = 0.5 с): чанки ±`EMITTER_CHUNK_RADIUS` = 2
  от камеры; чанк без `TORCH`/`FURNACE_LIT`/`LAVA` в палитре пропускается. Факел — дым 1.6/с и
  огонёк 0.8/с, горящая печь — дым 2/с, лава с воздухом сверху — искры 0.12/с на блок (до
  `MAX_LAVA_EMITTERS` = 96 ближайших).
- Пыль — 8/с в кубе ±5 блоков у камеры, только при небесном свете у камеры ниже
  `DUST_MAX_SKY_LIGHT` = 10 (пещеры): на открытом месте она выглядела бы снегом.

## Отрисовка

- `ParticleInstance::of(particle, brightness)` — рост/угасание/цвет по виду; освещённость
  считает `State::brightness_at` (небо × `daylight` и свет блоков), искрам она не нужна
  (HDR-цвет, светятся через bloom).
- `ParticleInstance` (64 байта): центр + полусторона, цвет + альфа, угол и размер кусочка
  текстуры, слой (`NO_TEXTURE` — мягкое пятно). Вершинный шейдер разворачивает квадрат к
  камере (6 вершин на instance).
- Два пайплайна на один буфер (сначала крошки): `fs_solid` — текстура (отсечение по альфе,
  окраска травы и листвы по карте оттенков), запись глубины, рисуется после моделей с
  непрозрачным миром; `fs_soft` — круглое пятно со смешиванием, без записи глубины, после
  воды и осадков. Шейдер объявляет `Frame` до `tint_layers`.

## Как сделать

- **Новый вид** — вариант `ParticleKind`, ветка в `physics()` и в `ParticleInstance::of`.
- **Новый источник** — вариант `Emitter`, блок в `read_emitters` (палитра!) и ветка в `emit`.

## Тесты

`simulation::particles`: крошки падают на пол и гаснут, факел дымит, число частиц ограничено.
Картинка — дым, искры, крошки в `target/world-preview-6.png`.
