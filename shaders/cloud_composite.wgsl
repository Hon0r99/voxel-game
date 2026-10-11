// Наложение объёмных облаков (renderer/cloud_volume.rs) на HDR-кадр.
// Кадр: `кадр · пропускание + свет облаков` (смешивание задаёт пайплайн).
@group(0) @binding(0)
var cloud_image: texture_2d<f32>;

@group(0) @binding(1)
var cloud_sampler: sampler;

struct CompositeOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_composite(@builtin(vertex_index) index: u32) -> CompositeOutput {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var output: CompositeOutput;
    output.clip_position = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    output.uv = vec2<f32>(uv.x, 1.0 - uv.y);
    return output;
}

@fragment
fn fs_composite(input: CompositeOutput) -> @location(0) vec4<f32> {
    return textureSampleLevel(cloud_image, cloud_sampler, input.uv, 0.0);
}
