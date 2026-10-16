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
// Палатка — f(x − 1) + 2·f(x) + f(x + 1) по каждой оси, где f — билинейная выборка. Это
// четыре соседних текселя с весами (1 − t, 2 − t, 1 + t, t) (t — дробная часть положения):
// две пары, каждая — одна билинейная выборка между её текселями. Итого 2×2 выборки вместо 3×3.
fn tent_axis(position: f32) -> vec4<f32> {
    let base = floor(position);
    let t = position - base;
    let near_weight = 3.0 - 2.0 * t;
    let far_weight = 1.0 + 2.0 * t;
    // xy — центры выборок в текселях, zw — их веса.
    return vec4<f32>(
        base - 1.0 + (2.0 - t) / near_weight + 0.5,
        base + 1.0 + t / far_weight + 0.5,
        near_weight,
        far_weight,
    );
}

@fragment
fn fs_upsample(input: VertexOutput) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(source));
    let position = input.uv * size - 0.5;
    let x = tent_axis(position.x);
    let y = tent_axis(position.y);
    var sum = vec3<f32>(0.0);
    sum += textureSampleLevel(source, linear_sampler, vec2<f32>(x.x, y.x) / size, 0.0).rgb * (x.z * y.z);
    sum += textureSampleLevel(source, linear_sampler, vec2<f32>(x.y, y.x) / size, 0.0).rgb * (x.w * y.z);
    sum += textureSampleLevel(source, linear_sampler, vec2<f32>(x.x, y.y) / size, 0.0).rgb * (x.z * y.w);
    sum += textureSampleLevel(source, linear_sampler, vec2<f32>(x.y, y.y) / size, 0.0).rgb * (x.w * y.w);
    return vec4<f32>(sum / 16.0, 1.0);
}
