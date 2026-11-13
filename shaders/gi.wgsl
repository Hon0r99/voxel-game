// Кэш света по клеткам: у воздушной клетки у поверхности — свет с шести сторон.
// `update` обновляет часть клеток лучами по локальному миру и копит результат во времени
// (отскок читает кэш в точке попадания — свет отражается многократно); `apply` читает
// кэш для каждого пикселя по глубине. Луч по сетке — `voxel_trace.wgsl` (дописан к этому файлу).
struct Params {
    inverse: mat4x4<f32>, camera: vec4<f32>, origin: vec4<i32>,
    sun: vec4<f32>, sun_color: vec4<f32>, params: vec4<f32>,
    frame: vec4<u32>, boost: array<vec4<u32>, 16>,
};
@group(0) @binding(0) var<uniform> gi: Params;
@group(0) @binding(1) var<storage, read> voxel_cells: array<u32>;
@group(0) @binding(2) var<storage, read> voxel_materials: array<Material>;
@group(0) @binding(3) var depth: texture_depth_2d;
@group(0) @binding(4) var textures: texture_2d_array<f32>;
@group(0) @binding(5) var output: texture_storage_2d<rgba16float, write>;
// Шесть сторон клетки (порядок `face_index`): rg, b и число накоплений — по два f16.
@group(0) @binding(6) var<storage, read_write> cache: array<vec2<u32>>;

// Предел накоплений: дальше история смешивается с долей 1/32.
const HISTORY: f32 = 128.0;
// Камера дальше этого (по наибольшей оси) от точки — кэш гаснет до края объёма.
const FADE_START: f32 = 18.0;
const FADE_END: f32 = 24.0;
const AXES = array<vec3<f32>, 6>(
    vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(-1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0),
    vec3<f32>(0.0, -1.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(0.0, 0.0, -1.0));
fn voxel_origin() -> vec3<i32> { return gi.origin.xyz; }
fn voxel_texel(coord: vec2<i32>, layer: i32) -> vec4<f32> { return textureLoad(textures, coord, layer, 0); }
fn world(pixel: vec2<i32>) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(depth));
    let p = clamp(pixel, vec2<i32>(0), size - 1);
    let uv = (vec2<f32>(p) + 0.5) / vec2<f32>(size);
    let h = gi.inverse * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, textureLoad(depth, p, 0), 1.0);
    return h.xyz / h.w;
}
fn cached(index: i32, axis: u32) -> vec4<f32> {
    let packed = cache[u32(index) * 6u + axis];
    return vec4<f32>(unpack2x16float(packed.x), unpack2x16float(packed.y));
}
// Веса кубического B-сплайна для четырёх клеток вокруг дробной позиции.
fn spline(f: f32) -> vec4<f32> {
    let g = 1.0 - f;
    return vec4<f32>(g * g * g, 3.0 * f * f * f - 6.0 * f * f + 4.0, -3.0 * f * f * f + 3.0 * f * f + 3.0 * f + 1.0, f * f * f) / 6.0;
}
fn hash(value: u32) -> u32 {
    var x = value * 747796405u + 2891336453u;
    x = ((x >> ((x >> 28u) + 4u)) ^ x) * 277803737u;
    return (x >> 22u) ^ x;
}
fn unit(value: u32) -> f32 { return f32(hash(value) >> 8u) / 16777216.0; }

// Свет, приходящий по лучу: цвет поверхности × (небо + солнце + её кэш) + свечение.
fn radiance(start: vec3<f32>, direction: vec3<f32>) -> vec3<f32> {
    let hit = trace(start, direction, gi.params.y);
    if hit.found != 1u { return vec3<f32>(0.0); }
    let sky = hit.sky * hit.sky;
    var incoming = vec3<f32>(0.25, 0.35, 0.5) * sky * gi.sun_color.w;
    let facing = max(dot(hit.normal, gi.sun.xyz), 0.0);
    if facing > 0.0 && sky > 0.5 && gi.sun.w > 0.0 {
        let shadow = trace(hit.point + hit.normal * 0.04, gi.sun.xyz, gi.params.y);
        if shadow.found == 0u { incoming += gi.sun_color.rgb * gi.sun.w * facing; }
    }
    // Свет, который уже отражён в точку попадания: следующий отскок без новых лучей.
    let bounce = cell_index(vec3<i32>(floor(hit.point + hit.normal * 0.5)));
    if bounce >= 0 { incoming += cached(bounce, face_index(hit.normal)).rgb; }
    incoming += vec3<f32>(4.0) * hit.emission;
    return hit.color * incoming;
}

// Одна группа — кирпич 4³ (в пределах секции): решение «обновлять ли» общее для группы,
// лучи соседних клеток идут рядом.
@compute @workgroup_size(64)
fn update(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let brick = vec3<i32>(i32(group.x % 16u), i32(group.x / 256u), i32(group.x / 16u % 16u));
    let cell = gi.origin.xyz + brick * 4 + vec3<i32>(i32(lane % 4u), i32(lane / 16u), i32(lane / 4u % 4u));
    let section = slot(cell);
    // Секция недавно изменилась (или соседняя с ней): обновлять каждый кадр и быстро забывать.
    let boosted = gi.boost[section / 4u][section % 4u] != 0u;
    if !boosted && (group.x + gi.frame.x) % gi.frame.y != 0u { return; }
    let packed = voxel(cell);
    if packed == UNKNOWN || (packed & FULL_CUBE) != 0u { return; }
    var surface = (packed & GEOMETRY) != 0u;
    for (var axis = 0u; axis < 6u; axis++) {
        let side = voxel(cell + vec3<i32>(AXES[axis]));
        surface = surface || (side != UNKNOWN && (side & GEOMETRY) != 0u);
    }
    if !surface { return; }
    let index = cell_index(cell);
    // Равномерные направления по сфере, повёрнутые случайно для клетки и кадра.
    let seed = u32(index) * 3u + gi.frame.x * 2654435761u;
    let u1 = unit(seed);
    let u2 = unit(seed + 1u) * 6.2831853;
    let u3 = unit(seed + 2u) * 6.2831853;
    let q = vec4<f32>(sqrt(1.0 - u1) * sin(u2), sqrt(1.0 - u1) * cos(u2), sqrt(u1) * sin(u3), sqrt(u1) * cos(u3));
    let rays = gi.frame.z;
    var sums: array<vec3<f32>, 6>;
    let start = vec3<f32>(cell) + 0.5;
    for (var ray = 0u; ray < rays; ray++) {
        let z = 1.0 - (2.0 * f32(ray) + 1.0) / f32(rays);
        let r = sqrt(max(1.0 - z * z, 0.0));
        let phi = f32(ray) * 2.39996323;
        let v = vec3<f32>(r * cos(phi), r * sin(phi), z);
        let direction = v + 2.0 * cross(q.xyz, cross(q.xyz, v) + q.w * v);
        let light = radiance(start, direction);
        for (var axis = 0u; axis < 6u; axis++) {
            sums[axis] += light * max(dot(direction, AXES[axis]), 0.0);
        }
    }
    for (var axis = 0u; axis < 6u; axis++) {
        // Освещённость / π по равномерной выборке сферы: 4/N · Σ L·cos.
        let sample = sums[axis] * (4.0 / f32(rays));
        let old = cached(index, axis);
        var count = min(old.a, HISTORY);
        var alpha = 1.0 / (count + 1.0);
        if boosted { alpha = max(alpha, 0.5); count = 1.0; }
        let value = mix(old.rgb, sample, alpha);
        cache[u32(index) * 6u + axis] = vec2<u32>(pack2x16float(value.rg), pack2x16float(vec2<f32>(value.b, count + 1.0)));
    }
}

// Свет для пикселя: кэш соседних воздушных клеток над поверхностью.
@compute @workgroup_size(8, 8)
fn apply(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(output);
    if any(id.xy >= size) { return; }
    let pixel = vec2<i32>((vec2<f32>(id.xy) + 0.5) / vec2<f32>(size) * vec2<f32>(textureDimensions(depth)));
    var result = vec4<f32>(0.0);
    if textureLoad(depth, pixel, 0) > 0.0 {
        let p = world(pixel);
        let local = p - vec3<f32>(gi.origin.xyz);
        let boundary = min(min(local.x, local.y), min(local.z, min(64.0-local.x, min(64.0-local.y, 64.0-local.z))));
        let away = abs(p - gi.camera.xyz);
        let reach = max(max(away.x, away.y), away.z);
        if boundary > 1.0 && reach < FADE_END {
            let xp = world(pixel + vec2<i32>(1, 0)) - p;
            let xm = p - world(pixel - vec2<i32>(1, 0));
            let yp = world(pixel + vec2<i32>(0, 1)) - p;
            let ym = p - world(pixel - vec2<i32>(0, 1));
            let dx = select(xm, xp, dot(xp,xp) < dot(xm,xm));
            let dy = select(ym, yp, dot(yp,yp) < dot(ym,ym));
            let crossed = cross(dx, dy);
            // Порог относительно шагов: абсолютный отбрасывал бы пиксели вблизи камеры.
            if dot(crossed, crossed) <= 1e-8 * dot(dx, dx) * dot(dy, dy) { textureStore(output, vec2<i32>(id.xy), vec4<f32>(0.0)); return; }
            var n = normalize(crossed);
            n = select(-n, n, dot(n, gi.camera.xyz - p) > 0.0);
            // Свет по нормали — смесь трёх сторон клетки с весами n² («ambient cube»).
            let weights = n * n;
            let axes = vec3<u32>(select(1u, 0u, n.x > 0.0), select(3u, 2u, n.y > 0.0), select(5u, 4u, n.z > 0.0));
            // Точка поднята на полклетки: по оси нормали — ближайшая клетка перед гранью,
            // вдоль грани — кубический B-сплайн по 4×4 клеткам: шум отдельных клеток размыт.
            let s = p + n * 0.5 - 0.5;
            let a = abs(n);
            let axis = select(select(2u, 1u, a.y >= a.z), 0u, a.x >= a.y && a.x >= a.z);
            let u_axis = (axis + 1u) % 3u;
            let v_axis = (axis + 2u) % 3u;
            var base = vec3<i32>(floor(s)) - vec3<i32>(1);
            base[axis] = i32(floor(s[axis] + 0.5));
            let wu = spline(fract(s[u_axis]));
            let wv = spline(fract(s[v_axis]));
            var light = vec3<f32>(0.0);
            var total = 0.0;
            for (var tap = 0u; tap < 16u; tap++) {
                var cell = base;
                cell[u_axis] += i32(tap % 4u);
                cell[v_axis] += i32(tap / 4u);
                let packed = voxel(cell);
                // Сплошные и неизвестные клетки не дают свет соседям через стену.
                if packed == UNKNOWN || (packed & FULL_CUBE) != 0u { continue; }
                let w = wu[tap % 4u] * wv[tap / 4u];
                let index = cell_index(cell);
                let x = cached(index, axes.x);
                let y = cached(index, axes.y);
                let z = cached(index, axes.z);
                if x.a + y.a + z.a <= 0.0 { continue; }
                light += (x.rgb * weights.x + y.rgb * weights.y + z.rgb * weights.z) * w;
                total += w;
            }
            let fade = smoothstep(1.0, 3.0, boundary) * (1.0 - smoothstep(FADE_START, FADE_END, reach));
            result = vec4<f32>(light / max(total, 0.0001) * fade, distance(p, gi.camera.xyz));
        }
    }
    textureStore(output, vec2<i32>(id.xy), result);
}
