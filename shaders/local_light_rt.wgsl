// Блоки на пути луча тени факела — аппаратными лучами (renderer/ray_tracing.rs): TLAS из
// мешей чанков рядом с камерой. Сплошная геометрия принимается сразу; у вырезанной
// (листва, растения, стекло) попадание проверяется по альфе текстуры, как в
// `voxel_trace.wgsl`. 1 — свободно, 0 — блок (кроме `own` — самого источника).
@group(1) @binding(0) var scene: acceleration_structure;
// Вершины `BlockVertex` и индексы `u16` пула мешей (`chunk_pool.rs`).
@group(1) @binding(1) var<storage, read> mesh_vertices: array<u32>;
@group(1) @binding(2) var<storage, read> mesh_indices: array<u32>;
// По экземпляру TLAS: первый индекс вырезанного в пуле, первая вершина меша.
@group(1) @binding(3) var<storage, read> instance_meshes: array<vec2<u32>>;

fn rt_mesh_index(index: u32) -> u32 {
    let word = mesh_indices[index >> 1u];
    return select(word & 0xffffu, word >> 16u, (index & 1u) == 1u);
}

// Вырезанный треугольник непрозрачен в точке попадания (UV и слой — как `decode` в block.wgsl).
fn rt_opaque_texel(hit: RayIntersection) -> bool {
    let mesh = instance_meshes[hit.instance_custom_data];
    let first = mesh.x + hit.primitive_index * 3u;
    let weights = vec3<f32>(1.0 - hit.barycentrics.x - hit.barycentrics.y, hit.barycentrics);
    var uv = vec2<f32>(0.0);
    var layer = 0u;
    for (var k = 0u; k < 3u; k++) {
        let vertex = (mesh.y + rt_mesh_index(first + k)) * 3u;
        let packed = mesh_vertices[vertex + 1u];
        let fraction = vec2<f32>(f32((packed >> 24u) & 15u), f32((packed >> 28u) & 15u)) / 16.0;
        uv += ((vec2<f32>(f32(packed & 1023u), f32((packed >> 10u) & 1023u)) + fraction) / 16.0) * weights[k];
        layer = mesh_vertices[vertex + 2u] & 0xffu;
    }
    let size = vec2<f32>(textureDimensions(textures));
    let texel = vec2<i32>(floor(fract(uv) * size));
    return textureLoad(textures, texel, i32(layer), 0).a >= 0.5;
}

fn blocks_visibility(start: vec3<f32>, goal: vec3<f32>, own: vec3<i32>) -> f32 {
    let offset = goal - start;
    let span = max(length(offset), 1e-4);
    let direction = offset / span;
    // Луч кончается на входе в блок источника: сам светильник тени не даёт.
    var reach = span;
    if own.x > -100000 {
        let inv = 1.0 / select(vec3<f32>(1e-6), direction, abs(direction) > vec3<f32>(1e-6));
        let low = (vec3<f32>(own) - start) * inv;
        let high = (vec3<f32>(own) + 1.0 - start) * inv;
        let entry = max(max(min(low.x, high.x), min(low.y, high.y)), min(low.z, high.z));
        reach = clamp(entry, 0.0, span);
    }
    if reach <= 0.001 { return 1.0; }
    var query: ray_query;
    rayQueryInitialize(&query, scene, RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT, 0xffu, 0.0, reach, start, direction));
    while rayQueryProceed(&query) {
        if rt_opaque_texel(rayQueryGetCandidateIntersection(&query)) {
            rayQueryConfirmIntersection(&query);
        }
    }
    let hit = rayQueryGetCommittedIntersection(&query);
    return select(1.0, 0.0, hit.kind != RAY_QUERY_INTERSECTION_NONE);
}
