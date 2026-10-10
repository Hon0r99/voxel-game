struct Frame {
    view_proj: mat4x4<f32>,
    camera_position: vec4<f32>,
    fog_color: vec4<f32>,
    fog_start: f32,
    fog_end: f32,
    // Яркость неба: 1 днём, около 0.2 ночью.
    daylight: f32,
    // Секунды с начала мира — для анимации воды.
    time: f32,
};

@group(0) @binding(0)
var<uniform> frame: Frame;

@group(1) @binding(0)
var block_textures: texture_2d_array<f32>;

@group(1) @binding(1)
var block_sampler: sampler;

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

// Упакованная вершина, раскладка как в `BlockVertex` (meshing.rs):
// `packed`: биты 0–14 — x, y, z; 15–24 — u, v; 25–27 — сторона.
// `lighting`: биты 0–7 — слой текстуры; 8–11 — небесный свет; 12–15 — свет от блоков;
// 16–17 — затенение AO.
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
    @location(2) brightness: vec3<f32>,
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
// Свет факелов и лавы тёплый.
const BLOCK_LIGHT_TINT: vec3<f32> = vec3<f32>(1.0, 0.85, 0.65);
// Слой текстуры воды (`TextureId::Water`): её поверхность колышется.
const WATER_LAYER: u32 = 10u;

// Качание на ветру: два синуса с разными частотами по мировым координатам — соседние
// блоки двигаются согласованно, без щелей. Растения качаются сильнее листвы.
// Периоды (2π/1.7 и 2π/1.1 с) не обязаны делить период времени анимаций: сбой раз в час.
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

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    let p = input.packed;
    let local = vec3<f32>(f32(p & 31u), f32((p >> 5u) & 31u), f32((p >> 10u) & 31u));
    let uv = vec2<f32>(f32((p >> 15u) & 31u), f32((p >> 20u) & 31u));
    let face = (p >> 25u) & 7u;

    let layer = input.lighting & 0xffu;
    let sky_light = f32((input.lighting >> 8u) & 15u);
    let block_light = f32((input.lighting >> 12u) & 15u);
    let occlusion = (input.lighting >> 16u) & 3u;

    // Каналы не складываются: берётся более яркий, как в Minecraft.
    let sky = pow(LIGHT_FALLOFF, 15.0 - sky_light) * frame.daylight;
    let block = select(0.0, pow(LIGHT_FALLOFF, 15.0 - block_light), block_light > 0.0);
    let light = max(max(vec3<f32>(sky), block * BLOCK_LIGHT_TINT), vec3<f32>(MIN_BRIGHTNESS));

    var world_position = input.chunk_origin + local;
    if ((input.lighting >> 18u) & 1u) == 1u {
        world_position += sway(world_position, face == 6u);
    }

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
    // Вода медленно течёт: сдвиг UV по времени (текстура повторяется).
    let flow = select(vec2<f32>(0.0), vec2<f32>(frame.time * 0.06, frame.time * 0.035), input.layer == WATER_LAYER);
    let color = sample_crisp(input.uv + flow, input.layer);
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
