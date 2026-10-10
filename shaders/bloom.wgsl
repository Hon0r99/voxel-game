// Свечение (bloom): цепочка уменьшенных копий HDR-кадра. Первое уменьшение отбирает
// только яркое (выше порога), остальные размывают; затем уровни складываются обратно
// с увеличением. Итог прибавляется к кадру в post.wgsl.

@group(0) @binding(0)
var source: texture_2d<f32>;

@group(0) @binding(1)
var linear_sampler: sampler;

// Порог и мягкое колено: обычная освещённость (до ~1) не светится, солнце и блики — да.
const THRESHOLD: f32 = 1.4;
const KNEE: f32 = 0.5;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var output: VertexOutput;
    output.position = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    output.uv = vec2<f32>(uv.x, 1.0 - uv.y);
    return output;
}

// Среднее 4×4 текселей источника: четыре билинейные выборки со сдвигом в тексель.
fn box4(uv: vec2<f32>) -> vec3<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(source));
    var sum = vec3<f32>(0.0);
    sum += textureSampleLevel(source, linear_sampler, uv + texel * vec2<f32>(-1.0, -1.0), 0.0).rgb;
    sum += textureSampleLevel(source, linear_sampler, uv + texel * vec2<f32>(1.0, -1.0), 0.0).rgb;
    sum += textureSampleLevel(source, linear_sampler, uv + texel * vec2<f32>(-1.0, 1.0), 0.0).rgb;
    sum += textureSampleLevel(source, linear_sampler, uv + texel * vec2<f32>(1.0, 1.0), 0.0).rgb;
    return sum * 0.25;
}

// Первое уменьшение: только то, что ярче порога (с мягким коленом, без резкой границы).
@fragment
fn fs_prefilter(input: VertexOutput) -> @location(0) vec4<f32> {
    let color = box4(input.uv);
    let brightness = max(color.r, max(color.g, color.b));
    let soft = clamp(brightness - THRESHOLD + KNEE, 0.0, 2.0 * KNEE);
    let contribution = max(soft * soft / (4.0 * KNEE), brightness - THRESHOLD) / max(brightness, 1e-4);
    return vec4<f32>(color * contribution, 1.0);
}

@fragment
fn fs_downsample(input: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(box4(input.uv), 1.0);
}

// Увеличение: «палатка» 3×3 по меньшему уровню, складывается с большим (смешивание One + One).
@fragment
fn fs_upsample(input: VertexOutput) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(source));
    var sum = vec3<f32>(0.0);
    for (var y = -1; y <= 1; y += 1) {
        for (var x = -1; x <= 1; x += 1) {
            let weight = (2.0 - abs(f32(x))) * (2.0 - abs(f32(y)));
            sum += textureSampleLevel(source, linear_sampler, input.uv + texel * vec2<f32>(f32(x), f32(y)), 0.0).rgb * weight;
        }
    }
    return vec4<f32>(sum / 16.0, 1.0);
}
