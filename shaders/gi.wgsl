// Один диффузный отскок: экран задаёт начало луча, пересечения — по локальному миру.
struct Params {
    inverse: mat4x4<f32>, camera: vec4<f32>, origin: vec4<i32>,
    sun: vec4<f32>, sun_color: vec4<f32>, params: vec4<f32>,
};
struct Material { layers: array<u32, 8>, boxes: array<vec4<f32>, 18> };
@group(0) @binding(0) var<uniform> gi: Params;
@group(0) @binding(1) var<storage, read> cells: array<u32>;
@group(0) @binding(2) var<storage, read> materials: array<Material>;
@group(0) @binding(3) var depth: texture_depth_2d;
@group(0) @binding(4) var textures: texture_2d_array<f32>;
@group(0) @binding(5) var output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var raw_light: texture_2d<f32>;

// Слово клетки: биты 0–15 — блок, 16–19 — небесный свет, флаги ниже; все биты — неизвестно.
const UNKNOWN: u32 = 0xffffffffu;
const GEOMETRY: u32 = 0x100000u;
const FULL_CUBE: u32 = 0x200000u;
const EMPTY_BRICK: u32 = 0x400000u;
struct Hit { color: vec3<f32>, emission: f32, point: vec3<f32>, sky: f32, normal: vec3<f32>, found: u32 };
fn empty_hit() -> Hit { return Hit(vec3<f32>(0.0), 0.0, vec3<f32>(0.0), 0.0, vec3<f32>(0.0), 0u); }
fn voxel(cell: vec3<i32>) -> u32 {
    let p = cell - gi.origin.xyz;
    if any(p < vec3<i32>(0)) || any(p >= vec3<i32>(64)) { return UNKNOWN; }
    let c = p / 16;
    let l = p % 16;
    return cells[u32((c.y * 16 + c.z * 4 + c.x) * 4096 + (l.y * 16 + l.z) * 16 + l.x)];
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

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(output);
    if any(id.xy >= size) { return; }
    let pixel = vec2<i32>((vec2<f32>(id.xy) + 0.5) / vec2<f32>(size) * vec2<f32>(textureDimensions(depth)));
    var result = vec4<f32>(0.0);
    if textureLoad(depth, pixel, 0) > 0.0 {
        let p = world(pixel);
        let local = p - vec3<f32>(gi.origin.xyz);
        let boundary = min(min(local.x, local.y), min(local.z, min(64.0-local.x, min(64.0-local.y, 64.0-local.z))));
        if boundary > 1.0 && distance(p, gi.camera.xyz) < gi.params.y {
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
            let tangent = normalize(cross(n, select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.y) > 0.9)));
            let bitangent = cross(n, tangent);
            let rotation = fract(sin(dot(vec2<f32>(id.xy), vec2<f32>(12.9898, 78.233))) * 43758.5453) * 6.2831853;
            var light = vec3<f32>(0.0);
            for (var ray = 0u; ray < u32(gi.params.x); ray++) {
                let r = sqrt((f32(ray) + 0.5) / gi.params.x);
                let phi = f32(ray) * 2.39996323 + rotation;
                let direction = tangent * (r * cos(phi)) + bitangent * (r * sin(phi)) + n * sqrt(1.0-r*r);
                let hit = trace(p + n * 0.04, direction, gi.params.y);
                if hit.found != 1u { continue; }
                let sky = hit.sky * hit.sky;
                var incoming = vec3<f32>(0.25, 0.35, 0.5) * sky * gi.sun_color.w;
                let facing = max(dot(hit.normal, gi.sun.xyz), 0.0);
                if facing > 0.0 && sky > 0.5 && gi.sun.w > 0.0 {
                    let shadow = trace(hit.point + hit.normal * 0.04, gi.sun.xyz, gi.params.y);
                    if shadow.found == 0u { incoming += gi.sun_color.rgb * gi.sun.w * facing; }
                }
                incoming += vec3<f32>(4.0) * hit.emission;
                light += hit.color * incoming;
            }
            let fade = smoothstep(1.0, 5.0, boundary) * (1.0 - smoothstep(gi.params.y * 0.75, gi.params.y, distance(p, gi.camera.xyz)));
            result = vec4<f32>(light / gi.params.x * fade, distance(p, gi.camera.xyz));
        }
    }
    textureStore(output, vec2<i32>(id.xy), result);
}

// Пространственный фильтр не переносит историю света через изменения мира.
@compute @workgroup_size(8, 8)
fn filter_light(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<i32>(textureDimensions(raw_light));
    let center = vec2<i32>(id.xy);
    if any(center >= size) { return; }
    let value = textureLoad(raw_light, center, 0);
    if value.a == 0.0 { textureStore(output, center, value); return; }
    let full_size = vec2<f32>(textureDimensions(depth));
    let pixel = vec2<i32>((vec2<f32>(center) + 0.5) / vec2<f32>(size) * full_size);
    let p = world(pixel);
    let xp = world(pixel + vec2<i32>(1,0)) - p;
    let xm = p - world(pixel - vec2<i32>(1,0));
    let yp = world(pixel + vec2<i32>(0,1)) - p;
    let ym = p - world(pixel - vec2<i32>(0,1));
    let crossed = cross(select(xm, xp, dot(xp,xp)<dot(xm,xm)), select(ym, yp, dot(yp,yp)<dot(ym,ym)));
    if dot(crossed,crossed) < 0.000000001 { textureStore(output, center, value); return; }
    let n = normalize(crossed);
    var sum = vec3<f32>(0.0);
    var weight = 0.0;
    for (var y = -2; y <= 2; y++) { for (var x = -2; x <= 2; x++) {
        let sample_pixel = clamp(center + vec2<i32>(x,y), vec2<i32>(0), size-1);
        let sample = textureLoad(raw_light, sample_pixel, 0);
        if sample.a == 0.0 { continue; }
        let full_pixel = vec2<i32>((vec2<f32>(sample_pixel)+0.5) / vec2<f32>(size) * full_size);
        let q = world(full_pixel);
        let w = (1.0 - smoothstep(0.02,0.12,abs(dot(q-p,n)))) / (1.0 + f32(x*x+y*y)*0.25);
        sum += sample.rgb*w; weight += w;
    }}
    textureStore(output, center, vec4<f32>(sum / max(weight,0.0001), value.a));
}
