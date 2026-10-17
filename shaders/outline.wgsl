// Контур блока под прицелом, границы чанков вокруг камеры и выделение дев-режима.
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

@vertex
fn vs_main(@location(0) position: vec3<f32>) -> @builtin(position) vec4<f32> {
    return frame.view_proj * vec4<f32>(position, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, 0.6);
}

// Границы чанков (F7): жёлтые линии.
@fragment
fn fs_chunk() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 0.85, 0.1, 0.85);
}

// Выделение дев-режима: голубые линии.
@fragment
fn fs_selection() -> @location(0) vec4<f32> {
    return vec4<f32>(0.25, 0.8, 1.0, 0.9);
}
