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

@group(0) @binding(0)
var<uniform> frame: Frame;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
};

@vertex
fn vs_main(@location(0) position: vec3<f32>) -> VertexOutput {
    var output: VertexOutput;
    output.clip_position = frame.view_proj * vec4<f32>(position, 1.0);
    output.world_position = position;
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    // Белые днём, серые ночью; вдали растворяются в тумане, а не обрываются краем.
    let color = vec3<f32>(1.0) * (0.15 + 0.85 * frame.daylight);
    let distance = length(input.world_position.xz - frame.camera_position.xz);
    let fade = 1.0 - smoothstep(frame.fog_end * 0.6, frame.fog_end * 1.4, distance);
    return vec4<f32>(color, 0.8 * fade);
}
