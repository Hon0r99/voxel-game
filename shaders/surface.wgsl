// Общее для block.wgsl и lod.wgsl (дописывается к обоим): выборка текстур блоков, поверхность
// воды, переход от чанков к дальнему рельефу, блеск и намокание по материалу. Использует
// `frame`, `block_textures`, `layer_flags` и `layer_has` шейдера, к которому дописан.

// Оттенок рассеянного света по нормали (по образцу `fast_global_illumination` из Minerust):
// сверху — цвет неба, снизу — отражённый от земли, бока — между ними плюс тёплый отскок от
// освещённой земли со стороны, противоположной солнцу. Яркость оттенков ≈ 1 — меняется цвет,
// а не сила света. Одна функция для чанков и дальнего рельефа: на стыке нет шва по цвету.
fn ambient_tint(normal: vec3<f32>, plant: bool) -> vec3<f32> {
    if plant {
        return mix(frame.ambient_ground.rgb, frame.ambient_sky.rgb, 0.6);
    }
    var tint = mix(frame.ambient_ground.rgb, frame.ambient_sky.rgb, normal.y * 0.5 + 0.5);
    let side = 1.0 - abs(normal.y);
    let bounce = max(dot(normal, frame.ambient_bounce.xyz), 0.0) * side * frame.ambient_ground.a;
    return tint * mix(vec3<f32>(1.0), vec3<f32>(1.18, 1.0, 0.8), bounce);
}

// Просвечивающая листва (`texture::LAYER_TRANSLUCENT`).
const LAYER_TRANSLUCENT: u32 = 16777216u;

// Свет сквозь лист или травинку: солнце с обратной стороны окрашивает их тёплой зеленью,
// сильнее всего — когда смотришь против него. Добавка к свету (множитель альбедо); тень
// заменяет открытость — своя крона и так «в тени» для карты теней.
fn foliage_glow(position: vec3<f32>, normal: vec3<f32>, plant: bool, open_light: f32) -> vec3<f32> {
    let toward_light = frame.light_direction.xyz;
    let view = normalize(position - frame.camera_position.xyz);
    let against = max(dot(view, toward_light), 0.0);
    let through = 0.18 + 0.95 * against * against * against;
    // У листвы светится сторона, отвёрнутая от солнца; освещённая и так яркая.
    let back = select(1.0 - smoothstep(-0.1, 0.5, dot(normal, toward_light)), 0.8, plant);
    return frame.light_color.rgb * frame.light_direction.w * vec3<f32>(1.0, 1.05, 0.45)
        * (through * back * open_light);
}

// Сторона текстуры блока в пикселях (BLOCK_TEXTURE_SIZE в renderer/texture.rs).
const TEXTURE_SIZE: f32 = 16.0;

// Выборка «чётких пикселей» при линейном анизотропном сэмплере: вблизи текстура остаётся
// пиксельной (сглажен только шов между текселями шириной в пиксель экрана), вдали работают
// мипмапы и анизотропия — без ряби и муара. Мип выбирается по исходным производным.
fn sample_crisp(uv: vec2<f32>, layer: u32) -> vec4<f32> {
    return sample_crisp_grad(uv, layer, dpdx(uv), dpdy(uv));
}

// То же с заданными производными UV — когда выборка идёт после ветвления (производные
// берутся до него).
fn sample_crisp_grad(uv: vec2<f32>, layer: u32, ddx: vec2<f32>, ddy: vec2<f32>) -> vec4<f32> {
    return textureSampleGrad(block_textures, block_sampler, crisp_uv(uv, ddx, ddy), layer, ddx, ddy);
}

// UV «чётких пикселей»: внутри текселя — его центр, на шве — переход шириной в пиксель экрана.
// Общая для цвета и карт материалов (block.wgsl `sample_material`).
fn crisp_uv(uv: vec2<f32>, ddx: vec2<f32>, ddy: vec2<f32>) -> vec2<f32> {
    let texel = uv * TEXTURE_SIZE;
    let seam = floor(texel + 0.5);
    let width = max((abs(ddx) + abs(ddy)) * TEXTURE_SIZE, vec2<f32>(1e-5));
    return (seam + clamp((texel - seam) / width, vec2<f32>(-0.5), vec2<f32>(0.5))) / TEXTURE_SIZE;
}

// Переход от чанков к дальнему рельефу (`frame.lod`: центр загруженного мира, край чанков
// и ширина полосы перед ним). true — пиксель в этой точке рисует дальний рельеф, а не чанк.
// В полосе доля дальнего рельефа растёт от 0 до 1; порог — шум по пикселю экрана, общий для
// чанков и плиток: на одной поверхности пиксель рисует ровно один из них — без дыр и без
// двойного слоя, а дальше по лучу (с большей долей) дальний рельеф всегда закрывает пропуск.
fn far_terrain_here(pixel: vec2<f32>, world_xz: vec2<f32>) -> bool {
    let away = distance(world_xz, frame.lod.xy);
    let band = frame.lod.w;
    if band <= 0.0 {
        return away >= frame.lod.z;
    }
    let share = clamp((away - (frame.lod.z - band)) / band, 0.0, 1.0);
    // Шум с чередованием градиента (interleaved gradient noise): ровный, без заметного узора.
    let noise = fract(52.9829189 * fract(dot(floor(pixel), vec2<f32>(0.06711056, 0.00583715))));
    return noise < share;
}

// Сколько блоков воды покрывает пиксель вдоль взгляда: растёт с расстоянием и как
// 1 / синус угла к воде — у глаза на уровне воды пиксель вдали накрывает много волн.
fn water_footprint(position: vec3<f32>) -> f32 {
    let offset = frame.camera_position.xyz - position;
    let distance = max(length(offset), 1e-3);
    // Строка y вид-проекции — масштаб проекции по y, умноженный на единичную строку вида.
    let projection_y = length(vec3<f32>(frame.view_proj[0][1], frame.view_proj[1][1], frame.view_proj[2][1]));
    let pixel = 2.0 / (projection_y * frame.screen.y);
    return distance * pixel / max(abs(offset.y) / distance, 0.02);
}

// Нормаль поверхности воды: сумма трёх бегущих волн (только наклон, геометрия плоская).
// Волна, период которой короче пары пикселей (`footprint` — `water_footprint`), гаснет:
// иначе вдали и под скользящим углом нормаль скачет от пикселя к пикселю и вода рябит.
fn water_normal(position: vec2<f32>, footprint: f32) -> vec3<f32> {
    let t = frame.time;
    var slope = vec2<f32>(0.0);
    // Направление, частота, амплитуда, скорость.
    let waves = array<vec4<f32>, 3>(
        vec4<f32>(0.96, 0.29, 0.9, 0.05),
        vec4<f32>(-0.37, 0.93, 1.4, 0.035),
        vec4<f32>(0.66, -0.75, 2.3, 0.02),
    );
    let speeds = array<f32, 3>(1.1, 1.6, 2.2);
    for (var i = 0; i < 3; i += 1) {
        let wave = waves[i];
        let phase = dot(wave.xy, position) * wave.z + t * speeds[i];
        let resolved = 1.0 - smoothstep(0.4, 1.6, footprint * wave.z);
        slope += wave.xy * (wave.w * wave.z * cos(phase) * resolved);
    }
    return normalize(vec3<f32>(-slope.x, 1.0, -slope.y));
}

// Поверхность воды: своё тело цвета `body`, отражение неба по Френелю (у горизонта
// вода почти зеркальная и плотнее) и блик светила там, где оно не в тени.
fn water_surface(position: vec3<f32>, body: vec3<f32>, body_alpha: f32, sunlit: f32) -> vec4<f32> {
    let to_eye = normalize(frame.camera_position.xyz - position);
    let normal = water_normal(position.xz, water_footprint(position));
    let cosine = clamp(abs(dot(to_eye, normal)), 0.0, 1.0);
    let fresnel = 0.03 + 0.97 * pow(1.0 - cosine, 5.0);
    let reflected = reflect(-to_eye, normal);
    let sky = sky_radiance(frame.sky, reflected);
    let toward_light = frame.light_direction.xyz;
    let highlight = pow(max(dot(reflected, toward_light), 0.0), 180.0) * 6.0;
    let specular = frame.light_color.rgb * frame.light_direction.w * highlight * sunlit;
    let tinted = body * vec3<f32>(0.75, 0.92, 1.0);
    let rgb = mix(tinted, sky, fresnel) + specular;
    return vec4<f32>(rgb, mix(body_alpha, 1.0, fresnel));
}


// --- Материалы: блеск и намокание (renderer/material_maps.rs, флаги — renderer/texture.rs) ---

// В слое есть металл: пиксели глаже `METAL_MIN_SMOOTHNESS` (`texture::LAYER_METAL`).
const LAYER_METAL: u32 = 128u;
const METAL_MIN_SMOOTHNESS: f32 = 0.45;
// Биты 8–15 слова слоя — пористость × 255 (`texture::LAYER_POROSITY_SHIFT`).
const LAYER_POROSITY_SHIFT: u32 = 8u;
// Биты 16–23 слова слоя — гладкость слоя без рельефа × 255 (`texture::LAYER_SMOOTHNESS_SHIFT`).
const LAYER_SMOOTHNESS_SHIFT: u32 = 16u;

// Гладкость слоя без рельефа (биты `LAYER_SMOOTHNESS_SHIFT` слова слоя).
fn layer_smoothness(layer: u32) -> f32 {
    let flags = layer_flags[layer / 4u][layer % 4u];
    return f32((flags >> LAYER_SMOOTHNESS_SHIFT) & 255u) / 255.0;
}

// Пиксель с картой материала: нормаль с рельефом (мировая), гладкость и высота.
struct Relief {
    normal: vec3<f32>,
    smoothness: f32,
    height: f32,
};

// Сглаженный шум значений — пятна луж.
fn value_noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let h = vec2<f32>(127.1, 311.7);
    let a = fract(sin(dot(cell, h)) * 43758.5453);
    let b = fract(sin(dot(cell + vec2<f32>(1.0, 0.0), h)) * 43758.5453);
    let c = fract(sin(dot(cell + vec2<f32>(0.0, 1.0), h)) * 43758.5453);
    let d = fract(sin(dot(cell + vec2<f32>(1.0, 1.0), h)) * 43758.5453);
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// Намокшая поверхность по материалу (с картами материалов вместо `wet_surface`).
struct Soaked {
    relief: Relief,
    // Множитель цвета: мокрое темнее.
    darken: f32,
};

// Гладкость намокшей плотной поверхности (пористость 0); пористая не глянцевеет.
const WET_SMOOTHNESS: f32 = 0.75;
// Гладкость лужи.
const PUDDLE_SMOOTHNESS: f32 = 0.9;
// Лужи видны ближе `PUDDLE_FADE_START` блоков и пропадают к `PUDDLE_FADE_END`.
const PUDDLE_FADE_START: f32 = 32.0;
const PUDDLE_FADE_END: f32 = 96.0;

// Дождь на открытой небу грани: пористое (земля, дерево) темнеет сильнее и остаётся
// матовым, плотное (камень, кладка) темнеет слабо и глянцевеет. Сверху — лужи: уровень
// воды — пятна шума, и низкие пиксели рельефа (швы, щели) заливаются раньше выступов.
// Блеск мокрого и луж считает `gloss`.
fn soak(layer: u32, face: u32, position: vec3<f32>, relief: Relief, openness: f32) -> Soaked {
    let wet = frame.weather.x * smoothstep(0.7, 0.95, openness);
    if wet <= 0.0 {
        return Soaked(relief, 1.0);
    }
    let flags = layer_flags[layer / 4u][layer % 4u];
    let porosity = f32((flags >> LAYER_POROSITY_SHIFT) & 255u) / 255.0;
    var darken = 1.0 - wet * (0.1 + 0.35 * porosity);
    var smoothness = mix(relief.smoothness,
        max(relief.smoothness, WET_SMOOTHNESS * (1.0 - porosity)), wet);
    var normal = relief.normal;
    if face == 2u {
        // Шум — по центру текселя: край лужи идёт ступеньками пикселей, как всё в мире.
        let texel = (floor(position.xz * TEXTURE_SIZE) + 0.5) / TEXTURE_SIZE;
        let spots = smoothstep(0.35, 0.8, value_noise(texel * 0.35));
        // Почва впитывает: луж на ней меньше.
        let level = wet * (0.15 + 0.7 * spots) * (1.0 - 0.25 * porosity);
        // Вдали лужи растворяются: тонкие верхние грани ступенек под скользящим взглядом
        // рябили бы полосами отражённого неба. Темнение и глянец остаются.
        let distance = length(position.xz - frame.camera_position.xz);
        let near = 1.0 - smoothstep(PUDDLE_FADE_START, PUDDLE_FADE_END, distance);
        let puddle = smoothstep(-0.03, 0.03, level - relief.height) * near;
        smoothness = mix(smoothness, PUDDLE_SMOOTHNESS, puddle);
        normal = normalize(mix(normal, vec3<f32>(0.0, 1.0, 0.0), puddle));
        darken *= 1.0 - 0.15 * puddle;
    }
    return Soaked(Relief(normal, smoothness, relief.height), darken);
}

// Ярче этого (× свет светила) блик не бывает: одиночный пиксель не вспыхивает искрой.
const MAX_SPECULAR: f32 = 3.0;
// Наибольшая доля отражённого неба.
const MAX_SKY_REFLECTION: f32 = 0.5;
// Глаже этого — блестит; почва (0.05) и ткань (0.02) пропускаются.
const MIN_GLOSS: f32 = 0.1;
const PI: f32 = 3.14159265;

// Блеск поверхности по гладкости карты материала: отражение неба (Френель — Шлик с
// поправкой на шероховатость) и блик светила (GGX). Металл отражает цветом пикселя,
// остальное — белым с F0 = 0.04. `sunlit` — доля прямого света (тень, открытость) на
// освещённой стороне грани.
fn gloss(rgb: vec3<f32>, albedo: vec3<f32>, layer: u32, position: vec3<f32>, relief: Relief,
    sunlit: f32, openness: f32) -> vec3<f32> {
    let smoothness = relief.smoothness;
    // Матовое (почва, трава, ткань) не блестит заметно — и не стоит ничего.
    if smoothness < MIN_GLOSS {
        return rgb;
    }
    let n = relief.normal;
    let v = normalize(frame.camera_position.xyz - position);
    let nv = max(dot(n, v), 1e-3);
    let metal = layer_has(layer, LAYER_METAL) && smoothness > METAL_MIN_SMOOTHNESS;
    let f0 = select(vec3<f32>(0.04), albedo, metal);

    // Небо — у неметаллов (лёд, стекло, полированный камень): доля — по квадрату гладкости,
    // только под открытым небом. Металл, отражая голубое небо, терял бы свой цвет — у него
    // только окрашенный блик светила.
    var result = rgb;
    if !metal {
        let fresnel_sky = 0.04 + (max(smoothness, 0.04) - 0.04) * pow(1.0 - nv, 5.0);
        let sky = fresnel_sky * smoothness * smoothness * smoothstep(0.55, 1.0, openness);
        // Не больше половины: лужа под скользящим взглядом не превращается в серую плиту.
        // Меньше сотой доли не видно — небо не считается.
        if sky > 0.01 {
            result = mix(rgb, sky_radiance(frame.sky, reflect(-v, n)), min(sky, MAX_SKY_REFLECTION));
        }
    }

    let l = frame.light_direction.xyz;
    let nl = dot(n, l);
    if nl > 0.0 && sunlit > 0.0 && frame.light_direction.w > 0.0 {
        let rough = 1.0 - smoothness;
        let a = max(rough * rough, 0.03);
        let a2 = a * a;
        let h = normalize(v + l);
        let nh = max(dot(n, h), 0.0);
        let vh = max(dot(v, h), 0.0);
        let q = nh * nh * (a2 - 1.0) + 1.0;
        let distribution = a2 / (PI * q * q);
        let k = a * 0.5;
        let visibility = 0.25 / ((nl * (1.0 - k) + k) * (nv * (1.0 - k) + k));
        let fresnel = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vh, 5.0);
        let peak = min(distribution * visibility * nl, MAX_SPECULAR);
        result += frame.light_color.rgb * frame.light_direction.w * sunlit * peak * fresnel;
    }
    return result;
}
