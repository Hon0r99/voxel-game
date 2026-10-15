// Затенение углов (SSAO) и контактные тени по глубине прохода глубины (renderer/ssao.rs).
// Считается в половинном разрешении: r — доля рассеянного света (1 — открыто), g — доля
// прямого света светила (0 — короткий луч к светилу упёрся в геометрию). Затем размытие
// с учётом глубины, чтобы не размазывать затенение через края предметов.

struct Ssao {
    view_proj: mat4x4<f32>,
    inverse_view_proj: mat4x4<f32>,
    camera_position: vec4<f32>,
    // xyz — направление на светило, w — сила прямого света.
    light: vec4<f32>,
    // x — радиус выборки в блоках, y — сила затенения, zw — размер кадра в пикселях.
    params: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> ssao: Ssao;

@group(0) @binding(1)
var depth_texture: texture_depth_2d;

// Сырое затенение — вход размытия.
@group(0) @binding(2)
var raw_occlusion: texture_2d<u32>;

@group(0) @binding(3)
var raw_sampler: sampler;

// Сырое затенение одним словом: младшие 16 бит — расстояние до камеры (f16; −1 — небо),
// дальше по 8 бит рассеянный и прямой свет (итог размытия тоже 8-битный). Одно слово на
// тексель — размытие читает квадрат 2×2 одной выборкой `textureGather`.
fn pack_raw(ao: f32, lit: f32, distance_to_eye: f32) -> vec4<u32> {
    let light = pack4x8unorm(vec4<f32>(0.0, 0.0, ao, lit)) & 0xffff0000u;
    return vec4<u32>(light | (pack2x16float(vec2<f32>(distance_to_eye, 0.0)) & 0xffffu), 0u, 0u, 0u);
}

fn raw_distance(raw: u32) -> f32 {
    return unpack2x16float(raw).x;
}

fn raw_light(raw: u32) -> vec2<f32> {
    return unpack4x8unorm(raw).zw;
}

const SAMPLES: i32 = 8;
// Наибольший радиус выборки на экране, доля высоты кадра: вплотную к стене радиус в блоках
// накрыл бы пол-экрана, и выборки читали бы глубину по всему кадру.
const MAX_SCREEN_RADIUS: f32 = 0.05;
// Дальше `AO_DISTANCE` блоков затенения нет (с `AO_FADE` оно плавно гаснет): радиус там —
// пара пикселей, а таких точек на виде вдаль большинство.
const AO_FADE: f32 = 128.0;
const AO_DISTANCE: f32 = 192.0;
// Контактные тени: шаги и длина луча к светилу, блоки; дальше этого от камеры их нет.
const CONTACT_STEPS: i32 = 10;
const CONTACT_LENGTH: f32 = 0.7;
const CONTACT_DISTANCE: f32 = 40.0;
// Насколько поверхность у выборки должна подняться над плоскостью точки, чтобы затенять:
// плоскость сама себя не затеняет (иначе на стене под острым углом — тёмные полосы).
const PLANE_BIAS: f32 = 0.02;
const PLANE_BIAS_PER_BLOCK: f32 = 0.002;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

fn full_size() -> vec2<f32> {
    return ssao.params.zw;
}

fn texel_of(uv: vec2<f32>) -> vec2<i32> {
    let size = full_size();
    return vec2<i32>(clamp(floor(uv * size), vec2<f32>(0.0), size - 1.0));
}

fn depth_of(texel: vec2<i32>) -> f32 {
    return textureLoad(depth_texture, texel, 0);
}

fn world_at(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let point = ssao.inverse_view_proj * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
    return point.xyz / point.w;
}

// Точка мира в центре текселя — по той же глубине, что прочитана: uv между текселями
// дал бы глубину одного, а положение другого, и точка ушла бы с поверхности.
fn point_of(texel: vec2<i32>, depth: f32) -> vec3<f32> {
    return world_at((vec2<f32>(texel) + 0.5) / full_size(), depth);
}

fn neighbour(texel: vec2<i32>, offset: vec2<i32>) -> vec3<f32> {
    let size = vec2<i32>(full_size());
    let at = clamp(texel + offset, vec2<i32>(0), size - 1);
    return point_of(at, depth_of(at));
}

fn screen_of(position: vec3<f32>) -> vec3<f32> {
    let clip = ssao.view_proj * vec4<f32>(position, 1.0);
    let ndc = clip.xyz / max(clip.w, 1e-5);
    return vec3<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5, ndc.z);
}

fn hash(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(12.9898, 78.233))) * 43758.5453);
}

@fragment
fn fs_ao(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<u32> {
    // Пиксель половинного разрешения — левый верхний тексель квадрата 2×2 полного.
    let center_texel = min(vec2<i32>(pixel.xy) * 2, vec2<i32>(full_size()) - 1);
    let depth = depth_of(center_texel);
    if depth <= 0.0 {
        return pack_raw(1.0, 1.0, -1.0);
    }
    let center = point_of(center_texel, depth);
    let distance_to_eye = distance(ssao.camera_position.xyz, center);
    if distance_to_eye >= AO_DISTANCE {
        return pack_raw(1.0, 1.0, distance_to_eye);
    }
    let uv = (vec2<f32>(center_texel) + 0.5) / full_size();
    // Нормаль по соседям: с каждой оси берётся меньший перепад — край предмета не ломает её.
    let right = neighbour(center_texel, vec2<i32>(1, 0)) - center;
    let left = center - neighbour(center_texel, vec2<i32>(-1, 0));
    let down = neighbour(center_texel, vec2<i32>(0, 1)) - center;
    let up = center - neighbour(center_texel, vec2<i32>(0, -1));
    let dx = select(left, right, dot(right, right) < dot(left, left));
    let dy = select(up, down, dot(down, down) < dot(up, up));
    var normal = normalize(cross(dy, dx));
    let to_eye = ssao.camera_position.xyz - center;
    if dot(normal, to_eye) < 0.0 {
        normal = -normal;
    }

    // Базис полусферы вокруг нормали, повёрнутый на случайный угол пикселя.
    let reference = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(normal.y) > 0.9);
    let tangent = normalize(cross(reference, normal));
    let bitangent = cross(normal, tangent);
    let rotation = hash(pixel.xy) * 6.2831853;
    let size = full_size();
    let edge = (screen_of(center + tangent * ssao.params.x).xy - uv) * vec2<f32>(size.x / size.y, 1.0);
    let radius = ssao.params.x * min(1.0, MAX_SCREEN_RADIUS / max(length(edge), 1e-5));
    let plane_bias = PLANE_BIAS + distance_to_eye * PLANE_BIAS_PER_BLOCK;

    var occluded = 0.0;
    for (var i = 0; i < SAMPLES; i += 1) {
        let t = (f32(i) + 0.5) / f32(SAMPLES);
        let height = sqrt(1.0 - t);
        let spread = sqrt(t);
        let angle = f32(i) * 2.3999632 + rotation;
        let direction = tangent * (cos(angle) * spread) + bitangent * (sin(angle) * spread) + normal * height;
        // Ближние выборки чаще: затенение собирается у самого угла.
        let scale = mix(0.15, 1.0, t * t);
        let sample_point = center + normal * 0.03 + direction * radius * scale;
        let screen = screen_of(sample_point);
        let sample_texel = texel_of(screen.xy);
        let scene = depth_of(sample_texel);
        // Геометрия кадра ближе выборки — выборка внутри предмета.
        if scene > screen.z {
            let surface = point_of(sample_texel, scene);
            // Затеняет только то, что выше плоскости точки: своя же плоскость — нет.
            if dot(surface - center, normal) > plane_bias {
                // Далёкий передний план (край обрыва) не затеняет точку за ним.
                let range = smoothstep(0.0, 1.0, radius * 1.5 / max(distance(surface, center), 1e-3));
                occluded += range;
            }
        }
    }
    let fade = 1.0 - smoothstep(AO_FADE, AO_DISTANCE, distance_to_eye);
    let ao = clamp(1.0 - occluded / f32(SAMPLES) * ssao.params.y * fade, 0.0, 1.0);

    // Контактная тень: короткий луч к светилу; мелкие предметы (трава декора) теней в
    // каскады не отбрасывают — здесь их тень видна.
    var lit = 1.0;
    if ssao.light.w > 0.0 && dot(normal, ssao.light.xyz) > 0.0 && distance_to_eye < CONTACT_DISTANCE {
        let step = CONTACT_LENGTH / f32(CONTACT_STEPS);
        var point = center + normal * 0.03;
        for (var i = 0; i < CONTACT_STEPS; i += 1) {
            point += ssao.light.xyz * step;
            let screen = screen_of(point);
            if any(screen.xy < vec2<f32>(0.0)) || any(screen.xy > vec2<f32>(1.0)) {
                break;
            }
            let contact_texel = texel_of(screen.xy);
            let scene = depth_of(contact_texel);
            if scene > screen.z {
                let surface = point_of(contact_texel, scene);
                let eye = ssao.camera_position.xyz;
                let behind = distance(eye, point) - distance(eye, surface);
                // Предмет тоньше полублока перед лучом — тень; толще — это стена позади.
                // Своя плоскость тени не даёт.
                if behind < 0.5 && dot(surface - center, normal) > plane_bias {
                    lit = 0.0;
                    break;
                }
            }
        }
        lit = mix(lit, 1.0, smoothstep(CONTACT_DISTANCE * 0.6, CONTACT_DISTANCE, distance_to_eye));
    }
    return pack_raw(ao, lit, distance_to_eye);
}

// Вклад одного текселя в размытие: (затенение·вес, вес).
fn blur_tap(raw: u32, center_distance: f32, falloff: f32) -> vec3<f32> {
    let distance = raw_distance(raw);
    if distance < 0.0 {
        return vec3<f32>(0.0);
    }
    let w = exp(-abs(distance - center_distance) * falloff);
    return vec3<f32>(raw_light(raw) * w, w);
}

// Размытие 5×5 с весом по близости расстояния до камеры (его пишет `fs_ao`): затенение не
// переходит через край предмета.
@fragment
fn fs_blur(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let half_size = vec2<f32>(textureDimensions(raw_occlusion));
    let center = vec2<i32>(pixel.xy);
    let center_distance = raw_distance(textureLoad(raw_occlusion, center, 0).r);
    if center_distance < 0.0 {
        return vec4<f32>(1.0);
    }
    let falloff = 1.0 / max(center_distance * 0.03, 0.05);
    var sum = vec3<f32>(0.0);
    // Квадрат 5×5 — девять выборок `textureGather` по 2×2 (лишние строка и столбец не
    // берутся); за краем сэмплер повторяет крайний тексель. Порядок `textureGather`:
    // w — (0, 0), z — (1, 0), x — (0, 1), y — (1, 1).
    for (var qy = 0; qy < 3; qy += 1) {
        for (var qx = 0; qx < 3; qx += 1) {
            let corner = vec2<f32>(center + vec2<i32>(qx, qy) * 2 - 1);
            let quad = textureGather(0, raw_occlusion, raw_sampler, corner / half_size);
            sum += blur_tap(quad.w, center_distance, falloff);
            if qx < 2 {
                sum += blur_tap(quad.z, center_distance, falloff);
            }
            if qy < 2 {
                sum += blur_tap(quad.x, center_distance, falloff);
                if qx < 2 {
                    sum += blur_tap(quad.y, center_distance, falloff);
                }
            }
        }
    }
    return vec4<f32>(sum.xy / max(sum.z, 1e-4), 0.0, 1.0);
}
