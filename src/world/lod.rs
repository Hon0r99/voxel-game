//! Дальний рельеф (LOD): грубые плитки поверхности за пределами загруженных чанков.
//!
//! Плитка — квадрат `TILE_COLUMNS × TILE_COLUMNS` столбцов, поделённый на клетки `STEP × STEP`
//! блоков. Высота и верхний блок клетки берутся из чистых функций генератора, поэтому
//! плитки не зависят от загруженных чанков (и не видят правок игрока — издалека их не видно).
//! Клетка — «столбик»: верхняя грань и стенки к более низким соседям, как у блоков.
//! Деревья — настоящие (те же клетки и породы, что вблизи), упрощённые до двух коробок:
//! ствол и крона по габаритам чертежа.

use glam::{IVec2, IVec3};

use super::{
    block::{BlockId, Face},
    chunk::CHUNK_SIZE,
    generation::TerrainGenerator,
};

pub const TILE_COLUMNS: i32 = 4;
pub const TILE_BLOCKS: i32 = TILE_COLUMNS * CHUNK_SIZE as i32;
/// Сторона клетки в блоках.
const STEP: i32 = 4;
const CELLS: i32 = TILE_BLOCKS / STEP;
/// Крона дерева вдали — коробка чуть меньше габаритов листвы: у настоящей кроны край рыхлый.
const CROWN_SHRINK: f32 = 0.8;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct LodVertex {
    pub position: [f32; 3],
    /// Слой texture array: плитка берёт средний цвет текстуры блока.
    pub layer: u32,
    /// Затенение грани, как у блоков.
    pub shade: f32,
}

#[derive(Default)]
pub struct LodMesh {
    pub vertices: Vec<LodVertex>,
    pub indices: Vec<u16>,
}

/// Плитка, в которой лежит столбец `column`.
pub fn tile_of(column: IVec2) -> IVec2 {
    column.div_euclid(IVec2::splat(TILE_COLUMNS))
}

/// Верх клетки и блок, чьи текстуры её окрашивают.
#[derive(Clone, Copy)]
struct Cell {
    /// Верх клетки в блоках (с полублоком — половинный).
    top: f32,
    block: BlockId,
}

fn sample(generator: &TerrainGenerator, x: i32, z: i32) -> Cell {
    let surface = generator.surface_sample(x, z);
    if surface.height < surface.water {
        return Cell {
            top: (surface.water + 1) as f32,
            block: BlockId::WATER,
        };
    }
    Cell {
        top: surface.height as f32 + if surface.slab { 1.5 } else { 1.0 },
        block: surface.top,
    }
}

fn face_layer(block: BlockId, face: Face) -> u32 {
    block
        .def()
        .textures
        .map_or(0, |textures| textures[face.index()].layer())
}

pub fn build_tile(generator: &TerrainGenerator, tile: IVec2) -> LodMesh {
    let origin = tile * TILE_BLOCKS;
    // Клетки плитки с рамкой в одну клетку: стенки по краю смотрят на соседнюю плитку.
    let side = (CELLS + 2) as usize;
    let mut cells = Vec::with_capacity(side * side);
    for cz in -1..=CELLS {
        for cx in -1..=CELLS {
            let x = origin.x + cx * STEP + STEP / 2;
            let z = origin.y + cz * STEP + STEP / 2;
            cells.push(sample(generator, x, z));
        }
    }
    let cell = |cx: i32, cz: i32| cells[((cz + 1) as usize) * side + (cx + 1) as usize];

    let mut mesh = LodMesh::default();
    for cz in 0..CELLS {
        for cx in 0..CELLS {
            let here = cell(cx, cz);
            let min = IVec3::new(origin.x + cx * STEP, 0, origin.y + cz * STEP);
            let max = min + IVec3::new(STEP, 0, STEP);
            let top = here.top;
            let (x0, z0, x1, z1) = (min.x as f32, min.z as f32, max.x as f32, max.z as f32);

            push_quad(
                &mut mesh,
                [[x0, top, z0], [x0, top, z1], [x1, top, z1], [x1, top, z0]],
                face_layer(here.block, Face::PosY),
                1.0,
            );

            // Стенки к более низким соседям: от их верха до своего.
            let walls = [
                (cell(cx + 1, cz), Face::PosX, [[x1, z1], [x1, z0]]),
                (cell(cx - 1, cz), Face::NegX, [[x0, z0], [x0, z1]]),
                (cell(cx, cz + 1), Face::PosZ, [[x0, z1], [x1, z1]]),
                (cell(cx, cz - 1), Face::NegZ, [[x1, z0], [x0, z0]]),
            ];
            for (neighbor, face, [[ax, az], [bx, bz]]) in walls {
                if neighbor.top >= here.top {
                    continue;
                }
                let bottom = neighbor.top;
                let shade = if matches!(face, Face::PosX | Face::NegX) {
                    0.6
                } else {
                    0.8
                };
                push_quad(
                    &mut mesh,
                    [
                        [ax, top, az],
                        [ax, bottom, az],
                        [bx, bottom, bz],
                        [bx, top, bz],
                    ],
                    face_layer(here.block, face),
                    shade,
                );
            }
        }
    }

    for tree in generator.tree_boxes(origin, origin + IVec2::splat(TILE_BLOCKS)) {
        let (low, high) = tree.trunk;
        push_box(
            &mut mesh,
            low.as_vec3().to_array(),
            high.as_vec3().to_array(),
            tree.wood,
        );
        if let Some((low, high, leaves)) = tree.crown {
            let (low, high) = (low.as_vec3(), high.as_vec3());
            let center = (low + high) * 0.5;
            let half = ((high - low) * 0.5 * CROWN_SHRINK).max(glam::Vec3::splat(0.5));
            push_box(
                &mut mesh,
                (center - half).to_array(),
                (center + half).to_array(),
                leaves,
            );
        }
    }
    mesh
}

/// Коробка из шести граней с текстурами блока `block` (верх — его верхняя текстура).
fn push_box(mesh: &mut LodMesh, min: [f32; 3], max: [f32; 3], block: BlockId) {
    let [x0, y0, z0] = min;
    let [x1, y1, z1] = max;
    let faces = [
        (
            Face::PosY,
            1.0,
            [[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]],
        ),
        (
            Face::NegY,
            0.5,
            [[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]],
        ),
        (
            Face::PosX,
            0.6,
            [[x1, y1, z1], [x1, y0, z1], [x1, y0, z0], [x1, y1, z0]],
        ),
        (
            Face::NegX,
            0.6,
            [[x0, y1, z0], [x0, y0, z0], [x0, y0, z1], [x0, y1, z1]],
        ),
        (
            Face::PosZ,
            0.8,
            [[x0, y1, z1], [x0, y0, z1], [x1, y0, z1], [x1, y1, z1]],
        ),
        (
            Face::NegZ,
            0.8,
            [[x1, y1, z0], [x1, y0, z0], [x0, y0, z0], [x0, y1, z0]],
        ),
    ];
    for (face, shade, corners) in faces {
        push_quad(mesh, corners, face_layer(block, face), shade);
    }
}

fn push_quad(mesh: &mut LodMesh, corners: [[f32; 3]; 4], layer: u32, shade: f32) {
    let base = mesh.vertices.len() as u16;
    mesh.vertices.extend(corners.map(|position| LodVertex {
        position,
        layer,
        shade,
    }));
    mesh.indices
        .extend([0, 1, 2, 0, 2, 3].map(|offset| base + offset));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_covers_its_area_with_tops_and_fits_u16() {
        let generator = TerrainGenerator::new(42);
        for tile in [IVec2::ZERO, IVec2::new(-7, 12)] {
            let mesh = build_tile(&generator, tile);
            assert!(mesh.vertices.len() < u16::MAX as usize);
            // Каждая клетка даёт хотя бы верхнюю грань.
            assert!(mesh.indices.len() >= (CELLS * CELLS * 6) as usize);

            // Кроны деревьев у края выступают за плитку не дальше, чем деревья вблизи.
            let origin = (tile * TILE_BLOCKS).as_vec2();
            let reach = 10.0;
            for vertex in &mesh.vertices {
                let [x, _, z] = vertex.position;
                assert!((origin.x - reach..=origin.x + TILE_BLOCKS as f32 + reach).contains(&x));
                assert!((origin.y - reach..=origin.y + TILE_BLOCKS as f32 + reach).contains(&z));
            }
        }
        assert_eq!(tile_of(IVec2::new(-1, 4)), IVec2::new(-1, 1));
    }
}

#[cfg(test)]
mod bench {
    use super::*;

    /// Время построения плитки с деревьями: `cargo test --release bench_lod_tile -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_lod_tile() {
        let generator = TerrainGenerator::new(42);
        let started = std::time::Instant::now();
        let mut vertices = 0;
        for i in 0..32 {
            vertices += build_tile(&generator, IVec2::new(i % 8 - 4, i / 8 - 2))
                .vertices
                .len();
        }
        crate::bench::report_time(
            "плитка дальнего рельефа",
            started.elapsed() / 32,
            std::time::Duration::from_millis(6),
        );
        println!("вершин на плитку в среднем {}", vertices / 32);
    }
}
