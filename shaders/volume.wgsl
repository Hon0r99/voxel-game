// Объёмный свет (дописывается к block.wgsl): рассеяние солнечного света в воздухе с учётом
// карт теней. Полноэкранный проход в уменьшенном разрешении после воды: от камеры до
// поверхности в пикселе (`scene_depth` группы 3) шаги, на каждом — тень солнца и облаков.
// Результат складывает post.wgsl вместо экранных лучей (renderer/shafts.rs). Только
// добавленный свет: ослабление кадра туманом остаётся прежним (`apply_haze`).

// Высота, ниже которой воздух плотнее (дымка в низинах), и масштаб спада плотности вверх.
const VOLUME_GROUND: f32 = 64.0;
const VOLUME_FALLOFF: f32 = 48.0;
// Вытянутость рассеяния вперёд (Хеньи — Гринстейн): у солнца ярче, за спиной — слабо.
const VOLUME_ANISOTROPY: f32 = 0.55;

struct VolumeOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_volume(@builtin(vertex_index) index: u32) -> VolumeOutput {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var output: VolumeOutput;
    output.position = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    output.uv = vec2<f32>(uv.x, 1.0 - uv.y);
    return output;
}

// Тень солнца в точке воздуха: одна выборка первого каскада, в который точка попала
// (PCF не нужен — шаги луча и так усредняют); за каскадами — свет.
fn volume_shadow(position: vec3<f32>) -> f32 {
    for (var index = 0; index < CASCADE_COUNT; index += 1) {
        let point = cascade_point(index, position, vec3<f32>(0.0));
        if point.w < 1.0 {
            return textureSampleCompareLevel(shadow_maps, shadow_sampler, point.xy, index, point.z);
        }
    }
    return 1.0;
}

// Доля рассеяния к камере относительно равномерного: (1 − g²) / (1 + g² − 2g·cos)^1.5.
fn volume_phase(cosine: f32) -> f32 {
    let g = VOLUME_ANISOTROPY;
    let denominator = 1.0 + g * g - 2.0 * g * cosine;
    return (1.0 - g * g) / (denominator * sqrt(denominator));
}

@fragment
fn fs_volume(input: VolumeOutput) -> @location(0) vec4<f32> {
    // x — сила прямого света (0 — выключено), y — плотность на блок, z — шагов, w — дальность.
    let strength = frame.volume.x;
    if strength <= 0.0 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let size = vec2<f32>(textureDimensions(scene_depth));
    let texel = vec2<i32>(clamp(input.uv * size, vec2<f32>(0.0), size - 1.0));
    let depth = textureLoad(scene_depth, texel, 0);
    let eye = frame.camera_position.xyz;
    let far = world_at(input.uv, max(depth, 1e-6));
    let direction = normalize(far - eye);
    // Небо — до дальности эффекта, поверхность — до неё.
    let reach = select(frame.volume.w, min(distance(eye, far), frame.volume.w), depth > 0.0);
    let steps = i32(frame.volume.z);
    let step = reach / f32(steps);
    // Сдвиг первого шага по пикселю (interleaved gradient noise) прячет полосы шагов.
    let jitter = fract(52.9829189 * fract(dot(input.position.xy, vec2<f32>(0.06711056, 0.00583715))));
    var transmittance = 1.0;
    var scattered = 0.0;
    for (var i = 0; i < steps; i += 1) {
        let position = eye + direction * (step * (f32(i) + jitter));
        let height = exp(-max(position.y - VOLUME_GROUND, 0.0) / VOLUME_FALLOFF);
        let density = frame.volume.y * max(height, 0.25);
        let lit = volume_shadow(position) * cloud_shadow(position);
        scattered += lit * density * transmittance * step;
        transmittance *= exp(-density * step);
    }
    let phase = volume_phase(dot(direction, frame.light_direction.xyz));
    let light = frame.light_color.rgb * strength * phase * scattered;
    return vec4<f32>(light, 1.0);
}
