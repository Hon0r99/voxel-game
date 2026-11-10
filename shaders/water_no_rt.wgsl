// Пайплайн воды без аппаратных лучей: режим отражений 3 в нём не выбирается
// (`Renderer::rays_reflections_active`), луч по TLAS — water_rt.wgsl.
fn trace_world_rays(origin: vec3<f32>, direction: vec3<f32>, footprint: f32) -> vec4<f32> {
    return vec4<f32>(0.0);
}
