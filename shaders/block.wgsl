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
    // Слои текстур, которые окрашиваются по карте оттенков (бит на слой).
    tint_layers: vec4<u32>,
    // Каскады теней (`shadows::CASCADE_RADII`): матрицы, с которыми нарисованы карты,
    // и полуширины их областей в блоках.
    shadow_cascades: array<mat4x4<f32>, 4>,
    shadow_radii: vec4<f32>,
    // Слои светящихся текстур (бит на слой, `EMISSIVE_TEXTURES` в renderer/mod.rs).
    emissive_layers: vec4<u32>,
    // x — уровень света предмета в руке у камеры (0 — нет).
    held_light: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> frame: Frame;

@group(0) @binding(1)
var tint_map: texture_2d<f32>;

@group(0) @binding(2)
var tint_sampler: sampler;

@group(1) @binding(0)
var block_textures: texture_2d_array<f32>;

@group(1) @binding(1)
var block_sampler: sampler;

// Карты теней (группа 2) и `shadow()` — в shadow.wgsl, он дописывается к этому шейдеру.

// Сторона текстуры блока в пикселях (BLOCK_TEXTURE_SIZE в renderer/texture.rs).
const TEXTURE_SIZE: f32 = 16.0;

// Выборка «чётких пикселей» при линейном анизотропном сэмплере: вблизи текстура остаётся
// пиксельной (сглажен только шов между текселями шириной в пиксель экрана), вдали работают
// мипмапы и анизотропия — без ряби и муара. Мип выбирается по исходным производным.
fn sample_crisp(uv: vec2<f32>, layer: u32) -> vec4<f32> {
    let texel = uv * TEXTURE_SIZE;
    let seam = floor(texel + 0.5);
    let width = max(fwidth(texel), vec2<f32>(1e-5));
    let crisp = (seam + clamp((texel - seam) / width, vec2<f32>(-0.5), vec2<f32>(0.5))) / TEXTURE_SIZE;
    return textureSampleGrad(block_textures, block_sampler, crisp, layer, dpdx(uv), dpdy(uv));
}

// Упакованная вершина, раскладка как в `BlockVertex` (meshing.rs), координаты в 1/16 блока:
// `position`: биты 0–26 — x, y, z (по 9 бит); 27–29 — сторона. `uv`: по 10 бит u и v.
// `lighting`: биты 0–7 — слой текстуры; 8–11 — небесный свет; 12–15 — свет от блоков;
// 16–17 — затенение AO; 18 — качается на ветру.
struct VertexInput {
    @location(0) position: u32,
    @location(1) uv: u32,
    @location(2) lighting: u32,
    // Мировые координаты блока (0, 0, 0) чанка — per-instance атрибут.
    @location(3) chunk_origin: vec3<f32>,
};

// Доли блока в координатах вершин (`SUB` в meshing.rs).
const SUB: f32 = 16.0;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) layer: u32,
    @location(2) @interpolate(flat) face: u32,
    // x — открытость небу (0..1), y — AO, z — свет от блоков (0..1).
    @location(3) light: vec3<f32>,
    @location(4) world_position: vec3<f32>,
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
    let strength = select(0.035, 0.09, plant) * gust;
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
};

// Позиция (с качанием), UV, сторона и слой — общее для основного прохода и теней.
fn decode(input: VertexInput) -> Decoded {
    let p = input.position;
    // Координаты упакованы со сдвигом на блок (`POSITION_BIAS` в meshing.rs).
    let local = vec3<f32>(f32(p & 511u), f32((p >> 9u) & 511u), f32((p >> 18u) & 511u)) / SUB - 1.0;
    var out: Decoded;
    out.uv = vec2<f32>(f32(input.uv & 1023u), f32((input.uv >> 10u) & 1023u)) / SUB;
    out.face = (p >> 27u) & 7u;
    out.layer = input.lighting & 0xffu;
    out.world_position = input.chunk_origin + local;
    if ((input.lighting >> 18u) & 1u) == 1u {
        out.world_position += sway(out.world_position, out.face >= 6u);
    }
    return out;
}

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    let decoded = decode(input);
    let sky_light = f32((input.lighting >> 8u) & 15u);
    let block_light = f32((input.lighting >> 12u) & 15u);
    let occlusion = (input.lighting >> 16u) & 3u;

    var output: VertexOutput;
    output.clip_position = frame.view_proj * vec4<f32>(decoded.world_position, 1.0);
    output.uv = decoded.uv;
    output.layer = decoded.layer;
    output.face = decoded.face;
    output.light = vec3<f32>(
        pow(LIGHT_FALLOFF, 15.0 - sky_light),
        AO_BRIGHTNESS[occlusion],
        select(0.0, pow(LIGHT_FALLOFF, 15.0 - block_light), block_light > 0.0),
    );
    output.world_position = decoded.world_position;
    return output;
}

// Множитель цвета по климату для травы и листвы (`renderer/biome_tint.rs`; оттенок хранится
// делённым на `TINT_SCALE` = 2).
fn biome_tint(layer: u32, position: vec3<f32>) -> vec3<f32> {
    let tinted = ((frame.tint_layers[layer / 32u] >> (layer % 32u)) & 1u) == 1u;
    if !tinted || frame.tint_rect.z <= 0.0 {
        return vec3<f32>(1.0);
    }
    let uv = (position.xz - frame.tint_rect.xy) / frame.tint_rect.z;
    return textureSampleLevel(tint_map, tint_sampler, uv, 0.0).rgb * 2.0;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    // Вода медленно течёт: сдвиг UV по времени (текстура повторяется).
    let flow = select(vec2<f32>(0.0), vec2<f32>(frame.time * 0.06, frame.time * 0.035), input.layer == WATER_LAYER);
    let color = sample_crisp(input.uv + flow, input.layer);
    // Просветы в листве и фон у растений: прозрачные пиксели отбрасываются.
    if color.a < 0.5 {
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

    let openness = input.light.x;
    let ao = input.light.y;
    let normal = FACE_NORMAL[input.face];

    // Рассеянный свет неба — по открытости (flood-fill света) и стороне грани.
    let ambient = openness * frame.daylight * SKY_AMBIENT * FACE_SHADE[input.face];
    // Прямой свет светила — только под открытым небом и не в тени.
    let toward_light = frame.light_direction.xyz;
    let facing = select(max(dot(normal, toward_light), 0.0), 0.6, input.face >= 6u);
    // Сколько прямого света доходит до точки: открытость небу и тень.
    var sunlit = smoothstep(0.55, 1.0, openness);
    if frame.light_direction.w > 0.0 && facing > 0.0 && sunlit > 0.0 {
        sunlit *= shadow(input.world_position, normal);
    }
    let direct = frame.light_color.rgb * frame.light_direction.w * facing * sunlit;
    let sky = (vec3<f32>(ambient) + direct) * ao;
    // Каналы не складываются: берётся более яркий, как в Minecraft. Свет факела в руке —
    // тот же канал блоков.
    let block_light = max(input.light.z, held_light(input.world_position, normal, input.face));
    var light = max(max(sky, block_light * ao * BLOCK_LIGHT_TINT), vec3<f32>(MIN_BRIGHTNESS));
    let emissive = is_emissive(input.layer);
    if emissive {
        light = max(light, vec3<f32>(1.0));
    }

    var rgb = color.rgb * biome_tint(input.layer, input.world_position) * light;
    if emissive {
        rgb *= emission(color.rgb);
    }
    var alpha = color.a;
    if input.layer == WATER_LAYER && input.face == 2u {
        let surface = water_surface(input.world_position, rgb, color.a, sunlit);
        rgb = surface.rgb;
        alpha = surface.a;
    }

    // Туман по горизонтальному расстоянию, как в классическом Minecraft.
    let distance = length(input.world_position.xz - frame.camera_position.xz);
    let fog = smoothstep(frame.fog_start, frame.fog_end, distance);
    return vec4<f32>(mix(rgb, frame.fog_color.rgb, fog), alpha);
}

// Свет предмета в руке: уровень падает на единицу за блок от камеры, как у блоков. Стен
// он не учитывает, поэтому грани, отвёрнутые от камеры, не освещаются — свет не пробивает
// стену в соседнюю пещеру.
fn held_light(position: vec3<f32>, normal: vec3<f32>, face: u32) -> f32 {
    let source = frame.held_light.x;
    if source <= 0.0 {
        return 0.0;
    }
    let to_camera = frame.camera_position.xyz - position;
    let distance = length(to_camera);
    let level = source - distance;
    if level <= 0.0 {
        return 0.0;
    }
    let toward = to_camera / max(distance, 1e-3);
    let facing = select(smoothstep(-0.05, 0.25, dot(normal, toward)), 1.0, face >= 6u);
    return pow(LIGHT_FALLOFF, 15.0 - level) * facing;
}

// Светящаяся ли текстура (лава, огонь факела и печи).
fn is_emissive(layer: u32) -> bool {
    return ((frame.emissive_layers[layer / 32u] >> (layer % 32u)) & 1u) == 1u;
}

// Множитель яркости светящегося пикселя: яркие (пламя, лава) выходят за порог свечения
// bloom, тёмные (камень печи, древко факела) остаются как есть.
fn emission(color: vec3<f32>) -> f32 {
    let brightest = max(color.r, max(color.g, color.b));
    return 1.0 + EMISSIVE_GLOW * smoothstep(0.45, 0.85, brightest);
}

// Нормаль поверхности воды: сумма трёх бегущих волн (только наклон, геометрия плоская).
fn water_normal(position: vec2<f32>) -> vec3<f32> {
    let t = frame.time;
    var slope = vec2<f32>(0.0);
    // Направление, частота, амплитуда, скорость.
    let waves = array<vec4<f32>, 3>(
        vec4<f32>(0.96, 0.29, 0.9, 0.05),
        vec4<f32>(-0.37, 0.93, 1.4, 0.035),
        vec4<f32>(0.66, -0.75, 2.3, 0.02),
    );
    let speeds = array<f32, 3>(1.1, 1.6, 2.2);
    for (var i = 0; i < 3; i += 1) {
        let wave = waves[i];
        let phase = dot(wave.xy, position) * wave.z + t * speeds[i];
        slope += wave.xy * (wave.w * wave.z * cos(phase));
    }
    return normalize(vec3<f32>(-slope.x, 1.0, -slope.y));
}

// Поверхность воды: своё тело цвета `body`, отражение неба по Френелю (у горизонта
// вода почти зеркальная и плотнее) и блик светила там, где оно не в тени.
fn water_surface(position: vec3<f32>, body: vec3<f32>, body_alpha: f32, sunlit: f32) -> vec4<f32> {
    let to_eye = normalize(frame.camera_position.xyz - position);
    let normal = water_normal(position.xz);
    let cosine = clamp(abs(dot(to_eye, normal)), 0.0, 1.0);
    let fresnel = 0.03 + 0.97 * pow(1.0 - cosine, 5.0);
    // Небо в отражении светлее у горизонта; ночью тёмное — цвет неба уже это учитывает.
    let sky = frame.fog_color.rgb * 1.15;
    let reflected = reflect(-to_eye, normal);
    let toward_light = frame.light_direction.xyz;
    let highlight = pow(max(dot(reflected, toward_light), 0.0), 180.0) * 6.0;
    let specular = frame.light_color.rgb * frame.light_direction.w * highlight * sunlit;
    let tinted = body * vec3<f32>(0.75, 0.92, 1.0);
    let rgb = mix(tinted, sky, fresnel) + specular;
    return vec4<f32>(rgb, mix(body_alpha, 1.0, fresnel));
}

// Проход теней: только глубина из положения светила.
struct ShadowOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) layer: u32,
};

@vertex
fn vs_shadow(input: VertexInput) -> ShadowOutput {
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
