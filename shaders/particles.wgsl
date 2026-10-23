// Частицы (renderer/particles.rs): квадраты, развёрнутые к камере. Раскладка — начало `Frame`
// из block.wgsl (до карты оттенков: крошки травы и листвы окрашены по климату).
struct Frame {
    view_proj: mat4x4<f32>,
    camera_position: vec4<f32>,
    fog_color: vec4<f32>,
    fog_start: f32,
    fog_end: f32,
    daylight: f32,
    time: f32,
    lod: vec4<f32>,
    shadow_view_proj: mat4x4<f32>,
    light_direction: vec4<f32>,
    light_color: vec4<f32>,
    tint_rect: vec4<f32>,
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

// Флаги слоя (`layer_flags` в renderer/texture.rs, как в block.wgsl).
@group(1) @binding(2)
var<uniform> layer_flags: array<vec4<u32>, 64>;
const LAYER_TINTED: u32 = 1u;
// Окраска только по маске в альфе (бок травы): альфа — не прозрачность.
const LAYER_TINT_MASK: u32 = 8u;
// Окраска по слою листвы и по слою воды карты оттенков.
const LAYER_TINT_FOLIAGE: u32 = 16u;
const LAYER_TINT_WATER: u32 = 32u;

struct ParticleInput {
    // xyz — центр, w — половина стороны.
    @location(0) center: vec4<f32>,
    // Цвет с освещением, a — непрозрачность.
    @location(1) color: vec4<f32>,
    // Крошка: угол кусочка текстуры и его размер. Пятно: x — доля выпавших клеток.
    @location(2) uv: vec4<f32>,
    // x — слой текстуры (0xffffffff — пиксельное пятно); у пятна y — клеток по стороне,
    // z — зерно узора, w — форма (`SHAPE_*`).
    @location(3) layer: vec4<u32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    // Угол квадрата: (−1..1, −1..1).
    @location(0) corner: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) @interpolate(flat) layer: u32,
    @location(4) world_position: vec3<f32>,
    // Пятно: клеток, зерно, форма (как `layer.yzw`).
    @location(5) @interpolate(flat) pattern: vec3<u32>,
    @location(6) @interpolate(flat) dissolve: f32,
};

var<private> CORNERS: array<vec2<f32>, 6> = array<vec2<f32>, 6>(
    vec2<f32>(-1.0, -1.0),
    vec2<f32>(1.0, -1.0),
    vec2<f32>(1.0, 1.0),
    vec2<f32>(-1.0, -1.0),
    vec2<f32>(1.0, 1.0),
    vec2<f32>(-1.0, 1.0),
);

@vertex
fn vs_main(@builtin(vertex_index) index: u32, particle: ParticleInput) -> VertexOutput {
    let corner = CORNERS[index];
    let center = particle.center.xyz;
    let to_camera = normalize(frame.camera_position.xyz - center);
    var right = cross(vec3<f32>(0.0, 1.0, 0.0), to_camera);
    if dot(right, right) < 1e-6 {
        right = vec3<f32>(1.0, 0.0, 0.0);
    }
    right = normalize(right);
    var up = cross(to_camera, right);
    // След лежит на земле носком по направлению шага (`uv.z` — угол, как yaw камеры).
    if particle.layer.x == 0xffffffffu && particle.layer.w == SHAPE_PRINT {
        let yaw = particle.uv.z;
        up = vec3<f32>(sin(yaw), 0.0, -cos(yaw));
        right = vec3<f32>(cos(yaw), 0.0, sin(yaw));
    }
    let world_position = center + (right * corner.x + up * corner.y) * particle.center.w;

    var output: VertexOutput;
    output.clip_position = frame.view_proj * vec4<f32>(world_position, 1.0);
    output.corner = corner;
    output.uv = particle.uv.xy + (vec2<f32>(corner.x, -corner.y) * 0.5 + 0.5) * particle.uv.zw;
    output.color = particle.color;
    output.layer = particle.layer.x;
    output.world_position = world_position;
    output.pattern = particle.layer.yzw;
    output.dissolve = particle.uv.x;
    return output;
}

fn fog(position: vec3<f32>) -> f32 {
    let distance = length(position.xz - frame.camera_position.xz);
    return smoothstep(frame.fog_start, frame.fog_end, distance);
}

// Множитель цвета по климату (трава, листва, вода) — как в block.wgsl; `alpha` — маска у
// `LAYER_TINT_MASK`.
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

fn tint_masked(layer: u32) -> bool {
    return (layer_flags[layer / 4u][layer % 4u] & LAYER_TINT_MASK) != 0u;
}

// Крошка блока: кусочек текстуры, прозрачные пиксели отбрасываются.
@fragment
fn fs_solid(input: VertexOutput) -> @location(0) vec4<f32> {
    let texel = textureSampleLevel(block_textures, block_sampler, input.uv, input.layer, 0.0);
    if texel.a < 0.5 && !tint_masked(input.layer) {
        discard;
    }
    let rgb = texel.rgb * biome_tint(input.layer, input.world_position, texel.a) * input.color.rgb;
    return vec4<f32>(mix(rgb, frame.fog_color.rgb, fog(input.world_position)), 1.0);
}

// Формы пиксельного пятна (`Shape` в renderer/particles.rs).
const SHAPE_BLOB: u32 = 0u;
const SHAPE_HEART: u32 = 1u;
const SHAPE_RING: u32 = 2u;
const SHAPE_PRINT: u32 = 3u;

// Сердечко 7×7, строки сверху вниз, бит x — столбец.
var<private> HEART: array<u32, 7> = array<u32, 7>(
    0x00u, 0x36u, 0x7fu, 0x7fu, 0x3eu, 0x1cu, 0x08u,
);

// Случайное 0..1 для клетки пятна.
fn cell_hash(cell: vec2<u32>, seed: u32) -> f32 {
    var h = (cell.x * 73856093u) ^ (cell.y * 19349663u) ^ (seed * 83492791u);
    h = (h ^ (h >> 13u)) * 1274126177u;
    h = h ^ (h >> 16u);
    return f32(h & 0xffffu) / 65535.0;
}

// Пиксельное пятно: дым, искра, капля, пылинка. Квадрат делится на клетки; клетка либо
// есть целиком, либо нет — плавных краёв и размытия нет, как у текстур блоков.
@fragment
fn fs_pixel(input: VertexOutput) -> @location(0) vec4<f32> {
    let cells = input.pattern.x;
    let seed = input.pattern.y;
    let shape = input.pattern.z;
    let grid = (vec2<f32>(input.corner.x, -input.corner.y) * 0.5 + 0.5) * f32(cells);
    let cell = min(vec2<u32>(grid), vec2<u32>(cells - 1u));
    // Центр клетки в −1..1, y вверх.
    let offset = ((vec2<f32>(cell) + 0.5) / f32(cells) * 2.0 - 1.0) * vec2<f32>(1.0, -1.0);

    var keep = true;
    if shape == SHAPE_HEART {
        keep = ((HEART[min(cell.y, 6u)] >> min(cell.x, 6u)) & 1u) != 0u;
    } else if shape == SHAPE_RING {
        let last = cells - 1u;
        let edge = cell.x == 0u || cell.y == 0u || cell.x == last || cell.y == last;
        let corner = (cell.x == 0u || cell.x == last) && (cell.y == 0u || cell.y == last);
        keep = edge && !corner;
    } else if shape == SHAPE_PRINT {
        // След: вытянутый овал вдоль шага, у каждого свой неровный край.
        let foot = offset / vec2<f32>(0.5, 0.95);
        keep = dot(foot, foot) < 1.0 + 0.25 * (cell_hash(cell, seed) - 0.5);
    } else if cells > 2u {
        // Неровный круг: край клеток у каждой частицы свой.
        keep = length(offset) < 0.95 + 0.3 * (cell_hash(cell, seed) - 0.5);
    }
    if !keep || cell_hash(cell, seed + 1u) < input.dissolve {
        discard;
    }

    // Ступенчатые оттенки клеток и чуть светлее сверху — без градиентов.
    let roll = cell_hash(cell, seed + 2u);
    var shade = 1.0;
    if cells > 2u && shape == SHAPE_BLOB {
        shade = select(select(1.0, 0.82, roll < 0.3), 1.14, roll > 0.8) + 0.08 * offset.y;
    }
    let rgb = mix(input.color.rgb * shade, frame.fog_color.rgb, fog(input.world_position));
    return vec4<f32>(rgb, input.color.a);
}
