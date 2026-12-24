// Поверхность воды сверху (дописывается к block.wgsl, только `fs_translucent`): кадр
// непрозрачного мира под водой и его глубина (группа 3, копия до прохода воды —
// renderer/water.rs) дают преломление, цвет по толщине воды, пену у берега и отражения
// в экранном пространстве; где луч отражения ничего не нашёл — небо.

@group(3) @binding(0)
var scene_color: texture_2d<f32>;

@group(3) @binding(1)
var scene_depth: texture_depth_2d;

// Отражения «Мир»: сетка блоков вокруг камеры, формы блоков и кэш света GI
// (renderer/gi.rs). Луч по сетке — voxel_trace.wgsl, дописан после этого файла.
@group(3) @binding(3)
var<storage, read> voxel_cells: array<u32>;

@group(3) @binding(4)
var<storage, read> voxel_materials: array<Material>;

// Свет клетки с шести сторон (rg, b и число накоплений — по два f16), как в gi.wgsl.
@group(3) @binding(5)
var<storage, read> voxel_light: array<vec2<u32>>;

// Отражения «Лучи»: цвет и уверенность мира в отражении из прохода лучей
// (renderer/reflection_rays.rs, water_rays.wgsl) в половинном разрешении; a < 0 — не вода.
@group(3) @binding(6)
var reflection_rays: texture_2d<f32>;

fn voxel_origin() -> vec3<i32> {
    return vec3<i32>(frame.reflections.yzw);
}

fn voxel_texel(coord: vec2<i32>, layer: i32) -> vec4<f32> {
    return textureLoad(block_textures, coord, layer, 0);
}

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
// Дальность луча отражения по сетке блоков; попадание дальше `WORLD_FADE` (по наибольшей
// оси от камеры) растворяется в небе — у края сетки отражение не обрывается.
const WORLD_REACH: f32 = 48.0;
const WORLD_FADE: vec2<f32> = vec2<f32>(20.0, 24.0);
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

// Отражение того, чего нет в кадре: луч по сетке блоков, точка освещается как в `shade`
// (небо по уровню клетки, солнце с тенью и тенью облаков, свет блоков, кэш GI), без AO и
// рельефа. a — уверенность (0 — промах, край сетки).
fn trace_world(origin: vec3<f32>, direction: vec3<f32>, footprint: f32) -> vec4<f32> {
    let hit = trace(origin + direction * 0.02, direction, WORLD_REACH);
    if hit.found != 1u {
        return vec4<f32>(0.0);
    }
    let away = abs(hit.point - frame.camera_position.xyz);
    let confidence = 1.0 - smoothstep(WORLD_FADE.x, WORLD_FADE.y, max(max(away.x, away.y), away.z));
    if confidence <= 0.0 {
        return vec4<f32>(0.0);
    }
    let sky_level = hit.sky * 15.0;
    let block_level = hit.block * 15.0;
    let light = vec3<f32>(pow(LIGHT_FALLOFF, 15.0 - sky_level), 1.0,
        pow(LIGHT_FALLOFF, 15.0 - block_level) * min(block_level, 1.0));
    let rgb = reflected_color(origin, footprint, hit.point, face_index(hit.normal), light,
        hit.uv * vec2<f32>(1.0, -1.0), hit.layer);
    return vec4<f32>(rgb, confidence);
}

// Освещённая точка попадания луча отражения (сетка или TLAS). `light` — как у вершины
// (`block_vertex`): открытость небу, AO, свет блоков (0..1); `uv` — в текселях грани / 16.
fn reflected_color(origin: vec3<f32>, footprint: f32, point: vec3<f32>, face: u32, light_in: vec3<f32>,
    surface_uv: vec2<f32>, layer: u32) -> vec3<f32> {
    let normal = FACE_NORMAL[face];
    let plant = face >= 6u;
    let openness = light_in.x;
    let ao = light_in.y;
    let ambient = openness * frame.daylight * SKY_AMBIENT * FACE_SHADE[face] * ambient_tint(normal, plant);
    let facing = select(max(dot(normal, frame.light_direction.xyz), 0.0), 0.6, plant);
    var sunlit = smoothstep(0.55, 1.0, openness);
    if frame.light_direction.w > 0.0 && facing > 0.0 && sunlit > 0.0 {
        sunlit *= shadow(point, normal);
    }
    sunlit *= cloud_shadow(point);
    let direct = frame.light_color.rgb * frame.light_direction.w * facing * sunlit;
    var indirect = vec3<f32>(0.0);
    if frame.gi.x > 0.5 && !plant {
        let index = cell_index(vec3<i32>(floor(point + normal * 0.5)));
        if index >= 0 {
            let packed = voxel_light[u32(index) * 6u + face];
            indirect = vec3<f32>(unpack2x16float(packed.x), unpack2x16float(packed.y).x);
        }
    }
    var light = max(max((ambient + direct + indirect) * ao, light_in.z * ao * BLOCK_LIGHT_TINT),
        vec3<f32>(MIN_BRIGHTNESS));
    // Мип по размеру пикселя отражения: вдали текстура не рябит.
    let length_along = distance(origin, point);
    let texel_size = footprint * (1.0 + length_along / max(distance(frame.camera_position.xyz, origin), 1.0));
    let level = clamp(log2(max(texel_size * TEXTURE_SIZE, 1.0)), 0.0, 4.0);
    let uv = (floor(fract(surface_uv) * TEXTURE_SIZE) + 0.5) / TEXTURE_SIZE;
    let texel = textureSampleLevel(block_textures, block_sampler, uv, layer, level);
    let albedo = texel.rgb * biome_tint(layer, point, texel.a);
    var rgb = albedo * light;
    if is_emissive(layer) {
        light = max(light, vec3<f32>(1.0));
        rgb = albedo * light * emission(texel.rgb, 1.0);
    }
    return rgb;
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

// Нормаль воды в точке (волны и круги от дождя), её спокойная версия для отражения и луч
// отражения — общее с проходом лучей (water_rays.wgsl).
struct WaterRay { normal: vec3<f32>, calm: vec3<f32>, reflected: vec3<f32>, footprint: f32 };

fn water_ray(position: vec3<f32>, to_eye: vec3<f32>) -> WaterRay {
    let footprint = water_footprint(position);
    let normal = rain_ripples(position.xz, water_normal(position.xz, footprint), footprint);
    // Для отражения волны вдвое спокойнее: иначе отражённый берег рассыпается рябью.
    let calm = normalize(mix(vec3<f32>(0.0, 1.0, 0.0), normal, 0.5));
    var reflected = reflect(-to_eye, calm);
    // Под скользящим углом волна может развернуть луч под воду — там отражать нечего.
    reflected = normalize(vec3<f32>(reflected.x, max(reflected.y, 0.01), reflected.z));
    return WaterRay(normal, calm, reflected, footprint);
}

// Отражение «Лучи» в пикселе кадра: билинейно по соседним текселям прохода лучей, которые
// тоже вода (a ≥ 0); a — уверенность.
fn rays_reflection_at(pixel: vec2<f32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(reflection_rays));
    let p = pixel * vec2<f32>(size) / screen_size() - 0.5;
    let base = vec2<i32>(floor(p));
    let f = p - floor(p);
    var total = vec4<f32>(0.0);
    var weights = 0.0;
    for (var y = 0; y < 2; y++) { for (var x = 0; x < 2; x++) {
        let value = textureLoad(reflection_rays, clamp(base + vec2<i32>(x, y), vec2<i32>(0), size - 1), 0);
        if value.a < 0.0 { continue; }
        let w = select(1.0 - f.x, f.x, x == 1) * select(1.0 - f.y, f.y, y == 1) + 1e-4;
        total += value * w;
        weights += w;
    }}
    return select(vec4<f32>(0.0), total / weights, weights > 0.0);
}

// Маска воды для прохода лучей отражения: только глубина верхних граней воды, видимых
// сверху и не закрытых кадром (`scene_depth` — полное разрешение, цель — половинное).
@fragment
fn fs_water_mask(input: VertexOutput) {
    if !is_water_top(input) || frame.camera_position.y <= input.world_position.y {
        discard;
    }
    let uv = input.clip_position.xy * 2.0 / screen_size();
    // Обратная глубина: больше — ближе.
    if depth_at(uv) > input.clip_position.z {
        discard;
    }
}

fn water_scene(position: vec3<f32>, pixel: vec2<f32>, shaded: Shaded) -> vec3<f32> {
    let eye = frame.camera_position.xyz;
    let to_eye = normalize(eye - position);
    let uv = pixel / screen_size();
    let ray = water_ray(position, to_eye);
    let footprint = ray.footprint;
    let normal = ray.normal;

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
    let calm = ray.calm;
    let reflected = ray.reflected;
    let sky = sky_radiance(frame.sky, reflected);
    // Режим отражений (`RenderQuality::reflections`): 0 — небо, 1 — кадр, 2 — кадр, а где
    // луч кадра промахнулся (за краем экрана, за камерой, за предметом) — сетка блоков;
    // 3 — там же результат прохода аппаратных лучей по TLAS (`rays_reflection_at`).
    let mode = frame.reflections.x;
    var reflection = sky;
    if mode > 0.5 {
        let traced = trace_reflection(position, reflected);
        var fallback = sky;
        if mode > 1.5 && traced.a < 0.999 {
            var world: vec4<f32>;
            if mode > 2.5 {
                world = rays_reflection_at(pixel);
            } else {
                world = trace_world(position, reflected, footprint);
            }
            fallback = mix(sky, world.rgb, world.a);
        }
        reflection = mix(fallback, traced.rgb, traced.a);
    }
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
