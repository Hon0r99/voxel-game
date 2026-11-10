// Проход лучей отражения «Лучи» (renderer/reflection_rays.rs; дописывается к шейдеру мира,
// модуль `RAYS_SHADER`): для каждого текселя маски воды (половинное разрешение,
// `fs_water_mask`) — точка воды, луч отражения как у `water_scene` и ray query по TLAS чанков
// вокруг камеры (renderer/ray_tracing.rs). Цвет, UV и свет точки попадания — из вершин мешей
// (квады и пул), как у самой грани в кадре; освещение — `reflected_color`. Вода читает
// результат (`rays_reflection_at`), в её шейдере ray query нет: Metal добавил бы код
// пересечения в шейдер всех пикселей воды. Разбор попадания — rt_mesh.wgsl (дописан после).
@group(3) @binding(7) var rays_depth: texture_depth_2d;
@group(3) @binding(8) var rays_output: texture_storage_2d<rgba16float, write>;
@group(4) @binding(0) var rt_scene: acceleration_structure;
@group(4) @binding(1) var<storage, read> mesh_vertices: array<u32>;
@group(4) @binding(2) var<storage, read> mesh_indices: array<u32>;
@group(4) @binding(3) var<storage, read> instance_meshes: array<RtInstance>;
// Упакованные квады пула (`PackedQuad`), по три слова.
@group(4) @binding(4) var<storage, read> rt_quads: array<u32>;

// Дальность луча; попадание дальше `RAYS_FADE` от камеры растворяется в небе: в TLAS —
// чанки ближе 48 блоков (`REACH` в ray_tracing.rs), за ними луч ничего не видит.
const RAYS_REACH: f32 = 64.0;
const RAYS_FADE: vec2<f32> = vec2<f32>(38.0, 46.0);

// Вершина `k` треугольника попадания, как её видит основной проход (`block_vertex`).
fn rt_vertex(instance: RtInstance, triangle: RtTriangle, k: u32, chunk_origin: vec3<f32>) -> VertexOutput {
    var input: VertexInput;
    if triangle.quad != RT_NO_QUAD {
        // Треугольники квада — углы (0, 1, 2) и (0, 2, 3), как в rt_geometry.wgsl.
        let corner = select(k, k + 1u, triangle.second && k > 0u);
        let q = triangle.quad * 3u;
        input = quad_corner_input(rt_quads[q], rt_quads[q + 1u], rt_quads[q + 2u], corner, chunk_origin);
    } else {
        input.position = rt_vertex_word(instance, triangle, k, 0u);
        input.uv = rt_vertex_word(instance, triangle, k, 1u);
        input.lighting = rt_vertex_word(instance, triangle, k, 2u);
        input.chunk_origin = chunk_origin;
    }
    return block_vertex(input);
}

fn trace_world_rays(origin: vec3<f32>, direction: vec3<f32>, footprint: f32) -> vec4<f32> {
    var query: ray_query;
    rayQueryInitialize(&query, rt_scene, RayDesc(0u, 0xffu, 0.02, RAYS_REACH, origin, direction));
    while rayQueryProceed(&query) {
        // Вырезанное (листва, растения, стекло) — по альфе текстуры, как `surface_color`.
        let surface = rt_cutout_surface(rayQueryGetCandidateIntersection(&query));
        let layer = u32(surface.z);
        let texel = vec2<i32>(floor(fract(surface.xy) * TEXTURE_SIZE));
        if textureLoad(block_textures, texel, i32(layer), 0).a >= 0.5 || layer_has(layer, LAYER_TINT_MASK) {
            rayQueryConfirmIntersection(&query);
        }
    }
    let hit = rayQueryGetCommittedIntersection(&query);
    if hit.kind == RAY_QUERY_INTERSECTION_NONE {
        return vec4<f32>(0.0);
    }
    let point = origin + direction * hit.t;
    let confidence = 1.0 - smoothstep(RAYS_FADE.x, RAYS_FADE.y, distance(point, frame.camera_position.xyz));
    if confidence <= 0.0 {
        return vec4<f32>(0.0);
    }
    let instance = instance_meshes[hit.instance_custom_data];
    let triangle = rt_triangle(instance, hit.geometry_index, hit.primitive_index);
    let chunk_origin = hit.object_to_world[3];
    let weights = vec3<f32>(1.0 - hit.barycentrics.x - hit.barycentrics.y, hit.barycentrics);
    let first = rt_vertex(instance, triangle, 0u, chunk_origin);
    var uv = first.uv * weights.x;
    var light = first.light * weights.x;
    for (var k = 1u; k < 3u; k++) {
        let vertex = rt_vertex(instance, triangle, k, chunk_origin);
        uv += vertex.uv * weights[k];
        light += vertex.light * weights[k];
    }
    let rgb = reflected_color(origin, footprint, point, first.face, light, uv, first.layer);
    return vec4<f32>(rgb, confidence);
}

@compute @workgroup_size(8, 8)
fn cs_reflection_rays(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(rays_output);
    if any(id.xy >= size) {
        return;
    }
    let depth = textureLoad(rays_depth, vec2<i32>(id.xy), 0);
    if depth <= 0.0 {
        textureStore(rays_output, id.xy, vec4<f32>(0.0, 0.0, 0.0, -1.0));
        return;
    }
    let position = world_at((vec2<f32>(id.xy) + 0.5) / vec2<f32>(size), depth);
    let ray = water_ray(position, normalize(frame.camera_position.xyz - position));
    textureStore(rays_output, id.xy, trace_world_rays(position, ray.reflected, ray.footprint));
}
