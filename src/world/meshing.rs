use glam::{IVec3, UVec3};

use super::{
    World,
    block::{BlockId, Face, RenderLayer},
    chunk::{CHUNK_SIZE, ChunkPos},
};

/// Упакованная вершина меша блоков, 8 байт.
///
/// `packed`: биты 0–14 — позиция x, y, z внутри чанка (по 5 бит, 0..=16),
/// 15–24 — UV u, v в размерах блока (по 5 бит, 0..=16), 25–27 — сторона (`Face::index`).
/// `layer` — слой texture array. Раскладка должна совпадать с распаковкой в `block.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct BlockVertex {
    pub packed: u32,
    pub layer: u32,
}

impl BlockVertex {
    fn new(position: UVec3, uv: [u32; 2], face: Face, layer: u32) -> Self {
        debug_assert!(position.max_element() <= CHUNK_SIZE as u32);
        debug_assert!(uv[0] <= CHUNK_SIZE as u32 && uv[1] <= CHUNK_SIZE as u32);
        Self {
            packed: position.x
                | position.y << 5
                | position.z << 10
                | uv[0] << 15
                | uv[1] << 20
                | (face.index() as u32) << 25,
            layer,
        }
    }

    #[cfg(test)]
    fn position(self) -> UVec3 {
        UVec3::new(
            self.packed & 31,
            (self.packed >> 5) & 31,
            (self.packed >> 10) & 31,
        )
    }

    #[cfg(test)]
    fn uv(self) -> [u32; 2] {
        [(self.packed >> 15) & 31, (self.packed >> 20) & 31]
    }

    #[cfg(test)]
    fn face(self) -> usize {
        ((self.packed >> 25) & 7) as usize
    }
}

/// Индексы `u16` достаточно: даже в худшем случае (шахматный порядок блоков)
/// в чанке не больше 16³ / 2 · 6 граней · 4 вершины = 49 152 вершин.
#[derive(Default)]
pub struct MeshData {
    pub vertices: Vec<BlockVertex>,
    pub indices: Vec<u16>,
}

/// Меш чанка, разделённый по проходам отрисовки.
#[derive(Default)]
pub struct ChunkMesh {
    pub opaque: MeshData,
    pub translucent: MeshData,
}

const PADDED_SIZE: usize = CHUNK_SIZE + 2;

/// Блоки чанка с рамкой в один блок из всех 26 соседей.
/// Самодостаточная копия данных: мешинг не обращается к `World` и идёт в рабочем потоке.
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
    fn get(&self, pos: IVec3) -> BlockId {
        let (x, y, z) = (
            (pos.x + 1) as usize,
            (pos.y + 1) as usize,
            (pos.z + 1) as usize,
        );
        self.blocks[(y * PADDED_SIZE + z) * PADDED_SIZE + x]
    }
}

/// Углы грани единичного куба против часовой стрелки, если смотреть снаружи:
/// нижний-левый, нижний-правый, верхний-правый, верхний-левый в координатах текстуры.
const FACE_CORNERS: [[[u32; 3]; 4]; 6] = [
    // PosX
    [[1, 0, 1], [1, 0, 0], [1, 1, 0], [1, 1, 1]],
    // NegX
    [[0, 0, 0], [0, 0, 1], [0, 1, 1], [0, 1, 0]],
    // PosY
    [[0, 1, 1], [1, 1, 1], [1, 1, 0], [0, 1, 0]],
    // NegY
    [[0, 0, 0], [1, 0, 0], [1, 0, 1], [0, 0, 1]],
    // PosZ
    [[0, 0, 1], [1, 0, 1], [1, 1, 1], [0, 1, 1]],
    // NegZ
    [[1, 0, 0], [0, 0, 0], [0, 1, 0], [1, 1, 0]],
];

const CORNER_UVS: [[u32; 2]; 4] = [[0, 1], [1, 1], [1, 0], [0, 0]];

/// Оси, вдоль которых на каждой стороне растут u и v текстуры (следует из `FACE_CORNERS`).
/// Они же — оси двумерной маски при жадном объединении граней.
const FACE_UV_AXES: [(usize, usize); 6] = [(2, 1), (2, 1), (0, 2), (0, 2), (0, 1), (0, 1)];

/// Что должно совпадать у соседних граней, чтобы их можно было слить в один прямоугольник.
#[derive(Clone, Copy, PartialEq, Eq)]
struct FaceKey {
    layer: u32,
    translucent: bool,
}

/// Грань `face` блока `cell` видна, если её не закрывает непрозрачный сосед
/// или такой же блок (вода рядом с водой).
fn visible_face(neighborhood: &ChunkNeighborhood, cell: IVec3, face: Face) -> Option<FaceKey> {
    let block = neighborhood.get(cell);
    let def = block.def();
    let textures = def.textures?;

    let neighbor = neighborhood.get(cell + IVec3::from(face.normal()));
    if neighbor.is_opaque() || neighbor == block {
        return None;
    }

    Some(FaceKey {
        layer: textures[face.index()].layer(),
        translucent: def.layer == RenderLayer::Translucent,
    })
}

/// Строит меш чанка жадным объединением: для каждой стороны и каждого слоя вдоль её нормали
/// собирается маска видимых граней, и совпадающие соседние грани сливаются в прямоугольники.
pub fn build_chunk_mesh(neighborhood: &ChunkNeighborhood) -> ChunkMesh {
    const SIZE: usize = CHUNK_SIZE;
    let mut mesh = ChunkMesh::default();
    let mut mask = [None::<FaceKey>; SIZE * SIZE];

    for face in Face::ALL {
        let normal_axis = face.axis();
        let (u_axis, v_axis) = FACE_UV_AXES[face.index()];

        for depth in 0..SIZE {
            for v in 0..SIZE {
                for u in 0..SIZE {
                    let mut cell = IVec3::ZERO;
                    cell[normal_axis] = depth as i32;
                    cell[u_axis] = u as i32;
                    cell[v_axis] = v as i32;
                    mask[v * SIZE + u] = visible_face(neighborhood, cell, face);
                }
            }

            for v in 0..SIZE {
                let mut u = 0;
                while u < SIZE {
                    let Some(key) = mask[v * SIZE + u] else {
                        u += 1;
                        continue;
                    };

                    let mut width = 1;
                    while u + width < SIZE && mask[v * SIZE + u + width] == Some(key) {
                        width += 1;
                    }

                    let mut height = 1;
                    while v + height < SIZE
                        && (0..width).all(|du| mask[(v + height) * SIZE + u + du] == Some(key))
                    {
                        height += 1;
                    }

                    for dv in 0..height {
                        mask[(v + dv) * SIZE + u..(v + dv) * SIZE + u + width].fill(None);
                    }

                    let mut origin = UVec3::ZERO;
                    origin[normal_axis] = depth as u32;
                    origin[u_axis] = u as u32;
                    origin[v_axis] = v as u32;
                    let mut extent = UVec3::ONE;
                    extent[u_axis] = width as u32;
                    extent[v_axis] = height as u32;

                    let target = if key.translucent {
                        &mut mesh.translucent
                    } else {
                        &mut mesh.opaque
                    };
                    target.push_quad(origin, extent, face, key.layer);

                    u += width;
                }
            }
        }
    }

    mesh
}

impl MeshData {
    /// Прямоугольник грани: `origin` — минимальный угол ячеек, `extent` — размер в блоках
    /// (по оси нормали всегда 1). UV растут вместе с размером, текстура повторяется по блокам.
    fn push_quad(&mut self, origin: UVec3, extent: UVec3, face: Face, layer: u32) {
        let base = self.vertices.len() as u16;
        let (u_axis, v_axis) = FACE_UV_AXES[face.index()];

        for (corner, [cu, cv]) in FACE_CORNERS[face.index()].iter().zip(CORNER_UVS) {
            let position = origin + UVec3::from(*corner) * extent;
            let uv = [cu * extent[u_axis], cv * extent[v_axis]];
            self.vertices
                .push(BlockVertex::new(position, uv, face, layer));
        }

        self.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn quads(mesh: &MeshData) -> usize {
        assert_eq!(mesh.vertices.len() * 6, mesh.indices.len() * 4);
        mesh.indices.len() / 6
    }

    fn quad_count(world: &World, chunk: IVec3) -> usize {
        let mesh = build_chunk_mesh(&ChunkNeighborhood::gather(world, ChunkPos(chunk)));
        quads(&mesh.opaque) + quads(&mesh.translucent)
    }

    #[test]
    fn missing_chunk_has_no_faces() {
        assert_eq!(quad_count(&World::default(), IVec3::ZERO), 0);
    }

    #[test]
    fn single_block_has_six_faces() {
        let mut world = World::default();
        world.set_block(IVec3::new(3, 4, 5), BlockId::STONE);
        assert_eq!(quad_count(&world, IVec3::ZERO), 6);
    }

    #[test]
    fn different_neighbors_cull_shared_face_but_do_not_merge() {
        let mut world = World::default();
        world.set_block(IVec3::new(3, 4, 5), BlockId::STONE);
        world.set_block(IVec3::new(4, 4, 5), BlockId::DIRT);
        assert_eq!(quad_count(&world, IVec3::ZERO), 10);
    }

    #[test]
    fn equal_neighbors_merge_into_one_quad_per_side() {
        let mut world = World::default();
        for x in 2..7 {
            world.set_block(IVec3::new(x, 4, 5), BlockId::STONE);
        }
        assert_eq!(quad_count(&world, IVec3::ZERO), 6);
    }

    #[test]
    fn shared_face_across_chunk_border_is_culled() {
        let mut world = World::default();
        world.set_block(IVec3::new(15, 4, 5), BlockId::STONE);
        world.set_block(IVec3::new(16, 4, 5), BlockId::DIRT);
        assert_eq!(quad_count(&world, IVec3::ZERO), 5);
        assert_eq!(quad_count(&world, IVec3::X), 5);
    }

    #[test]
    fn water_goes_to_translucent_mesh_and_merges_with_water() {
        let mut world = World::default();
        world.set_block(IVec3::new(3, 4, 5), BlockId::WATER);
        world.set_block(IVec3::new(4, 4, 5), BlockId::WATER);
        world.set_block(IVec3::new(3, 3, 5), BlockId::SAND);

        let mesh = build_chunk_mesh(&ChunkNeighborhood::gather(&world, ChunkPos(IVec3::ZERO)));
        // Вода 2×1: верх, ±Z — по одному слитому прямоугольнику, два торца по X,
        // низ — только под второй клеткой (под первой песок).
        assert_eq!(quads(&mesh.translucent), 6);
        // Песок под водой виден через неё: все 6 граней.
        assert_eq!(quads(&mesh.opaque), 6);
    }

    #[test]
    fn neighborhood_reads_negative_neighbor() {
        let mut world = World::default();
        world.set_block(IVec3::new(0, 16, 0), BlockId::STONE);
        world.set_block(IVec3::new(-1, 15, -1), BlockId::DIRT);
        let neighborhood = ChunkNeighborhood::gather(&world, ChunkPos(IVec3::Y));
        assert_eq!(neighborhood.get(IVec3::ZERO), BlockId::STONE);
        assert_eq!(neighborhood.get(IVec3::NEG_ONE), BlockId::DIRT);
    }

    #[test]
    fn solid_chunk_is_six_quads() {
        let mut world = World::default();
        for y in 0..16 {
            for z in 0..16 {
                for x in 0..16 {
                    world.set_block(IVec3::new(x, y, z), BlockId::STONE);
                }
            }
        }
        assert_eq!(quad_count(&world, IVec3::ZERO), 6);
    }

    #[test]
    fn vertex_packing_round_trips() {
        let vertex = BlockVertex::new(UVec3::new(16, 0, 9), [16, 3], Face::NegZ, 7);
        assert_eq!(vertex.position(), UVec3::new(16, 0, 9));
        assert_eq!(vertex.uv(), [16, 3]);
        assert_eq!(vertex.face(), Face::NegZ.index());
        assert_eq!(vertex.layer, 7);
    }

    #[test]
    fn faces_wind_counter_clockwise_from_outside() {
        for face in Face::ALL {
            let [a, b, c, _] =
                FACE_CORNERS[face.index()].map(|corner| UVec3::from(corner).as_vec3());
            let normal = (b - a).cross(c - a).normalize();
            assert_eq!(normal, IVec3::from(face.normal()).as_vec3(), "{face:?}");
        }
    }

    #[test]
    fn uv_axes_match_face_corners() {
        for face in Face::ALL {
            let [bl, br, tr, _] = FACE_CORNERS[face.index()].map(UVec3::from);
            let differing_axis = |a: UVec3, b: UVec3| (0..3).find(|&i| a[i] != b[i]).unwrap();
            assert_eq!(
                FACE_UV_AXES[face.index()],
                (differing_axis(bl, br), differing_axis(br, tr)),
                "{face:?}"
            );
            assert_ne!(FACE_UV_AXES[face.index()].0, face.axis());
            assert_ne!(FACE_UV_AXES[face.index()].1, face.axis());
        }
    }

    /// На случайном чанке жадный мешер должен покрыть ровно ту же площадь граней каждой стороны
    /// и текстуры, что и наивный подсчёт видимых граней, а UV — совпадать с размерами прямоугольников.
    #[test]
    fn greedy_mesh_covers_same_area_as_naive_faces() {
        let palette = [
            BlockId::AIR,
            BlockId::AIR,
            BlockId::STONE,
            BlockId::DIRT,
            BlockId::GRASS,
            BlockId::WATER,
        ];
        let mut world = World::default();
        let mut state = 0x2545_f491_u32;
        for y in 0..16 {
            for z in 0..16 {
                for x in 0..16 {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    let block = palette[(state % palette.len() as u32) as usize];
                    world.set_block(IVec3::new(x, y, z), block);
                }
            }
        }
        let neighborhood = ChunkNeighborhood::gather(&world, ChunkPos(IVec3::ZERO));

        let mut expected: HashMap<(usize, u32), u32> = HashMap::new();
        for y in 0..16 {
            for z in 0..16 {
                for x in 0..16 {
                    for face in Face::ALL {
                        if let Some(key) = visible_face(&neighborhood, IVec3::new(x, y, z), face) {
                            *expected.entry((face.index(), key.layer)).or_default() += 1;
                        }
                    }
                }
            }
        }

        let mesh = build_chunk_mesh(&neighborhood);
        let mut actual: HashMap<(usize, u32), u32> = HashMap::new();
        for part in [&mesh.opaque, &mesh.translucent] {
            for quad in part.vertices.chunks(4) {
                let face = quad[0].face();
                let (u_axis, v_axis) = FACE_UV_AXES[face];
                let (min, max) = quad.iter().fold((UVec3::MAX, UVec3::ZERO), |(lo, hi), v| {
                    (lo.min(v.position()), hi.max(v.position()))
                });
                let size = max - min;
                assert_eq!(size[face_axis(face)], 0, "грань должна быть плоской");

                let max_uv = quad.iter().fold([0, 0], |[mu, mv], v| {
                    let [u, vv] = v.uv();
                    [mu.max(u), mv.max(vv)]
                });
                assert_eq!(max_uv, [size[u_axis], size[v_axis]]);

                *actual.entry((face, quad[0].layer)).or_default() += size[u_axis] * size[v_axis];
            }
        }

        assert_eq!(actual, expected);
    }

    fn face_axis(index: usize) -> usize {
        Face::ALL[index].axis()
    }
}
