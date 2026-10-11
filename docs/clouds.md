# Облака

Два варианта, выбор — настройка «Облака» (`Settings::volumetric_clouds`,
`Renderer::set_volumetric_clouds`): объёмные (по умолчанию) или прежний плоский слой
(`renderer/clouds.rs`, см. [renderer-atmosphere-post.md](renderer-atmosphere-post.md#облака-cloudlayer)).

**Файлы:** [`src/renderer/cloud_volume.rs`](../src/renderer/cloud_volume.rs) ·
[`shaders/cloud_volume.wgsl`](../shaders/cloud_volume.wgsl) (луч) ·
[`shaders/cloud_composite.wgsl`](../shaders/cloud_composite.wgsl) (наложение) ·
`cloud_shadow` в [`block.wgsl`](../shaders/block.wgsl)

**Связано:** [renderer.md](renderer.md#порядок-кадра-encode_frame) · [weather.md](weather.md) ·
[water.md](water.md) (вода отражает облака) · [shaders.md](shaders.md)

## Объёмные облака

- Шум: `cloud_noise()` — бесшовная 3D-текстура 64³ (R8), сумма четырёх октав шума значений
  с периодом, кратным стороне; строится при запуске. Сэмплер с повтором.
- Слой `CLOUD_BOTTOM` = 180 … `CLOUD_TOP` = 250. Плотность: крупная форма (период
  `SHAPE_SCALE` = 768 блоков, порог по покрытию `mix(0.42, 0.85, облачность)`), профиль по
  высоте (плоское дно, округлый верх), эрозия мелким шумом (период 128). В непогоду — гуще.
- Ветер: сдвиг по X `wind(time)` = `time · 2 блока/с` по модулю 768 (точно в f32 сколь
  угодно долго); мелкий шум идёт в 1.5 раза быстрее (тот же период).
- `fs_march` (половинное разрешение): луч от камеры до пересечения со слоем, не дальше
  рельефа (глубина кадра) и `MAX_DISTANCE` = 3200; 28 шагов со сдвигом по шуму пикселя;
  в каждой точке — 3 шага к светилу (самозатенение), смесь двух фазовых функций
  Хеньи — Гринстейна (серебристый край против солнца), свет неба снизу темнее. Пропускание
  < 0.02 — выход. С `FADE_START` = 1400 облака растворяются в небе.
- `fs_composite`: `кадр · пропускание + свет` (смешивание `One` / `SrcAlpha`) — после
  прохода мира, до копии кадра для воды. Под водой не рисуются.
- Тени на земле (`cloud_shadow`, только при `FrameUniform::clouds.z` = 1): точка середины
  слоя на луче к светилу, та же форма без эрозии → прямой свет × до 0.3. Данные —
  `FrameUniform::clouds` (ветер, облачность, включено), шум — группа 0, binding 4–5.

## Как сделать

- **Выше/ниже/толще** — `CLOUD_BOTTOM`/`CLOUD_TOP` в `cloud_volume.wgsl` и `block.wgsl`.
- **Больше/меньше облаков** — `coverage()` (и та же формула в `cloud_shadow`).
- **Дешевле** — `STEPS`, `LIGHT_STEPS`; разрешение — `Targets::new`.

## Тесты

`cloud_volume::tests::cloud_noise_tiles_and_spans_the_range` (диапазон, шов, ветер по
модулю). Пайплайны — `shaders_and_pipelines_pass_validation` (с `encode_march`). Картинки —
все `world_preview` (по умолчанию объёмные). На GPU в игре не замерено.
