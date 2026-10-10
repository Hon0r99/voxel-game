struct Frame {
    view_proj: mat4x4<f32>,
    camera_position: vec4<f32>,
    fog_color: vec4<f32>,
    fog_start: f32,
    fog_end: f32,
};

@group(0) @binding(0)
var<uniform> frame: Frame;

@group(1) @binding(0)
var block_textures: texture_2d_array<f32>;

@group(1) @binding(1)
var block_sampler: sampler;

// Упакованная вершина, раскладка как в `BlockVertex` (meshing.rs):
// `packed`: биты 0–14 — x, y, z; 15–24 — u, v; 25–27 — сторона.
// `lighting`: биты 0–15 — слой текстуры; 16–19 — небесный свет; 20–21 — затенение AO.
struct VertexInput {
    @location(0) packed: u32,
    @location(1) lighting: u32,
    // Мировые координаты блока (0, 0, 0) чанка — per-instance атрибут.
    @location(2) chunk_origin: vec3<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) layer: u32,
    @location(2) brightness: f32,
    @location(3) world_position: vec3<f32>,
};

// Постоянное затенение сторон, как в классическом Minecraft; порядок как в `Face`,
// последний элемент — растения-«крестики» (`CROSS_FACE` в meshing.rs).
var<private> FACE_SHADE: array<f32, 7> = array<f32, 7>(0.6, 0.6, 1.0, 0.5, 0.8, 0.8, 0.9);

// Яркость за каждую ступень затенения AO (0 — нет, 3 — угол между двумя стенами).
var<private> AO_BRIGHTNESS: array<f32, 4> = array<f32, 4>(1.0, 0.8, 0.65, 0.5);

// Каждый уровень света ниже 15 темнее на 20 %, но не темнее рассеянного минимума,
// чтобы пещеры без источников света не были чёрными провалами.
const LIGHT_FALLOFF: f32 = 0.8;
const MIN_BRIGHTNESS: f32 = 0.06;

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    let p = input.packed;
    let local = vec3<f32>(f32(p & 31u), f32((p >> 5u) & 31u), f32((p >> 10u) & 31u));
    let uv = vec2<f32>(f32((p >> 15u) & 31u), f32((p >> 20u) & 31u));
    let face = (p >> 25u) & 7u;

    let layer = input.lighting & 0xffffu;
    let sky_light = f32((input.lighting >> 16u) & 15u);
    let occlusion = (input.lighting >> 20u) & 3u;
    let light = max(pow(LIGHT_FALLOFF, 15.0 - sky_light), MIN_BRIGHTNESS);

    let world_position = input.chunk_origin + local;

    var output: VertexOutput;
    output.clip_position = frame.view_proj * vec4<f32>(world_position, 1.0);
    output.uv = uv;
    output.layer = layer;
    output.brightness = FACE_SHADE[face] * AO_BRIGHTNESS[occlusion] * light;
    output.world_position = world_position;
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let color = textureSample(block_textures, block_sampler, input.uv, input.layer);
    // Просветы в листве и фон у растений: прозрачные пиксели отбрасываются.
    if color.a < 0.5 {
        discard;
    }

    // Туман по горизонтальному расстоянию, как в классическом Minecraft.
    let distance = length(input.world_position.xz - frame.camera_position.xz);
    let fog = smoothstep(frame.fog_start, frame.fog_end, distance);
    let rgb = mix(color.rgb * input.brightness, frame.fog_color.rgb, fog);

    return vec4<f32>(rgb, color.a);
}
