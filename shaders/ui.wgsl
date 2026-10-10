struct Screen {
    size: vec2<f32>,
};

@group(0) @binding(0)
var<uniform> screen: Screen;

@group(0) @binding(1)
var font_atlas: texture_2d<f32>;

@group(0) @binding(2)
var block_textures: texture_2d_array<f32>;

@group(0) @binding(3)
var ui_sampler: sampler;

// `layer` = FONT_LAYER (u32::MAX) — покрытие из атласа шрифта (текст и сплошные прямоугольники),
// иначе — слой массива текстур блоков (иконки предметов).
const FONT_LAYER: u32 = 0xffffffffu;

struct VertexInput {
    // Физические пиксели от левого верхнего угла окна.
    @location(0) position: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) layer: u32,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) layer: u32,
};

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    let ndc = vec2<f32>(
        input.position.x / screen.size.x * 2.0 - 1.0,
        1.0 - input.position.y / screen.size.y * 2.0,
    );

    var output: VertexOutput;
    output.clip_position = vec4<f32>(ndc, 0.0, 1.0);
    output.uv = input.uv;
    // Цвета интерфейса задаются в sRGB, как в редакторах; поверхность ждёт линейные значения.
    output.color = vec4<f32>(pow(input.color.rgb, vec3<f32>(2.2)), input.color.a);
    output.layer = input.layer;
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    // Выборка без производных (Level): ветвление по `layer` неоднородно между пикселями.
    let coverage = textureSampleLevel(font_atlas, ui_sampler, input.uv, 0.0).r;
    let icon_layer = select(input.layer, 0u, input.layer == FONT_LAYER);
    let icon = textureSampleLevel(block_textures, ui_sampler, input.uv, icon_layer, 0.0);

    if input.layer == FONT_LAYER {
        return vec4<f32>(input.color.rgb, input.color.a * coverage);
    }
    return vec4<f32>(icon.rgb * input.color.rgb, icon.a * input.color.a);
}
