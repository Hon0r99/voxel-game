// Тени по каскадам (renderer/shadows.rs). Дописывается к шейдерам мира (block.wgsl, lod.wgsl):
// их структура `Frame` должна содержать поля `shadow_cascades` и `shadow_radii`.

@group(2) @binding(0)
var shadow_maps: texture_depth_2d_array;

@group(2) @binding(1)
var shadow_sampler: sampler_comparison;

// Каскады теней: число и сторона карты (`CASCADE_COUNT`, `SHADOW_SIZE` в renderer/shadows.rs).
const CASCADE_COUNT: i32 = 4;
const SHADOW_SIZE: f32 = 2048.0;

// Точка в карте каскада: xy — UV, z — глубина, w — удалённость от центра карты
// (больше 1 — снаружи). Сдвиг по нормали против самозатенения — два текселя каскада.
fn cascade_point(index: i32, world_position: vec3<f32>, normal: vec3<f32>) -> vec4<f32> {
    let texel = 2.0 * frame.shadow_radii[index] / SHADOW_SIZE;
    // Проекция каскада ортографическая (w ≡ 1): без строки w и деления.
    let m = frame.shadow_cascades[index];
    let p = world_position + normal * texel * 2.0;
    let ndc = m[0].xyz * p.x + m[1].xyz * p.y + m[2].xyz * p.z + m[3].xyz;
    var edge = max(abs(ndc.x), abs(ndc.y));
    if ndc.z < 0.0 || ndc.z > 1.0 {
        edge = 2.0;
    }
    return vec4<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5, ndc.z, edge);
}

// PCF по карте каскада: доля света. Сэмплер сравнения билинейный — каждая выборка уже
// сравнивает 2×2 текселя, четыре выборки по диагоналям через тексель накрывают окно 4×4.
fn cascade_light(index: i32, point: vec4<f32>) -> f32 {
    let texel = 1.0 / SHADOW_SIZE;
    var lit = 0.0;
    for (var corner = 0; corner < 4; corner += 1) {
        let shift = vec2<f32>(f32(corner & 1) * 2.0 - 1.0, f32(corner >> 1u) * 2.0 - 1.0) * texel;
        lit += textureSampleCompareLevel(shadow_maps, shadow_sampler, point.xy + shift, index, point.z);
    }
    return lit * 0.25;
}

// Доля прямого света (1 — освещено). Берётся первый каскад, в карту которого попала точка;
// у края карты — плавный переход к следующему, за последним тени гаснут.
fn shadow(world_position: vec3<f32>, normal: vec3<f32>) -> f32 {
    for (var index = 0; index < CASCADE_COUNT; index += 1) {
        let point = cascade_point(index, world_position, normal);
        if point.w >= 1.0 {
            continue;
        }
        var lit = cascade_light(index, point);
        let blend = smoothstep(0.85, 1.0, point.w);
        if blend > 0.0 {
            var next = 1.0;
            if index + 1 < CASCADE_COUNT {
                let outer = cascade_point(index + 1, world_position, normal);
                if outer.w < 1.0 {
                    next = cascade_light(index + 1, outer);
                }
            }
            lit = mix(lit, next, blend);
        }
        return lit;
    }
    return 1.0;
}
