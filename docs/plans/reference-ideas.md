# План: идеи из сторонних воксельных движков

Разбор Minerust, NyraCraft, binary greedy meshing, shrubbery, bevy_sky_gradient и
worley_biomes (2026-10-11) против нашего кода. Сделанное (фазы M–S: профайлер GPU,
цветокоррекция, цветной рассеянный свет, ночное небо, листья и светлячки, отладочные режимы
F5–F8, FXAA, метрики пула, упакованные квады) описано в документах подсистем и
[../status.md](../status.md). Здесь — только то, что осталось открытым, и отвергнутое с
причинами, чтобы не предлагать его снова.

**Как пользоваться (для агента):** ссылки «Источник» — код сторонних проектов на
зафиксированном коммите. Код не копировать дословно — переносить принцип под наши инварианты
([../architecture.md](../architecture.md#инварианты)). Оптимизации кадра — по
[performance.md](performance.md); каждое изменение мерить `bench_render` до и после.

## Источники

| Проект | Коммит | Лицензия | Что смотреть |
|--------|--------|----------|--------------|
| [B4rtekk1/Minerust](https://github.com/B4rtekk1/Minerust) (MR) | `fb0f09b` | MIT | Тот же стек (`wgpu 30.0.1`): композит, небо, packed quads, GPU-culling, Hi-Z |
| [ASecondOne/NyraCraft](https://github.com/ASecondOne/NyraCraft) (NC) | `993356c` | MIT | Отладочные режимы, консоль команд |
| [cgerikj/binary-greedy-meshing](https://github.com/cgerikj/binary-greedy-meshing) (BGM) | `af8c688` | MIT | Битовый greedy-мешер, квад 8 байт (C++/GLSL) |
| [TanTanDev/binary_greedy_mesher_demo](https://github.com/TanTanDev/binary_greedy_mesher_demo) | `c205532` | MIT/Apache | Тот же мешер на Rust с AO |
| [TanTanDev/shrubbery](https://github.com/TanTanDev/shrubbery) | `6852523` | MIT/Apache | Деревья space colonization |
| [TanTanDev/worley_biomes](https://github.com/TanTanDev/worley_biomes) | `94b16d1` | **нет лицензии** | Только идея, код не брать |

## Открыто (делать по условию)

### R. Дефрагментация `ChunkPool`

Метрики есть (`ChunkPool::memory()` → `PoolMemory`, F3 и `bench_render`); после упакованных
квадов меши на дальности 32 — 236 из 336 МБ. **Делать, если** в F3 после долгой игры с
перемещением фрагментация держится выше ~25 %.

Что сделать: при нехватке места, когда свободного в сумме хватает, — упаковать живые
диапазоны в новый буфер копиями `copy_buffer_to_buffer` и обновить `MeshRange` у
`GpuChunkMesh` (слоты смещений не меняются). Тест в стиле `chunk_pool_grows_and_draws`.
Источник: MR рост/уплотнение арены —
[indirect.rs#L494-L690](https://github.com/B4rtekk1/Minerust/blob/fb0f09bf638b1f23a334ca3855028a0f4c90cb74/src/render/indirect.rs#L494-L690).
Где у нас: [`chunk_pool.rs`](../../src/renderer/chunk_pool.rs),
[renderer.md](../renderer.md#chunkpool-общие-буферы-и-multi-draw).

### P5. Консоль команд ⚠️

`/tp`, `/time`, `/weather`, `/give`, `/gamemode` — удобно для тестов выживания, но это новый
экран ввода текста (есть чат — можно разбирать команды из него). Делать, если творческих
клавиш станет мало; команды — действия сервера ([../multiplayer.md](../multiplayer.md)).
Источник: NC [console.rs](https://github.com/ASecondOne/NyraCraft/blob/993356ca55049c0171c0fb597ea4c6cee856643d/src/app/console.rs).

## Отвергнуто

| Идея | Почему нет |
|------|------------|
| GPU-culling и Hi-Z occlusion (MR [cull.wgsl](https://github.com/B4rtekk1/Minerust/blob/fb0f09bf638b1f23a334ca3855028a0f4c90cb74/src/shaders/cull.wgsl), [hiz.wgsl](https://github.com/B4rtekk1/Minerust/blob/fb0f09bf638b1f23a334ca3855028a0f4c90cb74/src/shaders/hiz.wgsl)) | Решение пользователя 2026-10-11. CPU кадра ≈ 1–1.4 мс, отрисовка — несколько multi-draw, пещеры отсекает BFS (`occlusion.rs`). Риски: мигание при повороте, с reversed-Z пирамида должна брать `min`; на Apple нет `MULTI_DRAW_INDIRECT_COUNT`. Может вернуться в [performance.md](performance.md) только по замерам |
| Битовый greedy-мешер (BGM, TT) | Решение пользователя 2026-10-11. Мешер 0.15 мс на чанк (цель 0.25), не узкое место; слияние зависит от света и AO (`FaceKey`), битовые маски дают только видимость. Брать разве что маску видимых граней, если `bench_meshing` станет узким местом |
| Большие деревья space colonization (shrubbery) | Решение пользователя 2026-10-11. Генерация столбца должна оставаться ≤ 0.7 мс и чистой функцией; дерево шире 3×3 столбцов ломает схему деревьев на границе (`trees_crossing_column_border_match_on_both_sides`) |
| GPU-мешинг (MR `gpu_mesher.rs`) | Нет слияния, света и AO; CPU-мешинг в потоках быстрее нужного |
| Кэш мешей/LOD в RAM или на диске (NC) | Повторный мешинг дешёвый (0.15 мс, плитка LOD ≤ 6 мс в потоках); инвалидация по версии алгоритма — лишняя сложность |
| Worley-биомы | Климатический подход богаче; у репозитория нет лицензии |
| Горячая перезагрузка шейдеров (NC) | Противоречит правилу `include_str!` |
| TAA | Дрожание камеры ломает пиксельные текстуры, вода и частицы дают шлейфы |
| MSAA | Проход глубины, SSAO, копия кадра для воды, HDR-цели — всё пришлось бы делать мультисэмплом; вместо него FXAA (+0.7 мс в 5K, по умолчанию выкл) |
| Пыльца днём на лугах | Мелкие точки на открытом месте выглядят как снег (поэтому пыль только в пещерах) |
