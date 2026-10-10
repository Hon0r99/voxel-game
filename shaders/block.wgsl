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
// биты 0–14 — x, y, z; 15–24 — u, v; 25–27 — сторона.
struct VertexInput {
    @location(0) packed: u32,
    @location(1) layer: u32,
    // Мировые координаты блока (0, 0, 0) чанка — per-instance атрибут.
    @location(2) chunk_origin: vec3<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) layer: u32,
    @location(2) shade: f32,
    @location(3) world_position: vec3<f32>,
};

// Постоянное затенение сторон, как в классическом Minecraft; порядок как в `Face`.
var<private> FACE_SHADE: array<f32, 6> = array<f32, 6>(0.6, 0.6, 1.0, 0.5, 0.8, 0.8);

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    let p = input.packed;
    let local = vec3<f32>(f32(p & 31u), f32((p >> 5u) & 31u), f32((p >> 10u) & 31u));
    let uv = vec2<f32>(f32((p >> 15u) & 31u), f32((p >> 20u) & 31u));
    let face = (p >> 25u) & 7u;

    let world_position = input.chunk_origin + local;

    var output: VertexOutput;
    output.clip_position = frame.view_proj * vec4<f32>(world_position, 1.0);
    output.uv = uv;
    output.layer = input.layer;
    output.shade = FACE_SHADE[face];
    output.world_position = world_position;
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let color = textureSample(block_textures, block_sampler, input.uv, input.layer);

    // Туман по горизонтальному расстоянию, как в классическом Minecraft.
    let distance = length(input.world_position.xz - frame.camera_position.xz);
    let fog = smoothstep(frame.fog_start, frame.fog_end, distance);
    let rgb = mix(color.rgb * input.shade, frame.fog_color.rgb, fog);

    return vec4<f32>(rgb, color.a);
}
