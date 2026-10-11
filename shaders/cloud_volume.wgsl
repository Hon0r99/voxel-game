// Объёмные облака (renderer/cloud_volume.rs): луч от камеры через слой облаков, в половинном
// разрешении, до рельефа по глубине кадра. Плотность — бесшовный 3D-шум (крупная форма и
// мелкая эрозия), свет — короткий луч к светилу (самозатенение), фазовая функция и свет неба.
// Результат (rgb — рассеянный свет, a — пропускание) накладывается на HDR-кадр.

struct Clouds {
    inverse_view_proj: mat4x4<f32>,
    camera_position: vec4<f32>,
    // xyz — направление на светило, w — сила прямого света.
    light_direction: vec4<f32>,
    // rgb — цвет прямого света.
    light_color: vec4<f32>,
    // rgb — цвет неба (и тумана), a — яркость дня.
    sky: vec4<f32>,
    // x — сдвиг ветра в блоках, y — облачность непогоды, zw — размер кадра в пикселях.
    params: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> clouds: Clouds;

@group(0) @binding(1)
var depth_texture: texture_depth_2d;

@group(0) @binding(2)
var noise: texture_3d<f32>;

@group(0) @binding(3)
var noise_sampler: sampler;

// Слой облаков и масштабы шума — те же, что у теней облаков в block.wgsl.
const CLOUD_BOTTOM: f32 = 180.0;
const CLOUD_TOP: f32 = 250.0;
const SHAPE_SCALE: f32 = 768.0;
const DETAIL_SCALE: f32 = 128.0;
// Плотность на блок в самой густой части.
const DENSITY: f32 = 0.05;
const STEPS: i32 = 28;
const LIGHT_STEPS: i32 = 3;
const LIGHT_STEP: f32 = 14.0;
// Дальше этого луч не идёт; облака растворяются в небе к горизонту.
const MAX_DISTANCE: f32 = 3200.0;
const FADE_START: f32 = 1400.0;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

fn world_at(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let point = clouds.inverse_view_proj * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
    return point.xyz / point.w;
}

// Покрытие неба: ясная погода — отдельные облака, ливень — сплошные тучи.
fn coverage() -> f32 {
    return mix(0.42, 0.85, clouds.params.y);
}

fn density(position: vec3<f32>) -> f32 {
    let height = (position.y - CLOUD_BOTTOM) / (CLOUD_TOP - CLOUD_BOTTOM);
    if height <= 0.0 || height >= 1.0 {
        return 0.0;
    }
    let wind = vec3<f32>(clouds.params.x, 0.0, 0.0);
    let shape = textureSampleLevel(noise, noise_sampler, (position + wind) / SHAPE_SCALE, 0.0).r;
    let threshold = 1.0 - coverage();
    var amount = smoothstep(threshold, threshold + 0.22, shape);
    // Плоское дно, округлый верх.
    amount *= smoothstep(0.0, 0.12, height) * (1.0 - smoothstep(0.45, 1.0, height));
    if amount <= 0.0 {
        return 0.0;
    }
    let detail = textureSampleLevel(noise, noise_sampler, (position + wind * 1.5) / DETAIL_SCALE, 0.0).r;
    amount = max(amount - (1.0 - detail) * 0.4, 0.0);
    return amount * DENSITY * (1.0 + clouds.params.y);
}

// Фазовая функция Хеньи — Гринстейна: свет сильнее рассеивается вперёд (серебристый край
// облака против солнца).
fn phase(cosine: f32, g: f32) -> f32 {
    let g2 = g * g;
    return (1.0 - g2) / (12.566371 * pow(1.0 + g2 - 2.0 * g * cosine, 1.5));
}

@fragment
fn fs_march(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let full = clouds.params.zw;
    let uv = pixel.xy * 2.0 / full;
    let texel = vec2<i32>(clamp(uv * full, vec2<f32>(0.0), full - 1.0));
    let depth = textureLoad(depth_texture, texel, 0);
    let eye = clouds.camera_position.xyz;
    let far_point = world_at(uv, max(depth, 1e-7));
    let direction = normalize(far_point - eye);
    // Луч не идёт дальше рельефа (небо — до предела).
    let scene_distance = select(distance(eye, far_point), MAX_DISTANCE, depth <= 0.0);

    // Пересечение со слоем облаков.
    var t0 = 0.0;
    var t1 = MAX_DISTANCE;
    if abs(direction.y) < 1e-4 {
        if eye.y < CLOUD_BOTTOM || eye.y > CLOUD_TOP {
            return vec4<f32>(0.0, 0.0, 0.0, 1.0);
        }
    } else {
        let a = (CLOUD_BOTTOM - eye.y) / direction.y;
        let b = (CLOUD_TOP - eye.y) / direction.y;
        t0 = max(min(a, b), 0.0);
        t1 = max(a, b);
    }
    t1 = min(min(t1, scene_distance), MAX_DISTANCE);
    if t1 <= t0 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }

    let toward_light = clouds.light_direction.xyz;
    let cosine = dot(direction, toward_light);
    let scatter = mix(phase(cosine, 0.55), phase(cosine, -0.2), 0.3) * 6.0 + 0.25;
    let sun = clouds.light_color.rgb * clouds.light_direction.w;
    let sky = clouds.sky.rgb;

    let step = (t1 - t0) / f32(STEPS);
    // Сдвиг начала по шуму пикселя — вместо полос шагов ровный мелкий шум.
    let jitter = fract(52.9829189 * fract(dot(pixel.xy, vec2<f32>(0.06711056, 0.00583715))));
    var t = t0 + step * jitter;
    var transmittance = 1.0;
    var light = vec3<f32>(0.0);
    var first_hit = -1.0;
    for (var i = 0; i < STEPS; i += 1) {
        let position = eye + direction * t;
        let d = density(position);
        if d > 0.0 {
            if first_hit < 0.0 {
                first_hit = t;
            }
            // Самозатенение: сколько облака между точкой и светилом.
            var optical = 0.0;
            for (var j = 1; j <= LIGHT_STEPS; j += 1) {
                optical += density(position + toward_light * LIGHT_STEP * f32(j)) * LIGHT_STEP;
            }
            let sunlit = exp(-optical * 1.6);
            let height = (position.y - CLOUD_BOTTOM) / (CLOUD_TOP - CLOUD_BOTTOM);
            // Низ облака темнее: на него меньше света неба.
            let ambient = sky * (0.55 + 0.6 * height) + vec3<f32>(0.08) * clouds.sky.a;
            let color = sun * sunlit * scatter + ambient * (1.0 - 0.45 * clouds.params.y);
            let absorbed = 1.0 - exp(-d * step);
            light += transmittance * absorbed * color;
            transmittance *= 1.0 - absorbed;
            if transmittance < 0.02 {
                break;
            }
        }
        t += step;
    }
    // К горизонту облака растворяются в небе.
    if first_hit >= 0.0 {
        let fade = smoothstep(FADE_START, MAX_DISTANCE, first_hit);
        light = mix(light, sky * (1.0 - transmittance), fade);
    }
    return vec4<f32>(light, transmittance);
}
