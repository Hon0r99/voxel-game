// Общее для block.wgsl и lod.wgsl (дописывается к обоим): выборка текстур блоков, поверхность
// воды и переход от чанков к дальнему рельефу. Использует `frame` и `block_textures`
// шейдера, к которому дописан.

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
    // Небо в отражении светлее у горизонта; ночью тёмное — цвет неба уже это учитывает.
    let sky = frame.fog_color.rgb * 1.15;
    let reflected = reflect(-to_eye, normal);
    let toward_light = frame.light_direction.xyz;
    let highlight = pow(max(dot(reflected, toward_light), 0.0), 180.0) * 6.0;
    let specular = frame.light_color.rgb * frame.light_direction.w * highlight * sunlit;
    let tinted = body * vec3<f32>(0.75, 0.92, 1.0);
    let rgb = mix(tinted, sky, fresnel) + specular;
    return vec4<f32>(rgb, mix(body_alpha, 1.0, fresnel));
}

