// Солнечные лучи (god rays) в экранном пространстве, четверть разрешения: от каждого
// пикселя к солнцу на экране собирается открытое небо вокруг солнца. Где их закрывают горы, деревья
// или стены пещеры, остаются тёмные полосы — лучи пробиваются сквозь просветы.
// Итог прибавляется к кадру в post.wgsl.

// Глубина кадра (обратная: небо — 0).
@group(0) @binding(0)
var depth: texture_depth_2d;

struct Shafts {
    // xy — солнце на экране (UV, может быть за краем), z — сила лучей (0 — выключены),
    // w — отношение ширины экрана к высоте.
    sun: vec4<f32>,
    // rgb — цвет лучей (цвет прямого света).
    color: vec4<f32>,
};

@group(0) @binding(1)
var<uniform> shafts: Shafts;

// Выборок вдоль луча, доля пути до солнца и затухание с каждой выборкой.
const SAMPLES: i32 = 48;
const REACH: f32 = 0.85;
const DECAY: f32 = 0.965;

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

// Радиус источника вокруг солнца (в высотах экрана). Источник — круглое пятно неба вокруг
// солнца, а не сам квадратный диск: иначе лучи повторяют его квадратную форму.
const SOURCE_RADIUS: f32 = 0.2;

// Сколько света даёт пиксель кадра: открытое небо (глубина 0) рядом с солнцем, всё прочее
// его заслоняет.
fn source(uv: vec2<f32>) -> f32 {
    let offset = (uv - shafts.sun.xy) * vec2<f32>(shafts.sun.w, 1.0);
    let near_sun = max(1.0 - length(offset) / SOURCE_RADIUS, 0.0);
    if near_sun <= 0.0 {
        return 0.0;
    }
    let size = vec2<f32>(textureDimensions(depth));
    let pixel = vec2<i32>(clamp(uv, vec2<f32>(0.0), vec2<f32>(0.999)) * size);
    if textureLoad(depth, pixel, 0) > 0.0 {
        return 0.0;
    }
    return near_sun * near_sun;
}

// Шум по пикселю (interleaved gradient noise): сдвиг первого шага убирает полосы от
// конечного числа выборок.
fn noise(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let strength = shafts.sun.z;
    if strength <= 0.0 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let sun = shafts.sun.xy;
    let step = (sun - input.uv) * REACH / f32(SAMPLES);
    let jitter = noise(input.position.xy);
    // Свет дают только выборки ближе `SOURCE_RADIUS` к солнцу, а луч идёт прямо к нему:
    // расстояние убывает линейно, и первую такую выборку можно найти сразу. Выборки до неё
    // пусты, а раз вышедший за экран луч не возвращается, пропустить их можно без проверок.
    let reach = length((input.uv - sun) * vec2<f32>(shafts.sun.w, 1.0));
    let first = max(ceil((1.0 - SOURCE_RADIUS / max(reach, 1e-6)) * f32(SAMPLES) / REACH - jitter), 0.0);
    if first >= f32(SAMPLES) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    var position = input.uv + step * (jitter + first);
    var weight = pow(DECAY, first);
    var sum = 0.0;
    for (var i = i32(first); i < SAMPLES; i += 1) {
        if any(position < vec2<f32>(0.0)) || any(position > vec2<f32>(1.0)) {
            break;
        }
        sum += source(position) * weight;
        weight *= DECAY;
        position += step;
    }
    // Лучи расходятся от солнца и гаснут к краю экрана.
    let offset = (input.uv - sun) * vec2<f32>(shafts.sun.w, 1.0);
    let falloff = 1.0 - smoothstep(0.1, 1.1, length(offset));
    let light = shafts.color.rgb * sum / f32(SAMPLES) * strength * falloff;
    return vec4<f32>(light, 1.0);
}
