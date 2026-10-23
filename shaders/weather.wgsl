// Осадки и молнии (renderer/weather.rs): полосы, развёрнутые к камере вокруг своей оси.
// Раскладка — начало `Frame` из block.wgsl.
struct Frame {
    view_proj: mat4x4<f32>,
    camera_position: vec4<f32>,
    fog_color: vec4<f32>,
    fog_start: f32,
    fog_end: f32,
    daylight: f32,
    time: f32,
};

@group(0) @binding(0)
var<uniform> frame: Frame;

struct StripInput {
    // xyz — начало, w — половина ширины.
    @location(0) start: vec4<f32>,
    // xyz — конец, w — непрозрачность (у молнии — яркость).
    @location(1) end: vec4<f32>,
    // x — вид (0 — дождь, 1 — снег, 2 — молния), y — случайное число столба, z — густота.
    @location(2) params: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    // x — поперёк полосы (0..1), y — вдоль.
    @location(0) uv: vec2<f32>,
    @location(1) world_position: vec3<f32>,
    @location(2) @interpolate(flat) params: vec4<f32>,
    @location(3) @interpolate(flat) strength: f32,
};

// Углы двух треугольников: x — поперёк, y — от начала к концу.
var<private> CORNERS: array<vec2<f32>, 6> = array<vec2<f32>, 6>(
    vec2<f32>(0.0, 0.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(1.0, 1.0),
    vec2<f32>(0.0, 0.0),
    vec2<f32>(1.0, 1.0),
    vec2<f32>(0.0, 1.0),
);

@vertex
fn vs_main(@builtin(vertex_index) index: u32, strip: StripInput) -> VertexOutput {
    let corner = CORNERS[index];
    let axis = strip.end.xyz - strip.start.xyz;
    let middle = (strip.start.xyz + strip.end.xyz) * 0.5;
    var side = cross(axis, frame.camera_position.xyz - middle);
    if dot(side, side) < 1e-8 {
        side = vec3<f32>(1.0, 0.0, 0.0);
    }
    side = normalize(side);
    let world_position = strip.start.xyz + axis * corner.y + side * (corner.x * 2.0 - 1.0) * strip.start.w;

    var output: VertexOutput;
    output.clip_position = frame.view_proj * vec4<f32>(world_position, 1.0);
    output.uv = corner;
    output.world_position = world_position;
    output.params = strip.params;
    output.strength = strip.end.w;
    return output;
}

fn hash(x: f32) -> f32 {
    return fract(sin(x * 127.1 + 311.7) * 43758.5453);
}

// Полос капель или снежинок на столб шириной в блок.
const LANES: f32 = 3.0;
const RAIN_COLOR: vec3<f32> = vec3<f32>(0.42, 0.46, 0.55);
const LIGHTNING_COLOR: vec3<f32> = vec3<f32>(3.2, 3.4, 4.6);
// След метеорита (params.w = 1): раскалённый, оранжево-белый.
const METEOR_COLOR: vec3<f32> = vec3<f32>(4.6, 2.4, 0.9);

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let kind = u32(input.params.x + 0.5);
    if kind == 2u {
        // Молния: яркая сердцевина с мягким краем, светится через bloom.
        let edge = 1.0 - abs(input.uv.x * 2.0 - 1.0);
        let alpha = smoothstep(0.0, 0.7, edge);
        let color = mix(LIGHTNING_COLOR, METEOR_COLOR, input.params.w);
        return vec4<f32>(color * input.strength, alpha);
    }

    let lane = floor(input.uv.x * LANES);
    let random = hash(input.params.y * 61.0 + lane * 7.13);
    // Редкий дождь — меньше полос.
    if hash(random * 13.7 + 0.5) > input.params.z {
        discard;
    }
    let across = fract(input.uv.x * LANES) - 0.5;
    let y = input.world_position.y;
    let t = frame.time;

    var alpha: f32;
    var color: vec3<f32>;
    if kind == 0u {
        // Капли — штрихи, летящие вниз по мировой высоте.
        let speed = 10.0 + 5.0 * random;
        let spacing = 3.0 + 1.5 * hash(random + 3.1);
        let phase = fract((y + t * speed) / spacing + random * 9.7);
        let streak = 1.0 - smoothstep(0.0, 0.05, abs(across) - 0.02);
        let streak_length = (0.7 + 0.5 * random) / spacing;
        alpha = streak * step(phase, streak_length) * 0.3;
        color = RAIN_COLOR;
    } else {
        // Снежинки: медленно падают и покачиваются из стороны в сторону.
        let speed = 1.1 + 0.7 * random;
        let spacing = 1.6 + 0.8 * hash(random + 5.3);
        let cell = (y + t * speed) / spacing + random * 9.7;
        let flake = floor(cell);
        let sway = sin(t * 1.3 + flake * 2.1 + random * 20.0) * 0.1;
        let offset = vec2<f32>(across / LANES - sway, (fract(cell) - 0.5) * spacing);
        let size = 0.03 + 0.025 * hash(flake + random);
        alpha = (1.0 - smoothstep(size * 0.6, size, length(offset))) * 0.9;
        color = vec3<f32>(1.0);
    }

    // У самой камеры полосы растворяются, чтобы не лезть в глаза; к верху столба — тоже
    // (низ столба — земля или крыша, капли долетают до неё).
    let distance = length(input.world_position - frame.camera_position.xyz);
    alpha *= smoothstep(1.0, 4.0, distance) * (1.0 - smoothstep(0.75, 1.0, input.uv.y));
    if alpha < 0.01 {
        discard;
    }
    let light = 0.1 + 0.9 * frame.daylight;
    let fog = smoothstep(frame.fog_start, frame.fog_end, length(input.world_position.xz - frame.camera_position.xz));
    return vec4<f32>(mix(color * light, frame.fog_color.rgb, fog), alpha * input.strength);
}
