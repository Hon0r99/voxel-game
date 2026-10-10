// Раскладка совпадает со структурой `Frame` в block.wgsl и `FrameUniform` в renderer/mod.rs.
struct Frame {
    view_proj: mat4x4<f32>,
    camera_position: vec4<f32>,
    fog_color: vec4<f32>,
    fog_start: f32,
    fog_end: f32,
    daylight: f32,
    time: f32,
    lod: vec4<f32>,
    // Матрица прохода теней (в буфере каскада — его своя).
    shadow_view_proj: mat4x4<f32>,
};

@group(0) @binding(0)
var<uniform> frame: Frame;

struct VertexInput {
    @location(0) position: vec3<f32>,
    // Линейный цвет с уже применёнными освещением, затенением грани и вспышкой удара.
    @location(1) color: vec3<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) world_position: vec3<f32>,
};

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    var output: VertexOutput;
    output.clip_position = frame.view_proj * vec4<f32>(input.position, 1.0);
    output.color = input.color;
    output.world_position = input.position;
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let distance = length(input.world_position.xz - frame.camera_position.xz);
    let fog = smoothstep(frame.fog_start, frame.fog_end, distance);
    return vec4<f32>(mix(input.color, frame.fog_color.rgb, fog), 1.0);
}

// Проход теней: мобы отбрасывают тень в ближние каскады.
@vertex
fn vs_shadow(input: VertexInput) -> @builtin(position) vec4<f32> {
    return frame.shadow_view_proj * vec4<f32>(input.position, 1.0);
}
