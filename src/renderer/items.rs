//! Объёмные предметы: в руке от первого лица, в руках других игроков. Предмет-иконка —
//! пластина толщиной в тексель с боковыми гранями по краю непрозрачных пикселей (как в
//! Minecraft), блок — параллелепипед своими текстурами, рука — цветной брус.
//! Геометрия собирается на CPU каждый кадр из кэша моделей в единичном пространстве.
//!
//! Рука рисуется отдельным проходом после полупрозрачного мира со своей проекцией
//! (`hand_projection`): постоянный угол обзора, глубина сжата к ближней плоскости — рука
//! не уходит в стены, но остаётся в глубине кадра для лучей солнца.

use std::collections::HashMap;

use glam::{Mat4, Vec3, Vec4};

use super::texture::{BLOCK_TEXTURE_SIZE, DEPTH_FORMAT};

const SHADER: &str = include_str!("../../shaders/items.wgsl");

/// Слой «без текстуры»: только цвет вершины (как `NO_TEXTURE` у частиц).
const NO_TEXTURE: u32 = u32::MAX;

/// Затенение граней как у блоков и моделей: +X, −X, +Y, −Y, +Z, −Z.
const FACE_SHADE: [f32; 6] = [0.6, 0.6, 1.0, 0.5, 0.8, 0.8];

/// Угол обзора руки — не зависит от настройки FOV.
const HAND_FOV_DEGREES: f32 = 70.0;
const HAND_NEAR: f32 = 0.05;
const HAND_FAR: f32 = 8.0;
/// Глубина руки — в `[HAND_DEPTH_MIN, 1]`: ближе любого блока мира, кроме подошедшего к
/// глазу ближе `z_near / HAND_DEPTH_MIN` (0.14 блока).
const HAND_DEPTH_MIN: f32 = 0.7;

/// Как выглядит предмет.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ItemShape {
    /// Иконка-пластина из слоя текстур: `[-0.5, 0.5]²` в плоскости XY (верх иконки — +Y),
    /// толщина 1/16 по Z.
    Flat { layer: u32 },
    /// Параллелепипед `min..max` внутри `[-0.5, 0.5]³`, текстуры граней по `Face::index`
    /// (UV — положение внутри куба, как у граней блока).
    Block {
        min: Vec3,
        max: Vec3,
        layers: [u32; 6],
    },
    /// Ступеньки в `[-0.5, 0.5]³`: нижняя половина и ступень сзади (−Z), текстуры — как у
    /// `Block`.
    Stairs { layers: [u32; 6] },
    /// Цветной единичный куб `[-0.5, 0.5]³` (рука), цвет sRGB.
    Solid { color: [u8; 3] },
}

/// Предмет в кадре: модель, перевод единичного пространства в мир, освещённость.
#[derive(Clone, Copy, Debug)]
pub struct ItemDraw {
    pub shape: ItemShape,
    pub transform: Mat4,
    pub brightness: f32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ItemVertex {
    position: [f32; 3],
    uv: [f32; 2],
    layer: u32,
    color: [f32; 3],
}

/// Вершина модели в единичном пространстве; `shade` — затенение грани.
#[derive(Clone, Copy, Debug)]
struct LocalVertex {
    position: Vec3,
    uv: [f32; 2],
    layer: u32,
    shade: f32,
}

struct VertexBuffer {
    buffer: wgpu::Buffer,
    capacity: usize,
    count: u32,
}

impl VertexBuffer {
    fn new(device: &wgpu::Device, capacity: usize) -> Self {
        Self {
            buffer: create_vertex_buffer(device, capacity),
            capacity,
            count: 0,
        }
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, vertices: &[ItemVertex]) {
        if vertices.len() > self.capacity {
            self.capacity = vertices.len().next_power_of_two();
            self.buffer = create_vertex_buffer(device, self.capacity);
        }
        if !vertices.is_empty() {
            queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(vertices));
        }
        self.count = vertices.len() as u32;
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline) {
        if self.count == 0 {
            return;
        }
        pass.set_pipeline(pipeline);
        pass.set_vertex_buffer(0, self.buffer.slice(..));
        pass.draw(0..self.count, 0..1);
    }
}

pub struct ItemRenderer {
    pipeline: wgpu::RenderPipeline,
    world: VertexBuffer,
    hand: VertexBuffer,
    /// Непрозрачные пиксели слоёв текстур (`BlockTextures::opaque_masks`).
    masks: Vec<[u16; BLOCK_TEXTURE_SIZE as usize]>,
    /// Пластины иконок по слою.
    flat_models: HashMap<u32, Vec<LocalVertex>>,
}

impl ItemRenderer {
    pub fn new(
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
        color_format: wgpu::TextureFormat,
        masks: Vec<[u16; BLOCK_TEXTURE_SIZE as usize]>,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("items-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("items-pipeline"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<ItemVertex>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3, 1 => Float32x2, 2 => Uint32, 3 => Float32x3
                    ],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            // Повороты и отражения меняют порядок обхода — без отсечения граней.
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            world: VertexBuffer::new(device, 4096),
            hand: VertexBuffer::new(device, 4096),
            masks,
            flat_models: HashMap::new(),
        }
    }

    /// Предметы в мире и в руке от первого лица.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        world: &[ItemDraw],
        hand: &[ItemDraw],
    ) {
        let world = self.vertices(world);
        self.world.upload(device, queue, &world);
        let hand = self.vertices(hand);
        self.hand.upload(device, queue, &hand);
    }

    pub fn has_hand(&self) -> bool {
        self.hand.count > 0
    }

    /// Предметы в мире — при уже установленных группах привязок мира.
    pub fn draw_world(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.world.draw(pass, &self.pipeline);
    }

    /// Рука — при группе 0 с матрицей `hand_projection`.
    pub fn draw_hand(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.hand.draw(pass, &self.pipeline);
    }

    fn vertices(&mut self, draws: &[ItemDraw]) -> Vec<ItemVertex> {
        let mut out = Vec::new();
        for draw in draws {
            let (local, tint): (&[LocalVertex], Vec3) = match draw.shape {
                ItemShape::Flat { layer } => {
                    let masks = &self.masks;
                    let model = self.flat_models.entry(layer).or_insert_with(|| {
                        flat_model(layer, masks.get(layer as usize).copied().unwrap_or_default())
                    });
                    (model, Vec3::ONE)
                }
                ItemShape::Block { min, max, layers } => {
                    let model = block_model(min, max, layers);
                    push_vertices(&mut out, &model, draw, Vec3::ONE);
                    continue;
                }
                ItemShape::Stairs { layers } => {
                    for (min, max) in [
                        (Vec3::splat(-0.5), Vec3::new(0.5, 0.0, 0.5)),
                        (Vec3::new(-0.5, 0.0, -0.5), Vec3::new(0.5, 0.5, 0.0)),
                    ] {
                        push_vertices(&mut out, &block_model(min, max, layers), draw, Vec3::ONE);
                    }
                    continue;
                }
                ItemShape::Solid { color } => {
                    let model = block_model(
                        Vec3::splat(-0.5),
                        Vec3::splat(0.5),
                        [NO_TEXTURE; 6],
                    );
                    let color = Vec3::from_array(color.map(srgb_to_linear));
                    push_vertices(&mut out, &model, draw, color);
                    continue;
                }
            };
            push_vertices(&mut out, local, draw, tint);
        }
        out
    }
}

fn push_vertices(out: &mut Vec<ItemVertex>, local: &[LocalVertex], draw: &ItemDraw, tint: Vec3) {
    out.extend(local.iter().map(|vertex| ItemVertex {
        position: draw.transform.transform_point3(vertex.position).to_array(),
        uv: vertex.uv,
        layer: vertex.layer,
        color: (tint * vertex.shade * draw.brightness).to_array(),
    }));
}

/// Матрица руки от первого лица: поворот камеры, свой угол обзора, глубина в
/// `[HAND_DEPTH_MIN, 1]` (обратная, как у мира).
pub fn hand_projection(position: Vec3, forward: Vec3, aspect: f32) -> Mat4 {
    let view = glam::camera::rh::view::look_to_mat4(position, forward, Vec3::Y);
    let projection = glam::camera::rh::proj::directx::perspective(
        HAND_FOV_DEGREES.to_radians(),
        aspect,
        HAND_FAR,
        HAND_NEAR,
    );
    // z' = (1 − min)·z + min·w: глубина [0, 1] → [min, 1].
    let squeeze = Mat4::from_cols(
        Vec4::X,
        Vec4::Y,
        Vec4::Z * (1.0 - HAND_DEPTH_MIN),
        Vec4::new(0.0, 0.0, HAND_DEPTH_MIN, 1.0),
    );
    squeeze * projection * view
}

/// Пластина иконки: лицевая и задняя стороны целиком (прозрачное отбрасывает шейдер) и
/// боковые грани по краям непрозрачных пикселей — цвет своего пикселя.
fn flat_model(layer: u32, mask: [u16; BLOCK_TEXTURE_SIZE as usize]) -> Vec<LocalVertex> {
    let size = BLOCK_TEXTURE_SIZE as i32;
    let texel = 1.0 / size as f32;
    let half_depth = texel * 0.5;
    let opaque = |x: i32, y: i32| {
        (0..size).contains(&x) && (0..size).contains(&y) && mask[y as usize] >> x & 1 == 1
    };
    let mut vertices = Vec::new();
    let mut quad = |corners: [Vec3; 4], uvs: [[f32; 2]; 4], shade: f32| {
        for index in [0, 1, 2, 0, 2, 3] {
            vertices.push(LocalVertex {
                position: corners[index],
                uv: uvs[index],
                layer,
                shade,
            });
        }
    };
    let full_uv = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
    for (z, shade) in [(half_depth, FACE_SHADE[4]), (-half_depth, FACE_SHADE[5])] {
        quad(
            [
                Vec3::new(-0.5, -0.5, z),
                Vec3::new(0.5, -0.5, z),
                Vec3::new(0.5, 0.5, z),
                Vec3::new(-0.5, 0.5, z),
            ],
            full_uv,
            shade,
        );
    }
    for y in 0..size {
        for x in 0..size {
            if !opaque(x, y) {
                continue;
            }
            let uv = [(x as f32 + 0.5) * texel, (y as f32 + 0.5) * texel];
            let left = -0.5 + x as f32 * texel;
            let right = left + texel;
            let top = 0.5 - y as f32 * texel;
            let bottom = top - texel;
            let (front, back) = (half_depth, -half_depth);
            // (сосед, две точки ребра в плоскости XY, затенение)
            let edges = [
                (opaque(x - 1, y), [left, top], [left, bottom], FACE_SHADE[1]),
                (opaque(x + 1, y), [right, bottom], [right, top], FACE_SHADE[0]),
                (opaque(x, y - 1), [right, top], [left, top], FACE_SHADE[2]),
                (opaque(x, y + 1), [left, bottom], [right, bottom], FACE_SHADE[3]),
            ];
            for (covered, a, b, shade) in edges {
                if covered {
                    continue;
                }
                quad(
                    [
                        Vec3::new(a[0], a[1], back),
                        Vec3::new(b[0], b[1], back),
                        Vec3::new(b[0], b[1], front),
                        Vec3::new(a[0], a[1], front),
                    ],
                    [uv; 4],
                    shade,
                );
            }
        }
    }
    vertices
}

/// Параллелепипед с текстурами граней; UV — положение внутри единичного куба.
fn block_model(min: Vec3, max: Vec3, layers: [u32; 6]) -> Vec<LocalVertex> {
    let mut vertices = Vec::with_capacity(36);
    for (face, shade) in FACE_SHADE.iter().enumerate() {
        let axis = face / 2;
        let positive = face % 2 == 0;
        let (u, v) = match axis {
            0 => (2, 1),
            1 => (0, 2),
            _ => (0, 1),
        };
        let point = |a: bool, b: bool| {
            let mut p = Vec3::ZERO;
            p[axis] = if positive { max[axis] } else { min[axis] };
            p[u] = if a { max[u] } else { min[u] };
            p[v] = if b { max[v] } else { min[v] };
            // Верх текстуры боковой грани — сверху (+Y).
            let uv = [p[u] + 0.5, 0.5 - p[v]];
            (p, uv)
        };
        let quad = [
            point(false, false),
            point(true, false),
            point(true, true),
            point(false, true),
        ];
        for index in [0, 1, 2, 0, 2, 3] {
            let (position, uv) = quad[index];
            vertices.push(LocalVertex {
                position,
                uv,
                layer: layers[face],
                shade: *shade,
            });
        }
    }
    vertices
}

fn srgb_to_linear(channel: u8) -> f32 {
    (channel as f32 / 255.0).powf(2.2)
}

fn create_vertex_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("item-vertices"),
        size: (capacity * std::mem::size_of::<ItemVertex>()) as wgpu::BufferAddress,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Пиксель 1×1 в углу: две стороны пластины и 4 боковые грани.
    #[test]
    fn single_pixel_has_four_sides() {
        let mut mask = [0u16; BLOCK_TEXTURE_SIZE as usize];
        mask[0] = 1;
        assert_eq!(flat_model(3, mask).len(), 6 * (2 + 4));
        // Два соседних пикселя: общая сторона не рисуется.
        mask[0] = 0b11;
        assert_eq!(flat_model(3, mask).len(), 6 * (2 + 6));
    }

    /// Глубина руки — у ближней плоскости, ближе любой геометрии мира дальше 0.15 блока.
    #[test]
    fn hand_depth_is_squeezed_near() {
        let matrix = hand_projection(Vec3::ZERO, Vec3::NEG_Z, 1.6);
        for distance in [HAND_NEAR, 0.3, 1.0, HAND_FAR] {
            let clip = matrix * Vec4::new(0.0, 0.0, -distance, 1.0);
            let depth = clip.z / clip.w;
            assert!((HAND_DEPTH_MIN - 1e-4..=1.0 + 1e-4).contains(&depth), "{distance}: {depth}");
        }
        let near = matrix * Vec4::new(0.0, 0.0, -0.3, 1.0);
        let far = matrix * Vec4::new(0.0, 0.0, -1.0, 1.0);
        assert!(near.z / near.w > far.z / far.w);
    }
}
