// Раскладка совпадает с `FrameUniform` в renderer/mod.rs. Другие шейдеры объявляют
// только начало структуры — поле `lod` нужно лишь дальнему рельефу.
struct Frame {
    view_proj: mat4x4<f32>,
    camera_position: vec4<f32>,
    fog_color: vec4<f32>,
    fog_start: f32,
    fog_end: f32,
    daylight: f32,
    time: f32,
    // xy — центр загруженного мира (x, z), z — радиус, внутри которого рисуют чанки.
    lod: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> frame: Frame;

@group(1) @binding(0)
var block_textures: texture_2d_array<f32>;

@group(1) @binding(1)
var block_sampler: sampler;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) layer: u32,
    @location(2) shade: f32,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) @interpolate(flat) layer: u32,
    @location(1) brightness: f32,
    @location(2) world_position: vec3<f32>,
};

// Самый мелкий мип текстуры 16×16 — 1×1, то есть её средний цвет.
const AVERAGE_MIP: f32 = 4.0;
const MIN_BRIGHTNESS: f32 = 0.06;
// Плитки чуть ниже настоящего рельефа: там, где они заходят под чанки, побеждают чанки.
const SINK: f32 = 0.75;

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    let world_position = input.position - vec3<f32>(0.0, SINK, 0.0);
    var output: VertexOutput;
    output.clip_position = frame.view_proj * vec4<f32>(world_position, 1.0);
    output.layer = input.layer;
    // Поверхность под открытым небом: небесный свет 15 с поправкой на время суток.
    output.brightness = input.shade * max(frame.daylight, MIN_BRIGHTNESS);
    output.world_position = world_position;
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    // Внутри загруженного мира рисуют чанки.
    if distance(input.world_position.xz, frame.lod.xy) < frame.lod.z {
        discard;
    }
    let color = textureSampleLevel(block_textures, block_sampler, vec2<f32>(0.5), input.layer, AVERAGE_MIP);
    let distance = length(input.world_position.xz - frame.camera_position.xz);
    let fog = smoothstep(frame.fog_start, frame.fog_end, distance);
    return vec4<f32>(mix(color.rgb * input.brightness, frame.fog_color.rgb, fog), 1.0);
}
