// Небо: градиент от горизонта к зениту с заревом вокруг солнца (полноэкранный проход),
// поверх — солнце, луна и звёзды (мерцание и падающие звёзды — на CPU, sky.rs); северное
// сияние в холодных биомах и радуга после дождя — в градиенте. Камера без перемещения: небо
// всегда вокруг наблюдателя.
struct Sky {
    rotation_view_proj: mat4x4<f32>,
    // Обратная к ней: направление луча по пикселю экрана.
    inverse_view_proj: mat4x4<f32>,
    // Цвет неба по направлению (atmosphere.wgsl).
    look: SkyLook,
    // x — время (секунды по модулю часа), y — ночь (0..1, с учётом туч), z — северное сияние
    // (холодный биом), w — радуга (после дождя, солнце низко).
    night: vec4<f32>,
};

const TAU: f32 = 6.2831853;

// Северное сияние: вертикальные занавеси по долготе — несколько бегущих гармоник, полоса на
// средней высоте, мерцание. По образцу `aurora` из Minerust (sky.wgsl).
fn aurora(direction: vec3<f32>) -> vec3<f32> {
    let strength = sky.night.z * smoothstep(0.6, 0.95, sky.night.y);
    let h = direction.y;
    if strength < 0.001 || h < 0.02 {
        return vec3<f32>(0.0);
    }
    let time = sky.night.x;
    // Долгота в оборотах; у гармоник целое число периодов — без шва сзади.
    let lon = atan2(direction.z, direction.x) / TAU;
    let wave1 = sin(lon * TAU * 3.0 + time * 0.18) * 0.5 + 0.5;
    let wave2 = sin(lon * TAU * 5.0 - time * 0.11) * 0.5 + 0.5;
    let wave3 = sin(lon * TAU * 2.0 + time * 0.07 + 1.4) * 0.5 + 0.5;
    let curtain = wave1 * 0.5 + wave2 * 0.3 + wave3 * 0.2;
    let band = smoothstep(0.03, 0.15, h) * smoothstep(0.75, 0.3, h);
    let shimmer = sin(lon * TAU * 17.0 + time * 1.3) * 0.5 + 0.5;
    let intensity = curtain * curtain * band * (0.6 + shimmer * 0.4);
    let green = vec3<f32>(0.1, 0.75, 0.38);
    let teal = vec3<f32>(0.05, 0.6, 0.72);
    let purple = vec3<f32>(0.45, 0.12, 0.7);
    let hue = mix(mix(green, teal, wave2), purple, smoothstep(0.2, 0.7, h));
    return hue * intensity * strength * 0.6;
}

// Дешёвый шум для туманностей: сглаженный по решётке 3D.
fn sky_hash(p: vec3<f32>) -> f32 {
    return fract(sin(dot(p, vec3<f32>(127.1, 311.7, 74.7))) * 43758.5453);
}

fn sky_noise(p: vec3<f32>) -> f32 {
    let cell = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let o = vec2<f32>(0.0, 1.0);
    let low = mix(mix(sky_hash(cell), sky_hash(cell + o.yxx), u.x),
        mix(sky_hash(cell + o.xyx), sky_hash(cell + o.yyx), u.x), u.y);
    let high = mix(mix(sky_hash(cell + o.xxy), sky_hash(cell + o.yxy), u.x),
        mix(sky_hash(cell + o.xyy), sky_hash(cell + o.yyy), u.x), u.y);
    return mix(low, high, u.z);
}

// Плоскость Млечного Пути (нормаль) в системе звёзд — вместе с ними поворачивается за ночь.
const GALAXY_NORMAL: vec3<f32> = vec3<f32>(0.42, 0.36, 0.83);

// Млечный Путь: светлая полоса поперёк неба с тёмными прожилками, гаснет к горизонту.
fn milky_way(direction: vec3<f32>) -> vec3<f32> {
    let night = sky.night.y;
    if night < 0.05 || direction.y < 0.0 {
        return vec3<f32>(0.0);
    }
    // Поворот неба вокруг Z вслед за солнцем (как у звёзд в sky.rs).
    let turn = normalize(sky.look.sun.xy);
    let star = vec3<f32>(direction.x * turn.x + direction.y * turn.y,
        direction.y * turn.x - direction.x * turn.y, direction.z);
    let across = dot(star, normalize(GALAXY_NORMAL));
    let band = exp(-across * across * 14.0);
    if band < 0.02 {
        return vec3<f32>(0.0);
    }
    let cloud = sky_noise(star * 5.0) * 0.45 + sky_noise(star * 13.0) * 0.35 + sky_noise(star * 31.0) * 0.2;
    let dust = smoothstep(0.35, 0.7, sky_noise(star * 8.0 + vec3<f32>(7.0)))
        * exp(-across * across * 90.0);
    let light = band * smoothstep(0.25, 0.8, cloud) * (1.0 - 0.7 * dust);
    let tint = mix(vec3<f32>(0.30, 0.46, 0.95), vec3<f32>(0.62, 0.60, 0.92), exp(-across * across * 60.0));
    return tint * light * night * night * smoothstep(0.0, 0.3, direction.y) * 0.075;
}

// Радуга: дуга 42° вокруг точки, противоположной солнцу (она под горизонтом, когда солнце
// над ним), красный снаружи. Видна только над горизонтом.
fn rainbow(direction: vec3<f32>) -> vec3<f32> {
    let strength = sky.night.w;
    if strength < 0.001 {
        return vec3<f32>(0.0);
    }
    let angle = degrees(acos(clamp(dot(direction, -sky.look.sun.xyz), -1.0, 1.0)));
    let band = 1.0 - smoothstep(0.0, 1.0, abs(angle - 41.5) / 2.5);
    if band <= 0.0 {
        return vec3<f32>(0.0);
    }
    let r = 1.0 - smoothstep(0.0, 1.0, abs(angle - 42.6) / 1.2);
    let g = 1.0 - smoothstep(0.0, 1.0, abs(angle - 41.5) / 1.2);
    let b = 1.0 - smoothstep(0.0, 1.0, abs(angle - 40.4) / 1.2);
    let above = smoothstep(-0.02, 0.1, direction.y);
    return vec3<f32>(r, g, b) * band * above * strength * 0.22;
}

@group(0) @binding(0)
var<uniform> sky: Sky;

struct GradientOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

// Один треугольник на весь экран.
@vertex
fn vs_gradient(@builtin(vertex_index) index: u32) -> GradientOutput {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var output: GradientOutput;
    output.ndc = uv * 2.0 - 1.0;
    output.clip_position = vec4<f32>(output.ndc, 0.0, 1.0);
    return output;
}

@fragment
fn fs_gradient(input: GradientOutput) -> @location(0) vec4<f32> {
    let point = sky.inverse_view_proj * vec4<f32>(input.ndc, 0.5, 1.0);
    let direction = normalize(point.xyz / point.w);
    var color = sky_radiance(sky.look, direction);
    color += milky_way(direction);
    color += aurora(direction) + rainbow(direction);
    return vec4<f32>(color, 1.0);
}

struct BodyOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_main(@location(0) position: vec3<f32>, @location(1) color: vec4<f32>) -> BodyOutput {
    var output: BodyOutput;
    output.clip_position = sky.rotation_view_proj * vec4<f32>(position, 1.0);
    output.color = color;
    return output;
}

// Цвет может быть ярче 1 (солнце): в HDR-кадре оно светится.
@fragment
fn fs_main(input: BodyOutput) -> @location(0) vec4<f32> {
    return input.color;
}
