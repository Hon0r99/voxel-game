// Кэш света по клеткам: у воздушной клетки у поверхности — свет с шести сторон.
// `update` обновляет часть клеток лучами по локальному миру и копит результат во времени
// (отскок читает кэш в точке попадания — свет отражается многократно); `apply` читает
// кэш для каждого пикселя по глубине.
struct Params {
    inverse: mat4x4<f32>, camera: vec4<f32>, origin: vec4<i32>,
    sun: vec4<f32>, sun_color: vec4<f32>, params: vec4<f32>,
    frame: vec4<u32>, boost: array<vec4<u32>, 16>,
};
struct Material { layers: array<u32, 8>, boxes: array<vec4<f32>, 18> };
@group(0) @binding(0) var<uniform> gi: Params;
@group(0) @binding(1) var<storage, read> cells: array<u32>;
@group(0) @binding(2) var<storage, read> materials: array<Material>;
@group(0) @binding(3) var depth: texture_depth_2d;
@group(0) @binding(4) var textures: texture_2d_array<f32>;
@group(0) @binding(5) var output: texture_storage_2d<rgba16float, write>;
// Шесть сторон клетки (порядок `face_index`): rg, b и число накоплений — по два f16.
@group(0) @binding(6) var<storage, read_write> cache: array<vec2<u32>>;

// Слово клетки: биты 0–15 — блок, 16–19 — небесный свет, флаги ниже; все биты — неизвестно.
const UNKNOWN: u32 = 0xffffffffu;
const GEOMETRY: u32 = 0x100000u;
const FULL_CUBE: u32 = 0x200000u;
const EMPTY_BRICK: u32 = 0x400000u;
// Предел накоплений: дальше история смешивается с долей 1/32.
const HISTORY: f32 = 128.0;
// Камера дальше этого (по наибольшей оси) от точки — кэш гаснет до края объёма.
const FADE_START: f32 = 18.0;
const FADE_END: f32 = 24.0;
const AXES = array<vec3<f32>, 6>(
    vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(-1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0),
    vec3<f32>(0.0, -1.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(0.0, 0.0, -1.0));
struct Hit { color: vec3<f32>, emission: f32, point: vec3<f32>, sky: f32, normal: vec3<f32>, found: u32 };
fn empty_hit() -> Hit { return Hit(vec3<f32>(0.0), 0.0, vec3<f32>(0.0), 0.0, vec3<f32>(0.0), 0u); }
// Секции лежат по кругу: место секции — её координата по модулю 4, так что при смене
// объёма уцелевшие секции и их кэш не перекладываются.
fn slot(cell: vec3<i32>) -> u32 {
    let c = (cell >> vec3<u32>(4u)) & vec3<i32>(3);
    return u32(c.y * 16 + c.z * 4 + c.x);
}
// Номер клетки в `cells` и в кэше; вне объёма — -1.
fn cell_index(cell: vec3<i32>) -> i32 {
    let p = cell - gi.origin.xyz;
    if any(p < vec3<i32>(0)) || any(p >= vec3<i32>(64)) { return -1; }
    let l = cell & vec3<i32>(15);
    return i32(slot(cell) * 4096u) + (l.y * 16 + l.z) * 16 + l.x;
}
fn voxel(cell: vec3<i32>) -> u32 {
    let index = cell_index(cell);
    if index < 0 { return UNKNOWN; }
    return cells[index];
}
fn world(pixel: vec2<i32>) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(depth));
    let p = clamp(pixel, vec2<i32>(0), size - 1);
    let uv = (vec2<f32>(p) + 0.5) / vec2<f32>(size);
    let h = gi.inverse * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, textureLoad(depth, p, 0), 1.0);
    return h.xyz / h.w;
}
// Нормаль и UV используют тот же порядок сторон, что и Face.
fn face_index(n: vec3<f32>) -> u32 {
    if abs(n.x) > 0.5 { return select(1u, 0u, n.x > 0.0); }
    if abs(n.y) > 0.5 { return select(3u, 2u, n.y > 0.0); }
    return select(5u, 4u, n.z > 0.0);
}
fn cached(index: i32, axis: u32) -> vec4<f32> {
    let packed = cache[u32(index) * 6u + axis];
    return vec4<f32>(unpack2x16float(packed.x), unpack2x16float(packed.y));
}
fn trace(start: vec3<f32>, direction: vec3<f32>, reach: f32) -> Hit {
    // Малые компоненты сохраняют знак: иначе луч у границы клетки идёт в соседнюю сторону.
    let epsilon = select(vec3<f32>(0.000001), vec3<f32>(-0.000001), direction < vec3<f32>(0.0));
    let d = select(epsilon, direction, abs(direction) > vec3<f32>(0.000001));
    let inv = 1.0 / d;
    let step = vec3<i32>(sign(d));
    var cell = vec3<i32>(floor(start));
    var edge = (vec3<f32>(cell) + select(vec3<f32>(0.0), vec3<f32>(1.0), d > vec3<f32>(0.0)) - start) * inv;
    let delta = abs(inv);
    var travelled = 0.0;
    var entry_normal = vec3<f32>(0.0);
    for (var iteration = 0u; iteration < 128u; iteration++) {
        if travelled > reach { break; }
        let packed = voxel(cell);
        // Неизвестное не считается открытым небом и не пропускает свет.
        if packed == UNKNOWN { var unknown = empty_hit(); unknown.found = 2u; return unknown; }
        // Флаги в самой клетке: в пустоте шаг — одно чтение памяти, материал — только у геометрии.
        if (packed & GEOMETRY) != 0u {
        let material_id = packed & 65535u;
        var closest = reach + 1.0;
        var hit_normal = vec3<f32>(0.0);
        let full_cube = (packed & FULL_CUBE) != 0u;
        if full_cube && iteration > 0u { closest = travelled; hit_normal = entry_normal; }
        for (var part = 0u; part < select(materials[material_id].layers[6], 0u, full_cube); part++) {
            let low = (vec3<f32>(cell) + materials[material_id].boxes[part * 2u].xyz - start) * inv;
            let high = (vec3<f32>(cell) + materials[material_id].boxes[part * 2u + 1u].xyz - start) * inv;
            let near = min(low, high);
            let far = max(low, high);
            let entry = max(max(near.x, near.y), near.z);
            let exit = min(min(far.x, far.y), far.z);
            if entry < 0.001 || entry > exit || entry >= closest { continue; }
            var n = vec3<f32>(0.0, 0.0, -sign(d.z));
            if near.x >= near.y && near.x >= near.z { n = vec3<f32>(-sign(d.x), 0.0, 0.0); }
            else if near.y >= near.z { n = vec3<f32>(0.0, -sign(d.y), 0.0); }
            let point = start + d * entry;
            var uv = point.xy;
            if abs(n.x) > 0.5 { uv = point.zy; }
            if abs(n.y) > 0.5 { uv = point.xz; }
            let texel = textureLoad(textures, vec2<i32>(floor(fract(uv * vec2<f32>(1.0, -1.0)) * 16.0)), i32(materials[material_id].layers[face_index(n)] & 65535u), 0);
            if texel.a < 0.5 && (materials[material_id].layers[face_index(n)] & 131072u) == 0u { continue; }
            closest = entry; hit_normal = n;
        }
        if closest <= reach {
            let point = start + d * closest;
            var uv = point.xy;
            if abs(hit_normal.x) > 0.5 { uv = point.zy; }
            if abs(hit_normal.y) > 0.5 { uv = point.xz; }
            let layer = materials[material_id].layers[face_index(hit_normal)];
            let texel = textureLoad(textures, vec2<i32>(floor(fract(uv * vec2<f32>(1.0, -1.0)) * 16.0)), i32(layer & 65535u), 0);
            var color = texel.rgb;
            if (layer & 65536u) != 0u {
                let strength = select(1.0, texel.a, (layer & 131072u) != 0u);
                color *= mix(vec3<f32>(1.0), vec3<f32>(0.48, 0.72, 0.32), strength);
            }
            let adjacent = voxel(cell + vec3<i32>(hit_normal));
            let sky = select(f32((adjacent >> 16u) & 15u) / 15.0, 0.0, adjacent == UNKNOWN);
            return Hit(color, f32(materials[material_id].layers[7] & 255u) / 15.0, point, sky, hit_normal, 1u);
        }
        } else if (packed & EMPTY_BRICK) != 0u {
            // Пустой кирпич 4³ проходится одним шагом до его выхода.
            let low = cell & vec3<i32>(-4);
            let exits = (vec3<f32>(low) + select(vec3<f32>(0.0), vec3<f32>(4.0), d > vec3<f32>(0.0)) - start) * inv;
            let t = min(min(exits.x, exits.y), exits.z);
            var next = clamp(vec3<i32>(floor(start + d * t)), low, low + vec3<i32>(3));
            if exits.x <= exits.y && exits.x <= exits.z { next.x = select(low.x - 1, low.x + 4, d.x > 0.0); entry_normal = vec3<f32>(-sign(d.x), 0.0, 0.0); }
            else if exits.y <= exits.z { next.y = select(low.y - 1, low.y + 4, d.y > 0.0); entry_normal = vec3<f32>(0.0, -sign(d.y), 0.0); }
            else { next.z = select(low.z - 1, low.z + 4, d.z > 0.0); entry_normal = vec3<f32>(0.0, 0.0, -sign(d.z)); }
            cell = next;
            travelled = t;
            edge = (vec3<f32>(cell) + select(vec3<f32>(0.0), vec3<f32>(1.0), d > vec3<f32>(0.0)) - start) * inv;
            continue;
        }
        if edge.x <= edge.y && edge.x <= edge.z { travelled = edge.x; edge.x += delta.x; cell.x += step.x; entry_normal = vec3<f32>(-sign(d.x),0.0,0.0); }
        else if edge.y <= edge.z { travelled = edge.y; edge.y += delta.y; cell.y += step.y; entry_normal = vec3<f32>(0.0,-sign(d.y),0.0); }
        else { travelled = edge.z; edge.z += delta.z; cell.z += step.z; entry_normal = vec3<f32>(0.0,0.0,-sign(d.z)); }
    }
    return empty_hit();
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
            if dot(crossed,crossed) < 0.000000001 { textureStore(output, vec2<i32>(id.xy), vec4<f32>(0.0)); return; }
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
