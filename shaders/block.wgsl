// Раскладка совпадает с `FrameUniform` в renderer/mod.rs. Другие шейдеры объявляют только
// начало структуры.
struct Frame {
    view_proj: mat4x4<f32>,
    camera_position: vec4<f32>,
    fog_color: vec4<f32>,
    fog_start: f32,
    fog_end: f32,
    // Яркость неба: 1 днём, около 0.2 ночью.
    daylight: f32,
    // Секунды (по модулю периода анимаций) — для воды и ветра.
    time: f32,
    lod: vec4<f32>,
    // Вид-проекция карты теней (из положения солнца или луны).
    shadow_view_proj: mat4x4<f32>,
    // xyz — направление на светило, w — сила прямого света (0 в сумерках).
    light_direction: vec4<f32>,
    // rgb — цвет прямого света, a — радиус области теней.
    light_color: vec4<f32>,
    // Карта оттенков травы и листвы: xy — угол (x, z), z — сторона в блоках (0 — карты нет).
    tint_rect: vec4<f32>,
    // Каскады теней (`shadows::CASCADE_RADII`): матрицы, с которыми нарисованы карты,
    // и полуширины их областей в блоках.
    shadow_cascades: array<mat4x4<f32>, 4>,
    shadow_radii: vec4<f32>,
    // x — уровень света предмета в руке у камеры (0 — нет), y — ослабление за блок.
    held_light: vec4<f32>,
    // x = 1 — плитки дальнего рельефа окрашены по уровню детализации (lod.wgsl).
    lod_view: vec4<f32>,
    // x — намокание открытых небу поверхностей, y — облачность непогоды, z — дождь у игрока.
    weather: vec4<f32>,
    // Обратная к view_proj: мировая точка по пикселю и глубине (water.wgsl).
    inverse_view_proj: mat4x4<f32>,
    // xy — размер кадра в пикселях, z = 1 — затенение SSAO посчитано (renderer/ssao.rs).
    screen: vec4<f32>,
    // x — сдвиг ветра облаков, y — облачность, z = 1 — объёмные облака (тени на земле).
    clouds: vec4<f32>,
    // Рассеянный свет (surface.wgsl `ambient_tint`): rgb — оттенок неба сверху (яркость ≈ 1).
    ambient_sky: vec4<f32>,
    // rgb — оттенок отражённого от земли снизу (яркость ≈ 1), a — сила тёплого отскока на боках.
    ambient_ground: vec4<f32>,
    // xyz — откуда идёт отскок от освещённой земли (по горизонтали, от солнца), w — не используется.
    ambient_bounce: vec4<f32>,
    // x — отладочный режим отображения чанков (`DebugView` в renderer/mod.rs, 0 — обычный).
    debug_view: vec4<f32>,
    // x = 1 — камера под водой, y — высота поверхности воды над ней (каустика на дне).
    underwater: vec4<f32>,
    // x — сила ветра в растительности (0 — настройка «Эффекты: минимум»).
    wind: vec4<f32>,
    // x = 1 — карты материалов включены (рельеф пикселей).
    materials: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> frame: Frame;

@group(0) @binding(1)
var tint_map: texture_2d_array<f32>;

@group(0) @binding(2)
var tint_sampler: sampler;

// Затенение SSAO половинного разрешения: r — рассеянный свет, g — прямой (контактные тени).
@group(0) @binding(3)
var screen_occlusion: texture_2d<f32>;

// Шум объёмных облаков (renderer/cloud_volume.rs) и сэмплер с повтором — тени облаков.
@group(0) @binding(4)
var cloud_noise: texture_3d<f32>;

@group(0) @binding(5)
var cloud_sampler: sampler;

// Слой облаков, масштабы шума и сетка колонок — как в cloud_volume.wgsl.
const CLOUD_BOTTOM: f32 = 180.0;
const CLOUD_TOP: f32 = 250.0;
const CLOUD_SHAPE_SCALE: f32 = 768.0;
const CLOUD_DETAIL_SCALE: f32 = 128.0;
const CLOUD_CELL: f32 = 12.0;
const CLOUD_LAYER: f32 = 10.0;
const CLOUD_LEVELS: f32 = 7.0;

@group(1) @binding(0)
var block_textures: texture_2d_array<f32>;

@group(1) @binding(1)
var block_sampler: sampler;

// Флаги слоя (`layer_flags` в renderer/texture.rs): окраска по климату, свечение, течение
// (лава). По слову на слой, 256 слоёв.
@group(1) @binding(2)
var<uniform> layer_flags: array<vec4<u32>, 64>;
const LAYER_TINTED: u32 = 1u;
// Окраска только по маске в альфе (бок травы): альфа — не прозрачность.
const LAYER_TINT_MASK: u32 = 8u;
// Окраска по слою листвы и по слою воды карты оттенков.
const LAYER_TINT_FOLIAGE: u32 = 16u;
const LAYER_TINT_WATER: u32 = 32u;
const LAYER_EMISSIVE: u32 = 2u;
const LAYER_FLOWING: u32 = 4u;
// У слоя есть рельеф в карте материала (`texture::LAYER_RELIEF`).
const LAYER_RELIEF: u32 = 64u;
// В слое есть металл: пиксели глаже `METAL_MIN_SMOOTHNESS` (`texture::LAYER_METAL`).
const LAYER_METAL: u32 = 128u;
const METAL_MIN_SMOOTHNESS: f32 = 0.45;
// Биты 8–15 слова слоя — пористость × 255 (`texture::LAYER_POROSITY_SHIFT`).
const LAYER_POROSITY_SHIFT: u32 = 8u;
// Биты 16–23 слова слоя — гладкость слоя без рельефа × 255 (`texture::LAYER_SMOOTHNESS_SHIFT`).
const LAYER_SMOOTHNESS_SHIFT: u32 = 16u;

// Карты материалов (`renderer/material_maps.rs`), слои — как у `block_textures`: rg — наклон
// нормали по u и v (0.5 — плоско), b — гладкость, a — высота пикселя.
@group(1) @binding(3)
var material_maps: texture_2d_array<f32>;

fn layer_has(layer: u32, flag: u32) -> bool {
    return (layer_flags[layer / 4u][layer % 4u] & flag) != 0u;
}

// Карты теней (группа 2) и `shadow()` — в shadow.wgsl, он дописывается к этому шейдеру.

// `sample_crisp`, вода (`water_surface`) и переход к дальнему рельефу (`far_terrain_here`) —
// в surface.wgsl, он тоже дописывается к этому шейдеру.

// Упакованная вершина, раскладка как в `BlockVertex` (meshing.rs), координаты в 1/16 блока:
// `position`: биты 0–26 — x, y, z (по 9 бит); 27–29 — сторона. `uv`: по 10 бит u и v.
// `lighting`: биты 0–7 — слой текстуры; 8–11 — небесный свет; 12–15 — свет от блоков;
// 16–17 — затенение AO; 18 — качается на ветру; 19–20 и 21–22 — четверти уровня неба и блоков.
struct VertexInput {
    @location(0) position: u32,
    @location(1) uv: u32,
    @location(2) lighting: u32,
    // Мировые координаты блока (0, 0, 0) чанка — per-instance атрибут.
    @location(3) chunk_origin: vec3<f32>,
};

// Доли блока в координатах вершин (`SUB` в meshing.rs).
const SUB: f32 = 16.0;

// `@invariant`: проход глубины и основной проход считают позицию одинаково — основной
// сравнивает глубину на равенство (`GreaterEqual`).
struct VertexOutput {
    @builtin(position) @invariant clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) layer: u32,
    @location(2) @interpolate(flat) face: u32,
    // x — открытость небу (0..1), y — AO, z — свет от блоков (0..1).
    @location(3) light: vec3<f32>,
    @location(4) world_position: vec3<f32>,
    // Края грани, за которыми такой же блок (`joins` в meshing.rs): у стекла там нет рамки.
    @location(5) @interpolate(flat) joins: u32,
};

// Рассеянный свет неба на сторонах, как в классическом Minecraft; порядок как в `Face`,
// затем растения-«крестики» (`CROSS_FACE`) и пучки травы декора (`DECOR_FACE` в meshing.rs).
var<private> FACE_SHADE: array<f32, 8> = array<f32, 8>(0.6, 0.6, 1.0, 0.5, 0.8, 0.8, 0.9, 0.9);
var<private> FACE_NORMAL: array<vec3<f32>, 8> = array<vec3<f32>, 8>(
    vec3<f32>(1.0, 0.0, 0.0),
    vec3<f32>(-1.0, 0.0, 0.0),
    vec3<f32>(0.0, 1.0, 0.0),
    vec3<f32>(0.0, -1.0, 0.0),
    vec3<f32>(0.0, 0.0, 1.0),
    vec3<f32>(0.0, 0.0, -1.0),
    vec3<f32>(0.0, 1.0, 0.0),
    vec3<f32>(0.0, 1.0, 0.0),
);

// Сторона пучков травы декора и радиус, к краю которого они растворяются
// (`DECOR_FACE` и `DECOR_DISTANCE` в meshing.rs).
const DECOR_FACE: u32 = 7u;
const DECOR_DISTANCE: f32 = 64.0;

// Яркость за каждую ступень затенения AO (0 — нет, 3 — угол между двумя стенами).
var<private> AO_BRIGHTNESS: array<f32, 4> = array<f32, 4>(1.0, 0.8, 0.65, 0.5);

// Каждый уровень света ниже 15 темнее на 20 %, но не темнее рассеянного минимума,
// чтобы пещеры без источников света не были чёрными провалами.
const LIGHT_FALLOFF: f32 = 0.8;
const MIN_BRIGHTNESS: f32 = 0.06;
// Доля рассеянного света неба; остальное даёт прямое солнце.
const SKY_AMBIENT: f32 = 0.45;
// Насколько ярче полного света горят светящиеся пиксели (порог bloom ≈ 1.4).
const EMISSIVE_GLOW: f32 = 1.6;
// Свет факелов и лавы тёплый.
const BLOCK_LIGHT_TINT: vec3<f32> = vec3<f32>(1.0, 0.85, 0.65);
// Слой текстуры воды (`TextureId::Water`): её поверхность колышется.
const WATER_LAYER: u32 = 10u;

// Качание на ветру: синусы с разными частотами по мировым координатам — соседние блоки
// двигаются согласованно, без щелей. Растения качаются сильнее листвы.
fn sway(position: vec3<f32>, plant: bool) -> vec3<f32> {
    let t = frame.time;
    let phase = position.x * 0.45 + position.z * 0.35 + position.y * 0.2;
    let gust = 0.6 + 0.4 * sin(t * 0.37 + position.x * 0.05 + position.z * 0.04);
    let strength = select(0.035, 0.09, plant) * gust * frame.wind.x;
    return vec3<f32>(
        sin(t * 1.7 + phase) * strength,
        sin(t * 2.3 + phase * 1.3) * strength * 0.3,
        sin(t * 1.1 + phase * 0.8 + 1.3) * strength,
    );
}

struct Decoded {
    world_position: vec3<f32>,
    uv: vec2<f32>,
    face: u32,
    layer: u32,
    joins: u32,
};

// Позиция (с качанием), UV, сторона и слой — общее для основного прохода и теней.
fn decode(input: VertexInput) -> Decoded {
    let p = input.position;
    // Координаты упакованы со сдвигом на блок (`POSITION_BIAS` в meshing.rs).
    let local = vec3<f32>(f32(p & 511u), f32((p >> 9u) & 511u), f32((p >> 18u) & 511u)) / SUB - 1.0;
    var out: Decoded;
    out.uv = vec2<f32>(f32(input.uv & 1023u), f32((input.uv >> 10u) & 1023u)) / SUB;
    out.face = (p >> 27u) & 7u;
    out.joins = (input.uv >> 20u) & 15u;
    out.layer = input.lighting & 0xffu;
    out.world_position = input.chunk_origin + local;
    if ((input.lighting >> 18u) & 1u) == 1u {
        out.world_position += sway(out.world_position, out.face >= 6u);
    }
    return out;
}

// Упакованные квады (`PackedQuad` в meshing.rs, `QUAD_GROUP` в renderer/chunk_pool.rs): по три
// слова на квад. Binding 0–1 группы 3 — копия кадра полупрозрачного прохода (water.wgsl).
@group(3) @binding(2)
var<storage, read> quads: array<u32>;

// Углы граней, UV углов и оси UV сторон — как `FACE_CORNERS`, `CORNER_UVS` и `FACE_UV_AXES`
// в meshing.rs (тест `quad_tables_in_shader_match_mesher`).
var<private> FACE_CORNERS: array<array<vec3<u32>, 4>, 6> = array<array<vec3<u32>, 4>, 6>(
    array<vec3<u32>, 4>(vec3<u32>(1u, 0u, 1u), vec3<u32>(1u, 0u, 0u), vec3<u32>(1u, 1u, 0u), vec3<u32>(1u, 1u, 1u)),
    array<vec3<u32>, 4>(vec3<u32>(0u, 0u, 0u), vec3<u32>(0u, 0u, 1u), vec3<u32>(0u, 1u, 1u), vec3<u32>(0u, 1u, 0u)),
    array<vec3<u32>, 4>(vec3<u32>(0u, 1u, 1u), vec3<u32>(1u, 1u, 1u), vec3<u32>(1u, 1u, 0u), vec3<u32>(0u, 1u, 0u)),
    array<vec3<u32>, 4>(vec3<u32>(0u, 0u, 0u), vec3<u32>(1u, 0u, 0u), vec3<u32>(1u, 0u, 1u), vec3<u32>(0u, 0u, 1u)),
    array<vec3<u32>, 4>(vec3<u32>(0u, 0u, 1u), vec3<u32>(1u, 0u, 1u), vec3<u32>(1u, 1u, 1u), vec3<u32>(0u, 1u, 1u)),
    array<vec3<u32>, 4>(vec3<u32>(1u, 0u, 0u), vec3<u32>(0u, 0u, 0u), vec3<u32>(0u, 1u, 0u), vec3<u32>(1u, 1u, 0u)),
);
var<private> CORNER_UVS: array<vec2<u32>, 4> = array<vec2<u32>, 4>(
    vec2<u32>(0u, 1u), vec2<u32>(1u, 1u), vec2<u32>(1u, 0u), vec2<u32>(0u, 0u),
);
var<private> FACE_UV_AXES: array<vec2<u32>, 6> = array<vec2<u32>, 6>(
    vec2<u32>(2u, 1u), vec2<u32>(2u, 1u), vec2<u32>(0u, 2u), vec2<u32>(0u, 2u), vec2<u32>(0u, 1u), vec2<u32>(0u, 1u),
);

// Вершина упакованного квада — та же, что дал бы `push_quad` (упаковка `BlockVertex`).
// `vertex` = 4 · квад + угол (общий буфер индексов, `base_vertex` — первый квад отрисовки);
// диагональ через углы 1 и 3 — те же индексы на углах, сдвинутых на один.
fn quad_vertex(vertex: u32, chunk_origin: vec3<f32>) -> VertexInput {
    let quad = vertex >> 2u;
    let shape = quads[quad * 3u];
    let light = quads[quad * 3u + 1u];
    let block = quads[quad * 3u + 2u];
    let corner = ((vertex & 3u) + ((shape >> 23u) & 1u)) & 3u;
    let face = (shape >> 12u) & 7u;
    let axes = FACE_UV_AXES[face];
    var extent = vec3<u32>(1u);
    extent[axes.x] = ((shape >> 15u) & 15u) + 1u;
    extent[axes.y] = ((shape >> 19u) & 15u) + 1u;
    let origin = vec3<u32>(shape & 15u, (shape >> 4u) & 15u, (shape >> 8u) & 15u);
    // Со сдвигом на блок, как `POSITION_BIAS` в meshing.rs.
    let position = (origin + FACE_CORNERS[face][corner] * extent) * 16u + vec3<u32>(16u);
    let uv = CORNER_UVS[corner] * vec2<u32>(extent[axes.x], extent[axes.y]) * 16u;
    var input: VertexInput;
    input.position = position.x | (position.y << 9u) | (position.z << 18u) | (face << 27u);
    input.uv = uv.x | (uv.y << 10u);
    input.lighting = (light & 0xffu)
        | (((light >> (16u + 4u * corner)) & 15u) << 8u)
        | (((block >> (4u * corner)) & 15u) << 12u)
        | (((light >> (8u + 2u * corner)) & 3u) << 16u)
        | (((block >> (16u + 2u * corner)) & 3u) << 19u)
        | (((block >> (24u + 2u * corner)) & 3u) << 21u);
    input.chunk_origin = chunk_origin;
    return input;
}

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    return block_vertex(input);
}

// Упакованные квады: вершина из буфера квадов, дальше — как у `vs_main`.
@vertex
fn vs_quad(@builtin(vertex_index) vertex: u32, @location(3) chunk_origin: vec3<f32>) -> VertexOutput {
    return block_vertex(quad_vertex(vertex, chunk_origin));
}

fn block_vertex(input: VertexInput) -> VertexOutput {
    let decoded = decode(input);
    // Уровни с четвертями: свет углов — среднее по клеткам (`corner_light` в meshing.rs).
    let sky_light = f32((input.lighting >> 8u) & 15u) + f32((input.lighting >> 19u) & 3u) * 0.25;
    let block_light = f32((input.lighting >> 12u) & 15u) + f32((input.lighting >> 21u) & 3u) * 0.25;
    let occlusion = (input.lighting >> 16u) & 3u;

    var output: VertexOutput;
    output.clip_position = frame.view_proj * vec4<f32>(decoded.world_position, 1.0);
    output.uv = decoded.uv;
    output.layer = decoded.layer;
    output.face = decoded.face;
    output.joins = decoded.joins;
    output.light = vec3<f32>(
        pow(LIGHT_FALLOFF, 15.0 - sky_light),
        AO_BRIGHTNESS[occlusion],
        // Без света блоков — ноль, плавно, а не скачком с последнего уровня.
        pow(LIGHT_FALLOFF, 15.0 - block_light) * min(block_light, 1.0),
    );
    output.world_position = decoded.world_position;
    return output;
}

// Множитель цвета по климату для травы, листвы и воды (`renderer/biome_tint.rs`: массив карт,
// оттенок хранится делённым на `TINT_SCALE` = 2). У `LAYER_TINT_MASK` (бок травы) окрашено по
// маске `alpha`.
// Слой карты оттенков по флагам слоя текстуры: 0 — трава, 1 — листва, 2 — вода;
// −1 — текстура не окрашивается.
fn tint_layer(flags: u32) -> i32 {
    if (flags & LAYER_TINT_WATER) != 0u {
        return 2;
    }
    if (flags & LAYER_TINT_FOLIAGE) != 0u {
        return 1;
    }
    if (flags & (LAYER_TINTED | LAYER_TINT_MASK)) != 0u {
        return 0;
    }
    return -1;
}

fn biome_tint(layer: u32, position: vec3<f32>, alpha: f32) -> vec3<f32> {
    let flags = layer_flags[layer / 4u][layer % 4u];
    let map_layer = tint_layer(flags);
    if map_layer < 0 || frame.tint_rect.z <= 0.0 {
        return vec3<f32>(1.0);
    }
    let uv = (position.xz - frame.tint_rect.xy) / frame.tint_rect.z;
    let tint = textureSampleLevel(tint_map, tint_sampler, uv, map_layer, 0.0).rgb * 2.0;
    return select(tint, mix(vec3<f32>(1.0), tint, alpha), (flags & LAYER_TINT_MASK) != 0u);
}

// Освещённый цвет грани без воды и тумана — общее для непрозрачного и полупрозрачного
// проходов.
struct Shaded {
    rgb: vec3<f32>,
    alpha: f32,
    // Доля прямого света (открытость небу и тень).
    sunlit: f32,
    // Освещённость точки (для пены на воде).
    light: vec3<f32>,
};

// Цвет текстуры грани без решений об отбрасывании.
fn surface_texture(input: VertexOutput) -> vec4<f32> {
    // Вода медленно течёт, лава — ещё медленнее: сдвиг UV по времени (текстура повторяется).
    let flow = select(vec2<f32>(0.0), vec2<f32>(frame.time * 0.06, frame.time * 0.035), input.layer == WATER_LAYER)
        + select(vec2<f32>(0.0), vec2<f32>(frame.time * 0.011, frame.time * -0.007), layer_has(input.layer, LAYER_FLOWING));
    let uv = input.uv + flow;
    // Производные — до ветвления (в неоднородном потоке они не определены).
    let ddx = dpdx(uv);
    let ddy = dpdy(uv);
    // Соединённое стекло: крайний ряд текселей у края, за которым такое же стекло, — пустой.
    if input.joins != 0u {
        let texel = floor(fract(uv) * TEXTURE_SIZE);
        let last = TEXTURE_SIZE - 1.0;
        let hidden = ((input.joins & 1u) != 0u && texel.x < 0.5)
            || ((input.joins & 2u) != 0u && texel.x > last - 0.5)
            || ((input.joins & 4u) != 0u && texel.y < 0.5)
            || ((input.joins & 8u) != 0u && texel.y > last - 0.5);
        if hidden {
            return vec4<f32>(0.0);
        }
    }
    return sample_crisp_grad(uv, input.layer, ddx, ddy);
}

// Цвет текстуры грани; отбрасывает пиксель там, где грани нет. Общее для прохода глубины и
// основного без него — решения о пропуске должны совпадать, иначе в глубине останутся дыры.
// После прохода глубины основной проход их не повторяет: отброшенный пиксель не совпадёт
// с готовой глубиной (`fs_main_prepassed`).
fn surface_color(input: VertexOutput) -> vec4<f32> {
    let color = surface_texture(input);
    // Просветы в листве и фон у растений: прозрачные пиксели отбрасываются (у маски
    // окраски альфа — не прозрачность).
    if color.a < 0.5 && !layer_has(input.layer, LAYER_TINT_MASK) {
        discard;
    }
    // У края загруженного мира чанки растворяются в дальнем рельефе.
    if far_terrain_here(input.clip_position.xy, input.world_position.xz) {
        discard;
    }
    // Декор к краю своего радиуса растворяется пятнами, без резкой границы.
    if input.face == DECOR_FACE {
        let distance = length(input.world_position.xz - frame.camera_position.xz);
        let fade = smoothstep(DECOR_DISTANCE * 0.65, DECOR_DISTANCE, distance);
        let dither = fract(sin(dot(floor(input.world_position.xz * 4.0), vec2<f32>(12.9898, 78.233))) * 43758.5453);
        if dither < fade {
            discard;
        }
    }
    return color;
}

// Проход глубины: только глубина непрозрачных чанков (для SSAO и раннего отсечения).
@fragment
fn fs_depth(input: VertexOutput) {
    _ = surface_color(input);
}

// Верх колонки облака в ячейке (как `column` в cloud_volume.wgsl; 0 — пусто).
fn cloud_column_top(cell: vec2<f32>) -> f32 {
    let center = (cell + 0.5) * CLOUD_CELL;
    let point = vec3<f32>(center.x, CLOUD_BOTTOM, center.y);
    let shape = textureSampleLevel(cloud_noise, cloud_sampler, point / CLOUD_SHAPE_SCALE, 0.0).r;
    let threshold = 1.0 - mix(0.42, 0.85, frame.clouds.y);
    let fill = smoothstep(threshold, threshold + 0.3, shape);
    if fill <= 0.0 {
        return 0.0;
    }
    let detail = textureSampleLevel(cloud_noise, cloud_sampler, point / CLOUD_DETAIL_SCALE, 0.0).r;
    let levels = clamp(floor(fill * CLOUD_LEVELS + (detail - 0.5) * 2.0 + 0.5), 0.0, CLOUD_LEVELS);
    return select(0.0, CLOUD_BOTTOM + levels * CLOUD_LAYER, levels > 0.0);
}

// Тень облака: точка у дна слоя облаков на луче к светилу — внутри колонки ли она.
fn cloud_shadow(position: vec3<f32>) -> f32 {
    let toward = frame.light_direction.xyz;
    if frame.clouds.z < 0.5 || toward.y < 0.05 {
        return 1.0;
    }
    let height = CLOUD_BOTTOM + CLOUD_LAYER * 0.6;
    let along = (height - position.y) / toward.y;
    if along <= 0.0 {
        return 1.0;
    }
    let point = position + toward * along;
    let cell = floor((point.xz + vec2<f32>(frame.clouds.x, 0.0)) / CLOUD_CELL);
    return select(1.0, 0.3, cloud_column_top(cell) > height);
}

// Затенение SSAO в пикселе: (рассеянный, прямой); без него — (1, 1).
fn occlusion_at(pixel: vec2<f32>) -> vec2<f32> {
    if frame.screen.z < 0.5 {
        return vec2<f32>(1.0);
    }
    let uv = pixel / frame.screen.xy;
    return textureSampleLevel(screen_occlusion, tint_sampler, uv, 0.0).rg;
}

// Пиксель с картой материала: нормаль с рельефом (мировая), гладкость и высота.
struct Relief {
    normal: vec3<f32>,
    smoothness: f32,
    height: f32,
};

// Насколько темнее рассеянный свет и свет блоков в самой глубокой щели (высота 0).
const CAVITY: f32 = 0.25;

// Ось мира, ближайшая к `v` в плоскости грани: UV граней повёрнуты только на 90°, а
// производные мировой позиции вдали от начала координат шумят — направление важнее точности.
fn snap_axis(v: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    let along = v - normal * dot(v, normal);
    let a = abs(along);
    if a.x >= a.y && a.x >= a.z {
        return vec3<f32>(sign(along.x), 0.0, 0.0);
    }
    if a.y >= a.z {
        return vec3<f32>(0.0, sign(along.y), 0.0);
    }
    return vec3<f32>(0.0, 0.0, sign(along.z));
}

// Карта материала пикселя. Вызывается первой во фрагментном шейдере: производные — до
// любых ветвлений и `discard`.
fn relief(input: VertexOutput) -> Relief {
    let duv_dx = dpdx(input.uv);
    let duv_dy = dpdy(input.uv);
    let dp_dx = dpdx(input.world_position);
    let dp_dy = dpdy(input.world_position);
    let normal = FACE_NORMAL[input.face];
    // Без рельефа: настройка выключена, растения и декор, слой без рельефа (в том числе
    // вода — у неё свои нормали). Карта не читается.
    if frame.materials.x < 0.5 || input.face >= 6u || !layer_has(input.layer, LAYER_RELIEF) {
        let flags = layer_flags[input.layer / 4u][input.layer % 4u];
        return Relief(normal, f32((flags >> LAYER_SMOOTHNESS_SHIFT) & 255u) / 255.0, 0.5);
    }
    let texel = textureSampleGrad(material_maps, block_sampler, crisp_uv(input.uv, duv_dx, duv_dy),
        input.layer, duv_dx, duv_dy);
    // Касательные dP/du и dP/dv — обращение матрицы производных UV по экрану.
    let det = duv_dx.x * duv_dy.y - duv_dx.y * duv_dy.x;
    let flip = select(1.0, -1.0, det < 0.0);
    let tangent = snap_axis((dp_dx * duv_dy.y - dp_dy * duv_dx.y) * flip, normal);
    let bitangent = snap_axis((dp_dy * duv_dx.x - dp_dx * duv_dy.x) * flip, normal);
    // В мипах наклон не нормирован (рельеф вдали плоский): z — по длине.
    let slope = texel.rg * 2.0 - vec2<f32>(1.0);
    let up = sqrt(max(1.0 - dot(slope, slope), 0.0));
    let bumped = normalize(tangent * slope.x + bitangent * slope.y + normal * up);
    return Relief(bumped, texel.b, texel.a);
}

fn shade(input: VertexOutput, color: vec4<f32>, use_occlusion: bool, relief: Relief) -> Shaded {
    // Затенение из кадра — только для непрозрачного: под водой в нём дно, а не поверхность.
    let screen = select(vec2<f32>(1.0), occlusion_at(input.clip_position.xy), use_occlusion);

    let openness = input.light.x;
    let ao = input.light.y;
    let normal = FACE_NORMAL[input.face];

    // Рассеянный свет неба — по открытости (flood-fill света) и стороне грани.
    // Щели рельефа темнее в рассеянном свете и свете блоков (прямой свет — по нормали).
    let cavity = 1.0 - CAVITY * max(1.0 - 2.0 * relief.height, 0.0);
    let ambient = openness * frame.daylight * SKY_AMBIENT * FACE_SHADE[input.face] * screen.x
        * ambient_tint(normal, input.face >= 6u) * cavity;
    // Прямой свет светила — только под открытым небом и не в тени.
    let toward_light = frame.light_direction.xyz;
    let facing = select(max(dot(normal, toward_light), 0.0), 0.6, input.face >= 6u);
    // Сколько прямого света доходит до точки: открытость небу и тень.
    var sunlit = smoothstep(0.55, 1.0, openness);
    if frame.light_direction.w > 0.0 && facing > 0.0 && sunlit > 0.0 {
        sunlit *= shadow(input.world_position, normal);
    }
    sunlit *= screen.y * cloud_shadow(input.world_position);
    // Рельеф меняет прямой свет только на освещённой грани: отвёрнутая не загорается от
    // наклона пикселя. На декоре нормаль рельефа — сама грань.
    let lambert = select(max(dot(relief.normal, toward_light), 0.0) * smoothstep(0.0, 0.1, facing),
        facing, input.face >= 6u);
    let direct = frame.light_color.rgb * frame.light_direction.w * lambert * sunlit;
    let sky = (ambient + direct) * ao;
    // Каналы не складываются: берётся более яркий, как в Minecraft. Свет факела в руке —
    // тот же канал блоков.
    let block_light = max(input.light.z, held_light(input.world_position, normal, input.face));
    var light = max(max(sky, block_light * ao * screen.x * cavity * BLOCK_LIGHT_TINT), vec3<f32>(MIN_BRIGHTNESS));
    let emissive = is_emissive(input.layer);
    if emissive {
        light = max(light, vec3<f32>(1.0));
    }

    let albedo = color.rgb * biome_tint(input.layer, input.world_position, color.a);
    var rgb = albedo * light;
    if emissive {
        rgb *= emission(color.rgb, flicker(input));
    }
    if !emissive && input.layer != WATER_LAYER {
        if frame.materials.x > 0.5 && input.face < 6u {
            let soaked = soak(input, relief, openness);
            let gate = smoothstep(0.0, 0.1, facing);
            rgb = gloss(rgb * soaked.darken, albedo, input, soaked.relief, sunlit * gate, openness);
        } else {
            rgb = wet_surface(rgb, input.world_position, input.face, openness);
        }
    }
    // Под водой дно и стены под открытым небом ловят каустику (сверху её добавляет вода).
    if frame.underwater.x > 0.5 && input.layer != WATER_LAYER && input.face < 6u
        && input.world_position.y < frame.underwater.y && normal.y > -0.5 {
        let depth = frame.underwater.y - input.world_position.y;
        rgb *= 1.0 + caustics(input.world_position.xz, frame.time) * caustic_strength(depth) * openness;
    }
    let alpha = select(color.a, 1.0, layer_has(input.layer, LAYER_TINT_MASK));
    return Shaded(rgb, alpha, sunlit, light);
}

// Намокшая поверхность по материалу (с картами материалов вместо `wet_surface`).
struct Soaked {
    relief: Relief,
    // Множитель цвета: мокрое темнее.
    darken: f32,
};

// Гладкость намокшей плотной поверхности (пористость 0); пористая не глянцевеет.
const WET_SMOOTHNESS: f32 = 0.75;
// Гладкость лужи.
const PUDDLE_SMOOTHNESS: f32 = 0.9;

// Дождь на открытой небу грани: пористое (земля, дерево) темнеет сильнее и остаётся
// матовым, плотное (камень, кладка) темнеет слабо и глянцевеет. Сверху — лужи: уровень
// воды — пятна шума, и низкие пиксели рельефа (швы, щели) заливаются раньше выступов.
// Блеск мокрого и луж считает `gloss`.
fn soak(input: VertexOutput, relief: Relief, openness: f32) -> Soaked {
    let wet = frame.weather.x * smoothstep(0.7, 0.95, openness);
    if wet <= 0.0 {
        return Soaked(relief, 1.0);
    }
    let flags = layer_flags[input.layer / 4u][input.layer % 4u];
    let porosity = f32((flags >> LAYER_POROSITY_SHIFT) & 255u) / 255.0;
    var darken = 1.0 - wet * (0.1 + 0.35 * porosity);
    var smoothness = mix(relief.smoothness,
        max(relief.smoothness, WET_SMOOTHNESS * (1.0 - porosity)), wet);
    var normal = relief.normal;
    if input.face == 2u {
        // Шум — по центру текселя: край лужи идёт ступеньками пикселей, как всё в мире.
        let texel = (floor(input.world_position.xz * TEXTURE_SIZE) + 0.5) / TEXTURE_SIZE;
        let spots = smoothstep(0.35, 0.8, value_noise(texel * 0.35));
        // Почва впитывает: луж на ней меньше.
        let level = wet * (0.15 + 0.7 * spots) * (1.0 - 0.25 * porosity);
        let puddle = smoothstep(-0.03, 0.03, level - relief.height);
        smoothness = mix(smoothness, PUDDLE_SMOOTHNESS, puddle);
        normal = normalize(mix(normal, FACE_NORMAL[2], puddle));
        darken *= 1.0 - 0.15 * puddle;
    }
    return Soaked(Relief(normal, smoothness, relief.height), darken);
}

// Ярче этого (× свет светила) блик не бывает: одиночный пиксель не вспыхивает искрой.
const MAX_SPECULAR: f32 = 3.0;
// Наибольшая доля отражённого неба.
const MAX_SKY_REFLECTION: f32 = 0.5;
// Глаже этого — блестит; почва (0.05) и ткань (0.02) пропускаются.
const MIN_GLOSS: f32 = 0.1;
const PI: f32 = 3.14159265;

// Блеск поверхности по гладкости карты материала: отражение неба (Френель — Шлик с
// поправкой на шероховатость) и блик светила (GGX). Металл отражает цветом пикселя,
// остальное — белым с F0 = 0.04. `sunlit` — доля прямого света (тень, открытость) на
// освещённой стороне грани.
fn gloss(rgb: vec3<f32>, albedo: vec3<f32>, input: VertexOutput, relief: Relief, sunlit: f32,
    openness: f32) -> vec3<f32> {
    let smoothness = relief.smoothness;
    // Матовое (почва, трава, ткань) не блестит заметно — и не стоит ничего.
    if smoothness < MIN_GLOSS {
        return rgb;
    }
    let n = relief.normal;
    let v = normalize(frame.camera_position.xyz - input.world_position);
    let nv = max(dot(n, v), 1e-3);
    let metal = layer_has(input.layer, LAYER_METAL) && smoothness > METAL_MIN_SMOOTHNESS;
    let f0 = select(vec3<f32>(0.04), albedo, metal);

    // Небо — у неметаллов (лёд, стекло, полированный камень): доля — по квадрату гладкости,
    // только под открытым небом. Металл, отражая голубое небо, терял бы свой цвет — у него
    // только окрашенный блик светила.
    var result = rgb;
    if !metal {
        let fresnel_sky = 0.04 + (max(smoothness, 0.04) - 0.04) * pow(1.0 - nv, 5.0);
        let sky = fresnel_sky * smoothness * smoothness * smoothstep(0.55, 1.0, openness);
        // Не больше половины: лужа под скользящим взглядом не превращается в серую плиту.
        result = mix(rgb, frame.fog_color.rgb, min(sky, MAX_SKY_REFLECTION));
    }

    let l = frame.light_direction.xyz;
    let nl = dot(n, l);
    if nl > 0.0 && sunlit > 0.0 && frame.light_direction.w > 0.0 {
        let rough = 1.0 - smoothness;
        let a = max(rough * rough, 0.03);
        let a2 = a * a;
        let h = normalize(v + l);
        let nh = max(dot(n, h), 0.0);
        let vh = max(dot(v, h), 0.0);
        let q = nh * nh * (a2 - 1.0) + 1.0;
        let distribution = a2 / (PI * q * q);
        let k = a * 0.5;
        let visibility = 0.25 / ((nl * (1.0 - k) + k) * (nv * (1.0 - k) + k));
        let fresnel = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vh, 5.0);
        let peak = min(distribution * visibility * nl, MAX_SPECULAR);
        result += frame.light_color.rgb * frame.light_direction.w * sunlit * peak * fresnel;
    }
    return result;
}

// Туман по горизонтальному расстоянию, как в классическом Minecraft.
fn apply_fog(rgb: vec3<f32>, position: vec3<f32>) -> vec3<f32> {
    let distance = length(position.xz - frame.camera_position.xz);
    let fog = smoothstep(frame.fog_start, frame.fog_end, distance);
    return mix(rgb, frame.fog_color.rgb, fog);
}

fn is_water_top(input: VertexOutput) -> bool {
    return input.layer == WATER_LAYER && input.face == 2u;
}

// Отладочные режимы (F5): нормали, AO, небесный свет, свет блоков, итоговое освещение,
// чанки разными цветами. Без тумана и текстур (кроме режима чанков).
fn debug_color(input: VertexOutput, shaded: Shaded, relief: Relief) -> vec3<f32> {
    let mode = u32(frame.debug_view.x + 0.5);
    switch mode {
        case 1u: {
            return relief.normal * 0.5 + vec3<f32>(0.5);
        }
        case 7u: {
            return vec3<f32>(relief.smoothness, relief.height, 0.0);
        }
        case 2u: {
            return vec3<f32>(input.light.y);
        }
        case 3u: {
            return vec3<f32>(0.25, 0.55, 1.0) * input.light.x;
        }
        case 4u: {
            return vec3<f32>(1.0, 0.6, 0.2) * input.light.z;
        }
        case 5u: {
            return min(shaded.light, vec3<f32>(1.0));
        }
        default: {
            let chunk = vec3<i32>(floor(input.world_position / 16.0));
            let h = bitcast<vec3<u32>>(chunk) * vec3<u32>(73856093u, 19349663u, 83492791u);
            let hash = (h.x ^ h.y ^ h.z) * 2654435761u;
            let tint = vec3<f32>(f32(hash & 255u), f32((hash >> 8u) & 255u), f32((hash >> 16u) & 255u)) / 255.0;
            let gray = dot(shaded.rgb, vec3<f32>(0.3, 0.6, 0.1));
            return mix(vec3<f32>(gray), tint, 0.6);
        }
    }
}

// Каркас (F6): рёбра треугольников чанков поверх мира, цвет — по стороне грани.
@fragment
fn fs_wire(input: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(FACE_NORMAL[input.face] * 0.4 + vec3<f32>(0.5), 1.0);
}

// Непрозрачный проход (и запасной для воды без кадра под ней).
@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let relief = relief(input);
    return opaque_color(input, surface_color(input), relief);
}

// Непрозрачный проход по готовой глубине (сравнение на равенство, без записи): пиксели,
// отброшенные в проходе глубины, туда не попадают, поэтому без `discard` — на тайловом GPU
// перекрытое отбрасывается до шейдера.
@fragment
fn fs_main_prepassed(input: VertexOutput) -> @location(0) vec4<f32> {
    let relief = relief(input);
    return opaque_color(input, surface_texture(input), relief);
}

fn opaque_color(input: VertexOutput, color: vec4<f32>, relief: Relief) -> vec4<f32> {
    let shaded = shade(input, color, true, relief);
    if frame.debug_view.x > 0.5 {
        return vec4<f32>(debug_color(input, shaded, relief), shaded.alpha);
    }
    var rgb = shaded.rgb;
    var alpha = shaded.alpha;
    if is_water_top(input) {
        let surface = water_surface(input.world_position, rgb, alpha, shaded.sunlit);
        rgb = surface.rgb;
        alpha = surface.a;
    }
    return vec4<f32>(apply_fog(rgb, input.world_position), alpha);
}

// Полупрозрачный проход: поверхность воды сверху видит кадр непрозрачного мира под собой
// (water.wgsl) — преломление, цвет по глубине, пена, отражения в экранном пространстве.
@fragment
fn fs_translucent(input: VertexOutput) -> @location(0) vec4<f32> {
    let relief = relief(input);
    let shaded = shade(input, surface_color(input), false, relief);
    var rgb = shaded.rgb;
    var alpha = shaded.alpha;
    if is_water_top(input) {
        if frame.camera_position.y > input.world_position.y {
            rgb = water_scene(input.world_position, input.clip_position.xy, shaded);
            alpha = 1.0;
        } else {
            // Снизу — прежняя поверхность: кадра над водой в копии нет.
            let surface = water_surface(input.world_position, rgb, alpha, shaded.sunlit);
            rgb = surface.rgb;
            alpha = surface.a;
        }
    }
    return vec4<f32>(apply_fog(rgb, input.world_position), alpha);
}

// Сглаженный шум значений — пятна луж.
fn value_noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let h = vec2<f32>(127.1, 311.7);
    let a = fract(sin(dot(cell, h)) * 43758.5453);
    let b = fract(sin(dot(cell + vec2<f32>(1.0, 0.0), h)) * 43758.5453);
    let c = fract(sin(dot(cell + vec2<f32>(0.0, 1.0), h)) * 43758.5453);
    let d = fract(sin(dot(cell + vec2<f32>(1.0, 1.0), h)) * 43758.5453);
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// Намокшая под дождём поверхность (только открытая небу): темнее, а на верхних гранях —
// пятна луж, отражающие небо, сильнее под скользящим взглядом.
fn wet_surface(rgb: vec3<f32>, position: vec3<f32>, face: u32, openness: f32) -> vec3<f32> {
    let wet = frame.weather.x * smoothstep(0.7, 0.95, openness);
    if wet <= 0.0 || face >= 6u {
        return rgb;
    }
    var result = rgb * (1.0 - 0.25 * wet);
    if face == 2u {
        let view = normalize(frame.camera_position.xyz - position);
        let fresnel = pow(1.0 - max(view.y, 0.0), 3.0);
        let puddle = smoothstep(0.45, 0.75, value_noise(position.xz * 0.35));
        let reflection = wet * (0.05 + 0.5 * puddle) * (0.15 + 0.85 * fresnel);
        result = mix(result, frame.fog_color.rgb, reflection);
    }
    return result;
}

// Свет предмета в руке: уровень падает на `held_light.y` за блок от камеры (у факела 1,
// как у блоков; фонарь светит дальше). Стен
// он не учитывает, поэтому грани, отвёрнутые от камеры, не освещаются — свет не пробивает
// стену в соседнюю пещеру.
fn held_light(position: vec3<f32>, normal: vec3<f32>, face: u32) -> f32 {
    let source = frame.held_light.x;
    if source <= 0.0 {
        return 0.0;
    }
    let to_camera = frame.camera_position.xyz - position;
    let distance = length(to_camera);
    let level = source - distance * frame.held_light.y;
    if level <= 0.0 {
        return 0.0;
    }
    let toward = to_camera / max(distance, 1e-3);
    let facing = select(smoothstep(-0.05, 0.25, dot(normal, toward)), 1.0, face >= 6u);
    return pow(LIGHT_FALLOFF, 15.0 - level) * facing;
}

// Светящаяся ли текстура (лава, огонь факела и печи).
fn is_emissive(layer: u32) -> bool {
    return layer_has(layer, LAYER_EMISSIVE);
}

// Множитель яркости светящегося пикселя: яркие (пламя, лава) выходят за порог свечения
// bloom, тёмные (камень печи, древко факела) остаются как есть. `flicker` — мерцание.
fn emission(color: vec3<f32>, flicker: f32) -> f32 {
    let brightest = max(color.r, max(color.g, color.b));
    return 1.0 + EMISSIVE_GLOW * flicker * smoothstep(0.45, 0.85, brightest);
}

// Мерцание огня ~0.55..1.35: волны яркости бегут по текселям вверх, у каждого блока своя
// фаза — пламя «пляшет» без кадров анимации в текстуре.
fn flicker(input: VertexOutput) -> f32 {
    let texel = floor(fract(input.uv) * TEXTURE_SIZE);
    let cell = floor(input.world_position);
    let phase = fract(sin(dot(cell, vec3<f32>(12.9898, 78.233, 37.719))) * 43758.547) * 6.283;
    let t = frame.time;
    return 0.95
        + 0.25 * sin(t * 9.0 + texel.y * 1.1 + texel.x * 0.4 + phase)
        + 0.15 * sin(t * 14.3 + texel.y * 2.3 - texel.x * 0.9 + phase * 1.7);
}

// Проход теней: только глубина из положения светила.
struct ShadowOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) layer: u32,
};

@vertex
fn vs_shadow(input: VertexInput) -> ShadowOutput {
    return shadow_vertex(input);
}

@vertex
fn vs_shadow_quad(@builtin(vertex_index) vertex: u32, @location(3) chunk_origin: vec3<f32>) -> ShadowOutput {
    return shadow_vertex(quad_vertex(vertex, chunk_origin));
}

fn shadow_vertex(input: VertexInput) -> ShadowOutput {
    let decoded = decode(input);
    var output: ShadowOutput;
    output.clip_position = frame.shadow_view_proj * vec4<f32>(decoded.world_position, 1.0);
    output.uv = decoded.uv;
    output.layer = decoded.layer;
    return output;
}

// Просветы листвы и растений не отбрасывают тень.
@fragment
fn fs_shadow(input: ShadowOutput) {
    let alpha = textureSampleLevel(block_textures, block_sampler, input.uv, input.layer, 0.0).a;
    if alpha < 0.5 {
        discard;
    }
}
