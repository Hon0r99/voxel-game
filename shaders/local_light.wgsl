// Тени от факелов и фонарей (renderer/local_light.rs): для пикселя — лучи к ближайшим
// светящимся блокам и к свету в руке, плюс коробки моделей мобов. Блоки на пути луча
// проверяет `blocks_visibility` из дописанного файла: `local_light_grid.wgsl` — по сетке
// блоков (`voxel_trace.wgsl`), `local_light_rt.wgsl` — аппаратными лучами. Результат читает основной проход (`block.wgsl`,
// `local_light_at`): r — свет видимых источников, g — тот же свет без теней, b — видимость
// света в руке, a — расстояние до камеры (0 — данных нет).
struct Params {
    inverse: mat4x4<f32>,
    camera: vec4<f32>,
    // xyz — угол объёма сетки в блоках.
    origin: vec4<i32>,
    // xyz — точка света в руке, w — его уровень (0 — нет).
    hand: vec4<f32>,
    // x — ослабление света в руке за блок.
    held: vec4<f32>,
    // x — источников, y — коробок моделей.
    counts: vec4<u32>,
};
// Коробка модели: строки обратной матрицы (мир → единичный куб [-0.5, 0.5]³).
struct Occluder { rows: array<vec4<f32>, 3> };

@group(0) @binding(0) var<uniform> lights: Params;
@group(0) @binding(1) var<storage, read> voxel_cells: array<u32>;
@group(0) @binding(2) var<storage, read> voxel_materials: array<Material>;
@group(0) @binding(3) var depth: texture_depth_2d;
@group(0) @binding(4) var textures: texture_2d_array<f32>;
@group(0) @binding(5) var output: texture_storage_2d<rgba16float, write>;
// xyz — центр светящегося блока, w — уровень свечения.
@group(0) @binding(6) var<storage, read> sources: array<vec4<f32>>;
@group(0) @binding(7) var<storage, read> occluders: array<Occluder>;

// Как `LIGHT_FALLOFF` в block.wgsl: яркость уровня — 0.8^(15 − уровень).
const FALLOFF: f32 = 0.8;

fn voxel_origin() -> vec3<i32> { return lights.origin.xyz; }
fn voxel_texel(coord: vec2<i32>, layer: i32) -> vec4<f32> { return textureLoad(textures, coord, layer, 0); }

fn world_point(pixel: vec2<i32>) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(depth));
    let p = clamp(pixel, vec2<i32>(0), size - 1);
    let uv = (vec2<f32>(p) + 0.5) / vec2<f32>(size);
    let h = lights.inverse * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, textureLoad(depth, p, 0), 1.0);
    return h.xyz / h.w;
}

// Отрезок от `start` до `end` пересекает коробку модели.
fn blocked_by_model(start: vec3<f32>, end: vec3<f32>) -> bool {
    for (var i = 0u; i < lights.counts.y; i++) {
        let rows = occluders[i].rows;
        let a = vec3<f32>(dot(rows[0], vec4<f32>(start, 1.0)), dot(rows[1], vec4<f32>(start, 1.0)), dot(rows[2], vec4<f32>(start, 1.0)));
        let b = vec3<f32>(dot(rows[0], vec4<f32>(end, 1.0)), dot(rows[1], vec4<f32>(end, 1.0)), dot(rows[2], vec4<f32>(end, 1.0)));
        let d = b - a;
        let inv = 1.0 / select(vec3<f32>(1e-6), d, abs(d) > vec3<f32>(1e-6));
        let low = (vec3<f32>(-0.5) - a) * inv;
        let high = (vec3<f32>(0.5) - a) * inv;
        let entry = max(max(min(low.x, high.x), min(low.y, high.y)), min(low.z, high.z));
        let exit = min(min(max(low.x, high.x), max(low.y, high.y)), max(low.z, high.z));
        if entry <= exit && exit > 0.0 && entry < 1.0 { return true; }
    }
    return false;
}

// Видна ли точка `goal` из `start`: блоки между ними (кроме блока `own` — самого
// источника) и модели. Неизвестная клетка — −1: данных нет.
fn visibility(start: vec3<f32>, goal: vec3<f32>, own: vec3<i32>) -> f32 {
    let blocks = blocks_visibility(start, goal, own);
    if blocks <= 0.0 { return blocks; }
    return select(1.0, 0.0, blocked_by_model(start, goal));
}

@compute @workgroup_size(8, 8)
fn local_light(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(output);
    if any(id.xy >= size) { return; }
    let pixel = vec2<i32>((vec2<f32>(id.xy) + 0.5) / vec2<f32>(size) * vec2<f32>(textureDimensions(depth)));
    if textureLoad(depth, pixel, 0) <= 0.0 { textureStore(output, vec2<i32>(id.xy), vec4<f32>(0.0)); return; }
    let p = world_point(pixel);
    let local = p - vec3<f32>(lights.origin.xyz);
    if any(local < vec3<f32>(0.5)) || any(local > vec3<f32>(63.5)) { textureStore(output, vec2<i32>(id.xy), vec4<f32>(0.0)); return; }
    // Нормаль по соседним точкам глубины (ближайшая сторона — без шва на краях).
    let xp = world_point(pixel + vec2<i32>(1, 0)) - p;
    let xm = p - world_point(pixel - vec2<i32>(1, 0));
    let yp = world_point(pixel + vec2<i32>(0, 1)) - p;
    let ym = p - world_point(pixel - vec2<i32>(0, 1));
    let dx = select(xm, xp, dot(xp, xp) < dot(xm, xm));
    let dy = select(ym, yp, dot(yp, yp) < dot(ym, ym));
    let crossed = cross(dx, dy);
    // Вырожденная нормаль — относительно шагов: |dx × dy|² растёт как четвёртая степень
    // размера пикселя, и порог в блоках отбрасывал бы всё вблизи камеры.
    if dot(crossed, crossed) <= 1e-8 * dot(dx, dx) * dot(dy, dy) { textureStore(output, vec2<i32>(id.xy), vec4<f32>(0.0)); return; }
    var n = normalize(crossed);
    n = select(-n, n, dot(n, lights.camera.xyz - p) > 0.0);
    let start = p + n * 0.02;
    let distance_to_camera = max(distance(p, lights.camera.xyz), 1e-3);
    // Клетка перед гранью без света блоков, и руки рядом нет: лучи не нужны.
    let front = voxel(vec3<i32>(floor(p + n * 0.5)));
    let held_near = lights.hand.w > 0.0 && distance(p, lights.hand.xyz) * lights.held.x < lights.hand.w;
    if !held_near && front != UNKNOWN && ((front >> 24u) & 15u) == 0u {
        textureStore(output, vec2<i32>(id.xy), vec4<f32>(0.0, 0.0, 1.0, distance_to_camera));
        return;
    }

    var shadowed = 0.0;
    var open = 0.0;
    for (var i = 0u; i < lights.counts.x; i++) {
        let source = sources[i];
        let toward = source.xyz - p;
        let range = length(toward);
        let level = source.w - range;
        if level <= 0.0 { continue; }
        let brightness = pow(FALLOFF, 15.0 - level) * min(level, 1.0);
        // Грань, отвёрнутая от источника, его не видит. Порог — только у нуля: заливка угол
        // не учитывает, и скользящий свет вдоль стены тоннеля — не тень. Центр источника
        // не лежит в плоскости граней (сдвиг 0.5), обращённая грань даёт ≥ 0.5 / дальность.
        let facing = smoothstep(-0.02, 0.02, dot(n, toward / max(range, 1e-4)));
        var visible = 0.0;
        if facing > 0.0 {
            visible = visibility(start, source.xyz, vec3<i32>(floor(source.xyz)));
            // Луч ушёл в неизвестную клетку: источник не учитывается вовсе.
            if visible < 0.0 { continue; }
        }
        open += brightness;
        shadowed += brightness * facing * visible;
    }
    var held = 1.0;
    if held_near {
        // Рука у стены может оказаться в блоке — тогда свет идёт из глаз.
        let hand_cell = voxel(vec3<i32>(floor(lights.hand.xyz)));
        let hand = select(lights.hand.xyz, lights.camera.xyz, hand_cell != UNKNOWN && (hand_cell & GEOMETRY) != 0u);
        held = max(visibility(start, hand, vec3<i32>(-100000)), 0.0);
    }
    textureStore(output, vec2<i32>(id.xy), vec4<f32>(shadowed, open, held, distance_to_camera));
}
