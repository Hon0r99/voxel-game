// Треугольники мешей чанков для структур ускорения аппаратных лучей (renderer/ray_tracing.rs):
// упакованные квады и вершины пула мешей (`chunk_pool.rs`) разворачиваются в список
// треугольников `Float32x3` в координатах чанка, из которого строится BLAS. Задание —
// непрерывный кусок квадов или индексов одного чанка; поток — один треугольник.
struct Job {
    // 0 — квады (`source` — первый квад), 1 — индексы меша (`source` — первый индекс,
    // `base` — первая вершина меша).
    kind: u32,
    source: u32,
    // Треугольников в задании.
    count: u32,
    // Первая вершина результата.
    destination: u32,
    base: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
};

@group(0) @binding(0) var<storage, read> quads: array<u32>;
@group(0) @binding(1) var<storage, read> vertices: array<u32>;
// Индексы `u16` по два в слове.
@group(0) @binding(2) var<storage, read> indices: array<u32>;
@group(0) @binding(3) var<storage, read> jobs: array<Job>;
@group(0) @binding(4) var<storage, read_write> positions: array<f32>;

// Углы граней и оси UV сторон — как `FACE_CORNERS` и `FACE_UV_AXES` в block.wgsl.
var<private> FACE_CORNERS: array<array<vec3<u32>, 4>, 6> = array<array<vec3<u32>, 4>, 6>(
    array<vec3<u32>, 4>(vec3<u32>(1u, 0u, 1u), vec3<u32>(1u, 0u, 0u), vec3<u32>(1u, 1u, 0u), vec3<u32>(1u, 1u, 1u)),
    array<vec3<u32>, 4>(vec3<u32>(0u, 0u, 0u), vec3<u32>(0u, 0u, 1u), vec3<u32>(0u, 1u, 1u), vec3<u32>(0u, 1u, 0u)),
    array<vec3<u32>, 4>(vec3<u32>(0u, 1u, 1u), vec3<u32>(1u, 1u, 1u), vec3<u32>(1u, 1u, 0u), vec3<u32>(0u, 1u, 0u)),
    array<vec3<u32>, 4>(vec3<u32>(0u, 0u, 0u), vec3<u32>(1u, 0u, 0u), vec3<u32>(1u, 0u, 1u), vec3<u32>(0u, 0u, 1u)),
    array<vec3<u32>, 4>(vec3<u32>(0u, 0u, 1u), vec3<u32>(1u, 0u, 1u), vec3<u32>(1u, 1u, 1u), vec3<u32>(0u, 1u, 1u)),
    array<vec3<u32>, 4>(vec3<u32>(1u, 0u, 0u), vec3<u32>(0u, 0u, 0u), vec3<u32>(0u, 1u, 0u), vec3<u32>(1u, 1u, 0u)),
);
var<private> FACE_UV_AXES: array<vec2<u32>, 6> = array<vec2<u32>, 6>(
    vec2<u32>(2u, 1u), vec2<u32>(2u, 1u), vec2<u32>(0u, 2u), vec2<u32>(0u, 2u), vec2<u32>(0u, 1u), vec2<u32>(0u, 1u),
);

// Угол квада: те же точки, что у `quad_vertex` в block.wgsl (диагональ для попадания луча
// не важна — квад плоский).
fn quad_corner(quad: u32, corner: u32) -> vec3<f32> {
    let shape = quads[quad * 3u];
    let face = (shape >> 12u) & 7u;
    let axes = FACE_UV_AXES[face];
    var extent = vec3<u32>(1u);
    extent[axes.x] = ((shape >> 15u) & 15u) + 1u;
    extent[axes.y] = ((shape >> 19u) & 15u) + 1u;
    let origin = vec3<u32>(shape & 15u, (shape >> 4u) & 15u, (shape >> 8u) & 15u);
    return vec3<f32>(origin + FACE_CORNERS[face][corner] * extent);
}

fn mesh_index(index: u32) -> u32 {
    let word = indices[index >> 1u];
    return select(word & 0xffffu, word >> 16u, (index & 1u) == 1u);
}

// Положение вершины `BlockVertex` в блоках чанка (как `decode` в block.wgsl, без качания).
fn mesh_position(vertex: u32) -> vec3<f32> {
    let p = vertices[vertex * 3u];
    return vec3<f32>(f32(p & 511u), f32((p >> 9u) & 511u), f32((p >> 18u) & 511u)) / 16.0 - 1.0;
}

fn store(vertex: u32, position: vec3<f32>) {
    positions[vertex * 3u] = position.x;
    positions[vertex * 3u + 1u] = position.y;
    positions[vertex * 3u + 2u] = position.z;
}

@compute @workgroup_size(64)
fn unpack(@builtin(global_invocation_id) id: vec3<u32>, @builtin(workgroup_id) group: vec3<u32>) {
    let job = jobs[group.y];
    let triangle = id.x;
    if triangle >= job.count { return; }
    let out = job.destination + triangle * 3u;
    if job.kind == 0u {
        let quad = job.source + (triangle >> 1u);
        let second = (triangle & 1u) == 1u;
        store(out, quad_corner(quad, 0u));
        store(out + 1u, quad_corner(quad, select(1u, 2u, second)));
        store(out + 2u, quad_corner(quad, select(2u, 3u, second)));
    } else {
        let first = job.source + triangle * 3u;
        for (var k = 0u; k < 3u; k++) {
            store(out + k, mesh_position(job.base + mesh_index(first + k)));
        }
    }
}
