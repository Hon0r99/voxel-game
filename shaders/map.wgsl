// Картинка карты мира в прямоугольнике экрана (renderer/map_view.rs).

// xy — левый нижний угол в NDC, zw — правый верхний.
@group(0) @binding(0)
var<uniform> rect: vec4<f32>;

@group(0) @binding(1)
var map_texture: texture_2d<f32>;

@group(0) @binding(2)
var map_sampler: sampler;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    // Два треугольника прямоугольника.
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0),
    );
    let corner = corners[index];
    var output: VertexOutput;
    output.position = vec4<f32>(mix(rect.xy, rect.zw, corner), 0.0, 1.0);
    // Верх картинки — у верхнего края прямоугольника.
    output.uv = vec2<f32>(corner.x, 1.0 - corner.y);
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSample(map_texture, map_sampler, input.uv).rgb, 1.0);
}
