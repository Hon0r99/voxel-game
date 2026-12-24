// Цвет неба по направлению — одна модель для всего кадра (`SkyLook` в renderer/atmosphere.rs):
// ею рисуется небо (sky.wgsl), в неё уходят туман и дымка (frame.wgsl), её отражает вода и
// в ней растворяются облака (cloud_volume.wgsl) — поэтому нигде нет шва по цвету.
struct SkyLook {
    // rgb — цвет у горизонта, a — сила розового пояса напротив солнца.
    horizon: vec4<f32>,
    // rgb — цвет зенита, a — сила ореола луны (она напротив солнца).
    zenith: vec4<f32>,
    // xyz — направление на солнце.
    sun: vec4<f32>,
    // rgb — зарево вокруг солнца (уже с силой).
    glow: vec4<f32>,
    // rgb — полоса зари у горизонта под солнцем, a — её непрозрачность.
    dusk: vec4<f32>,
};

const BELT_COLOR: vec3<f32> = vec3<f32>(0.62, 0.30, 0.42);
const MOON_HALO: vec3<f32> = vec3<f32>(0.10, 0.14, 0.24);

// Небо без светил и облаков. Ниже горизонта — цвет горизонта: туда уходит туман дальнего
// рельефа и моря.
fn sky_radiance(look: SkyLook, direction: vec3<f32>) -> vec3<f32> {
    let up = max(direction.y, 0.0);
    let toward = dot(direction, look.sun.xyz);
    // У горизонта слой воздуха толще: переход к зениту быстрый внизу и плавный вверху.
    var color = mix(look.zenith.rgb, look.horizon.rgb, exp2(-up * 5.0));
    if look.dusk.a > 0.001 {
        // Заря: прижата к горизонту, под солнцем выше и плотнее, напротив — почти нет.
        let side = clamp(toward * 0.5 + 0.5, 0.0, 1.0);
        let band = side * side * side * exp2(-up * mix(16.0, 5.0, side));
        color = mix(color, look.dusk.rgb, look.dusk.a * band);
        // Пояс Венеры: розовая полоса над горизонтом со стороны, противоположной заре.
        let belt = (1.0 - side) * (1.0 - side) * smoothstep(0.02, 0.16, up) * smoothstep(0.5, 0.18, up);
        color = mix(color, BELT_COLOR, look.horizon.a * belt);
    }
    // Зарево: широкое и узкое (степени 8 и 64 — умножениями, шейдер зовётся на каждый пиксель).
    let c2 = max(toward, 0.0) * max(toward, 0.0);
    let c4 = c2 * c2;
    let c8 = c4 * c4;
    let c16 = c8 * c8;
    let c32 = c16 * c16;
    color += look.glow.rgb * (c8 * 0.4 + c32 * c32 * 1.1);
    // Ореол луны.
    let m2 = min(toward, 0.0) * min(toward, 0.0);
    let m8 = m2 * m2 * m2 * m2;
    let m32 = m8 * m8 * m8 * m8;
    color += MOON_HALO * look.zenith.a * (m8 * 0.25 + m32 * m32 * m32 * 1.6);
    return color;
}
