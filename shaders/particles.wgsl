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
var tint_map: texture_2d<f32>;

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

struct ParticleInput {
    // xyz — центр, w — половина стороны.
    @location(0) center: vec4<f32>,
    // Цвет с освещением, a — непрозрачность.
    @location(1) color: vec4<f32>,
    // Угол кусочка текстуры и его размер.
    @location(2) uv: vec4<f32>,
    // x — слой текстуры (0xffffffff — мягкое пятно).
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
    let up = cross(to_camera, right);
    let world_position = center + (right * corner.x + up * corner.y) * particle.center.w;

    var output: VertexOutput;
    output.clip_position = frame.view_proj * vec4<f32>(world_position, 1.0);
    output.corner = corner;
    output.uv = particle.uv.xy + (vec2<f32>(corner.x, -corner.y) * 0.5 + 0.5) * particle.uv.zw;
    output.color = particle.color;
    output.layer = particle.layer.x;
    output.world_position = world_position;
    return output;
}

fn fog(position: vec3<f32>) -> f32 {
    let distance = length(position.xz - frame.camera_position.xz);
    return smoothstep(frame.fog_start, frame.fog_end, distance);
}

// Множитель цвета по климату для травы и листвы — как в block.wgsl; `alpha` — маска у
// `LAYER_TINT_MASK`.
fn biome_tint(layer: u32, position: vec3<f32>, alpha: f32) -> vec3<f32> {
    let flags = layer_flags[layer / 4u][layer % 4u];
    let masked = (flags & LAYER_TINT_MASK) != 0u;
    if (flags & (LAYER_TINTED | LAYER_TINT_MASK)) == 0u || frame.tint_rect.z <= 0.0 {
        return vec3<f32>(1.0);
    }
    let uv = (position.xz - frame.tint_rect.xy) / frame.tint_rect.z;
    let tint = textureSampleLevel(tint_map, tint_sampler, uv, 0.0).rgb * 2.0;
    return select(tint, mix(vec3<f32>(1.0), tint, alpha), masked);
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

// Мягкое круглое пятно: дым, искра, капля, пылинка.
@fragment
fn fs_soft(input: VertexOutput) -> @location(0) vec4<f32> {
    let radius = length(input.corner);
    let alpha = input.color.a * (1.0 - smoothstep(0.45, 1.0, radius));
    if alpha < 0.01 {
        discard;
    }
    let rgb = mix(input.color.rgb, frame.fog_color.rgb, fog(input.world_position));
    return vec4<f32>(rgb, alpha);
}
