// Раскладка совпадает со структурой `Frame` в block.wgsl и `FrameUniform` в renderer/mod.rs.
struct Frame {
    view_proj: mat4x4<f32>,
    camera_position: vec4<f32>,
    fog_color: vec4<f32>,
    fog_start: f32,
    fog_end: f32,
    daylight: f32,
    time: f32,
};

const MAX_CLOUD_RADIUS: f32 = 512.0;

@group(0) @binding(0)
var<uniform> frame: Frame;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
};

// x — дробный сдвиг слоя по ветру в блоках (целые клетки уже в геометрии), y — облачность
// непогоды: тучи темнее и плотнее.
@group(1) @binding(0)
var<uniform> drift: vec4<f32>;

@vertex
fn vs_main(@location(0) position: vec3<f32>) -> VertexOutput {
    let world_position = position - vec3<f32>(drift.x, 0.0, 0.0);
    var output: VertexOutput;
    output.clip_position = frame.view_proj * vec4<f32>(world_position, 1.0);
    output.world_position = world_position;
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    // Белые днём, серые ночью, свинцовые в непогоду; вдали растворяются в тумане, а не
    // обрываются краем.
    let overcast = drift.y;
    let color = vec3<f32>(1.0 - 0.5 * overcast) * (0.15 + 0.85 * frame.daylight);
    let distance = length(input.world_position.xz - frame.camera_position.xz);
    // Слой строится не дальше MAX_CLOUD_RADIUS (renderer/mod.rs) — к его краю облака тают.
    let reach = min(frame.fog_end * 1.4, MAX_CLOUD_RADIUS);
    let fade = 1.0 - smoothstep(reach * 0.45, reach, distance);
    return vec4<f32>(color, (0.8 + 0.15 * overcast) * fade);
}
