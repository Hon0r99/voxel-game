use glam::IVec3;

use super::{
    World,
    block::{BlockId, Face},
    chunk::{CHUNK_SIZE, ChunkPos},
};

/// Вершина меша блоков в том виде, в котором она уходит на GPU.
/// Позиция локальная внутри чанка; смещение чанка передаётся отдельно.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct BlockVertex {
    pub position: [f32; 3],
    /// Координаты в размерах блока: при `Repeat`-адресации крупная грань
    /// (после greedy meshing) получит повторяющуюся текстуру.
    pub uv: [f32; 2],
    pub layer: u32,
    pub shade: f32,
}

#[derive(Default)]
pub struct MeshData {
    pub vertices: Vec<BlockVertex>,
    pub indices: Vec<u32>,
}

const PADDED_SIZE: usize = CHUNK_SIZE + 2;

/// Блоки чанка с рамкой в один блок из всех 26 соседей.
/// Самодостаточная копия данных: мешинг не обращается к `World` и позже сможет идти в рабочем потоке.
pub struct ChunkNeighborhood {
    blocks: Box<[BlockId]>,
}

impl ChunkNeighborhood {
    pub fn gather(world: &World, pos: ChunkPos) -> Self {
        // Индекс соседа: (z + 1) * 9 + (y + 1) * 3 + (x + 1) для смещений -1..=1.
        let neighbors: [_; 27] = std::array::from_fn(|i| {
            let i = i as i32;
            let offset = IVec3::new(i % 3, i / 3 % 3, i / 9) - IVec3::ONE;
            world.chunk(pos.offset(offset))
        });

        let mut blocks = vec![BlockId::AIR; PADDED_SIZE.pow(3)];
        let size = IVec3::splat(CHUNK_SIZE as i32);

        for py in 0..PADDED_SIZE {
            for pz in 0..PADDED_SIZE {
                for px in 0..PADDED_SIZE {
                    let local = IVec3::new(px as i32, py as i32, pz as i32) - IVec3::ONE;
                    let chunk_offset = local.div_euclid(size) + IVec3::ONE;
                    let neighbor = neighbors
                        [(chunk_offset.z * 9 + chunk_offset.y * 3 + chunk_offset.x) as usize];

                    if let Some(chunk) = neighbor {
                        blocks[(py * PADDED_SIZE + pz) * PADDED_SIZE + px] =
                            chunk.get_local(local.rem_euclid(size));
                    }
                }
            }
        }

        Self {
            blocks: blocks.into_boxed_slice(),
        }
    }

    /// Координаты от `-1` до `CHUNK_SIZE` включительно.
    #[inline]
    fn get(&self, x: i32, y: i32, z: i32) -> BlockId {
        let (x, y, z) = ((x + 1) as usize, (y + 1) as usize, (z + 1) as usize);
        self.blocks[(y * PADDED_SIZE + z) * PADDED_SIZE + x]
    }
}

/// Углы грани единичного куба против часовой стрелки, если смотреть снаружи:
/// нижний-левый, нижний-правый, верхний-правый, верхний-левый в координатах текстуры.
const FACE_CORNERS: [[[f32; 3]; 4]; 6] = [
    // PosX
    [
        [1.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [1.0, 1.0, 1.0],
    ],
    // NegX
    [
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 1.0, 1.0],
        [0.0, 1.0, 0.0],
    ],
    // PosY
    [
        [0.0, 1.0, 1.0],
        [1.0, 1.0, 1.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ],
    // NegY
    [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
    ],
    // PosZ
    [
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 1.0],
        [1.0, 1.0, 1.0],
        [0.0, 1.0, 1.0],
    ],
    // NegZ
    [
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 1.0, 0.0],
    ],
];

const CORNER_UVS: [[f32; 2]; 4] = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];

/// Постоянное затенение сторон, как в классическом Minecraft.
const FACE_SHADE: [f32; 6] = [0.6, 0.6, 1.0, 0.5, 0.8, 0.8];

/// Строит меш чанка: только грани, не закрытые соседним непрозрачным блоком,
/// в том числе из соседних чанков.
pub fn build_chunk_mesh(neighborhood: &ChunkNeighborhood) -> MeshData {
    let mut mesh = MeshData::default();
    let size = CHUNK_SIZE as i32;

    for y in 0..size {
        for z in 0..size {
            for x in 0..size {
                let Some(textures) = neighborhood.get(x, y, z).def().textures else {
                    continue;
                };

                for face in Face::ALL {
                    let [dx, dy, dz] = face.normal();
                    if neighborhood.get(x + dx, y + dy, z + dz).is_opaque() {
                        continue;
                    }

                    let origin = [x as f32, y as f32, z as f32];
                    mesh.push_face(origin, face, textures[face.index()].layer());
                }
            }
        }
    }

    mesh
}

impl MeshData {
    fn push_face(&mut self, origin: [f32; 3], face: Face, layer: u32) {
        let base = self.vertices.len() as u32;

        for (corner, uv) in FACE_CORNERS[face.index()].iter().zip(CORNER_UVS) {
            self.vertices.push(BlockVertex {
                position: [
                    origin[0] + corner[0],
                    origin[1] + corner[1],
                    origin[2] + corner[2],
                ],
                uv,
                layer,
                shade: FACE_SHADE[face.index()],
            });
        }

        self.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face_count(world: &World, chunk: IVec3) -> usize {
        let mesh = build_chunk_mesh(&ChunkNeighborhood::gather(world, ChunkPos(chunk)));
        assert_eq!(mesh.vertices.len() * 6, mesh.indices.len() * 4);
        mesh.indices.len() / 6
    }

    #[test]
    fn missing_chunk_has_no_faces() {
        assert_eq!(face_count(&World::default(), IVec3::ZERO), 0);
    }

    #[test]
    fn single_block_has_six_faces() {
        let mut world = World::default();
        world.set_block(IVec3::new(3, 4, 5), BlockId::STONE);
        assert_eq!(face_count(&world, IVec3::ZERO), 6);
    }

    #[test]
    fn shared_face_between_neighbors_is_culled() {
        let mut world = World::default();
        world.set_block(IVec3::new(3, 4, 5), BlockId::STONE);
        world.set_block(IVec3::new(4, 4, 5), BlockId::DIRT);
        assert_eq!(face_count(&world, IVec3::ZERO), 10);
    }

    #[test]
    fn shared_face_across_chunk_border_is_culled() {
        let mut world = World::default();
        world.set_block(IVec3::new(15, 4, 5), BlockId::STONE);
        world.set_block(IVec3::new(16, 4, 5), BlockId::DIRT);
        assert_eq!(face_count(&world, IVec3::ZERO), 5);
        assert_eq!(face_count(&world, IVec3::X), 5);
    }

    #[test]
    fn neighborhood_reads_negative_neighbor() {
        let mut world = World::default();
        world.set_block(IVec3::new(0, 0, 0), BlockId::STONE);
        world.set_block(IVec3::new(-1, -1, -1), BlockId::DIRT);
        let neighborhood = ChunkNeighborhood::gather(&world, ChunkPos(IVec3::ZERO));
        assert_eq!(neighborhood.get(0, 0, 0), BlockId::STONE);
        assert_eq!(neighborhood.get(-1, -1, -1), BlockId::DIRT);
    }

    #[test]
    fn solid_chunk_has_only_outer_faces() {
        let mut world = World::default();
        for y in 0..16 {
            for z in 0..16 {
                for x in 0..16 {
                    world.set_block(IVec3::new(x, y, z), BlockId::STONE);
                }
            }
        }
        assert_eq!(face_count(&world, IVec3::ZERO), 6 * CHUNK_SIZE * CHUNK_SIZE);
    }

    #[test]
    fn faces_wind_counter_clockwise_from_outside() {
        for face in Face::ALL {
            let [a, b, c, _] = FACE_CORNERS[face.index()].map(glam::Vec3::from);
            let normal = (b - a).cross(c - a).normalize();
            let [nx, ny, nz] = face.normal();
            assert_eq!(
                normal,
                glam::Vec3::new(nx as f32, ny as f32, nz as f32),
                "{face:?}"
            );
        }
    }
}
