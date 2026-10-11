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
    shadow_view_proj: mat4x4<f32>,
    // xyz — направление на светило, w — сила прямого света.
    light_direction: vec4<f32>,
    // rgb — цвет прямого света.
    light_color: vec4<f32>,
    // Карта оттенков травы и листвы (как в block.wgsl).
    tint_rect: vec4<f32>,
    tint_layers: vec4<u32>,
    // Каскады теней (как в block.wgsl, функции — в shadow.wgsl).
    shadow_cascades: array<mat4x4<f32>, 4>,
    shadow_radii: vec4<f32>,
    // Слои светящихся текстур (как в block.wgsl).
    emissive_layers: vec4<u32>,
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

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) layer: u32,
    @location(2) shade: f32,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) @interpolate(flat) layer: u32,
    // Рассеянный свет неба и прямой свет светила (до теней).
    @location(1) ambient: vec3<f32>,
    @location(2) direct: vec3<f32>,
    @location(3) world_position: vec3<f32>,
};

// Самый мелкий мип текстуры 16×16 — 1×1, то есть её средний цвет.
const AVERAGE_MIP: f32 = 4.0;
const MIN_BRIGHTNESS: f32 = 0.06;
// Как в block.wgsl: доля рассеянного света неба.
const SKY_AMBIENT: f32 = 0.45;
// Плитки чуть ниже настоящего рельефа: там, где они заходят под чанки, побеждают чанки.
const SINK: f32 = 0.75;
// Слой текстуры воды (`TextureId::Water`, как в block.wgsl).
const WATER_LAYER: u32 = 10u;

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    let world_position = input.position - vec3<f32>(0.0, SINK, 0.0);
    var output: VertexOutput;
    output.clip_position = frame.view_proj * vec4<f32>(world_position, 1.0);
    output.layer = input.layer;
    // Поверхность под открытым небом: рассеянный свет неба и прямой свет светила (тени —
    // во фрагментном шейдере). Сторону стенки знак не хранит: берётся модуль проекции света.
    let toward = frame.light_direction.xyz;
    let facing = select(select(abs(toward.z), abs(toward.x), input.shade < 0.7), max(toward.y, 0.0), input.shade > 0.9);
    output.direct = frame.light_color.rgb * frame.light_direction.w * facing;
    output.ambient = vec3<f32>(input.shade * frame.daylight * SKY_AMBIENT);
    output.world_position = world_position;
    return output;
}

// Проход теней: только глубина из положения светила.
@vertex
fn vs_shadow(input: VertexInput) -> @builtin(position) vec4<f32> {
    return frame.shadow_view_proj * vec4<f32>(input.position - vec3<f32>(0.0, SINK, 0.0), 1.0);
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    // Внутри загруженного мира рисуют чанки.
    if distance(input.world_position.xz, frame.lod.xy) < frame.lod.z {
        discard;
    }
    let color = textureSampleLevel(block_textures, block_sampler, vec2<f32>(0.5), input.layer, AVERAGE_MIP);
    // Трава и листва вдали окрашены по климату, как вблизи (block.wgsl).
    var tint = vec3<f32>(1.0);
    let tinted = ((frame.tint_layers[input.layer / 32u] >> (input.layer % 32u)) & 1u) == 1u;
    if tinted && frame.tint_rect.z > 0.0 {
        let uv = (input.world_position.xz - frame.tint_rect.xy) / frame.tint_rect.z;
        tint = textureSampleLevel(tint_map, tint_sampler, uv, 0.0).rgb * 2.0;
    }
    // Нормаль стенки неизвестна (знак не хранится): сдвиг против самозатенения — к светилу.
    var direct = input.direct;
    if frame.light_direction.w > 0.0 && any(direct > vec3<f32>(0.0)) {
        direct *= shadow(input.world_position, frame.light_direction.xyz);
    }
    var brightness = max(input.ambient + direct, vec3<f32>(MIN_BRIGHTNESS));
    // Лава вдали светится и ночью, как вблизи (block.wgsl).
    let emissive = ((frame.emissive_layers[input.layer / 32u] >> (input.layer % 32u)) & 1u) == 1u;
    if emissive {
        brightness = max(brightness, vec3<f32>(1.0)) * 1.8;
    }
    var rgb = color.rgb * tint * brightness;
    // Вода вдали, как и вблизи (block.wgsl), отражает небо по Френелю: под скользящим
    // углом — почти целиком.
    if input.layer == WATER_LAYER {
        let to_eye = normalize(frame.camera_position.xyz - input.world_position);
        let fresnel = 0.03 + 0.97 * pow(1.0 - abs(to_eye.y), 5.0);
        rgb = mix(rgb * vec3<f32>(0.75, 0.92, 1.0), frame.fog_color.rgb * 1.15, fresnel);
    }
    let distance = length(input.world_position.xz - frame.camera_position.xz);
    let fog = smoothstep(frame.fog_start, frame.fog_end, distance);
    return vec4<f32>(mix(rgb, frame.fog_color.rgb, fog), 1.0);
}
