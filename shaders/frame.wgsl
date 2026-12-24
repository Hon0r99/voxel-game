// Данные кадра и дымка — общие для всех шейдеров мира (подключается к ним вместе с
// atmosphere.wgsl). Раскладка совпадает с `FrameUniform` в renderer/mod.rs.
struct Frame {
    view_proj: mat4x4<f32>,
    camera_position: vec4<f32>,
    fog_color: vec4<f32>,
    fog_start: f32,
    fog_end: f32,
    // Яркость неба: 1 днём, около 0.2 ночью.
    daylight: f32,
    // Секунды (по модулю периода анимаций) — для воды и ветра.
    time: f32,
    lod: vec4<f32>,
    // Вид-проекция карты теней (из положения солнца или луны).
    shadow_view_proj: mat4x4<f32>,
    // xyz — направление на светило, w — сила прямого света (0 в сумерках).
    light_direction: vec4<f32>,
    // rgb — цвет прямого света, a — радиус области теней.
    light_color: vec4<f32>,
    // Карта оттенков травы и листвы: xy — угол (x, z), z — сторона в блоках (0 — карты нет).
    tint_rect: vec4<f32>,
    // Каскады теней (`shadows::CASCADE_RADII`): матрицы, с которыми нарисованы карты,
    // и полуширины их областей в блоках.
    shadow_cascades: array<mat4x4<f32>, 4>,
    shadow_radii: vec4<f32>,
    // x — уровень света предмета в руке у камеры (0 — нет), y — ослабление за блок.
    held_light: vec4<f32>,
    // x = 1 — плитки дальнего рельефа окрашены по уровню детализации (lod.wgsl).
    lod_view: vec4<f32>,
    // x — намокание открытых небу поверхностей, y — облачность непогоды, z — дождь у игрока.
    weather: vec4<f32>,
    // Обратная к view_proj: мировая точка по пикселю и глубине (water.wgsl).
    inverse_view_proj: mat4x4<f32>,
    // xy — размер кадра в пикселях, z = 1 — затенение SSAO посчитано (renderer/ssao.rs).
    screen: vec4<f32>,
    // x — сдвиг ветра облаков, y — облачность, z = 1 — объёмные облака (тени на земле).
    clouds: vec4<f32>,
    // Рассеянный свет (surface.wgsl `ambient_tint`): rgb — оттенок неба сверху (яркость ≈ 1).
    ambient_sky: vec4<f32>,
    // rgb — оттенок отражённого от земли снизу (яркость ≈ 1), a — сила тёплого отскока на боках.
    ambient_ground: vec4<f32>,
    // xyz — откуда идёт отскок от освещённой земли (по горизонтали, от солнца), w — не используется.
    ambient_bounce: vec4<f32>,
    // x — отладочный режим отображения чанков (`DebugView` в renderer/mod.rs, 0 — обычный).
    debug_view: vec4<f32>,
    // x = 1 — камера под водой, y — высота поверхности воды над ней (каустика на дне).
    underwater: vec4<f32>,
    // x — сила ветра в растительности (0 — настройка «Эффекты: минимум»).
    wind: vec4<f32>,
    // x = 1 — карты материалов включены (рельеф пикселей).
    materials: vec4<f32>,
    // x — GI рассчитано, y — дальность чтения GI в блоках.
    gi: vec4<f32>,
    // x — отражения воды: 0 — небо, 1 — кадр, 2 — кадр и сетка блоков; yzw — угол сетки
    // (water.wgsl).
    reflections: vec4<f32>,
    // Объёмный свет (volume.wgsl): x — сила прямого света (0 — выключен), y — плотность на
    // блок, z — шагов луча, w — дальность в блоках.
    volume: vec4<f32>,
    // x = 1 — тени от факелов посчитаны (local_light.wgsl, `local_light_at`).
    local_light: vec4<f32>,
    // Небо по направлению (atmosphere.wgsl): туман, дымка, отражения.
    sky: SkyLook,
    // Дымка (`apply_haze`): x — плотность воздуха на блок, y — плотность тумана в низинах на
    // блок, z — его основание по высоте, w — 1 / высота спада. Под водой — нули.
    haze: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> frame: Frame;

// Ближе этого (в блоках) туман низин не виден: рядом с игроком воздух чистый.
const MIST_START: f32 = 16.0;
// Расстояние, на котором дымка набирает половину своей плотности.
const AIR_CLEAR: f32 = 250.0;

// Сколько точки закрыто воздухом (0..1): туман на границе видимости, воздушная перспектива и
// туман в низинах. `openness` — открытость точки небу: в пещерах дымки нет.
fn haze_amount(position: vec3<f32>, openness: f32) -> f32 {
    let offset = position - frame.camera_position.xyz;
    let fog = smoothstep(frame.fog_start, frame.fog_end, length(offset.xz));
    if openness <= 0.0 {
        return fog;
    }
    let away = length(offset);
    // Вблизи воздух прозрачен (доля растёт с расстоянием): тени и цвета рядом не блёкнут.
    var depth = frame.haze.x * away * away / (away + AIR_CLEAR);
    if frame.haze.y > 0.0 {
        // Плотность 1 у основания и ниже, вверх спадает экспонентой; среднее вдоль луча —
        // точный интеграл.
        let a = max(frame.camera_position.y - frame.haze.z, 0.0) * frame.haze.w;
        let b = max(position.y - frame.haze.z, 0.0) * frame.haze.w;
        let ea = exp(-a);
        let eb = exp(-b);
        let mean = select((ea - eb) / (b - a), (ea + eb) * 0.5, abs(b - a) < 0.01);
        depth += frame.haze.y * mean * max(away - MIST_START, 0.0);
    }
    return 1.0 - (1.0 - fog) * exp(-depth * openness);
}

// Точка мира сквозь воздух: растворяется в небе того же направления — силуэты гор тают в
// нём без шва, а против солнца дымка светится.
fn apply_haze(rgb: vec3<f32>, position: vec3<f32>, openness: f32) -> vec3<f32> {
    let amount = haze_amount(position, openness);
    if amount < 0.002 {
        return rgb;
    }
    if frame.underwater.x > 0.5 {
        return mix(rgb, frame.fog_color.rgb, amount);
    }
    return mix(rgb, sky_radiance(frame.sky, normalize(position - frame.camera_position.xyz)), amount);
}
