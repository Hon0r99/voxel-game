// Финальный проход: HDR-кадр мира → цвета экрана (тональная кривая с мягким плечом).
// Поверхность — sRGB, поэтому на выходе линейный цвет; гамму применяет GPU при записи.

@group(0) @binding(0)
var hdr: texture_2d<f32>;

struct Settings {
    // x — экспозиция, y — сила свечения.
    exposure: vec4<f32>,
};

@group(0) @binding(1)
var<uniform> settings: Settings;

// Свечение ярких мест (bloom.wgsl), половина разрешения.
@group(0) @binding(2)
var bloom: texture_2d<f32>;

@group(0) @binding(3)
var linear_sampler: sampler;

// Солнечные лучи (shafts.wgsl), четверть разрешения.
@group(0) @binding(4)
var shafts: texture_2d<f32>;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
};

// Один треугольник на весь экран: вершины (-1,-1), (3,-1), (-1,3).
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var output: VertexOutput;
    output.position = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    return output;
}

// Тональная кривая: до колена — без изменений (классический вид сохраняется), выше —
// мягкое плечо к 1: яркое (солнце, блики, свечение) не обрезается, а насыщается.
const KNEE: f32 = 0.6;

fn shoulder(x: vec3<f32>) -> vec3<f32> {
    let over = max(x - vec3<f32>(KNEE), vec3<f32>(0.0));
    let compressed = KNEE + (1.0 - KNEE) * (1.0 - exp(-over / (1.0 - KNEE)));
    return select(x, vec3<f32>(compressed), x > vec3<f32>(KNEE));
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(input.position.xy);
    let uv = input.position.xy / vec2<f32>(textureDimensions(hdr));
    let glow = textureSampleLevel(bloom, linear_sampler, uv, 0.0).rgb;
    let rays = textureSampleLevel(shafts, linear_sampler, uv, 0.0).rgb;
    let color = textureLoad(hdr, pixel, 0).rgb + glow * settings.exposure.y + rays;
    return vec4<f32>(shoulder(max(color * settings.exposure.x, vec3<f32>(0.0))), 1.0);
}
