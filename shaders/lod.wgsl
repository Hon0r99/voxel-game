// Раскладка совпадает с `FrameUniform` в renderer/mod.rs (как в block.wgsl, плюс `lod_view`).
struct Frame {
    view_proj: mat4x4<f32>,
    camera_position: vec4<f32>,
    fog_color: vec4<f32>,
    fog_start: f32,
    fog_end: f32,
    daylight: f32,
    time: f32,
    // xy — центр загруженного мира (x, z), z — край чанков, w — ширина полосы перехода.
    lod: vec4<f32>,
    shadow_view_proj: mat4x4<f32>,
    // xyz — направление на светило, w — сила прямого света.
    light_direction: vec4<f32>,
    // rgb — цвет прямого света.
    light_color: vec4<f32>,
    // Карта оттенков травы и листвы (как в block.wgsl).
    tint_rect: vec4<f32>,
    // Каскады теней (как в block.wgsl, функции — в shadow.wgsl).
    shadow_cascades: array<mat4x4<f32>, 4>,
    shadow_radii: vec4<f32>,
    held_light: vec4<f32>,
    // x = 1 — плитки окрашены по уровню детализации.
    lod_view: vec4<f32>,
    // x — намокание (surface.wgsl `soak`); остальные поля до `ambient_*` здесь не используются.
    weather: vec4<f32>,
    inverse_view_proj: mat4x4<f32>,
    screen: vec4<f32>,
    clouds: vec4<f32>,
    // Рассеянный свет (surface.wgsl `ambient_tint`): rgb — оттенок неба сверху (яркость ≈ 1).
    ambient_sky: vec4<f32>,
    // rgb — оттенок отражённого от земли снизу (яркость ≈ 1), a — сила тёплого отскока на боках.
    ambient_ground: vec4<f32>,
    // xyz — откуда идёт отскок от освещённой земли (по горизонтали, от солнца), w — не используется.
    ambient_bounce: vec4<f32>,
    // Поля до `materials` — как в block.wgsl (здесь не используются).
    debug_view: vec4<f32>,
    underwater: vec4<f32>,
    wind: vec4<f32>,
    // x = 1 — карты материалов: блеск и намокание вдали, как вблизи (без рельефа).
    materials: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> frame: Frame;

@group(0) @binding(1)
var tint_map: texture_2d_array<f32>;

@group(0) @binding(2)
var tint_sampler: sampler;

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

fn layer_has(layer: u32, flag: u32) -> bool {
    return (layer_flags[layer / 4u][layer % 4u] & flag) != 0u;
}

// `LodVertex` (world/lod.rs): `data` — биты 0–7 слой текстуры, 8–10 сторона (`Face`),
// 11–14 уровень плитки, 15–22 слой почвы и 23–30 слой камня стенки (у остального — тот же,
// что 0–7).
struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) data: u32,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) @interpolate(flat) layer: u32,
    @location(1) @interpolate(flat) face: u32,
    @location(2) @interpolate(flat) level: u32,
    @location(3) world_position: vec3<f32>,
    // Слои почвы и камня (биты 0–7, 8–15) и верх стенки — у первой вершины квада он и есть
    // (`LodMesh::wall`).
    @location(4) @interpolate(flat) bands: u32,
    @location(5) @interpolate(flat) top: f32,
};

// Полосы стенки, как `SOIL_LAYERS` и `FINE_WALL_LEVELS` в world/lod.rs: сверху блок
// поверхности (на ближних уровнях — блок толщиной), под ним почва, ниже — камень.
const SOIL_LAYERS: f32 = 3.0;
const FINE_WALL_LEVELS: u32 = 2u;

// Слой текстуры пикселя: стенка — одним квадом, полоса выбирается по высоте.
fn band_layer(input: VertexOutput) -> u32 {
    let y = input.world_position.y;
    let soil = select(input.top, input.top - 1.0, input.level < FINE_WALL_LEVELS);
    if y > soil {
        return input.layer;
    }
    if y > input.top - 1.0 - SOIL_LAYERS {
        return input.bands & 0xffu;
    }
    return input.bands >> 8u;
}

// Как в block.wgsl: затенение сторон, их нормали и доли света.
var<private> FACE_SHADE: array<f32, 6> = array<f32, 6>(0.6, 0.6, 1.0, 0.5, 0.8, 0.8);
var<private> FACE_NORMAL: array<vec3<f32>, 6> = array<vec3<f32>, 6>(
    vec3<f32>(1.0, 0.0, 0.0),
    vec3<f32>(-1.0, 0.0, 0.0),
    vec3<f32>(0.0, 1.0, 0.0),
    vec3<f32>(0.0, -1.0, 0.0),
    vec3<f32>(0.0, 0.0, 1.0),
    vec3<f32>(0.0, 0.0, -1.0),
);
const MIN_BRIGHTNESS: f32 = 0.06;
const SKY_AMBIENT: f32 = 0.45;
const EMISSIVE_GLOW: f32 = 1.6;
// Слой текстуры воды (`TextureId::Water`, как в block.wgsl).
const WATER_LAYER: u32 = 10u;
// Насколько темнее воды дно, просвечивающее сквозь неё: вблизи вода полупрозрачна.
const WATER_FLOOR: f32 = 0.3;

// Цвета уровней для подсветки (творческий режим, L).
var<private> LEVEL_COLORS: array<vec3<f32>, 8> = array<vec3<f32>, 8>(
    vec3<f32>(1.0, 0.2, 0.2),
    vec3<f32>(1.0, 0.6, 0.1),
    vec3<f32>(1.0, 1.0, 0.2),
    vec3<f32>(0.3, 1.0, 0.3),
    vec3<f32>(0.2, 0.9, 1.0),
    vec3<f32>(0.3, 0.4, 1.0),
    vec3<f32>(0.8, 0.3, 1.0),
    vec3<f32>(1.0, 1.0, 1.0),
);

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    var output: VertexOutput;
    output.clip_position = frame.view_proj * vec4<f32>(input.position, 1.0);
    output.layer = input.data & 0xffu;
    output.face = (input.data >> 8u) & 7u;
    output.level = (input.data >> 11u) & 15u;
    output.bands = (input.data >> 15u) & 0xffffu;
    output.top = input.position.y;
    output.world_position = input.position;
    return output;
}

// Проход теней: только глубина из положения светила. Вода тени не отбрасывает (вблизи она
// полупрозрачна и в карты не попадает, иначе затенила бы дно): её треугольники вырождаются в
// точку и не дают пикселей.
@vertex
fn vs_shadow(input: VertexInput) -> @builtin(position) vec4<f32> {
    if (input.data & 0xffu) == WATER_LAYER {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    return frame.shadow_view_proj * vec4<f32>(input.position, 1.0);
}

// Текстурные координаты грани по мировым координатам — как у блоков вблизи: на каждый блок
// своя копия текстуры, у стенок верх текстуры смотрит вверх.
fn face_uv(position: vec3<f32>, face: u32) -> vec2<f32> {
    switch face {
        case 0u, 1u: {
            return vec2<f32>(position.z, -position.y);
        }
        case 4u, 5u: {
            return vec2<f32>(position.x, -position.y);
        }
        default: {
            return position.xz;
        }
    }
}

// Плитки, задевающие полосу перехода: ближе края рисуют чанки (в полосе — вперемешку по шуму).
@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    if !far_terrain_here(input.clip_position.xy, input.world_position.xz) {
        discard;
    }
    return shade(input);
}

// Плитки целиком за краем чанков: отбрасывать нечего, а без `discard` GPU Apple отсекает
// перекрытые пиксели до шейдера (HSR).
@fragment
fn fs_beyond(input: VertexOutput) -> @location(0) vec4<f32> {
    return shade(input);
}

// Множитель цвета по климату — как в block.wgsl; `alpha` — маска у `LAYER_TINT_MASK`.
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

fn shade(input: VertexOutput) -> vec4<f32> {
    let layer = band_layer(input);
    let flow = select(vec2<f32>(0.0), vec2<f32>(frame.time * 0.06, frame.time * 0.035), layer == WATER_LAYER)
        + select(vec2<f32>(0.0), vec2<f32>(frame.time * 0.011, frame.time * -0.007), layer_has(layer, LAYER_FLOWING));
    let color = sample_crisp(face_uv(input.world_position, input.face) + flow, layer);
    // Трава, листва и вода вдали окрашены по климату, как вблизи (block.wgsl).
    let tint = biome_tint(layer, input.world_position, color.a);

    // Поверхность под открытым небом: рассеянный свет неба и прямой свет светила с тенями,
    // как у блоков вблизи.
    let normal = FACE_NORMAL[input.face];
    let ambient = frame.daylight * SKY_AMBIENT * FACE_SHADE[input.face] * ambient_tint(normal, false);
    let toward_light = frame.light_direction.xyz;
    let facing = max(dot(normal, toward_light), 0.0);
    var sunlit = 1.0;
    if frame.light_direction.w > 0.0 && facing > 0.0 {
        sunlit = shadow(input.world_position, normal);
    }
    let direct = frame.light_color.rgb * frame.light_direction.w * facing * sunlit;
    var light = max(ambient + direct, vec3<f32>(MIN_BRIGHTNESS));
    // Лава вдали светится и ночью, как вблизи (block.wgsl).
    let emissive = layer_has(layer, LAYER_EMISSIVE);
    if emissive {
        light = max(light, vec3<f32>(1.0));
    }
    let albedo = color.rgb * tint;
    var rgb = albedo * light;
    if emissive {
        let brightest = max(color.r, max(color.g, color.b));
        rgb *= 1.0 + EMISSIVE_GLOW * smoothstep(0.45, 0.85, brightest);
    }
    // Блеск и намокание — как у чанков (surface.wgsl), но без рельефа: вдали мипы карт
    // плоские. Дальний рельеф всегда под открытым небом.
    if frame.materials.x > 0.5 && !emissive && layer != WATER_LAYER {
        let flat = Relief(normal, layer_smoothness(layer), 0.5);
        let soaked = soak(layer, input.face, input.world_position, flat, 1.0);
        rgb = gloss(rgb * soaked.darken, albedo, layer, input.world_position, soaked.relief,
            sunlit * smoothstep(0.0, 0.1, facing), 1.0);
    }
    // Вода — как вблизи (волны, отражение неба, блик), но непрозрачная: дно под ней не
    // нарисовано, вместо него — затемнённый цвет самой воды.
    if layer == WATER_LAYER && input.face == 2u {
        let surface = water_surface(input.world_position, rgb, color.a, sunlit);
        rgb = mix(rgb * WATER_FLOOR, surface.rgb, surface.a);
    }
    if frame.lod_view.x > 0.0 {
        rgb = mix(rgb, LEVEL_COLORS[min(input.level, 7u)] * max(light, vec3<f32>(0.3)), 0.6);
    }
    let distance = length(input.world_position.xz - frame.camera_position.xz);
    let fog = smoothstep(frame.fog_start, frame.fog_end, distance);
    return vec4<f32>(mix(rgb, frame.fog_color.rgb, fog), 1.0);
}
