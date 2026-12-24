// Финальный проход: HDR-кадр мира → цвета экрана (тональная кривая с мягким плечом).
// Поверхность — sRGB, поэтому на выходе линейный цвет; гамму применяет GPU при записи.

@group(0) @binding(0)
var hdr: texture_2d<f32>;

struct Settings {
    // x — экспозиция, y — сила свечения, z = 1 — цветокоррекция, w = 1 — камера под водой.
    exposure: vec4<f32>,
    // x — насыщенность, y — контраст, z — сила виньетки, w — время (секунды, по модулю часа).
    grade: vec4<f32>,
    // rgb — оттенок теней, a — его сила.
    shadow_tint: vec4<f32>,
    // rgb — оттенок светов, a — его сила.
    highlight_tint: vec4<f32>,
    // xy — размер экрана в пикселях (кадр мира бывает меньше — «Разрешение 3D»).
    output: vec4<f32>,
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

// Сжатие каналов порознь выбеливает яркое (оранжевое солнце — в белое пятно), сжатие по
// самому яркому каналу держит оттенок, но делает свет плоским: берётся смесь.
const KEEP_HUE: f32 = 0.35;

fn shoulder(x: vec3<f32>) -> vec3<f32> {
    let peak = max(x.r, max(x.g, x.b));
    if peak <= KNEE {
        return x;
    }
    // Каналы порознь и, в w, самый яркий из них.
    let v = vec4<f32>(x, peak);
    let over = max(v - vec4<f32>(KNEE), vec4<f32>(0.0));
    let curve = select(v, KNEE + (1.0 - KNEE) * (1.0 - exp(-over / (1.0 - KNEE))), v > vec4<f32>(KNEE));
    return mix(curve.rgb, x * (curve.w / peak), KEEP_HUE);
}

fn luminance(color: vec3<f32>) -> f32 {
    return dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// Цветокоррекция после кривой (цвет в 0..1, линейный): насыщенность, контраст в
// перцептивном пространстве (корень ≈ гамма), холодные тени и тёплые света по времени суток,
// мягкая виньетка. По образцу `color_grade` из Minerust (composite.wgsl).
fn color_grade(color_in: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    let luma = luminance(color_in);
    var color = mix(vec3<f32>(luma), color_in, settings.grade.x);
    var perceptual = sqrt(max(color, vec3<f32>(0.0)));
    perceptual = (perceptual - vec3<f32>(0.5)) * settings.grade.y + vec3<f32>(0.5);
    color = max(perceptual, vec3<f32>(0.0));
    color *= color;

    let tone = sqrt(luma);
    let shadows = 1.0 - smoothstep(0.08, 0.55, tone);
    let highlights = smoothstep(0.55, 0.95, tone);
    color *= mix(vec3<f32>(1.0), settings.shadow_tint.rgb, shadows * settings.shadow_tint.a);
    color *= mix(vec3<f32>(1.0), settings.highlight_tint.rgb, highlights * settings.highlight_tint.a);

    var centered = uv * 2.0 - 1.0;
    let size = vec2<f32>(textureDimensions(hdr));
    centered.x *= size.x / size.y;
    let vignette = 1.0 - smoothstep(0.45, 1.9, dot(centered, centered)) * settings.grade.z;
    return clamp(color * vignette, vec3<f32>(0.0), vec3<f32>(1.0));
}

// Шум для дизеринга (interleaved gradient noise): равномерный, без узора, дёшев.
fn dither_noise(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
}

// Поверхность хранит 8 бит в sRGB: плавные градиенты неба и тумана распадаются на полосы.
// Шум в полшага sRGB, пересчитанный в линейный цвет (производная кривой sRGB), их скрывает.
fn dither(color: vec3<f32>, pixel: vec2<f32>) -> vec3<f32> {
    let step_linear = max(vec3<f32>(1.0 / 12.92), 2.2 * pow(max(color, vec3<f32>(1e-5)), vec3<f32>(1.2 / 2.2))) / 255.0;
    let noise = dither_noise(pixel) - dither_noise(pixel + vec2<f32>(19.0, 47.0));
    return max(color + step_linear * noise * 0.5, vec3<f32>(0.0));
}

// Сила повышения резкости при растяжении уменьшенного кадра.
const SHARPEN: f32 = 0.6;

// Цвет кадра мира в точке экрана `uv`. Кадр того же размера — пиксель как есть; меньше —
// билинейно с повышением резкости по четырём соседям (по образцу RCAS из FSR 1), результат
// не выходит за пределы соседей — без ореолов у краёв.
fn hdr_at(uv: vec2<f32>) -> vec3<f32> {
    let size = vec2<f32>(textureDimensions(hdr));
    if all(size == settings.output.xy) {
        return textureLoad(hdr, vec2<i32>(min(uv * size, size - 1.0)), 0).rgb;
    }
    let texel = 1.0 / size;
    let center = textureSampleLevel(hdr, linear_sampler, uv, 0.0).rgb;
    let up = textureSampleLevel(hdr, linear_sampler, uv - vec2<f32>(0.0, texel.y), 0.0).rgb;
    let down = textureSampleLevel(hdr, linear_sampler, uv + vec2<f32>(0.0, texel.y), 0.0).rgb;
    let left = textureSampleLevel(hdr, linear_sampler, uv - vec2<f32>(texel.x, 0.0), 0.0).rgb;
    let right = textureSampleLevel(hdr, linear_sampler, uv + vec2<f32>(texel.x, 0.0), 0.0).rgb;
    let low = min(center, min(min(up, down), min(left, right)));
    let high = max(center, max(max(up, down), max(left, right)));
    let sharp = center + SHARPEN * (center - (up + down + left + right) * 0.25);
    return clamp(sharp, low, high);
}

// Кадр мира с лёгким расхождением каналов к краям экрана — под водой.
fn scene(uv: vec2<f32>) -> vec3<f32> {
    let base = hdr_at(uv);
    if settings.exposure.w < 0.5 {
        return base;
    }
    let radial = (uv - vec2<f32>(0.5)) * 2.0;
    // Сдвиг в долях высоты кадра; по x — с поправкой на соотношение сторон.
    let amount = radial * (0.0012 + 0.0003 * sin(settings.grade.w * 0.8));
    let shift = amount * vec2<f32>(settings.output.y / settings.output.x, 1.0);
    let red = hdr_at(clamp(uv + shift, vec2<f32>(0.0), vec2<f32>(1.0))).r;
    let blue = hdr_at(clamp(uv - shift, vec2<f32>(0.0), vec2<f32>(1.0))).b;
    return vec3<f32>(red, base.g, blue);
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let uv = input.position.xy / settings.output.xy;
    let glow = textureSampleLevel(bloom, linear_sampler, uv, 0.0).rgb;
    let rays = textureSampleLevel(shafts, linear_sampler, uv, 0.0).rgb;
    let color = scene(uv) + glow * settings.exposure.y + rays;
    var mapped = shoulder(max(color * settings.exposure.x, vec3<f32>(0.0)));
    if settings.exposure.z > 0.5 {
        mapped = color_grade(mapped, uv);
    }
    return vec4<f32>(dither(mapped, input.position.xy), 1.0);
}
