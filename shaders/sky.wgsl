// Небо: градиент от горизонта к зениту с заревом вокруг солнца (полноэкранный проход),
// поверх — солнце, луна и звёзды (мерцание и падающие звёзды — на CPU, sky.rs); северное
// сияние в холодных биомах и радуга после дождя — в градиенте. Камера без перемещения: небо
// всегда вокруг наблюдателя.
struct Sky {
    rotation_view_proj: mat4x4<f32>,
    // Обратная к ней: направление луча по пикселю экрана.
    inverse_view_proj: mat4x4<f32>,
    // rgb — цвет у горизонта (он же цвет тумана: рельеф вдали сливается с небом).
    horizon: vec4<f32>,
    // xyz — направление на солнце.
    sun: vec4<f32>,
    // rgb — цвет зарева вокруг солнца (тёплое на закате), a — его сила.
    glow: vec4<f32>,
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

// Радуга: дуга 42° вокруг точки, противоположной солнцу (она под горизонтом, когда солнце
// над ним), красный снаружи. Видна только над горизонтом.
fn rainbow(direction: vec3<f32>) -> vec3<f32> {
    let strength = sky.night.w;
    if strength < 0.001 {
        return vec3<f32>(0.0);
    }
    let angle = degrees(acos(clamp(dot(direction, -sky.sun.xyz), -1.0, 1.0)));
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
    let horizon = sky.horizon.rgb;
    // Зенит глубже и насыщеннее горизонта; ниже горизонта — чуть темнее.
    let zenith = horizon * vec3<f32>(0.45, 0.62, 0.95);
    var color = mix(horizon, zenith, smoothstep(0.0, 0.65, direction.y));
    color *= select(1.0, 0.85, direction.y < 0.0);
    // Зарево: широкое и узкое вокруг солнца.
    let toward_sun = max(dot(direction, sky.sun.xyz), 0.0);
    let halo = pow(toward_sun, 6.0) * 0.45 + pow(toward_sun, 48.0) * 1.2;
    color += sky.glow.rgb * sky.glow.a * halo;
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
