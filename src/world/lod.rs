//! Дальний рельеф (LOD): грубые плитки поверхности за пределами загруженных чанков.
//!
//! Уровни детализации: плитка уровня `level` — квадрат из `CELLS × CELLS` клеток со стороной
//! `4 << level` блоков (на уровне 0 — 4 × 4 столбца). Каждый следующий уровень вдвое грубее
//! и лежит в своём кольце до `LEVEL_RADII` — клетка на экране остаётся примерно одного размера.
//! Плитки уровня — узлы квадродерева (`streaming::lod`): они не перекрываются, а щели на
//! стыке уровней закрывают «юбки» по краю плитки.
//! Высота и верхний блок клетки берутся из чистых функций генератора, поэтому
//! плитки не зависят от загруженных чанков (и не видят правок игрока — издалека их не видно).
//! Клетка — «столбик»: верхняя грань и стенки к более низким соседям, как у блоков.
//! Деревья — настоящие (те же клетки и породы, что вблизи), упрощённые до двух коробок:
//! ствол и крона по габаритам чертежа; на самом грубом уровне их нет — они мельче клетки.

use glam::{IVec2, IVec3};

use super::{
    block::{BlockId, Face},
    chunk::CHUNK_SIZE,
    generation::TerrainGenerator,
};

/// Число уровней детализации.
pub const LEVELS: usize = 3;
/// Внешний радиус кольца каждого уровня, в столбцах (чанках) от центра загрузки.
pub const LEVEL_RADII: [i32; LEVELS] = [64, 128, 256];
/// Клеток вдоль стороны плитки (на любом уровне).
const CELLS: i32 = 16;
/// Сторона клетки нулевого уровня в блоках.
const BASE_STEP: i32 = 4;
/// Уровни, на которых рисуются деревья.
const TREE_LEVELS: u8 = 2;
/// Крона дерева вдали — коробка чуть меньше габаритов листвы: у настоящей кроны край рыхлый.
const CROWN_SHRINK: f32 = 0.8;

/// Плитка дальнего рельефа: уровень детализации и позиция в сетке плиток этого уровня.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LodTile {
    pub level: u8,
    pub pos: IVec2,
}

impl LodTile {
    /// Сторона клетки в блоках.
    pub fn step(self) -> i32 {
        BASE_STEP << self.level
    }

    /// Сторона плитки в блоках.
    pub fn blocks(self) -> i32 {
        Self::blocks_at(self.level)
    }

    pub fn blocks_at(level: u8) -> i32 {
        (CELLS * BASE_STEP) << level
    }

    /// Угол плитки (x, z) в блоках.
    pub fn origin(self) -> IVec2 {
        self.pos * self.blocks()
    }

    /// Столбец в середине плитки.
    pub fn center_column(self) -> IVec2 {
        (self.origin() + IVec2::splat(self.blocks() / 2))
            .div_euclid(IVec2::splat(CHUNK_SIZE as i32))
    }

    /// Четыре плитки предыдущего (более подробного) уровня, из которых состоит эта.
    pub fn children(self) -> [Self; 4] {
        let level = self.level - 1;
        [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(x, z)| Self {
            level,
            pos: self.pos * 2 + IVec2::new(x, z),
        })
    }

    /// Плитка уровня `level`, в которой лежит блок (x, z).
    pub fn containing(level: u8, block: IVec2) -> Self {
        Self {
            level,
            pos: block.div_euclid(IVec2::splat(Self::blocks_at(level))),
        }
    }
}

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

pub fn build_tile(generator: &TerrainGenerator, tile: LodTile) -> LodMesh {
    let origin = tile.origin();
    let step = tile.step();
    // Клетки плитки с рамкой в одну клетку: стенки по краю смотрят на соседнюю плитку.
    let side = (CELLS + 2) as usize;
    let mut cells = Vec::with_capacity(side * side);
    for cz in -1..=CELLS {
        for cx in -1..=CELLS {
            let x = origin.x + cx * step + step / 2;
            let z = origin.y + cz * step + step / 2;
            cells.push(sample(generator, x, z));
        }
    }
    let cell = |cx: i32, cz: i32| cells[((cz + 1) as usize) * side + (cx + 1) as usize];

    let mut mesh = LodMesh::default();
    for cz in 0..CELLS {
        for cx in 0..CELLS {
            let here = cell(cx, cz);
            let min = IVec3::new(origin.x + cx * step, 0, origin.y + cz * step);
            let max = min + IVec3::new(step, 0, step);
            let top = here.top;
            let (x0, z0, x1, z1) = (min.x as f32, min.z as f32, max.x as f32, max.z as f32);

            push_quad(
                &mut mesh,
                [[x0, top, z0], [x0, top, z1], [x1, top, z1], [x1, top, z0]],
                face_layer(here.block, Face::PosY),
                1.0,
            );

            // Стенки к более низким соседям: от их верха до своего. На краю плитки — «юбка»
            // глубже соседа на клетку: соседняя плитка другого уровня может лежать ниже.
            let walls = [
                (
                    cx + 1 == CELLS,
                    cell(cx + 1, cz),
                    Face::PosX,
                    [[x1, z1], [x1, z0]],
                ),
                (cx == 0, cell(cx - 1, cz), Face::NegX, [[x0, z0], [x0, z1]]),
                (
                    cz + 1 == CELLS,
                    cell(cx, cz + 1),
                    Face::PosZ,
                    [[x0, z1], [x1, z1]],
                ),
                (cz == 0, cell(cx, cz - 1), Face::NegZ, [[x1, z0], [x0, z0]]),
            ];
            for (edge, neighbor, face, [[ax, az], [bx, bz]]) in walls {
                let bottom = if edge {
                    neighbor.top.min(top) - step as f32
                } else if neighbor.top < top {
                    neighbor.top
                } else {
                    continue;
                };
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

    if tile.level >= TREE_LEVELS {
        return mesh;
    }
    for tree in generator.tree_boxes(origin, origin + IVec2::splat(tile.blocks())) {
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
        for level in 0..LEVELS as u8 {
            for pos in [IVec2::ZERO, IVec2::new(-7, 12)] {
                let tile = LodTile { level, pos };
                let mesh = build_tile(&generator, tile);
                assert!(mesh.vertices.len() < u16::MAX as usize);
                // Каждая клетка даёт хотя бы верхнюю грань.
                assert!(mesh.indices.len() >= (CELLS * CELLS * 6) as usize);

                // Кроны деревьев у края выступают за плитку не дальше, чем деревья вблизи.
                let origin = tile.origin().as_vec2();
                let (reach, size) = (10.0, tile.blocks() as f32);
                for vertex in &mesh.vertices {
                    let [x, _, z] = vertex.position;
                    assert!((origin.x - reach..=origin.x + size + reach).contains(&x));
                    assert!((origin.y - reach..=origin.y + size + reach).contains(&z));
                }
            }
        }
        let tile = LodTile::containing(1, IVec2::new(-1, 130));
        assert_eq!(tile.pos, IVec2::new(-1, 1));
        assert_eq!(tile.center_column(), IVec2::new(-4, 12));
    }
}

#[cfg(test)]
mod bench {
    use super::*;

    /// Время построения плитки каждого уровня:
    /// `cargo test --release bench_lod_tile -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_lod_tile() {
        let generator = TerrainGenerator::new(42);
        for level in 0..LEVELS as u8 {
            let started = std::time::Instant::now();
            let mut vertices = 0;
            for i in 0..32 {
                let pos = IVec2::new(i % 8 - 4, i / 8 - 2);
                vertices += build_tile(&generator, LodTile { level, pos })
                    .vertices
                    .len();
            }
            crate::bench::report_time(
                &format!("плитка дальнего рельефа, уровень {level}"),
                started.elapsed() / 32,
                std::time::Duration::from_millis(6),
            );
            println!("вершин на плитку в среднем {}", vertices / 32);
        }
    }
}
