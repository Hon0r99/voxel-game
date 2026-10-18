// Объёмные предметы (renderer/items.rs): в руке от первого лица и в руках других игроков.
// Раскладка — начало `Frame` из block.wgsl (до карты оттенков: трава и листва окрашены
// по климату). У руки `view_proj` — своя матрица (`hand_projection`).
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

// Сторона текстуры блока в пикселях (BLOCK_TEXTURE_SIZE в renderer/texture.rs).
const TEXTURE_SIZE: f32 = 16.0;
// Только цвет вершины (NO_TEXTURE в renderer/items.rs).
const NO_TEXTURE: u32 = 0xffffffffu;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) layer: u32,
    // Линейный цвет: освещённость × затенение грани (× цвет у бруса руки).
    @location(3) color: vec3<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) layer: u32,
    @location(2) color: vec3<f32>,
    @location(3) world_position: vec3<f32>,
};

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    var output: VertexOutput;
    output.clip_position = frame.view_proj * vec4<f32>(input.position, 1.0);
    output.uv = input.uv;
    output.layer = input.layer;
    output.color = input.color;
    output.world_position = input.position;
    return output;
}

// Чёткие пиксели вблизи, мипмапы вдали — как `sample_crisp` в sprites.wgsl.
fn sample_crisp(uv: vec2<f32>, layer: u32) -> vec4<f32> {
    let texel = uv * TEXTURE_SIZE;
    let seam = floor(texel + 0.5);
    let width = max(fwidth(texel), vec2<f32>(1e-5));
    let crisp = (seam + clamp((texel - seam) / width, vec2<f32>(-0.5), vec2<f32>(0.5))) / TEXTURE_SIZE;
    return textureSampleGrad(block_textures, block_sampler, crisp, layer, dpdx(uv), dpdy(uv));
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

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    // Выборка — при любом слое (производные в неоднородном ветвлении недопустимы).
    let layer = select(input.layer, 0u, input.layer == NO_TEXTURE);
    let texel = sample_crisp(input.uv, layer);
    var rgb = input.color;
    if input.layer != NO_TEXTURE {
        if texel.a < 0.5 && !tint_masked(input.layer) {
            discard;
        }
        rgb = texel.rgb * biome_tint(input.layer, input.world_position, texel.a) * input.color;
    }
    let distance = length(input.world_position.xz - frame.camera_position.xz);
    let fog = smoothstep(frame.fog_start, frame.fog_end, distance);
    return vec4<f32>(mix(rgb, frame.fog_color.rgb, fog), 1.0);
}
