// Блоки на пути луча тени факела — по сетке блоков (`voxel_trace.wgsl`): 1 — свободно,
// 0 — блок (кроме `own` — самого источника), −1 — луч ушёл в неизвестную клетку.
fn blocks_visibility(start: vec3<f32>, goal: vec3<f32>, own: vec3<i32>) -> f32 {
    let offset = goal - start;
    let span = max(length(offset), 1e-4);
    let hit = trace(start, offset / span, span);
    if hit.found == 2u { return -1.0; }
    if hit.found == 1u && any(vec3<i32>(floor(hit.point - hit.normal * 0.01)) != own) { return 0.0; }
    return 1.0;
}
