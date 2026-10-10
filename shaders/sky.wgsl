// Небо: градиент от горизонта к зениту с заревом вокруг солнца (полноэкранный проход),
// поверх — солнце, луна и звёзды. Камера без перемещения: небо всегда вокруг наблюдателя.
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
};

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
