// Попадание аппаратного луча → треугольник меша чанка (renderer/ray_tracing.rs): общее для
// теней от факелов (local_light_rt.wgsl) и отражений воды (water_rays.wgsl). Шейдер, к которому
// дописан этот файл, объявляет `mesh_vertices` (слова `BlockVertex` пула), `mesh_indices`
// (индексы `u16` по два в слове) и `instance_meshes` (`array<RtInstance>`).

// Сведения экземпляра TLAS (`InstanceInfo` в ray_tracing.rs). Сплошная геометрия BLAS —
// подряд квады, стороны (индексы 0..`sides_end` меша) и детали
// (`detail_start`..`detail_end`); вырезанная — индексы `sides_end`..`detail_start`.
// `solid` — 1, если сплошная геометрия есть (иначе вырезанная — геометрия 0).
struct RtInstance {
    first_quad: u32, quad_triangles: u32, first_vertex: u32, first_index: u32,
    sides_end: u32, detail_start: u32, detail_end: u32, solid: u32,
};

// Треугольник попадания: квад `quad` (второй треугольник — `second`) или три индекса меша,
// начиная с `index` в общем буфере индексов.
const RT_NO_QUAD: u32 = 0xffffffffu;
struct RtTriangle { quad: u32, second: bool, index: u32 };

fn rt_mesh_index(index: u32) -> u32 {
    let word = mesh_indices[index >> 1u];
    return select(word & 0xffffu, word >> 16u, (index & 1u) == 1u);
}

fn rt_triangle(instance: RtInstance, geometry: u32, primitive: u32) -> RtTriangle {
    if geometry == 1u || instance.solid == 0u {
        return RtTriangle(RT_NO_QUAD, false, instance.first_index + instance.sides_end + primitive * 3u);
    }
    if primitive < instance.quad_triangles {
        return RtTriangle(instance.first_quad + (primitive >> 1u), (primitive & 1u) == 1u, 0u);
    }
    let p = primitive - instance.quad_triangles;
    let sides = instance.sides_end / 3u;
    if p < sides {
        return RtTriangle(RT_NO_QUAD, false, instance.first_index + p * 3u);
    }
    return RtTriangle(RT_NO_QUAD, false, instance.first_index + instance.detail_start + (p - sides) * 3u);
}

// Слово вершины пула треугольника меша: `k` — вершина 0–2, `word` — 0 позиция, 1 UV, 2 свет.
fn rt_vertex_word(instance: RtInstance, triangle: RtTriangle, k: u32, word: u32) -> u32 {
    return mesh_vertices[(instance.first_vertex + rt_mesh_index(triangle.index + k)) * 3u + word];
}

// UV вершины пула в текселях грани / 16 (как `decode` в block.wgsl).
fn rt_vertex_uv(packed: u32) -> vec2<f32> {
    let fraction = vec2<f32>(f32((packed >> 24u) & 15u), f32((packed >> 28u) & 15u)) / 16.0;
    return (vec2<f32>(f32(packed & 1023u), f32((packed >> 10u) & 1023u)) + fraction) / 16.0;
}

// UV (xy) и слой текстуры (z) точки на вырезанном треугольнике — для альфа-теста.
fn rt_cutout_surface(hit: RayIntersection) -> vec3<f32> {
    let instance = instance_meshes[hit.instance_custom_data];
    let triangle = rt_triangle(instance, hit.geometry_index, hit.primitive_index);
    let weights = vec3<f32>(1.0 - hit.barycentrics.x - hit.barycentrics.y, hit.barycentrics);
    var uv = vec2<f32>(0.0);
    for (var k = 0u; k < 3u; k++) {
        uv += rt_vertex_uv(rt_vertex_word(instance, triangle, k, 1u)) * weights[k];
    }
    return vec3<f32>(uv, f32(rt_vertex_word(instance, triangle, 0u, 2u) & 0xffu));
}
