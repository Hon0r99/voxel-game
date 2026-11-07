// Луч по локальной сетке блоков (`renderer/gi.rs`): общий для GI (`gi.wgsl`) и отражений
// воды (`water.wgsl`). Шейдер, к которому дописан этот файл, объявляет `voxel_cells`
// (слова клеток), `voxel_materials` (формы и текстуры блоков), `voxel_origin()` (угол
// объёма 64³ в блоках) и `voxel_texel()` (тексель слоя текстур блоков).

// Слово клетки: биты 0–15 — блок, 16–19 — небесный свет, флаги ниже, 24–27 — свет блоков
// у клетки; все биты — неизвестно.
const UNKNOWN: u32 = 0xffffffffu;
const GEOMETRY: u32 = 0x100000u;
const FULL_CUBE: u32 = 0x200000u;
const EMPTY_BRICK: u32 = 0x400000u;
struct Material { layers: array<u32, 8>, boxes: array<vec4<f32>, 18> };
// `color` — тексель с постоянным оттенком растительности (для GI), `texel` — без оттенка,
// `layer` — слой текстуры, `sky` и `block` — свет клетки перед гранью (0..1), `uv` — точка
// на грани. `found`: 0 — дальность кончилась, 1 — попадание, 2 — неизвестная клетка.
struct Hit {
    color: vec3<f32>, emission: f32, point: vec3<f32>, sky: f32, normal: vec3<f32>, found: u32,
    texel: vec4<f32>, layer: u32, block: f32, uv: vec2<f32>,
};
fn empty_hit() -> Hit {
    return Hit(vec3<f32>(0.0), 0.0, vec3<f32>(0.0), 0.0, vec3<f32>(0.0), 0u, vec4<f32>(0.0), 0u, 0.0, vec2<f32>(0.0));
}
// Секции лежат по кругу: место секции — её координата по модулю 4, так что при смене
// объёма уцелевшие секции и их кэш не перекладываются.
fn slot(cell: vec3<i32>) -> u32 {
    let c = (cell >> vec3<u32>(4u)) & vec3<i32>(3);
    return u32(c.y * 16 + c.z * 4 + c.x);
}
// Номер клетки в `voxel_cells` и в кэше GI; вне объёма — -1.
fn cell_index(cell: vec3<i32>) -> i32 {
    let p = cell - voxel_origin();
    if any(p < vec3<i32>(0)) || any(p >= vec3<i32>(64)) { return -1; }
    let l = cell & vec3<i32>(15);
    return i32(slot(cell) * 4096u) + (l.y * 16 + l.z) * 16 + l.x;
}
fn voxel(cell: vec3<i32>) -> u32 {
    let index = cell_index(cell);
    if index < 0 { return UNKNOWN; }
    return voxel_cells[index];
}
// Нормаль и UV используют тот же порядок сторон, что и Face.
fn face_index(n: vec3<f32>) -> u32 {
    if abs(n.x) > 0.5 { return select(1u, 0u, n.x > 0.0); }
    if abs(n.y) > 0.5 { return select(3u, 2u, n.y > 0.0); }
    return select(5u, 4u, n.z > 0.0);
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
        for (var part = 0u; part < select(voxel_materials[material_id].layers[6], 0u, full_cube); part++) {
            let low = (vec3<f32>(cell) + voxel_materials[material_id].boxes[part * 2u].xyz - start) * inv;
            let high = (vec3<f32>(cell) + voxel_materials[material_id].boxes[part * 2u + 1u].xyz - start) * inv;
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
            let texel = voxel_texel(vec2<i32>(floor(fract(uv * vec2<f32>(1.0, -1.0)) * 16.0)), i32(voxel_materials[material_id].layers[face_index(n)] & 65535u));
            if texel.a < 0.5 && (voxel_materials[material_id].layers[face_index(n)] & 131072u) == 0u { continue; }
            closest = entry; hit_normal = n;
        }
        if closest <= reach {
            let point = start + d * closest;
            var uv = point.xy;
            if abs(hit_normal.x) > 0.5 { uv = point.zy; }
            if abs(hit_normal.y) > 0.5 { uv = point.xz; }
            let layer = voxel_materials[material_id].layers[face_index(hit_normal)];
            let texel = voxel_texel(vec2<i32>(floor(fract(uv * vec2<f32>(1.0, -1.0)) * 16.0)), i32(layer & 65535u));
            var color = texel.rgb;
            if (layer & 65536u) != 0u {
                let strength = select(1.0, texel.a, (layer & 131072u) != 0u);
                color *= mix(vec3<f32>(1.0), vec3<f32>(0.48, 0.72, 0.32), strength);
            }
            let adjacent = voxel(cell + vec3<i32>(hit_normal));
            let sky = select(f32((adjacent >> 16u) & 15u) / 15.0, 0.0, adjacent == UNKNOWN);
            let block = select(f32((adjacent >> 24u) & 15u) / 15.0, 0.0, adjacent == UNKNOWN);
            return Hit(color, f32(voxel_materials[material_id].layers[7] & 255u) / 15.0, point, sky,
                hit_normal, 1u, texel, layer & 65535u, block, uv);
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
