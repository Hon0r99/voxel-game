// Поверхность воды сверху (дописывается к block.wgsl, только `fs_translucent`): кадр
// непрозрачного мира под водой и его глубина (группа 3, копия до прохода воды —
// renderer/water.rs) дают преломление, цвет по толщине воды, пену у берега и отражения
// в экранном пространстве; где луч отражения ничего не нашёл — небо.

@group(3) @binding(0)
var scene_color: texture_2d<f32>;

@group(3) @binding(1)
var scene_depth: texture_depth_2d;

// Поглощение света водой на блок толщины: красный гаснет первым — глубина синеет.
const WATER_ABSORPTION: vec3<f32> = vec3<f32>(0.42, 0.13, 0.08);
// Шаги луча отражения: первый шаг и рост каждого следующего, дальность луча. У далёкой
// воды первый шаг длиннее (пропорционально расстоянию, начиная с `SSR_NEAR` блоков): её
// отражение занимает мало пикселей, и луч доходит до той же дальности за меньшее число шагов.
const SSR_STEPS: i32 = 40;
const SSR_FIRST_STEP: f32 = 0.35;
const SSR_GROWTH: f32 = 1.12;
const SSR_REACH: f32 = 270.0;
const SSR_NEAR: f32 = 24.0;
// Ниже этой глубины у берега — пена.
const FOAM_DEPTH: f32 = 1.3;

fn screen_size() -> vec2<f32> {
    return vec2<f32>(textureDimensions(scene_color));
}

fn texel_of(uv: vec2<f32>) -> vec2<i32> {
    let size = screen_size();
    return vec2<i32>(clamp(uv * size, vec2<f32>(0.0), size - 1.0));
}

fn depth_at(uv: vec2<f32>) -> f32 {
    return textureLoad(scene_depth, texel_of(uv), 0);
}

// Мировая точка по экранной координате (0..1, y вниз) и глубине (обратная: 1 — у камеры).
fn world_at(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
    let point = frame.inverse_view_proj * ndc;
    return point.xyz / point.w;
}

// Экранная координата и глубина мировой точки; w < 0 — точка за камерой.
fn screen_of(position: vec3<f32>) -> vec4<f32> {
    let clip = frame.view_proj * vec4<f32>(position, 1.0);
    let ndc = clip.xyz / clip.w;
    return vec4<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5, ndc.z, clip.w);
}

fn water_hash(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(127.1, 311.7))) * 43758.5453);
}

// Круги от капель дождя: в клетках по полблока расходится кольцо со случайной фазой.
// Кольца тоньше пикселя (`footprint`) гаснут, как волны в `water_normal`.
fn rain_ripples(position: vec2<f32>, normal: vec3<f32>, footprint: f32) -> vec3<f32> {
    let rain = frame.weather.z;
    let resolved = 1.0 - smoothstep(0.02, 0.08, footprint);
    if rain <= 0.0 || resolved <= 0.0 {
        return normal;
    }
    let scaled = position * 2.0;
    let cell = floor(scaled);
    if water_hash(cell + 17.0) > rain {
        return normal;
    }
    let center = vec2<f32>(water_hash(cell), water_hash(cell + 5.3)) * 0.6 + 0.2;
    let offset = fract(scaled) - center;
    let distance = length(offset);
    let age = fract(frame.time * 0.9 + water_hash(cell + 9.1));
    let ring = distance - age * 0.45;
    let wave = sin(ring * 45.0) * exp(-abs(ring) * 25.0) * (1.0 - age);
    let slope = offset / max(distance, 1e-3) * wave * 0.35 * resolved;
    return normalize(normal + vec3<f32>(slope.x, 0.0, slope.y));
}

// Отражение в экранном пространстве: шаги вдоль луча, пока он не уйдёт за геометрию
// кадра; точка уточняется делением отрезка пополам. a — уверенность (0 — промах).
fn trace_reflection(origin: vec3<f32>, direction: vec3<f32>) -> vec4<f32> {
    let eye = frame.camera_position.xyz;
    var step = SSR_FIRST_STEP * max(distance(eye, origin) / SSR_NEAR, 1.0);
    var previous = origin;
    var position = origin + direction * 0.05;
    var along = 0.0;
    // Сколько шагов нужно до `SSR_REACH` (для уверенности у конца луча).
    let steps = min(f32(SSR_STEPS), ceil(log(1.0 + SSR_REACH * (SSR_GROWTH - 1.0) / step) / log(SSR_GROWTH)));
    for (var i = 0; i < SSR_STEPS; i += 1) {
        if along > SSR_REACH {
            break;
        }
        previous = position;
        position += direction * step;
        along += step;
        step *= SSR_GROWTH;
        let screen = screen_of(position);
        if screen.w <= 0.0 || any(screen.xy < vec2<f32>(0.0)) || any(screen.xy > vec2<f32>(1.0)) {
            break;
        }
        let depth = depth_at(screen.xy);
        // Обратная глубина: больше — ближе. Геометрия кадра ближе точки луча — луч за ней.
        if depth <= screen.z {
            continue;
        }
        let surface = world_at(screen.xy, depth);
        let behind = distance(eye, position) - distance(eye, surface);
        if behind > step * 2.0 + 0.5 {
            // Луч прошёл за предметом, а не упёрся в него: что за ним — неизвестно.
            break;
        }
        var near = previous;
        var far = position;
        for (var j = 0; j < 5; j += 1) {
            let middle = (near + far) * 0.5;
            let probe = screen_of(middle);
            if depth_at(probe.xy) > probe.z {
                far = middle;
            } else {
                near = middle;
            }
        }
        let hit = screen_of(far);
        // У края экрана и в конце луча отражение растворяется в небе.
        let edge = min(min(hit.x, 1.0 - hit.x), min(hit.y, 1.0 - hit.y));
        let confidence = smoothstep(0.0, 0.08, edge) * (1.0 - smoothstep(0.75, 1.0, f32(i) / steps));
        return vec4<f32>(textureLoad(scene_color, texel_of(hit.xy), 0).rgb, confidence);
    }
    return vec4<f32>(0.0);
}

// Каустика — световая сетка от волн на дне: яркие тонкие линии там, где две бегущие
// искривлённые волны гасят друг друга. 0..1.
fn caustics(position: vec2<f32>, time: f32) -> f32 {
    let p = position * 0.9;
    let waves = sin(p.x * 2.1 + time * 1.1 + 1.5 * sin(p.y * 1.7 + time * 0.6))
        + sin(p.y * 2.3 - time * 0.9 + 1.5 * sin(p.x * 1.3 - time * 0.5));
    return pow(1.0 - clamp(abs(waves) * 0.5, 0.0, 1.0), 6.0);
}

// Сила каустики на дне под слоем воды `depth` блоков: только при прямом свете, гаснет с
// глубиной.
fn caustic_strength(depth: f32) -> f32 {
    return 0.9 * frame.light_direction.w * exp(-depth * 0.18);
}

fn water_scene(position: vec3<f32>, pixel: vec2<f32>, shaded: Shaded) -> vec3<f32> {
    let eye = frame.camera_position.xyz;
    let to_eye = normalize(eye - position);
    let uv = pixel / screen_size();
    let footprint = water_footprint(position);
    let normal = rain_ripples(position.xz, water_normal(position.xz, footprint), footprint);

    // Что под водой: дно из кадра и толщина воды вдоль луча и по вертикали.
    let bottom_depth = depth_at(uv);
    let bottom = world_at(uv, bottom_depth);
    let open_sky = bottom_depth <= 0.0;
    let surface_distance = distance(eye, position);
    let thickness = select(max(distance(eye, bottom) - surface_distance, 0.0), 64.0, open_sky);
    let vertical = select(max(position.y - bottom.y, 0.0), 64.0, open_sky);

    // Преломление: сдвиг по наклону волн, больше на глубине; если сдвинутая точка
    // оказалась над водой (берег перед ней), берётся точка без сдвига.
    var refracted_uv = uv + normal.xz * 0.035 * clamp(thickness / 3.0, 0.0, 1.0) / max(surface_distance * 0.1, 1.0);
    refracted_uv = clamp(refracted_uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let refracted_depth = depth_at(refracted_uv);
    if refracted_depth > 0.0 && distance(eye, world_at(refracted_uv, refracted_depth)) < surface_distance {
        refracted_uv = uv;
    }
    var behind = textureLoad(scene_color, texel_of(refracted_uv), 0).rgb;
    if !open_sky {
        behind *= 1.0 + caustics(bottom.xz, frame.time) * caustic_strength(vertical) * shaded.sunlit;
    }
    let transmittance = exp(-thickness * WATER_ABSORPTION);
    // Цвет толщи воды — цвет текстуры воды с освещением.
    let body = shaded.rgb * vec3<f32>(0.28, 0.48, 0.6);
    let below = behind * transmittance + body * (1.0 - transmittance);

    // Отражение: найденное в кадре или небо (светлее у горизонта).
    // Для отражения волны вдвое спокойнее: иначе отражённый берег рассыпается рябью.
    let calm = normalize(mix(vec3<f32>(0.0, 1.0, 0.0), normal, 0.5));
    var reflected = reflect(-to_eye, calm);
    // Под скользящим углом волна может развернуть луч под воду — там отражать нечего.
    reflected = normalize(vec3<f32>(reflected.x, max(reflected.y, 0.01), reflected.z));
    let sky = frame.fog_color.rgb * 1.15;
    let traced = trace_reflection(position, reflected);
    let reflection = mix(sky, traced.rgb, traced.a);
    let cosine = clamp(dot(to_eye, calm), 0.0, 1.0);
    // Отражение чуть сильнее физического (0.02): так берег в воде виден и сверху.
    let fresnel = 0.1 + 0.9 * pow(1.0 - cosine, 4.0);
    let highlight = pow(max(dot(reflected, frame.light_direction.xyz), 0.0), 180.0) * 6.0;
    let specular = frame.light_color.rgb * frame.light_direction.w * highlight * shaded.sunlit;
    var rgb = mix(below, reflection, fresnel) + specular;

    // Пена у берега: полоса там, где вода мелкая, разорванная бегущим шумом.
    let shallow = 1.0 - smoothstep(0.0, FOAM_DEPTH, vertical);
    let pattern = value_noise(position.xz * 3.0 + vec2<f32>(frame.time * 0.25, frame.time * 0.17));
    let foam = smoothstep(0.75, 1.0, shallow * 0.7 + pattern * 0.5) * shallow;
    rgb = mix(rgb, min(shaded.light, vec3<f32>(1.0)) * 0.85, foam * 0.6);
    return rgb;
}
