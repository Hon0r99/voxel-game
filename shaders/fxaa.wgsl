// Сглаживание краёв FXAA по готовому кадру (после тональной кривой и цветокоррекции, до
// интерфейса). Классический вариант Тимоти Лоттса («FXAA 3.11 console»): направление края по
// яркости четырёх диагональных соседей, две пары выборок вдоль него, проверка, что смесь не
// вышла за диапазон яркости окрестности. Перепады ниже порога не трогаются — пиксельные
// текстуры остаются чёткими. Полный вариант с поиском концов края — bevy_anti_alias/fxaa.

@group(0) @binding(0)
var frame_color: texture_2d<f32>;

@group(0) @binding(1)
var frame_sampler: sampler;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var output: VertexOutput;
    output.position = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    return output;
}

// Минимальный перепад яркости, который считается краем: абсолютный и доля от максимума.
const EDGE_THRESHOLD_MIN: f32 = 0.0312;
const EDGE_THRESHOLD: f32 = 0.125;
const REDUCE_MIN: f32 = 1.0 / 128.0;
const REDUCE_MUL: f32 = 1.0 / 8.0;
// Дальше стольких пикселей вдоль края не смешивать.
const SPAN_MAX: f32 = 8.0;

// Яркость в перцептивном пространстве (текстура sRGB отдаёт линейный цвет).
fn luma(rgb: vec3<f32>) -> f32 {
    return sqrt(dot(rgb, vec3<f32>(0.299, 0.587, 0.114)));
}

fn sample_at(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(frame_color, frame_sampler, uv, 0.0).rgb;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(frame_color));
    let uv = input.position.xy * texel;
    let center = textureLoad(frame_color, vec2<i32>(input.position.xy), 0).rgb;
    let luma_m = luma(center);
    let luma_nw = luma(sample_at(uv + vec2<f32>(-1.0, -1.0) * texel));
    let luma_ne = luma(sample_at(uv + vec2<f32>(1.0, -1.0) * texel));
    let luma_sw = luma(sample_at(uv + vec2<f32>(-1.0, 1.0) * texel));
    let luma_se = luma(sample_at(uv + vec2<f32>(1.0, 1.0) * texel));
    let luma_min = min(luma_m, min(min(luma_nw, luma_ne), min(luma_sw, luma_se)));
    let luma_max = max(luma_m, max(max(luma_nw, luma_ne), max(luma_sw, luma_se)));
    if luma_max - luma_min < max(EDGE_THRESHOLD_MIN, luma_max * EDGE_THRESHOLD) {
        return vec4<f32>(center, 1.0);
    }

    var direction = vec2<f32>(
        -((luma_nw + luma_ne) - (luma_sw + luma_se)),
        (luma_nw + luma_sw) - (luma_ne + luma_se),
    );
    let reduce = max((luma_nw + luma_ne + luma_sw + luma_se) * 0.25 * REDUCE_MUL, REDUCE_MIN);
    let scale = 1.0 / (min(abs(direction.x), abs(direction.y)) + reduce);
    direction = clamp(direction * scale, vec2<f32>(-SPAN_MAX), vec2<f32>(SPAN_MAX)) * texel;

    let near = 0.5 * (sample_at(uv + direction * (1.0 / 3.0 - 0.5)) + sample_at(uv + direction * (2.0 / 3.0 - 0.5)));
    let far = near * 0.5 + 0.25 * (sample_at(uv - direction * 0.5) + sample_at(uv + direction * 0.5));
    let luma_far = luma(far);
    let rgb = select(far, near, luma_far < luma_min || luma_far > luma_max);
    return vec4<f32>(rgb, 1.0);
}
