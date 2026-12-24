// Модели мобов и игроков (renderer/models.rs). Данные кадра — frame.wgsl.

// Коробка модели (`ModelInstance`): матрица единичного куба [-0.5, 0.5]³ в мир по столбцам и
// линейный цвет с уже применёнными освещением и вспышкой удара.
struct InstanceInput {
    @location(0) column0: vec4<f32>,
    @location(1) column1: vec4<f32>,
    @location(2) column2: vec4<f32>,
    @location(3) column3: vec4<f32>,
    @location(4) color: vec3<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) world_position: vec3<f32>,
};

// Вершина куба по номеру 0..36: грань = номер / 6 (+X, −X, +Y, −Y, +Z, −Z), по два
// треугольника на грань; возвращает точку куба и номер грани.
fn cube_corner(index: u32) -> vec4<f32> {
    let face = index / 6u;
    var quad = array<u32, 6>(0u, 1u, 2u, 0u, 2u, 3u);
    let corner = quad[index % 6u];
    let axis = face / 2u;
    let sign = select(-0.5, 0.5, face % 2u == 0u);
    // Две другие оси обходят квадрат грани.
    let a = select(-0.5, 0.5, corner == 1u || corner == 2u);
    let b = select(-0.5, 0.5, corner >= 2u);
    var local = vec3<f32>(0.0);
    local[axis] = sign;
    local[(axis + 1u) % 3u] = a;
    local[(axis + 2u) % 3u] = b;
    return vec4<f32>(local, f32(face));
}

fn world_position(instance: InstanceInput, local: vec3<f32>) -> vec3<f32> {
    let transform = mat4x4<f32>(instance.column0, instance.column1, instance.column2, instance.column3);
    return (transform * vec4<f32>(local, 1.0)).xyz;
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32, instance: InstanceInput) -> VertexOutput {
    // Затенение граней как у блоков.
    var face_shade = array<f32, 6>(0.6, 0.6, 1.0, 0.5, 0.8, 0.8);
    let corner = cube_corner(index);
    let position = world_position(instance, corner.xyz);
    var output: VertexOutput;
    output.clip_position = frame.view_proj * vec4<f32>(position, 1.0);
    output.color = instance.color * face_shade[u32(corner.w)];
    output.world_position = position;
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(apply_haze(input.color, input.world_position, 1.0), 1.0);
}

// Проход теней: мобы отбрасывают тень в ближние каскады.
@vertex
fn vs_shadow(@builtin(vertex_index) index: u32, instance: InstanceInput) -> @builtin(position) vec4<f32> {
    let position = world_position(instance, cube_corner(index).xyz);
    return frame.shadow_view_proj * vec4<f32>(position, 1.0);
}
