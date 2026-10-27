use std::sync::{Arc, LazyLock};

use glam::{IVec3, UVec3};

use super::{
    MIN_CHUNK_Y, World,
    block::{BlockId, BlockShape, Face, Facing, RenderLayer, TextureId},
    chunk::{CHUNK_SIZE, Chunk, ChunkPos},
    lighting::{self, ColumnLight},
    pixel_plate::{PLATE_SIZE, PixelMask, PixelMasks, PlateQuad, PlateSide, pixel_plate},
    shape::{self, Cuboid},
    visibility::ChunkVisibility,
};

/// Доли блока в координатах вершин: формы блоков (полублоки, тонкие стволы) задаются
/// с точностью 1/16.
pub const SUB: u32 = 16;

/// Сдвиг координат вершины: в упаковке они неотрицательны (см. `block.wgsl`).
const POSITION_BIAS: i32 = SUB as i32;

/// Упакованная вершина меша блоков, 12 байт. Координаты и UV — в 1/16 блока (`SUB`).
///
/// `position`: биты 0–26 — x, y, z внутри чанка со сдвигом `POSITION_BIAS` (по 9 бит:
/// растение на полублоке опускается ниже клетки), 27–29 — сторона
/// (`Face::index`, или `CROSS_FACE` для растений-«крестиков»).
/// `uv`: биты 0–9 — u, 10–19 — v (повторение текстуры — по целым блокам), 20–23 — края
/// грани, за которыми такой же блок (`joins`: u = 0, u = 1, v = 0, v = 1) — у стекла там
/// нет рамки; 24–27 и 28–31 — шестнадцатые доли текселя u и v (стенки пиксельных
/// пластин берут цвет из центра пикселя).
/// `lighting`: биты 0–7 — слой texture array, 8–11 — небесный свет вершины (целые уровни
/// 0–15), 12–15 — свет от блоков, 16–17 — затенение AO (0 — нет, 3 — максимальное),
/// 18 — вершина качается на ветру, 19–20 и 21–22 — четверти уровня неба и блоков,
/// 23–26 — ослабление качания в шестнадцатых (у пластины растения — по высоте вершины над
/// основанием: стенки на средней высоте качаются вместе с лицевой стороной).
/// Раскладка должна совпадать с распаковкой в `block.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct BlockVertex {
    pub position: u32,
    pub uv: u32,
    pub lighting: u32,
}

impl BlockVertex {
    /// Та же вершина с маской соединённых краёв грани (`FaceKey::joins`).
    fn with_joins(mut self, joins: u8) -> Self {
        self.uv |= u32::from(joins) << 20;
        self
    }

    /// Та же вершина с дробной частью UV в шестнадцатых текселя (0–15).
    fn with_uv_fraction(mut self, fraction: [u32; 2]) -> Self {
        debug_assert!(fraction[0] < 16 && fraction[1] < 16);
        self.uv |= fraction[0] << 24 | fraction[1] << 28;
        self
    }

    /// Та же вершина с ослаблением качания на `fade` шестнадцатых (0 — в полную силу).
    fn with_sway_fade(mut self, fade: u32) -> Self {
        debug_assert!(fade < 16);
        self.lighting |= fade << 23;
        self
    }

    /// Небесный свет вершины в четвертях уровня (0–60).
    pub fn sky_light(self) -> u32 {
        ((self.lighting >> 8) & 15) << 2 | ((self.lighting >> 19) & 3)
    }

    /// `position` и `uv` — в 1/16 блока.
    fn new(
        position: IVec3,
        uv: [u32; 2],
        face: u32,
        layer: u32,
        corner: CornerLight,
        sway: bool,
    ) -> Self {
        let biased = (position + IVec3::splat(POSITION_BIAS)).as_uvec3();
        debug_assert!(position.min_element() >= -POSITION_BIAS);
        debug_assert!(biased.max_element() < 512);
        debug_assert!(uv[0] < 1024 && uv[1] < 1024);
        debug_assert!(layer <= 0xff);
        Self {
            position: biased.x | biased.y << 9 | biased.z << 18 | face << 27,
            uv: uv[0] | uv[1] << 10,
            lighting: layer
                | (corner.sky as u32 >> 2) << 8
                | (corner.block as u32 >> 2) << 12
                | (corner.occlusion as u32) << 16
                | (sway as u32) << 18
                | (corner.sky as u32 & 3) << 19
                | (corner.block as u32 & 3) << 21,
        }
    }

    /// Позиция в 1/16 блока.
    #[cfg(test)]
    fn position_sub(self) -> UVec3 {
        (IVec3::new(
            (self.position & 511) as i32,
            ((self.position >> 9) & 511) as i32,
            ((self.position >> 18) & 511) as i32,
        ) - IVec3::splat(POSITION_BIAS))
        .as_uvec3()
    }

    /// Позиция в целых блоках (для вершин на границах блоков).
    #[cfg(test)]
    fn position(self) -> UVec3 {
        self.position_sub() / SUB
    }

    /// UV в целых блоках.
    #[cfg(test)]
    fn uv(self) -> [u32; 2] {
        [(self.uv & 1023) / SUB, ((self.uv >> 10) & 1023) / SUB]
    }

    #[cfg(test)]
    fn face(self) -> usize {
        ((self.position >> 27) & 7) as usize
    }

    #[cfg(test)]
    fn layer(self) -> u32 {
        self.lighting & 0xff
    }

    #[cfg(test)]
    fn corner(self) -> CornerLight {
        CornerLight {
            sky: self.sky_light() as u8,
            block: (((self.lighting >> 12) & 15) << 2 | ((self.lighting >> 21) & 3)) as u8,
            occlusion: ((self.lighting >> 16) & 3) as u8,
        }
    }
}

/// Квад сплошной грани куба из жадного мешинга одним описанием, 12 байт (вместо 4 вершин
/// по 12 байт и 6 индексов). Вершины восстанавливает шейдер (`vs_quad` в `block.wgsl`) —
/// ровно такие же, как дал бы `MeshData::push_quad` (`vertices`).
///
/// Слово 0: биты 0–11 — x, y, z угла (по 4 бита, 0–15), 12–14 — сторона, 15–18 — ширина − 1
/// (по оси u стороны), 19–22 — высота − 1 (по оси v), 23 — диагональ разбиения через углы
/// 1 и 3. Слово 1: биты 0–7 — слой текстуры, 8–15 — AO четырёх углов (по 2 бита), 16–31 —
/// небесный свет углов (целые уровни, по 4 бита). Слово 2: биты 0–15 — свет от блоков углов
/// (по 4 бита), 16–23 и 24–31 — четверти уровня неба и блоков углов (по 2 бита).
/// Раскладка должна совпадать с распаковкой в `block.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct PackedQuad(pub [u32; 3]);

impl PackedQuad {
    fn new(origin: UVec3, extent: UVec3, face: Face, key: &FaceKey) -> Self {
        let (u_axis, v_axis) = FACE_UV_AXES[face.index()];
        debug_assert!(origin.max_element() < CHUNK_SIZE as u32);
        debug_assert!(!key.sway && key.layer <= 0xff);
        let mut words = [
            origin.x
                | origin.y << 4
                | origin.z << 8
                | (face.index() as u32) << 12
                | (extent[u_axis] - 1) << 15
                | (extent[v_axis] - 1) << 19
                | (split_through_1_3(&key.corners) as u32) << 23,
            key.layer,
            0,
        ];
        for (corner, light) in key.corners.iter().enumerate() {
            let (sky, block) = (light.sky as u32, light.block as u32);
            words[1] |=
                (light.occlusion as u32) << (8 + 2 * corner) | (sky >> 2) << (16 + 4 * corner);
            words[2] |= (block >> 2) << (4 * corner)
                | (sky & 3) << (16 + 2 * corner)
                | (block & 3) << (24 + 2 * corner);
        }
        Self(words)
    }

    /// Четыре вершины квада и шесть индексов к ним — как у `push_quad` (тесты сверяют с ним
    /// и этой развёрткой — распаковку в `vs_quad`).
    #[cfg(test)]
    pub fn vertices(self) -> ([BlockVertex; 4], [u16; 6]) {
        let [position, lighting, block] = self.0;
        let origin = UVec3::new(position & 15, (position >> 4) & 15, (position >> 8) & 15);
        let face = Face::ALL[((position >> 12) & 7) as usize];
        let (u_axis, v_axis) = FACE_UV_AXES[face.index()];
        let mut extent = UVec3::ONE;
        extent[u_axis] = ((position >> 15) & 15) + 1;
        extent[v_axis] = ((position >> 19) & 15) + 1;
        let corner = |index: usize| CornerLight {
            sky: (((lighting >> (16 + 4 * index)) & 15) << 2 | ((block >> (16 + 2 * index)) & 3))
                as u8,
            block: (((block >> (4 * index)) & 15) << 2 | ((block >> (24 + 2 * index)) & 3)) as u8,
            occlusion: ((lighting >> (8 + 2 * index)) & 3) as u8,
        };
        let vertices = std::array::from_fn(|index| {
            let [cu, cv] = CORNER_UVS[index];
            let corner_position = UVec3::from(FACE_CORNERS[face.index()][index]);
            BlockVertex::new(
                ((origin + corner_position * extent) * SUB).as_ivec3(),
                [cu * extent[u_axis] * SUB, cv * extent[v_axis] * SUB],
                face.index() as u32,
                lighting & 0xff,
                corner(index),
                false,
            )
        });
        (vertices, quad_indices((position >> 23) & 1 == 1))
    }

    /// Есть ли у углов квада небесный свет.
    pub fn has_sky_light(self) -> bool {
        self.0[1] >> 16 != 0 || (self.0[2] >> 16) & 0xff != 0
    }
}

/// Квад делится по диагонали через более светлую пару углов: тогда одиночная тень в углу
/// остаётся треугольником в этом углу, а не тянется полосой через весь квад.
fn split_through_1_3(corners: &[CornerLight; 4]) -> bool {
    let [a, b, c, d] = corners.map(CornerLight::brightness);
    b + d > a + c
}

/// Индексы квада из четырёх вершин; при разбиении через углы 1 и 3 — те же треугольники,
/// что у углов, сдвинутых на один (так `vs_quad` и переворачивает диагональ).
fn quad_indices(through_1_3: bool) -> [u16; 6] {
    if through_1_3 {
        [1, 2, 3, 1, 3, 0]
    } else {
        [0, 1, 2, 0, 2, 3]
    }
}

/// Индексы `u16` достаточно: даже в худшем случае (шахматный порядок блоков)
/// в чанке не больше 16³ / 2 · 6 граней · 4 вершины = 49 152 вершин.
#[derive(Default)]
pub struct MeshData {
    pub vertices: Vec<BlockVertex>,
    pub indices: Vec<u16>,
}

/// Число порций непрозрачного меша: шесть сторон сплошных граней, вырезанное и стенки
/// пиксельных пластин.
pub const OPAQUE_PARTS: usize = 8;
/// Порция граней с альфа-вырезом (листва, растения, стекло) — после сторон.
pub const CUTOUT_PART: usize = 6;
/// Порция стенок пиксельных пластин растений — последняя: в основном проходе и проходе
/// глубины рисуется с вырезанным, в карты теней не идёт (тень формы дают лицевые стороны).
pub const DETAIL_PART: usize = 7;
/// Порядок сторон в непрозрачном меше: по кругу +X, +Y, +Z, −X, −Y, −Z. Видимые из камеры
/// стороны (по одной на ось) чаще всего лежат подряд и рисуются одной отрисовкой.
pub const SIDE_ORDER: [Face; 6] = [
    Face::PosX,
    Face::PosY,
    Face::PosZ,
    Face::NegX,
    Face::NegY,
    Face::NegZ,
];

/// Номер порции сплошных граней стороны `face` (`SIDE_ORDER`).
pub const fn side_part(face: Face) -> usize {
    match face {
        Face::PosX => 0,
        Face::PosY => 1,
        Face::PosZ => 2,
        Face::NegX => 3,
        Face::NegY => 4,
        Face::NegZ => 5,
    }
}

/// Меш чанка, разделённый по проходам отрисовки.
#[derive(Default)]
pub struct ChunkMesh {
    /// Непрозрачное: порции подряд — сплошные грани по сторонам (`SIDE_ORDER`), затем
    /// вырезанное (`CUTOUT_PART`). Границы — в `opaque_parts`.
    pub opaque: MeshData,
    /// Конец каждой порции в `opaque.indices` (начало — конец предыдущей или 0).
    pub opaque_parts: [u32; OPAQUE_PARTS],
    /// Сплошные грани кубов из жадного мешинга — упакованными квадами по сторонам
    /// (`SIDE_ORDER`); в `opaque` остаются формы, листва, растения и стекло.
    pub quads: Vec<PackedQuad>,
    /// Конец квадов каждой стороны в `quads`.
    pub quad_parts: [u32; 6],
    pub translucent: MeshData,
    /// Пучки низкой травы (`BlockShape::Tufts`) — только у чанков рядом с игроком (`DECOR_RADIUS`).
    pub decor: MeshData,
    /// Связность сторон чанка — для отсечения невидимого под землёй.
    pub visibility: ChunkVisibility,
}

/// Радиус травяного декора в чанках по горизонтали от центра загрузки; рендерер рисует
/// его до `DECOR_DISTANCE` блоков, растворяя к краю.
pub const DECOR_RADIUS: i32 = 4;
pub const DECOR_DISTANCE: f32 = (DECOR_RADIUS * CHUNK_SIZE as i32) as f32;

const PADDED_SIZE: usize = CHUNK_SIZE + 2;

/// Признаки блока для мешера (`MESH_FLAGS`): горячие циклы мешинга проверяют бит в маленькой
/// таблице вместо полей `BlockDef`.
const OPAQUE: u8 = 1;
/// Грань строит жадный проход (`visible_face`): куб с текстурой, не листва и не течение
/// ниже клетки.
const GREEDY: u8 = 1 << 1;
/// Листва — пышные грани (`push_leaf_face`).
const FOLIAGE: u8 = 1 << 2;
/// Жидкость или неполная форма — по параллелепипедам и граням течения.
const SHAPED: u8 = 1 << 3;
/// Растение-«крестик» или пламя горящего костра.
const CROSS: u8 = 1 << 4;
/// Пучки травы декора (`build_decor`).
const TUFTS: u8 = 1 << 5;
/// Соединяемое стекло (`TextureId::connects`): рядом с игроком — рама из пикселей.
const FRAMED: u8 = 1 << 6;

/// `MESH_FLAGS` по номеру блока.
static MESH_FLAGS: LazyLock<Box<[u8]>> = LazyLock::new(|| {
    (0..=u16::MAX)
        .map_while(BlockId::from_raw)
        .map(mesh_flags)
        .collect()
});

fn mesh_flags(block: BlockId) -> u8 {
    let def = block.def();
    let textured = def.textures.is_some();
    let cube = matches!(def.shape, BlockShape::Cube);
    let low_liquid = def
        .liquid
        .is_some_and(|liquid| liquid.height(block) < shape::SUB);
    let shaped = matches!(
        def.shape,
        BlockShape::Slab
            | BlockShape::Post { .. }
            | BlockShape::Bed { .. }
            | BlockShape::Fence
            | BlockShape::Ladder { .. }
            | BlockShape::Door { .. }
            | BlockShape::Parts(_)
            | BlockShape::Campfire { .. }
            | BlockShape::Layer { .. }
            | BlockShape::Fixture(_)
            | BlockShape::Trapdoor { .. }
            | BlockShape::Stairs { .. }
    );
    let cross = matches!(
        (def.shape, def.textures),
        (BlockShape::Cross, Some(_)) | (BlockShape::Campfire { lit: true }, _)
    );
    [
        (def.opaque, OPAQUE),
        (textured && cube && !is_foliage(def) && !low_liquid, GREEDY),
        (textured && cube && is_foliage(def), FOLIAGE),
        (def.liquid.is_some() || (textured && shaped), SHAPED),
        (cross, CROSS),
        (matches!(def.shape, BlockShape::Tufts), TUFTS),
        (
            cube && def.textures.is_some_and(|textures| textures[0].connects()),
            FRAMED,
        ),
    ]
    .into_iter()
    .fold(0, |flags, (set, bit)| if set { flags | bit } else { flags })
}

/// У чанка заведомо нет граней: он весь из воздуха или из непрозрачных блоков, закрытых
/// со всех шести сторон непрозрачными слоями соседей (толща камня). Такие чанки не
/// отправляются в мешинг — под землёй их большинство.
pub fn has_no_faces(world: &World, pos: ChunkPos) -> bool {
    let Some(chunk) = world.chunk(pos) else {
        return true;
    };
    if chunk.is_empty() {
        return true;
    }
    chunk.all(BlockId::is_opaque)
        && Face::ALL.into_iter().all(|face| {
            let neighbor = pos.offset(IVec3::from(face.normal()));
            side_is_opaque(world, neighbor, face.opposite())
        })
}

/// Закрыт ли чанк `pos` со стороны `face` непрозрачными блоками целиком.
/// Ниже мира — закрыт (нижние грани бедрока никто не увидит), незагруженный чанк — воздух.
fn side_is_opaque(world: &World, pos: ChunkPos, face: Face) -> bool {
    if pos.0.y < MIN_CHUNK_Y {
        return true;
    }
    let Some(chunk) = world.chunk(pos) else {
        return false;
    };
    if chunk.palette().iter().all(|block| block.is_opaque()) {
        return true;
    }
    let last = CHUNK_SIZE - 1;
    let layer = match face {
        Face::PosX | Face::PosY | Face::PosZ => last,
        Face::NegX | Face::NegY | Face::NegZ => 0,
    };
    (0..CHUNK_SIZE).all(|a| {
        (0..CHUNK_SIZE).all(|b| {
            let (x, y, z) = match face.axis() {
                0 => (layer, a, b),
                1 => (a, layer, b),
                _ => (a, b, layer),
            };
            chunk.get(x, y, z).is_opaque()
        })
    })
}

/// Смещение соседа с индексом `(z + 1) * 9 + (y + 1) * 3 + (x + 1)`, координаты -1..=1.
fn neighbor_offset(index: usize) -> IVec3 {
    let i = index as i32;
    IVec3::new(i % 3, i / 3 % 3, i / 9) - IVec3::ONE
}

/// Ссылки на чанк, его 26 соседей и свет столбца. Главный поток собирает их за 27 поисков
/// в таблице чанков; копию 18³ (`ChunkNeighborhood`) строит уже рабочий поток.
/// Чанки неизменяемы под `Arc` (запись — через `Arc::make_mut`), поэтому снимок согласован.
pub struct NeighborhoodSnapshot {
    pos: ChunkPos,
    neighbors: [Option<Arc<Chunk>>; 27],
    light: Arc<ColumnLight>,
}

impl NeighborhoodSnapshot {
    /// `light` — свет столбца, в котором лежит чанк (он уже включает рамку по X и Z).
    pub fn gather(world: &World, pos: ChunkPos, light: Arc<ColumnLight>) -> Self {
        Self {
            pos,
            neighbors: std::array::from_fn(|i| world.chunk_arc(pos.offset(neighbor_offset(i)))),
            light,
        }
    }

    /// Сам чанк (без соседей).
    pub fn center(&self) -> Option<&Chunk> {
        self.neighbors[13].as_deref()
    }

    pub fn build(&self) -> ChunkNeighborhood {
        let neighbors = std::array::from_fn(|i| self.neighbors[i].as_deref());
        ChunkNeighborhood::from_neighbors(self.pos, neighbors, &self.light)
    }
}

/// Блоки и небесный свет чанка с рамкой в один блок из всех 26 соседей.
/// Самодостаточная копия данных: мешинг не обращается к `World` и идёт в рабочем потоке.
pub struct ChunkNeighborhood {
    /// Мировой угол чанка — для узоров от мировых координат (сугробы).
    origin: IVec3,
    blocks: Box<[BlockId]>,
    light: Box<[u8]>,
    /// `MESH_FLAGS`.
    flags: &'static [u8],
}

impl ChunkNeighborhood {
    fn from_neighbors(pos: ChunkPos, neighbors: [Option<&Chunk>; 27], light: &ColumnLight) -> Self {
        let mut blocks = vec![BlockId::AIR; PADDED_SIZE.pow(3)];
        let mut lights = vec![0u8; PADDED_SIZE.pow(3)];
        let size = IVec3::splat(CHUNK_SIZE as i32);
        let base_y = pos.origin().y;

        for py in 0..PADDED_SIZE {
            for pz in 0..PADDED_SIZE {
                for px in 0..PADDED_SIZE {
                    let local = IVec3::new(px as i32, py as i32, pz as i32) - IVec3::ONE;
                    let index = (py * PADDED_SIZE + pz) * PADDED_SIZE + px;
                    lights[index] = light.packed(local.x, base_y + local.y, local.z);

                    let chunk_offset = local.div_euclid(size) + IVec3::ONE;
                    let neighbor = neighbors
                        [(chunk_offset.z * 9 + chunk_offset.y * 3 + chunk_offset.x) as usize];
                    if let Some(chunk) = neighbor {
                        blocks[index] = chunk.get_local(local.rem_euclid(size));
                    }
                }
            }
        }

        Self {
            origin: pos.origin(),
            blocks: blocks.into_boxed_slice(),
            light: lights.into_boxed_slice(),
            flags: &MESH_FLAGS,
        }
    }

    #[inline]
    fn index(pos: IVec3) -> usize {
        let (x, y, z) = (
            (pos.x + 1) as usize,
            (pos.y + 1) as usize,
            (pos.z + 1) as usize,
        );
        (y * PADDED_SIZE + z) * PADDED_SIZE + x
    }

    /// Координаты от `-1` до `CHUNK_SIZE` включительно.
    #[inline]
    fn get(&self, pos: IVec3) -> BlockId {
        self.blocks[Self::index(pos)]
    }

    #[inline]
    fn light(&self, pos: IVec3) -> u8 {
        self.light[Self::index(pos)]
    }

    /// `MESH_FLAGS` блока в клетке.
    #[inline]
    fn flags(&self, pos: IVec3) -> u8 {
        self.flags_of(self.get(pos))
    }

    #[inline]
    fn flags_of(&self, block: BlockId) -> u8 {
        self.flags[block.0 as usize]
    }

    #[inline]
    fn is_opaque(&self, pos: IVec3) -> bool {
        self.flags(pos) & OPAQUE != 0
    }

    /// Признаки, которые есть хотя бы у одного блока самого чанка (без рамки): проходы
    /// мешинга по редким формам пропускаются целиком.
    fn present_flags(&self) -> u8 {
        let mut present = 0;
        for y in 1..=CHUNK_SIZE {
            for z in 1..=CHUNK_SIZE {
                let row = (y * PADDED_SIZE + z) * PADDED_SIZE;
                for block in &self.blocks[row + 1..=row + CHUNK_SIZE] {
                    present |= self.flags_of(*block);
                }
            }
        }
        present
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

/// Значение поля «сторона» для растений: в шейдере у него своё затенение.
const CROSS_FACE: u32 = 6;
/// Пучок травы декора: как растение, но растворяется к краю радиуса декора
/// (то же значение — в `block.wgsl`, его сверяет тест рендерера).
const DECOR_FACE: u32 = 7;

/// Две диагональные плоскости «крестика»: углы в порядке нижний-левый, нижний-правый,
/// верхний-правый, верхний-левый.
const CROSS_QUADS: [[[u32; 3]; 4]; 2] = [
    [[0, 0, 0], [1, 0, 1], [1, 1, 1], [0, 1, 0]],
    [[1, 0, 0], [0, 0, 1], [0, 1, 1], [1, 1, 0]],
];

/// Оси, вдоль которых на каждой стороне растут u и v текстуры (следует из `FACE_CORNERS`).
/// Они же — оси двумерной маски при жадном объединении граней.
const FACE_UV_AXES: [(usize, usize); 6] = [(2, 1), (2, 1), (0, 2), (0, 2), (0, 1), (0, 1)];

/// Доли уровня света в свете угла: среднее по клеткам хранится в четвертях уровня, чтобы
/// свет плавно спадал по граням, а не ступенями по целым уровням.
const LIGHT_STEPS: u8 = 4;

/// Освещение угла грани: сглаженный небесный свет и свет от блоков (в `LIGHT_STEPS` долях
/// уровня, 0–60) и ambient occlusion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CornerLight {
    sky: u8,
    block: u8,
    occlusion: u8,
}

impl CornerLight {
    /// Свет одной клетки без AO (растения, нестандартные формы).
    fn cell(packed: u8) -> Self {
        Self {
            sky: lighting::sky_of(packed) * LIGHT_STEPS,
            block: lighting::block_of(packed) * LIGHT_STEPS,
            occlusion: 0,
        }
    }

    /// Яркость для выбора диагонали квада: больше — светлее (ступень AO — четверть уровня).
    fn brightness(self) -> u32 {
        self.sky.max(self.block) as u32 + (3 - self.occlusion as u32)
    }
}

/// Что должно совпадать у соседних граней, чтобы их можно было слить в один прямоугольник:
/// текстура, проход отрисовки и освещение всех четырёх углов (иначе пропали бы тени).
#[derive(Clone, Copy, PartialEq, Eq)]
struct FaceKey {
    layer: u32,
    translucent: bool,
    /// В текстуре есть просветы (стекло) — грань идёт в вырезанное.
    holes: bool,
    sway: bool,
    corners: [CornerLight; 4],
    /// Края грани, за которыми в её плоскости такой же блок (стекло — без рамки там):
    /// биты u = 0, u = 1, v = 0, v = 1. Слитые грани с одной маской стыкуются верно: общий
    /// край у обеих отмечен.
    joins: u8,
}

/// Грань `face` блока `cell` видна, если её не закрывает непрозрачный сосед,
/// такой же блок (вода рядом с водой) или сосед, закрывающий эту сторону целиком
/// (полублок над блоком).
fn visible_face(neighborhood: &ChunkNeighborhood, cell: IVec3, face: Face) -> Option<FaceKey> {
    let block = neighborhood.get(cell);
    // Листва строится отдельно — пышными гранями (`push_leaf_face`), течение ниже клетки —
    // по клетке (`push_liquid_faces`).
    if neighborhood.flags_of(block) & GREEDY == 0 {
        return None;
    }
    let front = cell + IVec3::from(face.normal());
    let neighbor = neighborhood.get(front);
    if neighborhood.flags_of(neighbor) & OPAQUE != 0 {
        return None;
    }
    let def = block.def();
    let textures = def.textures?;
    // Своя жидкость любого уровня закрывает грань; полоску над более низким течением
    // достраивает `push_liquid_faces`.
    let same_liquid = def.liquid.is_some() && neighbor.liquid() == def.liquid;
    if neighbor == block || same_liquid || shape::covers(neighbor, face.opposite()) {
        return None;
    }

    let texture = textures[face.index()];
    Some(FaceKey {
        layer: texture.layer(),
        translucent: def.layer == RenderLayer::Translucent,
        holes: texture.has_holes(),
        sway: def.waves,
        corners: std::array::from_fn(|corner| corner_light(neighborhood, front, face, corner)),
        joins: if texture.connects() {
            joins(neighborhood, cell, face)
        } else {
            0
        },
    })
}

/// Маска краёв грани (`FaceKey::joins`): соседи в плоскости грани — такой же блок.
fn joins(neighborhood: &ChunkNeighborhood, cell: IVec3, face: Face) -> u8 {
    let block = neighborhood.get(cell);
    let (u_axis, v_axis) = FACE_UV_AXES[face.index()];
    let corners = FACE_CORNERS[face.index()];
    // u растёт от угла 0 к углу 1, v — от угла 3 к углу 0 (`CORNER_UVS`).
    let u_rises = corners[1][u_axis] > corners[0][u_axis];
    let v_rises = corners[0][v_axis] > corners[3][v_axis];
    let same = |axis: usize, sign: i32| {
        let mut step = IVec3::ZERO;
        step[axis] = sign;
        neighborhood.get(cell + step) == block
    };
    let edge = |axis: usize, rises: bool, high: bool| same(axis, if rises == high { 1 } else { -1 });
    u8::from(edge(u_axis, u_rises, false))
        | u8::from(edge(u_axis, u_rises, true)) << 1
        | u8::from(edge(v_axis, v_rises, false)) << 2
        | u8::from(edge(v_axis, v_rises, true)) << 3
}

/// Освещение угла грани по четырём клеткам перед ней, сходящимся в этом углу:
/// клетка перед гранью, два соседа по сторонам и диагональный.
fn corner_light(
    neighborhood: &ChunkNeighborhood,
    front: IVec3,
    face: Face,
    corner: usize,
) -> CornerLight {
    let (u_axis, v_axis) = FACE_UV_AXES[face.index()];
    let position = FACE_CORNERS[face.index()][corner];
    let toward = |axis: usize| {
        let mut step = IVec3::ZERO;
        step[axis] = if position[axis] == 1 { 1 } else { -1 };
        step
    };
    let (side_u, side_v) = (front + toward(u_axis), front + toward(v_axis));
    let diagonal = front + toward(u_axis) + toward(v_axis);

    let opaque_u = neighborhood.is_opaque(side_u);
    let opaque_v = neighborhood.is_opaque(side_v);
    let opaque_diagonal = neighborhood.is_opaque(diagonal);

    // Угол между двумя стенами затенён полностью: диагональ сквозь них не видна.
    let occlusion = if opaque_u && opaque_v {
        3
    } else {
        opaque_u as u8 + opaque_v as u8 + opaque_diagonal as u8
    };

    // Среднее по прозрачным клеткам; клетка перед видимой гранью прозрачна всегда.
    let front_light = neighborhood.light(front);
    let mut sky = lighting::sky_of(front_light) as u32;
    let mut block = lighting::block_of(front_light) as u32;
    let mut count = 1;
    let diagonal_visible = !(opaque_u && opaque_v);
    for (pos, opaque) in [
        (side_u, opaque_u),
        (side_v, opaque_v),
        (diagonal, opaque_diagonal || !diagonal_visible),
    ] {
        if !opaque {
            let light = neighborhood.light(pos);
            sky += lighting::sky_of(light) as u32;
            block += lighting::block_of(light) as u32;
            count += 1;
        }
    }

    // В долях уровня с округлением к ближайшей.
    let steps = LIGHT_STEPS as u32;
    let average = |sum: u32| ((sum * steps * 2 + count) / (count * 2)) as u8;
    CornerLight {
        sky: average(sky),
        block: average(block),
        occlusion,
    }
}

/// Строит меш чанка жадным объединением: для каждой стороны и каждого слоя вдоль её нормали
/// собирается маска видимых граней, и совпадающие соседние грани сливаются в прямоугольники.
/// `detail` — маски пикселей текстур у чанка рядом с игроком: растения строятся объёмными
/// пластинами из пикселей (`push_plant_plates`), иначе — плоским «крестиком».
pub fn build_chunk_mesh(neighborhood: &ChunkNeighborhood, detail: Option<&PixelMasks>) -> ChunkMesh {
    const SIZE: usize = CHUNK_SIZE;
    let mut mesh = ChunkMesh::default();
    let mut parts = OpaqueParts::default();
    let mut quads: [Vec<PackedQuad>; 6] = Default::default();
    let mut mask = [None::<FaceKey>; SIZE * SIZE];

    // Шаг индекса окрестности по осям x, y, z.
    const STRIDES: [usize; 3] = [1, PADDED_SIZE * PADDED_SIZE, PADDED_SIZE];
    let first = ChunkNeighborhood::index(IVec3::ZERO);
    for face in Face::ALL {
        let normal_axis = face.axis();
        let (u_axis, v_axis) = FACE_UV_AXES[face.index()];
        let front_step = face.normal()[normal_axis] as isize * STRIDES[normal_axis] as isize;

        for depth in 0..SIZE {
            for v in 0..SIZE {
                let row = first + depth * STRIDES[normal_axis] + v * STRIDES[v_axis];
                for u in 0..SIZE {
                    // Почти все клетки — воздух или грань, закрытая непрозрачным соседом:
                    // их отсекают два бита `MESH_FLAGS` без сборки координат.
                    let index = row + u * STRIDES[u_axis];
                    let block = neighborhood.blocks[index];
                    let front = neighborhood.blocks[index.wrapping_add_signed(front_step)];
                    mask[v * SIZE + u] = if neighborhood.flags_of(block) & GREEDY == 0
                        || neighborhood.flags_of(front) & OPAQUE != 0
                    {
                        None
                    } else {
                        let mut cell = IVec3::ZERO;
                        cell[normal_axis] = depth as i32;
                        cell[u_axis] = u as i32;
                        cell[v_axis] = v as i32;
                        visible_face(neighborhood, cell, face)
                    };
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

                    if key.translucent {
                        mesh.translucent.push_quad(origin, extent, face, &key);
                    } else if key.holes {
                        parts.cutout().push_quad(origin, extent, face, &key);
                    } else {
                        quads[side_part(face)].push(PackedQuad::new(origin, extent, face, &key));
                    }

                    u += width;
                }
            }
        }
    }

    // Проходы ниже — по редким блокам (`MESH_FLAGS`): если таких нет в чанке, проход
    // пропускается целиком.
    let present = neighborhood.present_flags();
    let cells_with = |flag: u8| {
        let size = SIZE as i32;
        (0..size)
            .flat_map(move |y| {
                (0..size).flat_map(move |z| (0..size).map(move |x| IVec3::new(x, y, z)))
            })
            .filter(move |&cell| present & flag != 0 && neighborhood.flags(cell) & flag != 0)
    };

    // Листва: наружные грани — увеличенные и вынесенные наружу пластины, силуэт кроны
    // неровный и «лохматый»; на части верхних граней — наклонная пластинка для объёма.
    // Рядом с игроком у граней (кроме нижних) — ещё выдвинутые пятна пикселей, их строит
    // последний проход: что осталось от вершин меша.
    let mut leaf_spots = Vec::new();
    for cell in cells_with(FOLIAGE) {
        let block = neighborhood.get(cell);
        let Some(textures) = block.def().textures else {
            continue;
        };
        let layer = textures[0].layer();
        for face in Face::ALL {
            let front = cell + IVec3::from(face.normal());
            let neighbor = neighborhood.get(front);
            if neighborhood.flags_of(neighbor) & OPAQUE != 0
                || neighbor.base() == block.base()
                || shape::covers(neighbor, face.opposite())
            {
                continue;
            }
            let corners =
                std::array::from_fn(|corner| corner_light(neighborhood, front, face, corner));
            parts.cutout().push_leaf_face(cell, face, layer, corners);
            if face == Face::PosY {
                parts.cutout().push_leaf_card(cell, layer, corners[0]);
            }
            if detail.is_some() && face != Face::NegY {
                leaf_spots.push((cell, face, layer, corners));
            }
        }
    }

    // Блоки неполной формы (полублоки, стволы): каждый параллелепипед отдельно; жидкости —
    // течение ниже клетки и полоски над более низкой своей жидкостью.
    let mut drifts = Vec::new();
    let mut thin_plates = Vec::new();
    for cell in cells_with(SHAPED) {
        let block = neighborhood.get(cell);
        let def = block.def();
        if def.liquid.is_some() {
            push_liquid_faces(&mut mesh.translucent, &mut parts, neighborhood, cell);
            continue;
        }
        let Some(textures) = def.textures else {
            continue;
        };
        // Лужа — только верх тонкого слоя в полупрозрачном меше вместе с водой.
        if let (RenderLayer::Translucent, BlockShape::Layer { height }) = (def.layer, def.shape) {
            let front = cell + IVec3::Y;
            let corners =
                std::array::from_fn(|corner| corner_light(neighborhood, front, Face::PosY, corner));
            let full = u32::from(shape::SUB);
            mesh.translucent.push_box_face(
                cell,
                [0, 0, 0],
                [full, u32::from(height), full],
                Face::PosY,
                textures[Face::PosY.index()].layer(),
                corners,
            );
            continue;
        }
        // Слой снега рядом с игроком — сугроб из пикселей, после остальных форм.
        if let (Some(_), Some(level)) = (detail, snow_level(block)) {
            drifts.push((cell, level, textures));
            continue;
        }
        // Пластина с просветами (лестница, окно двери, люк) рядом с игроком — из пикселей.
        if let Some(plate) = detail.and_then(|_| thin_plate(neighborhood, cell, &textures)) {
            thin_plates.push((cell, plate, textures));
            continue;
        }
        push_shape(&mut parts, neighborhood, cell, &textures);
    }

    // Пластины с просветами: лицевые стороны — в вырезанном (тени как у прежней пластины),
    // стенки по краям пикселей — в порции без теней. Не влезает в меш — прежняя форма.
    let mut plates = PlateCache::default();
    for (cell, plate, textures) in thin_plates {
        let quads = match detail.and_then(|masks| masks.get(plate.layer)) {
            Some(mask) => plates.full(plate.layer, mask),
            None => &[][..],
        };
        if quads.is_empty() || parts.vertex_count() + quads.len() * 4 > MAX_MESH_VERTICES {
            push_shape(&mut parts, neighborhood, cell, &textures);
            continue;
        }
        parts
            .cutout()
            .push_face_plate(quads, cell, &plate, PlateSide::is_face);
        parts.0[DETAIL_PART].push_face_plate(quads, cell, &plate, |side| !side.is_face());
    }

    // Сугробы: верх слоя снега по пикселям. Все сугробы чанка не влезают в индексы меша —
    // у всех прежний слой: стенки сугроба рассчитаны на соседа-сугроб, иначе на стыке щели.
    let mut drift = OpaqueParts::default();
    for &(cell, level, textures) in &drifts {
        push_snow_drift(&mut drift, neighborhood, cell, level, &textures);
    }
    if parts.vertex_count() + drift.vertex_count() <= MAX_MESH_VERTICES {
        parts.append(drift);
    } else {
        for (cell, _, textures) in drifts {
            push_shape(&mut parts, neighborhood, cell, &textures);
        }
    }

    // Растения: рядом с игроком — пластины из пикселей, иначе «крестики» — две
    // диагональные плоскости, видимые с обеих сторон. Растения — последний проход: что
    // осталось от 16-битных индексов меша, всё доступно пластинам.
    let mut room = MAX_MESH_VERTICES.saturating_sub(parts.vertex_count());
    for cell in cells_with(CROSS) {
        let def = neighborhood.get(cell).def();
        // Пламя горящего костра — тот же «крестик» над брёвнами.
        let layer = match (def.shape, def.textures) {
            (BlockShape::Cross, Some(textures)) => textures[0].layer(),
            (BlockShape::Campfire { lit: true }, _) => TextureId::CampfireFlame.layer(),
            _ => continue,
        };
        let packed = neighborhood.light(cell);
        let light = CornerLight::cell(packed);
        let lowered = matches!(
            neighborhood.get(cell - IVec3::Y).def().shape,
            BlockShape::Slab
        );
        let base = cell * SUB as i32 - IVec3::Y * if lowered { SUB as i32 / 2 } else { 0 };
        let quads = match (detail.and_then(|masks| masks.get(layer)), def.shape) {
            (Some(mask), BlockShape::Cross) => plates.full(layer, mask),
            _ => &[][..],
        };
        let needed = 2 * quads.len() * 4;
        if !quads.is_empty() && needed <= room {
            room -= needed;
            let center = base + IVec3::new(SUB as i32 / 2, 0, SUB as i32 / 2);
            let plant = Plant {
                face: CROSS_FACE,
                layer,
                light,
                sway: def.waves,
                base_y: base.y,
            };
            let pivot = PLATE_SIZE as i32 / 2;
            parts
                .cutout()
                .push_plus_plates(quads, center, pivot, 0, &plant, PlateSide::is_face);
            parts.0[DETAIL_PART].push_plus_plates(quads, center, pivot, 0, &plant, |side| {
                !side.is_face()
            });
        } else {
            parts
                .cutout()
                .push_cross(cell.as_uvec3(), layer, light, def.waves, lowered);
        }
    }

    // Пятна листвы: на грань 2–3 связных кусочка маски вокруг пикселя по хешу клетки,
    // выдвинутые над гранью на 2–4/16, — силуэт кроны неровный из пикселей. В тени не идут.
    if let Some(masks) = detail {
        'spots: for (cell, face, layer, corners) in leaf_spots {
            let Some(mask) = masks.get(layer) else {
                continue;
            };
            let opaque: u32 = mask.iter().map(|row| row.count_ones()).sum();
            if opaque == 0 {
                continue;
            }
            let jitter = cell_hash(cell.as_uvec3(), 17 + face.index() as u32);
            for spot in 0..2 + jitter % 2 {
                let seed = nth_pixel(mask, (jitter >> (2 + 7 * spot)) % opaque);
                let quads = plates.blob(layer, mask, seed);
                let needed = quads.iter().filter(|quad| quad.side != PlateSide::Back).count() * 4;
                if needed > room {
                    break 'spots;
                }
                room -= needed;
                let height = 2 + (jitter >> (24 + 2 * spot)) as i32 % 3;
                let plate = FacePlate {
                    face,
                    offset: leaf_offsets(cell, face).1,
                    height,
                    layer,
                    corners,
                    sway: true,
                };
                parts.0[DETAIL_PART].push_face_plate(quads, cell, &plate, |side| {
                    side != PlateSide::Back
                });
            }
        }
    }

    // Рамы стекла: непрозрачные пиксели грани (рамка, блики) выступают на 1/16; у краёв,
    // за которыми такое же стекло (`FaceKey::joins`), рамки нет — как и на самой грани.
    if let Some(masks) = detail {
        'frames: for cell in cells_with(FRAMED) {
            for face in Face::ALL {
                let Some(key) = visible_face(neighborhood, cell, face) else {
                    continue;
                };
                let Some(mask) = masks.get(key.layer) else {
                    continue;
                };
                let quads = plates.joined(key.layer, mask, key.joins);
                let needed = quads.iter().filter(|quad| quad.side != PlateSide::Back).count() * 4;
                if needed > room {
                    break 'frames;
                }
                room -= needed;
                let plate = FacePlate {
                    face,
                    offset: 0,
                    height: 1,
                    layer: key.layer,
                    corners: key.corners,
                    sway: false,
                };
                parts.0[DETAIL_PART].push_face_plate(quads, cell, &plate, |side| {
                    side != PlateSide::Back
                });
            }
        }
    }

    (mesh.opaque, mesh.opaque_parts) = parts.concat();
    for (side, end) in quads.into_iter().zip(&mut mesh.quad_parts) {
        mesh.quads.extend(side);
        *end = mesh.quads.len() as u32;
    }
    mesh
}

/// Грани жидкости, которые не строит жадный проход: у течения (поверхность ниже клетки —
/// `LiquidDef::height`) — верх, низ и бока по высоте; у полной клетки — только полоски
/// боков над более низкой своей жидкостью рядом. Вода — в полупрозрачный меш, лава — в
/// непрозрачный.
fn push_liquid_faces(
    translucent: &mut MeshData,
    parts: &mut OpaqueParts,
    neighborhood: &ChunkNeighborhood,
    cell: IVec3,
) {
    let block = neighborhood.get(cell);
    let def = block.def();
    let (Some(liquid), Some(textures)) = (def.liquid, def.textures) else {
        return;
    };
    let full = u32::from(shape::SUB);
    let height = u32::from(liquid.height(block));
    for face in Face::ALL {
        let front = cell + IVec3::from(face.normal());
        let neighbor = neighborhood.get(front);
        // Такая же клетка рядом (толща моря) — граней нет.
        if neighbor == block {
            continue;
        }
        let same = neighbor.liquid() == Some(liquid);
        let hidden = neighbor.is_opaque() || shape::covers(neighbor, face.opposite());
        // Высота, с которой грань видна (бока), или пропуск.
        let from = match face {
            Face::PosY if height < full && !same => 0,
            Face::NegY if height < full && !same && !hidden => 0,
            Face::PosY | Face::NegY => continue,
            _ if same => u32::from(liquid.height(neighbor)),
            _ if height < full && !hidden => 0,
            _ => continue,
        };
        if from >= height {
            continue;
        }
        let corners =
            std::array::from_fn(|corner| corner_light(neighborhood, front, face, corner));
        let texture = textures[face.index()];
        let target = if def.layer == RenderLayer::Translucent {
            &mut *translucent
        } else {
            parts.for_texture(face, false)
        };
        target.push_box_face(
            cell,
            [0, from, 0],
            [full, height, full],
            face,
            texture.layer(),
            corners,
        );
    }
}

/// Параллелепипеды блока неполной формы (`shape::cuboids`) — `push_cuboid` каждого.
fn push_shape(
    parts: &mut OpaqueParts,
    neighborhood: &ChunkNeighborhood,
    cell: IVec3,
    textures: &[TextureId; 6],
) {
    let block = neighborhood.get(cell);
    let shape = block.def().shape;
    let connections = shape::connections(block, cell, |p| neighborhood.get(p));
    for (index, cuboid) in shape::cuboids(shape, connections).iter().enumerate() {
        MeshData::push_cuboid(
            parts,
            neighborhood,
            cell,
            cuboid,
            CuboidRole::of(shape, index, connections),
            connections,
            textures,
        );
    }
}

/// Шаг спуска сугроба к более низкому соседу: на столько 1/16 выше соседа каждый следующий
/// от края пиксель.
const DRIFT_STEP: i32 = 2;
/// Уровень слоя снега в 1/16 (непрозрачный `BlockShape::Layer`; лужа — не снег).
fn snow_level(block: BlockId) -> Option<i32> {
    let def = block.def();
    match def.shape {
        BlockShape::Layer { height } if def.layer != RenderLayer::Translucent => {
            Some(i32::from(height))
        }
        _ => None,
    }
}

/// Высота, к которой сугроб спускается у стороны `face` с соседом `neighbor`: слой снега —
/// его уровень, закрывающий эту сторону блок — без спуска, иначе (воздух, растение) — 0.
fn drift_target(neighbor: BlockId, face: Face) -> Option<i32> {
    match snow_level(neighbor) {
        Some(level) => Some(level),
        None if neighbor.is_opaque() || shape::covers(neighbor, face.opposite()) => None,
        None => Some(0),
    }
}

/// Намёт на слое снега клетки (мировые координаты `world`): у двух клеток из трёх —
/// прямоугольник 3–6 × 3–6 пикселей на 1/16 выше слоя, `[x0, z0, x1, z1)` в клетке. Рисунок
/// крупный: мелкий шум давал сотни ступенек на клетку и не помещался в меш.
fn drift_bump(world: IVec3) -> Option<[i32; 4]> {
    let hash = cell_hash(world.as_uvec3(), 0x5e0);
    if hash.is_multiple_of(3) {
        return None;
    }
    let size = |shift: u32| 3 + (hash >> shift) as i32 % 4;
    let (width, depth) = (size(2), size(4));
    let x0 = 1 + (hash >> 6) as i32 % (15 - width);
    let z0 = 1 + (hash >> 10) as i32 % (15 - depth);
    Some([x0, z0, x0 + width, z0 + depth])
}

/// Стороны клетки, у которых сугроб спускается к соседу, — порядок `DriftCell::targets`.
const DRIFT_SIDES: [Face; 4] = [Face::PosX, Face::NegX, Face::PosZ, Face::NegZ];

/// Сугроб клетки: уровень слоя, намёт (`drift_bump`) и высоты, к которым он спускается у
/// сторон `DRIFT_SIDES` (`drift_target`). Соседи спрашиваются один раз на клетку.
struct DriftCell {
    level: i32,
    bump: Option<[i32; 4]>,
    targets: [Option<i32>; 4],
}

impl DriftCell {
    /// `away` — сторона, соседа за которой не спрашивать: у клетки за краем чанка его нет в
    /// окрестности, а до её пикселей у нашего края спуск с той стороны не достаёт.
    /// Нет соседа, к которому клетка спускается: верх — уровень слоя и намёт.
    fn is_flat(&self) -> bool {
        self.targets
            .iter()
            .flatten()
            .all(|target| target + DRIFT_STEP >= self.level)
    }

    fn new(neighborhood: &ChunkNeighborhood, cell: IVec3, level: i32, away: Option<Face>) -> Self {
        let targets = DRIFT_SIDES.map(|face| {
            if Some(face) == away || DRIFT_STEP > level {
                return None;
            }
            drift_target(neighborhood.get(cell + IVec3::from(face.normal())), face)
        });
        Self {
            level,
            bump: drift_bump(neighborhood.origin + cell),
            targets,
        }
    }

    /// Высота столбика пикселя (`x`, `z` — 0..16 в клетке): уровень, на намёте — на 1/16
    /// выше, у края с более низким соседом — не выше его высоты плюс `DRIFT_STEP` на каждый
    /// пиксель от края. От 1 до 16.
    fn height(&self, x: i32, z: i32) -> i32 {
        let last = SUB as i32 - 1;
        let bump = self
            .bump
            .is_some_and(|[x0, z0, x1, z1]| (x0..x1).contains(&x) && (z0..z1).contains(&z));
        let distances = [last - x, x, last - z, z];
        let height = self
            .targets
            .iter()
            .zip(distances)
            .filter_map(|(target, distance)| target.map(|t| t + DRIFT_STEP * (distance + 1)))
            .fold(self.level + i32::from(bump), i32::min);
        height.clamp(1, SUB as i32)
    }
}

/// Что за стороной `face` клетки для стенок сугроба: сугроб соседа или постоянная высота
/// (закрывающий блок — 16, иначе 0).
enum DriftBeyond {
    Drift(DriftCell),
    Height(i32),
}

impl DriftBeyond {
    fn new(neighborhood: &ChunkNeighborhood, cell: IVec3, face: Face) -> Self {
        let front = cell + IVec3::from(face.normal());
        let neighbor = neighborhood.get(front);
        match snow_level(neighbor) {
            Some(level) => Self::Drift(DriftCell::new(neighborhood, front, level, Some(face))),
            None if neighbor.is_opaque() || shape::covers(neighbor, face.opposite()) => {
                Self::Height(SUB as i32)
            }
            None => Self::Height(0),
        }
    }

    /// Высота столбика соседа рядом с пикселем (`x`, `z`) своей клетки у стороны `face`.
    fn height(&self, face: Face, x: i32, z: i32) -> i32 {
        let last = SUB as i32 - 1;
        match self {
            Self::Height(height) => *height,
            Self::Drift(drift) => match face {
                Face::PosX => drift.height(0, z),
                Face::NegX => drift.height(last, z),
                Face::PosZ => drift.height(x, 0),
                _ => drift.height(x, last),
            },
        }
    }
}

/// Сугроб на месте слоя снега `level`: верх — прямоугольники одной высоты столбиков
/// (`DriftCell::height`), стенки — где столбик выше соседнего (внутри клетки или за её краем),
/// подряд одинаковые сливаются; низ — как у слоя. Свет — билинейно от углов граней.
fn push_snow_drift(
    parts: &mut OpaqueParts,
    neighborhood: &ChunkNeighborhood,
    cell: IVec3,
    level: i32,
    textures: &[TextureId; 6],
) {
    let own = DriftCell::new(neighborhood, cell, level, None);
    let lights = |light_cell: IVec3, face: Face| -> [CornerLight; 4] {
        std::array::from_fn(|corner| corner_light(neighborhood, light_cell, face, corner))
    };
    let beyond = DRIFT_SIDES.map(|face| DriftBeyond::new(neighborhood, cell, face));
    if own.is_flat() {
        push_flat_drift(parts, cell, &own, &beyond, textures, lights);
    } else {
        push_pixel_drift(parts, cell, &own, &beyond, textures, lights);
    }

    // Низ — как у слоя: если снизу не закрыто.
    let below = neighborhood.get(cell - IVec3::Y);
    if !below.is_opaque() && !shape::covers(below, Face::PosY) {
        let full = SUB;
        parts.for_texture(Face::NegY, false).push_box_face(
            cell,
            [0, 0, 0],
            [full, level as u32, full],
            Face::NegY,
            textures[Face::NegY.index()].layer(),
            lights(cell - IVec3::Y, Face::NegY),
        );
    }
}

/// Ровный сугроб (`DriftCell::is_flat`): верх на уровне слоя, намёт — на 1/16 выше с
/// четырьмя стенками (свет — как у верха: стенка в 1/16 внутри клетки), вокруг него — четыре
/// прямоугольника верха; по краям — стенки над более низкими столбиками соседа.
fn push_flat_drift(
    parts: &mut OpaqueParts,
    cell: IVec3,
    own: &DriftCell,
    beyond: &[DriftBeyond; 4],
    textures: &[TextureId; 6],
    lights: impl Fn(IVec3, Face) -> [CornerLight; 4],
) {
    let full = SUB;
    let top = lights(cell, Face::PosY);
    let top_layer = textures[Face::PosY.index()].layer();
    let level = own.level as u32;
    let last = full - 1;
    // Края: столбики ровной клетки у края — ровно `level` (намёт края не касается).
    for (face, beyond) in DRIFT_SIDES.into_iter().zip(beyond) {
        if let DriftBeyond::Height(height) = beyond
            && *height >= own.level
        {
            continue;
        }
        let other: [i32; SUB as usize] = std::array::from_fn(|i| {
            let i = i as i32;
            beyond.height(face, i, i)
        });
        let mut corners = None;
        let mut start = 0;
        while start < SUB as usize {
            let low = other[start];
            if low >= own.level {
                start += 1;
                continue;
            }
            let end = start + other[start..].iter().take_while(|&&h| h == low).count();
            let (a, b, low) = (start as u32, end as u32, low as u32);
            let (min, max) = match face {
                Face::PosX => ([last, low, a], [full, level, b]),
                Face::NegX => ([0, low, a], [1, level, b]),
                Face::PosZ => ([a, low, last], [b, level, full]),
                _ => ([a, low, 0], [b, level, 1]),
            };
            let corners =
                *corners.get_or_insert_with(|| lights(cell + IVec3::from(face.normal()), face));
            parts.for_texture(face, false).push_box_part(
                cell,
                min,
                max,
                face,
                textures[face.index()].layer(),
                corners,
            );
            start = end;
        }
    }
    let mut push_top = |x0: u32, z0: u32, x1: u32, z1: u32, height: u32| {
        if x0 < x1 && z0 < z1 {
            parts.for_texture(Face::PosY, false).push_box_part(
                cell,
                [x0, 0, z0],
                [x1, height, z1],
                Face::PosY,
                top_layer,
                top,
            );
        }
    };
    let Some(bump) = own.bump else {
        push_top(0, 0, full, full, level);
        return;
    };
    let [x0, z0, x1, z1] = bump.map(|c| c as u32);
    push_top(0, 0, full, z0, level);
    push_top(0, z1, full, full, level);
    push_top(0, z0, x0, z1, level);
    push_top(x1, z0, full, z1, level);
    push_top(x0, z0, x1, z1, level + 1);
    for face in DRIFT_SIDES {
        let (min, max) = match face {
            Face::PosX => ([x1 - 1, level, z0], [x1, level + 1, z1]),
            Face::NegX => ([x0, level, z0], [x0 + 1, level + 1, z1]),
            Face::PosZ => ([x0, level, z1 - 1], [x1, level + 1, z1]),
            _ => ([x0, level, z0], [x1, level + 1, z0 + 1]),
        };
        parts.for_texture(face, false).push_box_part(
            cell,
            min,
            max,
            face,
            textures[face.index()].layer(),
            top,
        );
    }
}

/// Сугроб по пикселям: верх — прямоугольники одной высоты столбиков, стенки — где столбик
/// выше соседнего (внутри клетки или за её краем), подряд одинаковые сливаются.
fn push_pixel_drift(
    parts: &mut OpaqueParts,
    cell: IVec3,
    own: &DriftCell,
    beyond: &[DriftBeyond; 4],
    textures: &[TextureId; 6],
    lights: impl Fn(IVec3, Face) -> [CornerLight; 4],
) {
    const N: usize = SUB as usize;
    let heights: [[i32; N]; N] =
        std::array::from_fn(|z| std::array::from_fn(|x| own.height(x as i32, z as i32)));

    // Верх: жадно — вправо, потом вглубь.
    let top = lights(cell, Face::PosY);
    let top_layer = textures[Face::PosY.index()].layer();
    let mut done = [[false; N]; N];
    for z in 0..N {
        for x in 0..N {
            if done[z][x] {
                continue;
            }
            let height = heights[z][x];
            let same = |zz: usize, xx: usize| !done[zz][xx] && heights[zz][xx] == height;
            let width = (x..N).take_while(|&xx| same(z, xx)).count();
            let depth = (z..N)
                .take_while(|&zz| (x..x + width).all(|xx| same(zz, xx)))
                .count();
            for row in &mut done[z..z + depth] {
                row[x..x + width].fill(true);
            }
            parts.for_texture(Face::PosY, false).push_box_part(
                cell,
                [x as u32, 0, z as u32],
                [(x + width) as u32, height as u32, (z + depth) as u32],
                Face::PosY,
                top_layer,
                top,
            );
        }
    }

    // Стенки: по рядам поперёк стороны (ряд без перепада — одним сравнением), вдоль ряда —
    // слияние одинаковых; свет граней — только у сторон со стенками.
    for (face, beyond) in DRIFT_SIDES.into_iter().zip(beyond) {
        let mut inside = None;
        let mut border = None;
        let layer = textures[face.index()].layer();
        let along_x = face.axis() == 2;
        let positive = face.normal()[face.axis()] > 0;
        for line in 0..N {
            // Высоты ряда и соседнего ряда (за краем — соседа) вдоль стороны.
            let row = |index: usize| -> [i32; N] {
                std::array::from_fn(|i| if along_x { heights[index][i] } else { heights[i][index] })
            };
            let own = row(line);
            let edge = if positive { line == N - 1 } else { line == 0 };
            let other: [i32; N] = if edge {
                std::array::from_fn(|i| {
                    let (x, z) = if along_x { (i, line) } else { (line, i) };
                    beyond.height(face, x as i32, z as i32)
                })
            } else {
                row(if positive { line + 1 } else { line - 1 })
            };
            if own.iter().zip(&other).all(|(own, other)| own <= other) {
                continue;
            }
            let corners = if edge {
                *border.get_or_insert_with(|| lights(cell + IVec3::from(face.normal()), face))
            } else {
                *inside.get_or_insert_with(|| lights(cell, face))
            };
            let mut start = 0;
            while start < N {
                let wall = |i: usize| (other[i] < own[i]).then_some((other[i], own[i]));
                let Some((low, high)) = wall(start) else {
                    start += 1;
                    continue;
                };
                let end = (start..N).take_while(|&i| wall(i) == Some((low, high))).count() + start;
                let (a, b, l) = (start as u32, end as u32, line as u32);
                let (min, max) = if along_x {
                    ([a, low as u32, l], [b, high as u32, l + 1])
                } else {
                    ([l, low as u32, a], [l + 1, high as u32, b])
                };
                parts
                    .for_texture(face, false)
                    .push_box_part(cell, min, max, face, layer, corners);
                start = end;
            }
        }
    }
}

/// Блок из одной пластины во всю клетку с просветами в текстуре (лестница, окно двери, люк):
/// пластина из пикселей на положительной стороне оси толщины — задняя сторона у `min`,
/// лицевая у `max`. Лестница в 1/16 — толщиной 2/16: перекладины выступают от стены.
fn thin_plate(neighborhood: &ChunkNeighborhood, cell: IVec3, textures: &[TextureId; 6]) -> Option<FacePlate> {
    let block = neighborhood.get(cell);
    let connections = shape::connections(block, cell, |p| neighborhood.get(p));
    let cuboids = shape::cuboids(block.def().shape, connections);
    let mut all = cuboids.iter();
    let cuboid = all.next()?;
    if all.next().is_some() {
        return None;
    }
    let full = SUB as u8;
    let mut thin = (0..3).filter(|&axis| cuboid.max[axis] - cuboid.min[axis] < full);
    let axis = thin.next()?;
    let whole = (0..3).all(|i| i == axis || (cuboid.min[i] == 0 && cuboid.max[i] == full));
    if thin.next().is_some() || !whole {
        return None;
    }
    let face = Face::ALL.into_iter().find(|face| face.normal()[axis] == 1)?;
    let texture = textures[face.index()];
    if !texture.has_holes() {
        return None;
    }
    let (mut min, mut max) = (i32::from(cuboid.min[axis]), i32::from(cuboid.max[axis]));
    if max - min == 1 {
        if max == SUB as i32 {
            min -= 1;
        } else {
            max += 1;
        }
    }
    Some(FacePlate {
        face,
        offset: min - SUB as i32,
        height: max - min,
        layer: texture.layer(),
        corners: [CornerLight::cell(neighborhood.light(cell)); 4],
        sway: false,
    })
}

/// Пиксельная пластина на грани клетки (`MeshData::push_face_plate`): сторона грани, сдвиг
/// задней стороны от плоскости грани и толщина в 1/16, слой текстуры, свет углов грани и
/// качание.
#[derive(Clone, Copy)]
struct FacePlate {
    face: Face,
    offset: i32,
    height: i32,
    layer: u32,
    corners: [CornerLight; 4],
    sway: bool,
}

/// Больше вершин в одном меше чанка не адресуют 16-битные индексы.
const MAX_MESH_VERTICES: usize = u16::MAX as usize + 1;

/// Растение из пиксельных пластин: сторона в вершине (`CROSS_FACE` или `DECOR_FACE`),
/// слой текстуры, свет клетки, качается ли и основание в 1/16 чанка (от него — ослабление
/// качания по высоте).
struct Plant {
    face: u32,
    layer: u32,
    light: CornerLight,
    sway: bool,
    base_y: i32,
}

/// Квады пластин на время сборки меша: целые маски слоёв и окна маски пучков травы —
/// `pixel_plate` на каждое растение заново считался бы дольше всего мешинга.
#[derive(Default)]
struct PlateCache {
    full: std::collections::HashMap<u32, Vec<PlateQuad>>,
    joined: std::collections::HashMap<(u32, u8), Vec<PlateQuad>>,
    windows: std::collections::HashMap<(u32, u8, u8, u8), Vec<PlateQuad>>,
    blobs: std::collections::HashMap<(u32, u8, u8), Vec<PlateQuad>>,
}

impl PlateCache {
    fn full(&mut self, layer: u32, mask: &PixelMask) -> &[PlateQuad] {
        self.full.entry(layer).or_insert_with(|| pixel_plate(mask))
    }

    /// Окно маски: столбцы `x0..x0 + width`, нижние `height` строк.
    fn window(
        &mut self,
        layer: u32,
        mask: &PixelMask,
        x0: u8,
        width: u8,
        height: u8,
    ) -> &[PlateQuad] {
        self.windows
            .entry((layer, x0, width, height))
            .or_insert_with(|| pixel_plate(&mask_window(mask, x0, width, height)))
    }

    /// Маска без крайних рядов у соединённых краёв `joins` (`FaceKey::joins`).
    fn joined(&mut self, layer: u32, mask: &PixelMask, joins: u8) -> &[PlateQuad] {
        self.joined.entry((layer, joins)).or_insert_with(|| {
            let last = PLATE_SIZE - 1;
            let mut mask = *mask;
            for (row, bits) in mask.iter_mut().enumerate() {
                let hidden_row = (joins & 4 != 0 && row == 0) || (joins & 8 != 0 && row == last);
                if hidden_row {
                    *bits = 0;
                }
                if joins & 1 != 0 {
                    *bits &= !1;
                }
                if joins & 2 != 0 {
                    *bits &= !(1 << last);
                }
            }
            pixel_plate(&mask)
        })
    }

    /// Пятно маски вокруг пикселя `seed` (`mask_blob`).
    fn blob(&mut self, layer: u32, mask: &PixelMask, seed: (u8, u8)) -> &[PlateQuad] {
        self.blobs
            .entry((layer, seed.0, seed.1))
            .or_insert_with(|| pixel_plate(&mask_blob(mask, seed)))
    }
}

/// Пятно: непрозрачные пиксели маски, связные (по сторонам) с пикселем `seed` = (столбец,
/// строка) и не дальше 2 от него по каждой оси — кусочек не больше 5×5.
fn mask_blob(mask: &PixelMask, seed: (u8, u8)) -> PixelMask {
    let (sx, sy) = (seed.0 as i32, seed.1 as i32);
    let size = PLATE_SIZE as i32;
    let mut blob = [0u16; PLATE_SIZE];
    let mut stack = vec![(sx, sy)];
    while let Some((x, y)) = stack.pop() {
        if (x - sx).abs() > 2
            || (y - sy).abs() > 2
            || !(0..size).contains(&x)
            || !(0..size).contains(&y)
            || mask[y as usize] >> x & 1 == 0
            || blob[y as usize] >> x & 1 == 1
        {
            continue;
        }
        blob[y as usize] |= 1 << x;
        stack.extend([(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)]);
    }
    blob
}

/// `n`-й непрозрачный пиксель маски (по строкам сверху, в строке — по столбцам) как
/// (столбец, строка); `n` меньше числа непрозрачных пикселей.
fn nth_pixel(mask: &PixelMask, mut n: u32) -> (u8, u8) {
    for (row, &bits) in mask.iter().enumerate() {
        let count = bits.count_ones();
        if n < count {
            let rest = (0..n).fold(bits, |bits, _| bits & (bits - 1));
            return (rest.trailing_zeros() as u8, row as u8);
        }
        n -= count;
    }
    unreachable!("в маске меньше непрозрачных пикселей, чем {n}")
}

/// Свет точки грани (`u`, `v` в текселях 0..=16): небо и блоки — билинейно от углов
/// (`CORNER_UVS`), AO — ближайшего угла.
fn face_light_at(corners: [CornerLight; 4], u: i32, v: i32) -> CornerLight {
    let (u, v) = (u.clamp(0, 16) as u32, v.clamp(0, 16) as u32);
    let weights = CORNER_UVS.map(|[cu, cv]| {
        (if cu == 1 { u } else { 16 - u }) * (if cv == 1 { v } else { 16 - v })
    });
    let mix = |level: fn(&CornerLight) -> u8| {
        let sum: u32 = (0..4).map(|k| weights[k] * level(&corners[k]) as u32).sum();
        ((sum + 128) / 256) as u8
    };
    let nearest = (0..4).max_by_key(|&k| weights[k]).unwrap_or(0);
    CornerLight {
        sky: mix(|corner| corner.sky),
        block: mix(|corner| corner.block),
        occlusion: corners[nearest].occlusion,
    }
}

/// Пиксели маски в столбцах `x0..x0 + width` и нижних `height` строках.
fn mask_window(mask: &PixelMask, x0: u8, width: u8, height: u8) -> PixelMask {
    let columns = (((1u32 << width) - 1) << x0) as u16;
    std::array::from_fn(|row| {
        if row >= PLATE_SIZE - height as usize {
            mask[row] & columns
        } else {
            0
        }
    })
}

/// Поворот смещения в плоскости XZ на `turns` четвертей оборота вокруг Y (без отражения:
/// обход углов граней сохраняется).
fn rotate_xz(offset: IVec3, turns: u32) -> IVec3 {
    (0..turns % 4).fold(offset, |o, _| IVec3::new(o.z, o.y, -o.x))
}

/// Непрозрачный меш, пока он строится: порции по отдельности (`OPAQUE_PARTS`).
#[derive(Default)]
struct OpaqueParts([MeshData; OPAQUE_PARTS]);

impl OpaqueParts {
    /// Порция грани стороны `face`: вырезанное, если в текстуре есть просветы.
    fn for_texture(&mut self, face: Face, holes: bool) -> &mut MeshData {
        if holes {
            self.cutout()
        } else {
            &mut self.0[side_part(face)]
        }
    }

    fn cutout(&mut self) -> &mut MeshData {
        &mut self.0[CUTOUT_PART]
    }

    fn vertex_count(&self) -> usize {
        self.0.iter().map(|part| part.vertices.len()).sum()
    }

    /// Дописать порции `other` к своим.
    fn append(&mut self, other: OpaqueParts) {
        for (part, extra) in self.0.iter_mut().zip(other.0) {
            let base = part.vertices.len() as u16;
            part.vertices.extend(extra.vertices);
            part.indices
                .extend(extra.indices.into_iter().map(|index| base + index));
        }
    }

    /// Порции подряд в одном меше и конец каждой в его индексах.
    fn concat(self) -> (MeshData, [u32; OPAQUE_PARTS]) {
        let mut mesh = MeshData::default();
        let mut ends = [0; OPAQUE_PARTS];
        for (part, end) in self.0.into_iter().zip(&mut ends) {
            let base = mesh.vertices.len();
            debug_assert!(base + part.vertices.len() <= u16::MAX as usize + 1);
            mesh.vertices.extend(part.vertices);
            mesh.indices
                .extend(part.indices.into_iter().map(|index| index + base as u16));
            *end = mesh.indices.len() as u32;
        }
        (mesh, ends)
    }
}

/// Какие грани параллелепипеда скрыты внутри формы: у бруса центр закрыт отростками
/// по сторонам соединений, а отросток — центром и соседом, к которому он тянется.
#[derive(Clone, Copy)]
enum CuboidRole {
    Whole,
    /// Центр бруса и его полутолщина.
    Center(u8),
    Arm(Face),
    /// Ножка кровати: верх упирается в днище.
    Leg,
    /// Ступень ступенек: низ лежит на нижней половине.
    Step,
}

impl CuboidRole {
    /// Роль части по её номеру в `shape::cuboids`: у бруса центр, затем отростки
    /// в порядке `Face::ALL`; у забора столб, затем по две перекладины на сторону.
    fn of(block_shape: BlockShape, index: usize, arms: shape::Arms) -> Self {
        let radius = match block_shape {
            BlockShape::Post { radius } => radius,
            BlockShape::Bed { .. } if index > 0 => return Self::Leg,
            BlockShape::Stairs { .. } if index > 0 => return Self::Step,
            // Торцы перекладины: у столба и у соседа.
            BlockShape::Fence if index > 0 => {
                let face = Face::ALL
                    .into_iter()
                    .filter(|face| arms[face.index()] > 0)
                    .nth((index - 1) / 2)
                    .expect("перекладина есть в маске");
                return Self::Arm(face);
            }
            _ => return Self::Whole,
        };
        if index == 0 {
            return Self::Center(radius);
        }
        let face = Face::ALL
            .into_iter()
            .filter(|face| arms[face.index()] > 0)
            .nth(index - 1)
            .expect("отросток есть в маске");
        Self::Arm(face)
    }

    fn hides(self, face: Face, arms: shape::Arms) -> bool {
        match self {
            Self::Whole => false,
            // Грань центра закрыта, только если отросток той же толщины.
            Self::Center(radius) => arms[face.index()] >= radius,
            Self::Arm(direction) => face == direction || face == direction.opposite(),
            Self::Leg => face == Face::PosY,
            Self::Step => face == Face::NegY,
        }
    }
}

/// Пучки низкой травы (`BlockShape::Tufts`) у чанка рядом с игроком: 2–4 на клетку (центр
/// не ближе 5/16 к краю — пучок не торчит из клетки), каждый —
/// две пиксельные пластины «плюсом» из окна текстуры травы 1:1 (нижние 6–11 строк, 6–10
/// столбцов: травинки растут из земли, их верх — свои кончики пикселей); 1/40 — цветок
/// целиком. Случайность — от мировых координат: при перестройке пучки не прыгают.
/// Вершин больше, чем адресуют индексы меша, — оставшиеся пучки не строятся.
pub fn build_decor(neighborhood: &ChunkNeighborhood, origin: IVec3, masks: &PixelMasks) -> MeshData {
    use super::noise::{SplitMix64, hash2};

    let mut mesh = MeshData::default();
    if neighborhood.present_flags() & TUFTS == 0 {
        return mesh;
    }
    let mut plates = PlateCache::default();
    for y in 0..CHUNK_SIZE as i32 {
        for z in 0..CHUNK_SIZE as i32 {
            for x in 0..CHUNK_SIZE as i32 {
                let cell = IVec3::new(x, y, z);
                if neighborhood.flags(cell) & TUFTS == 0 {
                    continue;
                }
                // Основание пучков в 1/16: на полублоке — ниже на его половину.
                let lowered = matches!(
                    neighborhood.get(cell - IVec3::Y).def().shape,
                    BlockShape::Slab
                );
                let base_y = y * SUB as i32 - if lowered { SUB as i32 / 2 } else { 0 };
                let light = CornerLight::cell(neighborhood.light(cell));
                // Тот же узор, что был у декора на блоке травы под этой клеткой.
                let world = origin + cell - IVec3::Y;
                let mut rng = SplitMix64(hash2(0x6772_6173, world.x, world.z) ^ world.y as u64);
                let roll = |rng: &mut SplitMix64, low: i32, high: i32| {
                    low + (rng.next() % (high - low + 1) as u64) as i32
                };
                let tufts = roll(&mut rng, 2, 4);
                for _ in 0..tufts {
                    let center = IVec3::new(
                        x * SUB as i32 + roll(&mut rng, 5, 11),
                        base_y,
                        z * SUB as i32 + roll(&mut rng, 5, 11),
                    );
                    let turns = roll(&mut rng, 0, 3) as u32;
                    let flower = match rng.next() % 40 {
                        0 => Some(TextureId::YellowFlower),
                        1 => Some(TextureId::RedFlower),
                        _ => None,
                    };
                    let width = roll(&mut rng, 6, 10) as u8;
                    let height = roll(&mut rng, 6, 11) as u8;
                    let shift = roll(&mut rng, 0, 15) as u8;
                    let layer = flower.unwrap_or(TextureId::TallGrass).layer();
                    let Some(mask) = masks.get(layer) else {
                        continue;
                    };
                    let (quads, pivot) = if flower.is_some() {
                        (plates.full(layer, mask), PLATE_SIZE as i32 / 2)
                    } else {
                        // Окно — внутри столбцов, где у травы есть пиксели.
                        let columns = mask.iter().fold(0u16, |all, row| all | row);
                        if columns == 0 {
                            continue;
                        }
                        let first = columns.trailing_zeros() as u8;
                        let last = 15 - columns.leading_zeros() as u8;
                        let width = width.min(last - first + 1);
                        let x0 = first + shift % (last - first + 2 - width);
                        let pivot = x0 as i32 + width as i32 / 2;
                        (plates.window(layer, mask, x0, width, height), pivot)
                    };
                    if mesh.vertices.len() + 2 * quads.len() * 4 > MAX_MESH_VERTICES {
                        return mesh;
                    }
                    let plant = Plant {
                        face: DECOR_FACE,
                        layer,
                        light,
                        sway: true,
                        base_y,
                    };
                    mesh.push_plus_plates(quads, center, pivot, turns, &plant, |_| true);
                }
            }
        }
    }
    mesh
}

/// Текстуры кровати повёрнуты к изголовью: у верха `v` — расстояние от изголовья, у боков
/// `u` — тоже (на обоих боках подушка с одной стороны); торцы — как у куба.
fn bed_uv(uv: &mut [u32; 2], face: Face, facing: Facing, local: [u32; 3]) {
    let axis = facing.face().axis();
    let from_head = if facing.face().normal()[axis] > 0 {
        SUB - local[axis]
    } else {
        local[axis]
    };
    match face.axis() {
        1 => *uv = [local[2 - axis], from_head],
        side if side != axis => uv[0] = from_head,
        _ => {}
    }
}

/// Листва: качающийся полупрозрачный куб (листья, хвоя).
fn is_foliage(def: &super::block::BlockDef) -> bool {
    def.waves && matches!(def.shape, BlockShape::Cube)
}

/// Углы грани `face` параллелепипеда `min..max` (в 1/16 клетки) в порядке `FACE_CORNERS` и
/// их UV: текстура привязана к блоку, как у целой грани куба.
#[inline]
fn box_face_corners(min: [u32; 3], max: [u32; 3], face: Face) -> [([u32; 3], [u32; 2]); 4] {
    let (u_axis, v_axis) = FACE_UV_AXES[face.index()];
    let [flip_u, flip_v] = BOX_UV_FLIPS[face.index()];
    let mut out = [([0; 3], [0; 2]); 4];
    for (slot, corner) in out.iter_mut().zip(FACE_CORNERS[face.index()]) {
        let local = [0, 1, 2].map(|i| if corner[i] == 1 { max[i] } else { min[i] });
        let along = |axis: usize, flip: bool| if flip { SUB - local[axis] } else { local[axis] };
        *slot = (local, [along(u_axis, flip_u), along(v_axis, flip_v)]);
    }
    out
}

/// Отражены ли u и v грани относительно её осей (`FACE_UV_AXES`): у угла с координатой 0 по
/// оси UV равна 1 (`CORNER_UVS`).
const BOX_UV_FLIPS: [[bool; 2]; 6] = {
    let mut flips = [[false; 2]; 6];
    let mut face = 0;
    while face < 6 {
        let axes = [FACE_UV_AXES[face].0, FACE_UV_AXES[face].1];
        let mut k = 0;
        while k < 4 {
            let mut a = 0;
            while a < 2 {
                if FACE_CORNERS[face][k][axes[a]] == 0 && CORNER_UVS[k][a] == 1 {
                    flips[face][a] = true;
                }
                a += 1;
            }
            k += 1;
        }
        face += 1;
    }
    flips
};

/// Пышная грань листвы клетки: полуприрост стороны и вынос наружу, в 1/16.
fn leaf_offsets(cell: IVec3, face: Face) -> (i32, i32) {
    let jitter = cell_hash(cell.as_uvec3(), face.index() as u32);
    (5 + (jitter % 3) as i32, 2 + ((jitter >> 4) % 3) as i32)
}

/// Псевдослучайное число для клетки — разброс пышных граней листвы.
fn cell_hash(cell: UVec3, salt: u32) -> u32 {
    let mut h = cell.x.wrapping_mul(0x9e37_79b1)
        ^ cell.y.wrapping_mul(0x85eb_ca77)
        ^ cell.z.wrapping_mul(0xc2b2_ae3d)
        ^ salt.wrapping_mul(0x27d4_eb2f);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^ (h >> 12)
}

impl MeshData {
    /// Пышная грань листвы: квадрат грани, увеличенный примерно в 1.35 раза и вынесенный
    /// наружу на 2–4 шестнадцатых (у каждой клетки по-своему — соседние не совпадают).
    fn push_leaf_face(&mut self, cell: IVec3, face: Face, layer: u32, corners: [CornerLight; 4]) {
        let (grow, push) = leaf_offsets(cell, face);
        let axis = face.axis();
        let sign = face.normal()[axis];
        let base = self.vertices.len() as u16;
        for (corner, (uv, light)) in FACE_CORNERS[face.index()]
            .iter()
            .zip(CORNER_UVS.into_iter().zip(corners))
        {
            let mut position = IVec3::ZERO;
            for i in 0..3 {
                let at = corner[i] as i32 * SUB as i32;
                position[i] = if i == axis {
                    at + sign * push
                } else if corner[i] == 1 {
                    at + grow
                } else {
                    at - grow
                };
            }
            // UV растут вместе с квадратом; сдвиг на повтор текстуры держит их положительными.
            let uv = uv.map(|c| {
                if c == 1 {
                    2 * SUB + grow as u32
                } else {
                    SUB - grow as u32
                }
            });
            self.vertices.push(BlockVertex::new(
                cell * SUB as i32 + position,
                uv,
                face.index() as u32,
                layer,
                light,
                true,
            ));
        }
        let [a, b, c, d] = corners.map(CornerLight::brightness);
        let indices = if b + d > a + c {
            [1, 2, 3, 1, 3, 0]
        } else {
            [0, 1, 2, 0, 2, 3]
        };
        self.indices
            .extend(indices.into_iter().map(|offset| base + offset));
    }

    /// Пиксельная пластина `quads` на грани стороны `face` клетки: оси пластины x, y, z
    /// идут в u, −v грани (UV растут от её угла с UV (0, 0), `CORNER_UVS`) и нормаль, задняя
    /// сторона — в `plate.offset` 1/16 от плоскости грани клетки, лицевая — на `plate.height`
    /// дальше. Пиксели пластины стоят над теми же пикселями грани; свет — билинейно от
    /// `plate.corners`, стенки — темнее на ступень AO, сторона вершины — своя у каждой
    /// стенки. Берутся только квады сторон, для которых `keep` верно.
    fn push_face_plate(
        &mut self,
        quads: &[PlateQuad],
        cell: IVec3,
        plate: &FacePlate,
        keep: impl Fn(PlateSide) -> bool,
    ) {
        let FacePlate {
            face,
            offset,
            height,
            layer,
            corners,
            sway,
        } = *plate;
        // Углы грани с UV (0, 1), (1, 0) и (0, 0) — `CORNER_UVS`.
        let [c0, _, c2, c3] = FACE_CORNERS[face.index()].map(|c| UVec3::from(c).as_ivec3());
        let (u_axis, v_axis) = (c2 - c3, c0 - c3);
        let normal = IVec3::from(face.normal());
        let origin = (cell + c3) * SUB as i32 + normal * offset;
        // Оси пластины x, y, z идут в u, −v и нормаль грани; при отражении обход обратный.
        let flipped = u_axis.dot((-v_axis).cross(normal)) < 0;
        let indices = if flipped {
            [0, 2, 1, 0, 3, 2]
        } else {
            [0, 1, 2, 0, 2, 3]
        };
        let size = PLATE_SIZE as i32;
        for quad in quads.iter().filter(|quad| keep(quad.side)) {
            let outward = match quad.side {
                PlateSide::Front => normal,
                PlateSide::Back => -normal,
                PlateSide::Left => -u_axis,
                PlateSide::Right => u_axis,
                PlateSide::Top => -v_axis,
                PlateSide::Bottom => v_axis,
            };
            let side = Face::ALL
                .into_iter()
                .find(|face| IVec3::from(face.normal()) == outward)
                .expect("сторона пластины — по оси");
            let base = self.vertices.len() as u16;
            for (corner, uv) in quad.corners.iter().zip(quad.uv) {
                let [x, y, z] = corner.map(i32::from);
                let position = origin + u_axis * x + v_axis * (size - y) + normal * (z * height);
                let mut light = face_light_at(corners, x, size - y);
                if !quad.side.is_face() {
                    light.occlusion = (light.occlusion + 1).min(3);
                }
                let [u, v] = uv.map(|c| (c * 16.0).round() as u32);
                self.vertices.push(
                    BlockVertex::new(
                        position,
                        [u / 16, v / 16],
                        side.index() as u32,
                        layer,
                        light,
                        sway,
                    )
                    .with_uv_fraction([u % 16, v % 16]),
                );
            }
            self.indices.extend(indices.map(|offset| base + offset));
        }
    }

    /// Наклонная пластинка листвы над верхом кроны (на половине клеток): разбивает плоскую
    /// крышку кроны. Освещается как растение, видна с обеих сторон.
    fn push_leaf_card(&mut self, cell: IVec3, layer: u32, light: CornerLight) {
        let jitter = cell_hash(cell.as_uvec3(), 9);
        if jitter.is_multiple_of(2) {
            return;
        }
        let half = SUB as i32 * 6 / 10;
        let lift = 4 + ((jitter >> 3) % 4) as i32;
        let tilt = 5 + ((jitter >> 6) % 4) as i32;
        // Ось наклона — вдоль X или Z, сторона — по хешу.
        let along_x = (jitter >> 9).is_multiple_of(2);
        let center = cell * SUB as i32 + IVec3::new(8, SUB as i32 + lift, 8);
        let (side, rise) = if along_x {
            (IVec3::new(half, 0, 0), IVec3::new(0, tilt, half))
        } else {
            (IVec3::new(0, 0, half), IVec3::new(half, tilt, 0))
        };
        let corners = [
            center - side - rise,
            center + side - rise,
            center + side + rise,
            center - side + rise,
        ];
        let base = self.vertices.len() as u16;
        for (corner, uv) in corners.into_iter().zip(CORNER_UVS) {
            self.vertices.push(BlockVertex::new(
                corner,
                uv.map(|c| c * SUB),
                CROSS_FACE,
                layer,
                light,
                true,
            ));
        }
        self.indices
            .extend([0, 1, 2, 0, 2, 3, 0, 2, 1, 0, 3, 2].map(|offset| base + offset));
    }

    /// Грани параллелепипеда блока неполной формы. Грань на границе блока скрыта, если её
    /// закрывает сосед; свет углов сглажен, как у целых граней (`corner_light`), от клетки
    /// перед гранью (на границе) или своей (внутри).
    fn push_cuboid(
        parts: &mut OpaqueParts,
        neighborhood: &ChunkNeighborhood,
        cell: IVec3,
        cuboid: Cuboid,
        role: CuboidRole,
        connections: shape::Arms,
        textures: &[super::block::TextureId; 6],
    ) {
        let block = neighborhood.get(cell);
        for face in Face::ALL {
            if role.hides(face, connections) {
                continue;
            }
            let axis = face.axis();
            let positive = face.normal()[axis] > 0;
            let on_border = if positive {
                cuboid.max[axis] == shape::SUB
            } else {
                cuboid.min[axis] == 0
            };
            let light_cell = if on_border {
                let front = cell + IVec3::from(face.normal());
                let neighbor = neighborhood.get(front);
                // Соседние полублоки (и половины кроватей) закрывают друг другу бока, такие же
                // ступеньки — бока поперёк подъёма; слой снега закрыт сбоку слоем не ниже себя.
                let same_slab = axis != 1
                    && match (block.def().shape, neighbor.def().shape) {
                        (BlockShape::Slab, _) => neighbor == block,
                        (BlockShape::Stairs { facing }, _) => {
                            neighbor == block && axis != facing.face().axis()
                        }
                        (BlockShape::Layer { height }, BlockShape::Layer { height: other }) => {
                            other >= height
                        }
                        _ => false,
                    };
                let beds = axis != 1 && block.bed_part().is_some() && neighbor.bed_part().is_some();
                if neighbor.is_opaque()
                    || shape::covers(neighbor, face.opposite())
                    || same_slab
                    || beds
                {
                    continue;
                }
                front
            } else {
                cell
            };
            let lights: [CornerLight; 4] =
                std::array::from_fn(|corner| corner_light(neighborhood, light_cell, face, corner));

            let texture = textures[face.index()];
            let target = parts.for_texture(face, texture.has_holes());
            let base = target.vertices.len() as u16;
            let (u_axis, v_axis) = FACE_UV_AXES[face.index()];
            let corners = FACE_CORNERS[face.index()];
            // Текстура привязана к блоку: та же ориентация, что у целой грани куба.
            let flip_u = corners
                .iter()
                .zip(CORNER_UVS)
                .any(|(corner, uv)| corner[u_axis] == 0 && uv[0] == 1);
            let flip_v = corners
                .iter()
                .zip(CORNER_UVS)
                .any(|(corner, uv)| corner[v_axis] == 0 && uv[1] == 1);
            let origin = cell.as_uvec3() * SUB;
            for (corner, light) in corners.into_iter().zip(lights) {
                let local: [u32; 3] = std::array::from_fn(|i| {
                    if corner[i] == 1 {
                        cuboid.max[i] as u32
                    } else {
                        cuboid.min[i] as u32
                    }
                });
                let along = |axis: usize, flip: bool| {
                    if flip { SUB - local[axis] } else { local[axis] }
                };
                let mut uv = [along(u_axis, flip_u), along(v_axis, flip_v)];
                if let BlockShape::Bed { facing, .. } = block.def().shape {
                    bed_uv(&mut uv, face, facing, local);
                }
                target.vertices.push(BlockVertex::new(
                    (origin + UVec3::from(local)).as_ivec3(),
                    uv,
                    face.index() as u32,
                    texture.layer(),
                    light,
                    false,
                ));
            }
            target
                .indices
                .extend([0, 1, 2, 0, 2, 3].into_iter().map(|offset| base + offset));
        }
    }

    /// Грань `face` параллелепипеда `min..max` (в 1/16) клетки `cell` со сглаженным светом
    /// углов; текстура привязана к блоку, как у целой грани куба.
    fn push_box_face(
        &mut self,
        cell: IVec3,
        min: [u32; 3],
        max: [u32; 3],
        face: Face,
        layer: u32,
        corners: [CornerLight; 4],
    ) {
        self.push_box_corners(cell, box_face_corners(min, max, face), face, layer, corners);
    }

    /// Квад грани по углам `box_face_corners`.
    fn push_box_corners(
        &mut self,
        cell: IVec3,
        box_corners: [([u32; 3], [u32; 2]); 4],
        face: Face,
        layer: u32,
        corners: [CornerLight; 4],
    ) {
        let base = self.vertices.len() as u16;
        let origin = cell.as_uvec3() * SUB;
        for ((local, uv), light) in box_corners.into_iter().zip(corners) {
            self.vertices.push(BlockVertex::new(
                (origin + UVec3::from(local)).as_ivec3(),
                uv,
                face.index() as u32,
                layer,
                light,
                false,
            ));
        }
        let indices = quad_indices(split_through_1_3(&corners));
        self.indices
            .extend(indices.into_iter().map(|offset| base + offset));
    }

    /// Часть грани `face` параллелепипеда (`push_box_face`), свет углов — билинейно от
    /// `corners` целой грани клетки.
    fn push_box_part(
        &mut self,
        cell: IVec3,
        min: [u32; 3],
        max: [u32; 3],
        face: Face,
        layer: u32,
        corners: [CornerLight; 4],
    ) {
        let box_corners = box_face_corners(min, max, face);
        let lights = box_corners.map(|(_, [u, v])| face_light_at(corners, u as i32, v as i32));
        self.push_box_corners(cell, box_corners, face, layer, lights);
    }

    /// Две пиксельные пластины толщиной 1/16 «плюсом»: первая — вдоль X (лицом к +Z), вторая —
    /// она же, повёрнутая на четверть оборота; обе — ещё на `turns` четвертей. `center` —
    /// середина основания в 1/16 чанка; пластина стоит пикселем `pivot` (по x) на центре, а
    /// по толщине — сразу перед ним (сетка 1/16 не делит толщину пополам). Квады
    /// односторонние: у пластины есть и лицевая, и задняя сторона. Берутся только квады
    /// сторон, для которых `keep` верно.
    fn push_plus_plates(
        &mut self,
        quads: &[PlateQuad],
        center: IVec3,
        pivot: i32,
        turns: u32,
        plant: &Plant,
        keep: impl Fn(PlateSide) -> bool,
    ) {
        for turn in [turns, turns + 1] {
            for quad in quads.iter().filter(|quad| keep(quad.side)) {
                let base = self.vertices.len() as u16;
                // Стенки темнее лицевой стороны (верхние — нет): объём виден и в тени.
                let occlusion = match quad.side {
                    PlateSide::Front | PlateSide::Back | PlateSide::Top => 0,
                    PlateSide::Left | PlateSide::Right => 1,
                    PlateSide::Bottom => 2,
                };
                let light = CornerLight {
                    occlusion,
                    ..plant.light
                };
                for (corner, uv) in quad.corners.iter().zip(quad.uv) {
                    let local = IVec3::new(
                        corner[0] as i32 - pivot,
                        corner[1] as i32,
                        corner[2] as i32 - 1,
                    );
                    let position = center + rotate_xz(local, turn);
                    // UV пластины — в текселях с шагом 1/16: целые и шестнадцатые доли.
                    let [u, v] = uv.map(|c| (c * 16.0).round() as u32);
                    let height = (position.y - plant.base_y).clamp(0, SUB as i32) as u32;
                    let sway = plant.sway && height > 0;
                    self.vertices.push(
                        BlockVertex::new(
                            position,
                            [u / 16, v / 16],
                            plant.face,
                            plant.layer,
                            light,
                            sway,
                        )
                        .with_uv_fraction([u % 16, v % 16])
                        .with_sway_fade(if sway { SUB - height } else { 0 }),
                    );
                }
                self.indices
                    .extend([0, 1, 2, 0, 2, 3].map(|offset| base + offset));
            }
        }
    }

    fn push_cross(
        &mut self,
        cell: UVec3,
        layer: u32,
        light: CornerLight,
        waves: bool,
        lowered: bool,
    ) {
        for quad in CROSS_QUADS {
            let base = self.vertices.len() as u16;
            for (corner, uv) in quad.iter().zip(CORNER_UVS) {
                let mut position = ((cell + UVec3::from(*corner)) * SUB).as_ivec3();
                // Растение на полублоке стоит на его верху.
                if lowered {
                    position.y -= SUB as i32 / 2;
                }
                // Стебель стоит в земле: качается только верх.
                let sway = waves && corner[1] == 1;
                self.vertices.push(BlockVertex::new(
                    position,
                    uv.map(|c| c * SUB),
                    CROSS_FACE,
                    layer,
                    light,
                    sway,
                ));
            }
            // Обе стороны: лицевая и обратная (back-face culling включён).
            self.indices.extend(
                [0, 1, 2, 0, 2, 3, 0, 2, 1, 0, 3, 2]
                    .into_iter()
                    .map(|offset| base + offset),
            );
        }
    }

    /// Прямоугольник грани: `origin` — минимальный угол ячеек, `extent` — размер в блоках
    /// (по оси нормали всегда 1). UV растут вместе с размером, текстура повторяется по блокам.
    fn push_quad(&mut self, origin: UVec3, extent: UVec3, face: Face, key: &FaceKey) {
        let base = self.vertices.len() as u16;
        let (u_axis, v_axis) = FACE_UV_AXES[face.index()];

        for (corner, ([cu, cv], light)) in FACE_CORNERS[face.index()]
            .iter()
            .zip(CORNER_UVS.into_iter().zip(key.corners))
        {
            let position = ((origin + UVec3::from(*corner) * extent) * SUB).as_ivec3();
            let uv = [cu * extent[u_axis] * SUB, cv * extent[v_axis] * SUB];
            self.vertices.push(
                BlockVertex::new(
                    position,
                    uv,
                    face.index() as u32,
                    key.layer,
                    light,
                    key.sway,
                )
                .with_joins(key.joins),
            );
        }

        let indices = quad_indices(split_through_1_3(&key.corners));
        self.indices
            .extend(indices.into_iter().map(|offset| base + offset));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::world::lighting::{LightRegion, compute_column_light};

    fn neighborhood(world: &World, chunk: IVec3) -> ChunkNeighborhood {
        let pos = ChunkPos(chunk);
        let light = compute_column_light(&LightRegion::gather(world, pos.column()));
        NeighborhoodSnapshot::gather(world, pos, Arc::new(light)).build()
    }

    /// Меш с развёрнутыми квадами: их вершины — в начале `opaque`, как до упаковки.
    fn mesh_of(world: &World, chunk: IVec3) -> ChunkMesh {
        expanded(build_chunk_mesh(&neighborhood(world, chunk), None))
    }

    fn expanded(mut mesh: ChunkMesh) -> ChunkMesh {
        let mut opaque = MeshData::default();
        for quad in std::mem::take(&mut mesh.quads) {
            let (vertices, indices) = quad.vertices();
            let base = opaque.vertices.len() as u16;
            opaque.vertices.extend(vertices);
            opaque.indices.extend(indices.map(|index| base + index));
        }
        let base = opaque.vertices.len() as u16;
        opaque.vertices.extend(&mesh.opaque.vertices);
        opaque
            .indices
            .extend(mesh.opaque.indices.iter().map(|index| base + index));
        mesh.opaque = opaque;
        mesh
    }

    fn quads(mesh: &MeshData) -> usize {
        assert_eq!(mesh.vertices.len() * 6, mesh.indices.len() * 4);
        mesh.indices.len() / 6
    }

    fn quad_count(world: &World, chunk: IVec3) -> usize {
        let mesh = mesh_of(world, chunk);
        quads(&mesh.opaque) + quads(&mesh.translucent)
    }

    /// Квады одной стороны.
    fn side_quads(mesh: &MeshData, face: Face) -> Vec<&[BlockVertex]> {
        mesh.vertices
            .chunks(4)
            .filter(|quad| quad[0].face() == face.index())
            .collect()
    }

    /// Замер мешинга на настоящем рельефе: `cargo test --release bench_meshing -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_meshing() {
        use crate::world::generation::TerrainGenerator;
        use std::time::{Duration, Instant};

        let generator = TerrainGenerator::new(42);
        let mut world = World::default();
        for cz in -2..=2 {
            for cx in -2..=2 {
                for (pos, chunk) in generator.generate_column(cx, cz) {
                    world.insert_chunk(pos, chunk);
                }
            }
        }
        let masks = crate::renderer::pixel_masks_from_pack();
        let (mut copy, mut build, mut decor) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
        let mut detailed = Duration::ZERO;
        let (mut meshed, mut skipped, mut quads_total) = (0, 0, 0);
        // Треугольники вырезанного без пластин и с ними, вершины декора; наибольший меш рядом.
        let (mut cutout, mut cutout_near, mut decor_vertices, mut largest) = (0, 0, 0, 0);
        for cz in -1..=1 {
            for cx in -1..=1 {
                let column = glam::IVec2::new(cx, cz);
                let light = Arc::new(compute_column_light(&LightRegion::gather(&world, column)));
                for cy in MIN_CHUNK_Y..crate::world::MAX_CHUNK_Y {
                    let pos = ChunkPos(IVec3::new(cx, cy, cz));
                    if has_no_faces(&world, pos) {
                        skipped += 1;
                        continue;
                    }
                    let snapshot = NeighborhoodSnapshot::gather(&world, pos, light.clone());
                    let started = Instant::now();
                    let neighborhood = snapshot.build();
                    copy += started.elapsed();
                    let started = Instant::now();
                    let mesh = build_chunk_mesh(&neighborhood, None);
                    build += started.elapsed();
                    let started = Instant::now();
                    let near = build_chunk_mesh(&neighborhood, Some(&masks));
                    detailed += started.elapsed();
                    let started = Instant::now();
                    let tufts = build_decor(&neighborhood, pos.origin(), &masks);
                    decor += started.elapsed();
                    let cutout_of = |mesh: &ChunkMesh| {
                        let start = mesh.opaque_parts[CUTOUT_PART - 1] as usize;
                        (mesh.opaque_parts[DETAIL_PART] as usize - start) / 3
                    };
                    cutout += cutout_of(&mesh);
                    cutout_near += cutout_of(&near);
                    decor_vertices += tufts.vertices.len();
                    largest = largest
                        .max(near.opaque.vertices.len())
                        .max(tufts.vertices.len());
                    meshed += 1;
                    quads_total += mesh.quads.len()
                        + (mesh.opaque.indices.len() + mesh.translucent.indices.len()) / 6;
                }
            }
        }
        let n = meshed as u32;
        println!(
            "чанков {meshed} (пропущено {skipped}), квадов в среднем {}: копия {:?}, меш {:?}, декор {:?} на чанк",
            quads_total / meshed,
            copy / n,
            build / n,
            decor / n
        );
        println!(
            "рядом с игроком: меш с пиксельными растениями {:?} на чанк; треугольников \
             вырезанного {} → {}, вершин декора {} в среднем; наибольший меш {} вершин (предел {MAX_MESH_VERTICES})",
            detailed / n,
            cutout / meshed,
            cutout_near / meshed,
            decor_vertices / meshed,
            largest
        );
        crate::bench::report_time(
            "меш чанка с копией окрестности",
            (copy + build) / n,
            Duration::from_micros(250),
        );
    }

    /// Чанк камня в толще камня мешить не нужно; стоит открыть одного соседа
    /// или вырезать полость — нужно, и меш тогда действительно не пуст.
    #[test]
    fn enclosed_and_empty_chunks_are_skipped() {
        let mut world = World::default();
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let pos = ChunkPos(IVec3::new(dx, dy, dz));
                    world.insert_chunk(pos, Chunk::uniform(BlockId::STONE));
                }
            }
        }
        let center = ChunkPos(IVec3::ZERO);
        assert!(has_no_faces(&world, center));
        assert!(has_no_faces(&world, ChunkPos(IVec3::new(5, 0, 0))));

        // Руда в камне ничего не меняет, воздух на краю соседа — открывает чанк.
        world.set_block(IVec3::new(4, 4, 4), BlockId::COAL_ORE);
        assert!(has_no_faces(&world, center));
        world.set_block(IVec3::new(4, 16, 4), BlockId::AIR);
        assert!(!has_no_faces(&world, center));
        assert!(quad_count(&world, IVec3::ZERO) > 0);
        world.set_block(IVec3::new(4, 16, 4), BlockId::STONE);
        assert!(has_no_faces(&world, center));

        world.set_block(IVec3::new(8, 8, 8), BlockId::AIR);
        assert!(!has_no_faces(&world, center));
        assert!(quad_count(&world, IVec3::ZERO) > 0);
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
    fn equal_lit_neighbors_merge_into_one_quad() {
        let mut world = World::default();
        for x in 2..7 {
            world.set_block(IVec3::new(x, 4, 5), BlockId::STONE);
        }
        let mesh = mesh_of(&world, IVec3::ZERO);
        // Верх и бок под открытым небом освещены одинаково — по одному квадрату на ряд.
        assert_eq!(side_quads(&mesh.opaque, Face::PosY).len(), 1);
        assert_eq!(side_quads(&mesh.opaque, Face::PosZ).len(), 1);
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

        let mesh = mesh_of(&world, IVec3::ZERO);
        // Вода 2×1: верх, ±Z — по одному слитому прямоугольнику, два торца по X,
        // низ — только под второй клеткой (под первой песок).
        assert_eq!(quads(&mesh.translucent), 6);
        // Песок под водой виден через неё: все 6 граней.
        assert_eq!(quads(&mesh.opaque), 6);
    }

    /// Течение ниже клетки строится по клетке на своей высоте; источник рядом с ним
    /// достраивает полоску бока над течением, но не грань внутри воды.
    #[test]
    fn flowing_water_surface_is_lowered_and_source_gets_a_strip() {
        use crate::world::block::Level;
        let mut world = World::default();
        let flow = BlockId::WATER.with(Level(4));
        world.set_block(IVec3::new(3, 4, 5), BlockId::WATER);
        world.set_block(IVec3::new(4, 4, 5), flow);
        for x in 3..=4 {
            world.set_block(IVec3::new(x, 3, 5), BlockId::STONE);
        }
        let mesh = mesh_of(&world, IVec3::ZERO);
        let tops: Vec<i32> = mesh
            .translucent
            .vertices
            .iter()
            .map(|vertex| (vertex.position >> 9 & 0x1ff) as i32 - POSITION_BIAS)
            .collect();
        let height = i32::from(crate::world::block::WATER_LIQUID.height(flow));
        assert!(height < 16);
        // Верх течения — на его высоте (позиции в 1/16).
        assert!(tops.contains(&(4 * 16 + height)), "{tops:?}");
        // Источник: верх, торец −X, ±Z и полоска над течением; течение: верх, торец +X, ±Z.
        assert_eq!(quads(&mesh.translucent), 9);
    }

    /// Низкая трава — только пучками декора, в основном меше её нет; мелочь из
    /// параллелепипедов — в основном меше.
    #[test]
    fn short_grass_is_decor_and_clutter_is_meshed() {
        let mut world = World::default();
        world.set_block(IVec3::new(3, 4, 5), BlockId::GRASS);
        world.set_block(IVec3::new(3, 5, 5), BlockId::SHORT_GRASS);
        let around = neighborhood(&world, IVec3::ZERO);
        let mesh = build_chunk_mesh(&around, None);
        let decor = build_decor(&around, IVec3::ZERO, &crate::renderer::pixel_masks_from_pack());
        assert!(!decor.vertices.is_empty());
        assert!(decor.vertices.iter().all(|vertex| vertex.face() == DECOR_FACE as usize));
        let before = mesh.opaque.vertices.len();

        world.set_block(IVec3::new(8, 5, 5), BlockId::PEBBLES);
        let mesh = build_chunk_mesh(&neighborhood(&world, IVec3::ZERO), None);
        assert!(mesh.opaque.vertices.len() > before);
    }

    /// Два стекла рядом по X: у их передних граней общий край отмечен, внешние — нет.
    #[test]
    fn glass_faces_mark_joined_edges() {
        let mut world = World::default();
        world.set_block(IVec3::new(4, 4, 4), BlockId::GLASS);
        world.set_block(IVec3::new(5, 4, 4), BlockId::GLASS);
        let mesh = build_chunk_mesh(&neighborhood(&world, IVec3::ZERO), None);
        let joins: Vec<u32> = mesh
            .opaque
            .vertices
            .iter()
            .filter(|vertex| vertex.face() == Face::PosZ.index())
            .map(|vertex| (vertex.uv >> 20) & 15)
            .collect();
        // У +Z u растёт по +X: у левого стекла соединён край u = 1, у правого — u = 0; маски
        // разные, грани не слились.
        let mut masks = joins.clone();
        masks.sort_unstable();
        masks.dedup();
        assert_eq!(masks, vec![0b01, 0b10]);
    }

    #[test]
    fn opaque_parts_hold_one_side_each_and_cutout_last() {
        let mut world = World::default();
        world.set_block(IVec3::new(3, 4, 5), BlockId::STONE);
        world.set_block(IVec3::new(8, 4, 5), BlockId::STONE_SLAB);
        world.set_block(IVec3::new(3, 4, 10), BlockId::OAK_LEAVES);
        world.set_block(IVec3::new(8, 4, 10), BlockId::GLASS);
        world.set_block(IVec3::new(12, 4, 10), BlockId::TALL_GRASS);
        let mesh = build_chunk_mesh(&neighborhood(&world, IVec3::ZERO), None);
        assert_eq!(
            *mesh.opaque_parts.last().unwrap() as usize,
            mesh.opaque.indices.len()
        );
        assert_eq!(*mesh.quad_parts.last().unwrap() as usize, mesh.quads.len());

        let holes = |vertex: &BlockVertex| TextureId::ALL[vertex.layer() as usize].has_holes();
        // Камень — упакованными квадами, по одному на сторону.
        let mut start = 0;
        for (part, &end) in mesh.quad_parts.iter().enumerate() {
            let face = SIDE_ORDER[part];
            assert_eq!(end - start, 1, "{face:?}");
            let (vertices, _) = mesh.quads[start as usize].vertices();
            assert!(
                vertices
                    .iter()
                    .all(|v| v.face() == face.index() && !holes(v))
            );
            start = end;
        }
        // Полублок — вершинами в порциях своих сторон; листва, стекло и трава — в вырезанном.
        let mut start = 0;
        for (part, &end) in mesh.opaque_parts.iter().enumerate() {
            let indices = &mesh.opaque.indices[start as usize..end as usize];
            start = end;
            let vertices: Vec<BlockVertex> = indices
                .iter()
                .map(|&index| mesh.opaque.vertices[index as usize])
                .collect();
            if part == DETAIL_PART {
                // Без масок пикселей стенок пластин нет.
                assert!(vertices.is_empty());
            } else if part == CUTOUT_PART {
                assert!(vertices.iter().all(holes));
                assert!(!vertices.is_empty());
            } else {
                let face = SIDE_ORDER[part];
                assert!(
                    vertices
                        .iter()
                        .all(|v| v.face() == face.index() && !holes(v))
                );
                assert_eq!(indices.len(), 6, "{face:?}");
            }
        }
    }

    #[test]
    fn quad_tables_in_shader_match_mesher() {
        let shader = include_str!("../../shaders/block.wgsl");
        let vec3 = |c: [u32; 3]| format!("vec3<u32>({}u, {}u, {}u)", c[0], c[1], c[2]);
        for corners in FACE_CORNERS {
            let row = format!("array<vec3<u32>, 4>({})", corners.map(vec3).join(", "));
            assert!(shader.contains(&row), "{row}");
        }
        let uvs = CORNER_UVS
            .map(|[u, v]| format!("vec2<u32>({u}u, {v}u)"))
            .join(", ");
        assert!(shader.contains(&uvs), "{uvs}");
        let axes = FACE_UV_AXES
            .map(|(u, v)| format!("vec2<u32>({u}u, {v}u)"))
            .join(", ");
        assert!(shader.contains(&axes), "{axes}");
        assert!(shader.contains(&format!("* {SUB}u + vec3<u32>({POSITION_BIAS}u)")));
    }

    #[test]
    fn packed_quad_expands_to_the_vertices_of_push_quad() {
        let key = FaceKey {
            layer: 77,
            translucent: false,
            holes: false,
            sway: false,
            corners: [(60, 0, 0), (37, 14, 1), (1, 59, 2), (0, 30, 3)].map(
                |(sky, block, occlusion)| CornerLight {
                    sky,
                    block,
                    occlusion,
                },
            ),
            joins: 0,
        };
        for face in Face::ALL {
            for (origin, size) in [
                (UVec3::ZERO, (1, 1)),
                (UVec3::ZERO, (16, 16)),
                (UVec3::new(5, 3, 9), (7, 4)),
            ] {
                let (u_axis, v_axis) = FACE_UV_AXES[face.index()];
                let mut extent = UVec3::ONE;
                extent[u_axis] = size.0;
                extent[v_axis] = size.1;
                let mut expected = MeshData::default();
                expected.push_quad(origin, extent, face, &key);
                let (vertices, indices) = PackedQuad::new(origin, extent, face, &key).vertices();
                assert_eq!(
                    vertices.as_slice(),
                    expected.vertices.as_slice(),
                    "{face:?}"
                );
                assert_eq!(indices.as_slice(), expected.indices.as_slice(), "{face:?}");
            }
        }
        assert!(PackedQuad::new(UVec3::ZERO, UVec3::ONE, Face::PosY, &key).has_sky_light());
    }

    #[test]
    fn neighborhood_reads_negative_neighbor() {
        let mut world = World::default();
        world.set_block(IVec3::new(0, 16, 0), BlockId::STONE);
        world.set_block(IVec3::new(-1, 15, -1), BlockId::DIRT);
        let neighborhood = neighborhood(&world, IVec3::Y);
        assert_eq!(neighborhood.get(IVec3::ZERO), BlockId::STONE);
        assert_eq!(neighborhood.get(IVec3::NEG_ONE), BlockId::DIRT);
    }

    #[test]
    fn solid_chunk_has_only_outer_surface() {
        let mut world = World::default();
        for y in 0..16 {
            for z in 0..16 {
                for x in 0..16 {
                    world.set_block(IVec3::new(x, y, z), BlockId::STONE);
                }
            }
        }
        let mesh = mesh_of(&world, IVec3::ZERO);
        let area: u32 = mesh.opaque.vertices.chunks(4).map(quad_area).sum();
        assert_eq!(area, 6 * 16 * 16);
    }

    fn quad_area(quad: &[BlockVertex]) -> u32 {
        let (u_axis, v_axis) = FACE_UV_AXES[quad[0].face()];
        let (min, max) = quad.iter().fold((UVec3::MAX, UVec3::ZERO), |(lo, hi), v| {
            (lo.min(v.position()), hi.max(v.position()))
        });
        let size = max - min;
        size[u_axis] * size[v_axis]
    }

    /// Пол 5×5 и блок на нём: вершины пола, касающиеся блока, затенены.
    fn floor_with_block() -> World {
        let mut world = World::default();
        for z in 0..5 {
            for x in 0..5 {
                world.set_block(IVec3::new(x, 4, z), BlockId::STONE);
            }
        }
        world.set_block(IVec3::new(2, 5, 2), BlockId::STONE);
        world
    }

    #[test]
    fn floor_vertices_next_to_block_are_occluded() {
        let mesh = mesh_of(&floor_with_block(), IVec3::ZERO);
        let floor_top: Vec<BlockVertex> = side_quads(&mesh.opaque, Face::PosY)
            .into_iter()
            .flatten()
            .copied()
            .filter(|vertex| vertex.position().y == 5)
            .collect();

        // Угол блока (2, 5, 2): у трёх соседних клеток пола вершина затенена одним блоком.
        let touching: Vec<_> = floor_top
            .iter()
            .filter(|vertex| vertex.position() == UVec3::new(2, 5, 2))
            .collect();
        assert_eq!(touching.len(), 3);
        assert!(touching.iter().all(|vertex| vertex.corner().occlusion == 1));

        // Дальний угол пола ничем не затенён.
        let far = floor_top
            .iter()
            .find(|vertex| vertex.position() == UVec3::new(0, 5, 0))
            .unwrap();
        assert_eq!(far.corner().occlusion, 0);
        assert_eq!(far.corner().sky, 15 * LIGHT_STEPS);
    }

    #[test]
    fn corner_between_two_walls_is_fully_occluded() {
        let mut world = floor_with_block();
        // Стены по обе стороны угла (1, 5, 1): блоки (0, 5, 1) и (1, 5, 0).
        world.set_block(IVec3::new(0, 5, 1), BlockId::STONE);
        world.set_block(IVec3::new(1, 5, 0), BlockId::STONE);
        let neighborhood = neighborhood(&world, IVec3::ZERO);

        let key = visible_face(&neighborhood, IVec3::new(1, 4, 1), Face::PosY).unwrap();
        // У грани PosY угол 3 — минимальные x и z.
        assert_eq!(FACE_CORNERS[Face::PosY.index()][3], [0, 1, 0]);
        assert_eq!(key.corners[3].occlusion, 3);
    }

    #[test]
    fn quad_splits_along_brighter_diagonal() {
        let mesh = mesh_of(&floor_with_block(), IVec3::ZERO);
        // Клетка пола (1, 4, 1): затенён только угол (2, 5, 2) — у PosY это угол 1 (max x, max z).
        let index = mesh
            .opaque
            .vertices
            .chunks(4)
            .position(|quad| {
                quad[0].face() == Face::PosY.index()
                    && quad.iter().any(|v| v.position() == UVec3::new(1, 5, 1))
                    && quad.iter().any(|v| v.position() == UVec3::new(2, 5, 2))
                    && quad_area(quad) == 1
            })
            .unwrap();
        let quad = &mesh.opaque.vertices[index * 4..index * 4 + 4];
        assert_eq!(quad[1].position(), UVec3::new(2, 5, 2));
        assert_eq!(quad[1].corner().occlusion, 1);

        // Диагональ проходит через светлые углы 0 и 2, тёмный угол 1 остаётся в одном треугольнике.
        let base = (index * 4) as u16;
        let indices = &mesh.opaque.indices[index * 6..index * 6 + 6];
        assert_eq!(indices, [0, 1, 2, 0, 2, 3].map(|i| base + i));
    }

    #[test]
    fn shaded_floor_under_roof_is_darker() {
        let mut world = floor_with_block();
        for z in -3..8 {
            for x in -3..8 {
                world.set_block(IVec3::new(x, 9, z), BlockId::STONE);
            }
        }
        let mesh = mesh_of(&world, IVec3::ZERO);
        let floor_light: Vec<u8> = side_quads(&mesh.opaque, Face::PosY)
            .into_iter()
            .flatten()
            .filter(|vertex| vertex.position().y == 5)
            .map(|vertex| vertex.corner().sky)
            .collect();
        assert!(!floor_light.is_empty());
        assert!(floor_light.iter().all(|&light| light < 15 * LIGHT_STEPS));
    }

    #[test]
    fn slab_faces_have_smooth_corner_light() {
        let mut world = World::default();
        for x in 0..12 {
            world.set_block(IVec3::new(x, 4, 5), BlockId::STONE);
            world.set_block(IVec3::new(x, 5, 5), BlockId::STONE_SLAB);
        }
        world.set_block(IVec3::new(0, 5, 4), BlockId::TORCH);
        let mesh = mesh_of(&world, IVec3::ZERO);
        // Верх полублока внутри клетки: свет углов разный, а не один на грань.
        let tops: Vec<_> = side_quads(&mesh.opaque, Face::PosY)
            .into_iter()
            .filter(|quad| quad[0].position_sub().y == 5 * SUB + SUB / 2)
            .collect();
        assert!(!tops.is_empty());
        assert!(tops.iter().any(|quad| {
            let light = quad.iter().map(|vertex| vertex.corner().block);
            light.clone().min() != light.max()
        }));
    }

    #[test]
    fn plants_are_two_double_sided_diagonal_quads() {
        let mut world = World::default();
        world.set_block(IVec3::new(3, 4, 5), BlockId::STONE);
        world.set_block(IVec3::new(3, 5, 5), BlockId::TALL_GRASS);
        let mesh = mesh_of(&world, IVec3::ZERO);

        let plant: Vec<_> = mesh
            .opaque
            .vertices
            .iter()
            .filter(|vertex| vertex.face() == CROSS_FACE as usize)
            .collect();
        assert_eq!(plant.len(), 8);
        // Растение не закрывает верх камня под собой.
        assert_eq!(side_quads(&mesh.opaque, Face::PosY).len(), 1);
    }

    /// Позиция вершины в 1/16 чанка (может быть ниже клетки — растение на полублоке).
    fn sub_position(vertex: &BlockVertex) -> IVec3 {
        IVec3::new(
            (vertex.position & 511) as i32,
            ((vertex.position >> 9) & 511) as i32,
            ((vertex.position >> 18) & 511) as i32,
        ) - IVec3::splat(POSITION_BIAS)
    }

    fn sway_fade(vertex: &BlockVertex) -> Option<u32> {
        ((vertex.lighting >> 18) & 1 == 1).then_some((vertex.lighting >> 23) & 15)
    }

    /// Рядом с игроком растение — две пиксельные пластины в своей клетке, а не «крестик»;
    /// качание ослаблено по высоте вершины, у основания — не качается.
    #[test]
    fn plants_near_the_player_are_pixel_plates_inside_their_cell() {
        let mut world = World::default();
        world.set_block(IVec3::new(3, 4, 5), BlockId::STONE);
        world.set_block(IVec3::new(3, 5, 5), BlockId::TALL_GRASS);
        let masks = crate::renderer::pixel_masks_from_pack();
        let mesh = build_chunk_mesh(&neighborhood(&world, IVec3::ZERO), Some(&masks));
        let plant: Vec<_> = mesh
            .opaque
            .vertices
            .iter()
            .filter(|vertex| vertex.face() == CROSS_FACE as usize)
            .collect();
        let quads = pixel_plate(masks.get(TextureId::TallGrass.layer()).unwrap()).len();
        assert_eq!(plant.len(), 2 * quads * 4);
        let cell = IVec3::new(3, 5, 5) * SUB as i32;
        for vertex in &plant {
            let position = sub_position(vertex);
            let local = position - cell;
            assert!(local.min_element() >= 0 && local.max_element() <= SUB as i32, "{local}");
            let height = local.y as u32;
            match sway_fade(vertex) {
                Some(fade) => assert_eq!(fade, SUB - height, "{local}"),
                None => assert_eq!(height, 0, "{local}"),
            }
        }
        // Лицевые стороны — в вырезанном (дают тень), стенки — в порции без теней.
        let cutout_start = mesh.opaque_parts[CUTOUT_PART - 1] as usize;
        let detail_start = mesh.opaque_parts[CUTOUT_PART] as usize;
        let detail_end = mesh.opaque_parts[DETAIL_PART] as usize;
        assert_eq!(detail_end, mesh.opaque.indices.len());
        assert_eq!(detail_start - cutout_start, 2 * 2 * 6);
        assert_eq!(detail_end - detail_start, 2 * (quads - 2) * 6);
        // Вдали — прежний «крестик».
        let far = build_chunk_mesh(&neighborhood(&world, IVec3::ZERO), None);
        let crosses = far.opaque.vertices.iter().filter(|v| v.face() == CROSS_FACE as usize);
        assert_eq!(crosses.count(), 8);
    }

    /// Рядом с игроком у граней листвы (кроме нижних) — пятна пикселей над гранью: в порции
    /// без теней, обход снаружи по своей стороне, пиксели лица пятна — над теми же пикселями
    /// грани. Вдали пятен нет.
    #[test]
    fn leaf_spots_stand_over_the_same_pixels_of_their_face() {
        let mut world = World::default();
        let cell = IVec3::new(5, 6, 7);
        world.set_block(cell, BlockId::OAK_LEAVES);
        let masks = crate::renderer::pixel_masks_from_pack();
        let mesh = build_chunk_mesh(&neighborhood(&world, IVec3::ZERO), Some(&masks));
        let start = mesh.opaque_parts[CUTOUT_PART] as usize;
        let detail = &mesh.opaque.indices[start..mesh.opaque_parts[DETAIL_PART] as usize];
        assert!(!detail.is_empty());
        let mut fronts = [0; 6];
        for triangle in detail.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|k| mesh.opaque.vertices[triangle[k] as usize]);
            let [pa, pb, pc] = [a, b, c].map(|v| sub_position(&v));
            let face = Face::ALL[a.face()];
            let normal = (pb - pa).cross(pc - pa);
            assert_eq!(normal.signum(), IVec3::from(face.normal()), "{face:?}");
            for p in [pa, pb, pc] {
                let local = p - cell * SUB as i32;
                assert!(local.min_element() >= -8 && local.max_element() <= 24, "{local}");
            }
            let (_, push) = leaf_offsets(cell, face);
            let n = IVec3::from(face.normal());
            let plane = (cell + UVec3::from(FACE_CORNERS[face.index()][3]).as_ivec3()) * SUB as i32;
            let height = (pa - plane).dot(n) - push;
            // Лицо пятна — UV в целых текселях (у стенок — центр пикселя поперёк).
            if [a, b, c].iter().all(|vertex| vertex.uv >> 24 == 0) {
                // UV — те же, что у грани под ним.
                fronts[face.index()] += 1;
                assert!((2..=4).contains(&height), "{height}");
                let [c0, _, c2, c3] =
                    FACE_CORNERS[face.index()].map(|c| UVec3::from(c).as_ivec3());
                for vertex in [a, b, c] {
                    let offset = sub_position(&vertex) - (cell + c3) * SUB as i32;
                    let u = (vertex.uv & 1023) as i32;
                    let v = ((vertex.uv >> 10) & 1023) as i32;
                    assert_eq!(u, offset.dot(c2 - c3), "{face:?}");
                    assert_eq!(v, offset.dot(c0 - c3), "{face:?}");
                }
            }
        }
        assert_eq!(fronts[Face::NegY.index()], 0);
        assert!(fronts.iter().filter(|&&count| count > 0).count() == 5);
        let far = build_chunk_mesh(&neighborhood(&world, IVec3::ZERO), None);
        assert_eq!(
            far.opaque_parts[DETAIL_PART],
            far.opaque_parts[CUTOUT_PART]
        );
    }

    /// Рядом с игроком слой снега — сугроб: верх закрывает каждый пиксель клетки один раз,
    /// в середине поля высота — уровень ±1/16, у края с воздухом — спуск к нулю; грани
    /// обходятся снаружи. Вдали — ровный слой.
    #[test]
    fn snow_layers_near_the_player_become_pixel_drifts() {
        let mut world = World::default();
        let (lo, hi) = (2, 7);
        for z in 0..9 {
            for x in 0..9 {
                world.set_block(IVec3::new(x, 4, z), BlockId::STONE);
            }
        }
        for z in lo..hi {
            for x in lo..hi {
                world.set_block(IVec3::new(x, 5, z), BlockId::snow_layer(4));
            }
        }
        let cells = (hi - lo) * (hi - lo);
        let level = 8;
        let base = 5 * SUB as i32;
        let masks = crate::renderer::pixel_masks_from_pack();
        for detail in [Some(&masks), None] {
            let mesh = build_chunk_mesh(&neighborhood(&world, IVec3::ZERO), detail);
            let mut top_area = 0;
            for triangle in mesh.opaque.indices.chunks(3) {
                let [a, b, c] = [0, 1, 2].map(|k| mesh.opaque.vertices[triangle[k] as usize]);
                let [pa, pb, pc] = [a, b, c].map(|v| sub_position(&v));
                let face = Face::ALL[a.face()];
                let normal = (pb - pa).cross(pc - pa);
                assert_eq!(normal.signum(), IVec3::from(face.normal()), "{face:?}");
                if face != Face::PosY {
                    continue;
                }
                top_area += normal.y;
                let height = pa.y - base;
                let corner = pa.min(pb).min(pc) / SUB as i32;
                let column = glam::IVec2::new(corner.x, corner.z);
                let inner = column.cmpge(glam::IVec2::splat(lo + 1)).all()
                    && column.cmplt(glam::IVec2::splat(hi - 1)).all();
                if detail.is_none() {
                    assert_eq!(height, level);
                } else if inner {
                    assert!((level - 1..=level + 1).contains(&height), "{height}");
                } else if pa.x.min(pb.x).min(pc.x) == lo * SUB as i32 {
                    // Пиксели у края с воздухом — не выше шага спуска.
                    let row = [pa, pb, pc].iter().all(|p| p.x <= lo * SUB as i32 + 1);
                    if row {
                        assert!(height <= DRIFT_STEP, "{height}");
                    }
                }
            }
            // Удвоенная площадь треугольников — по пикселю на каждый.
            assert_eq!(top_area, 2 * cells * (SUB * SUB) as i32, "{}", detail.is_some());
        }
    }

    /// Поле сугробов разной глубины в воздухе замкнуто: сумма векторов площадей граней — ноль
    /// (ровные клетки и клетки со ступенями стыкуются без щелей и наложений).
    #[test]
    fn snow_drifts_of_mixed_depth_are_watertight() {
        let mut world = World::default();
        let mut rng = crate::world::noise::SplitMix64(5);
        for z in 2..12 {
            for x in 2..12 {
                let eighths = 1 + (rng.next() % 4) as u8;
                world.set_block(IVec3::new(x, 5, z), BlockId::snow_layer(eighths));
            }
        }
        let masks = crate::renderer::pixel_masks_from_pack();
        let mesh = build_chunk_mesh(&neighborhood(&world, IVec3::ZERO), Some(&masks));
        let mut sum = IVec3::ZERO;
        let mut faces = 0;
        for triangle in mesh.opaque.indices.chunks(3) {
            let [pa, pb, pc] =
                [0, 1, 2].map(|k| sub_position(&mesh.opaque.vertices[triangle[k] as usize]));
            sum += (pb - pa).cross(pc - pa);
            faces += 1;
        }
        assert!(faces > 2 * 100 * 6, "{faces}");
        assert_eq!(sum, IVec3::ZERO);
    }

    /// Рядом с игроком лестница, окно двери и люк — пиксельные пластины в своей клетке
    /// (лестница — 2/16 от стены), у стекла — рама из пикселей, на стыке двух стёкол её нет;
    /// грани обходятся снаружи. Вдали — прежние формы без стенок пластин.
    #[test]
    fn frames_near_the_player_are_pixel_plates() {
        let mut world = World::default();
        let ladder = IVec3::new(4, 4, 4);
        world.set_block(ladder, BlockId::ladder(Facing::North));
        world.set_block(IVec3::new(6, 4, 4), BlockId::door(false, Facing::East, false));
        world.set_block(IVec3::new(6, 5, 4), BlockId::door(true, Facing::East, false));
        world.set_block(IVec3::new(8, 4, 4), BlockId::trapdoor(Facing::North, false));
        world.set_block(IVec3::new(10, 4, 4), BlockId::GLASS);
        let masks = crate::renderer::pixel_masks_from_pack();
        let near = build_chunk_mesh(&neighborhood(&world, IVec3::ZERO), Some(&masks));
        let detail_start = near.opaque_parts[CUTOUT_PART] as usize;
        let cutout_start = near.opaque_parts[CUTOUT_PART - 1] as usize;
        let mut layers = Vec::new();
        for (index, triangle) in near.opaque.indices.chunks(3).enumerate() {
            if index * 3 < cutout_start {
                continue;
            }
            let [a, b, c] = [0, 1, 2].map(|k| near.opaque.vertices[triangle[k] as usize]);
            let [pa, pb, pc] = [a, b, c].map(|v| sub_position(&v));
            let face = Face::ALL[a.face()];
            let normal = (pb - pa).cross(pc - pa);
            assert_eq!(normal.signum(), IVec3::from(face.normal()), "{face:?}");
            let texture = TextureId::ALL[a.layer() as usize];
            if index * 3 >= detail_start {
                layers.push(texture);
            }
            if texture == TextureId::Ladder {
                for p in [pa, pb, pc] {
                    let local = p - ladder * SUB as i32;
                    assert!(local.min_element() >= 0 && local.max_element() <= 16, "{local}");
                    assert!(local.z >= 14, "{local}");
                }
            }
        }
        for texture in [TextureId::Ladder, TextureId::DoorUpper, TextureId::Trapdoor, TextureId::Glass] {
            assert!(layers.contains(&texture), "{texture:?}");
        }
        assert!(!layers.contains(&TextureId::DoorLower));
        // У пары стёкол рама только снаружи: треугольников меньше, чем у двух одиночных.
        let glass_frames = |cells: &[IVec3]| {
            let mut world = World::default();
            for &cell in cells {
                world.set_block(cell, BlockId::GLASS);
            }
            let mesh = build_chunk_mesh(&neighborhood(&world, IVec3::ZERO), Some(&masks));
            mesh.opaque_parts[DETAIL_PART] - mesh.opaque_parts[CUTOUT_PART]
        };
        let single = glass_frames(&[IVec3::new(5, 5, 5)]);
        let pair = glass_frames(&[IVec3::new(5, 5, 5), IVec3::new(6, 5, 5)]);
        assert!(single > 0 && pair < 2 * single, "{single} {pair}");
        let far = build_chunk_mesh(&neighborhood(&world, IVec3::ZERO), None);
        assert_eq!(far.opaque_parts[DETAIL_PART], far.opaque_parts[CUTOUT_PART]);
    }

    /// Углы части грани параллелепипеда у целой грани — те же UV, что у `CORNER_UVS`:
    /// свет части (`face_light_at`) совпадает со светом углов целой грани.
    #[test]
    fn box_face_corners_of_a_whole_face_follow_corner_uvs() {
        for face in Face::ALL {
            let corners = box_face_corners([0; 3], [SUB; 3], face);
            for (k, (_, uv)) in corners.into_iter().enumerate() {
                assert_eq!(uv, CORNER_UVS[k].map(|c| c * SUB), "{face:?}");
            }
        }
    }

    /// Стенки пластины берут цвет из центра пикселя: дробная часть UV — половина текселя.
    #[test]
    fn plate_walls_sample_pixel_centers() {
        let mut world = World::default();
        world.set_block(IVec3::new(3, 4, 5), BlockId::STONE);
        world.set_block(IVec3::new(3, 5, 5), BlockId::TALL_GRASS);
        let masks = crate::renderer::pixel_masks_from_pack();
        let mesh = build_chunk_mesh(&neighborhood(&world, IVec3::ZERO), Some(&masks));
        let halves = mesh
            .opaque
            .vertices
            .iter()
            .filter(|v| (v.uv >> 24) & 15 == 8 || (v.uv >> 28) & 15 == 8)
            .count();
        assert!(halves > 0);
    }

    /// Поворот четвертями без отражения: обход углов (а с ним лицевая сторона) сохраняется.
    #[test]
    fn plate_rotation_keeps_winding() {
        for turns in 0..4 {
            let x = rotate_xz(IVec3::X, turns);
            let z = rotate_xz(IVec3::Z, turns);
            assert_eq!(x.cross(z), IVec3::X.cross(IVec3::Z), "{turns}");
            assert_eq!(rotate_xz(IVec3::Y, turns), IVec3::Y);
        }
    }

    /// Пучки — окна текстуры 1:1 в своей клетке: на сетке 1/16, не выше 11/16.
    #[test]
    fn tufts_stay_inside_their_cell() {
        let mut world = World::default();
        for x in 0..16 {
            for z in 0..16 {
                world.set_block(IVec3::new(x, 4, z), BlockId::GRASS);
                world.set_block(IVec3::new(x, 5, z), BlockId::SHORT_GRASS);
            }
        }
        let masks = crate::renderer::pixel_masks_from_pack();
        let decor = build_decor(&neighborhood(&world, IVec3::ZERO), IVec3::new(32, 0, 48), &masks);
        assert!(!decor.vertices.is_empty());
        assert!(decor.vertices.len() <= MAX_MESH_VERTICES);
        // Одна клетка при разных мировых координатах (узор пучков — от них).
        let mut single = World::default();
        single.set_block(IVec3::new(3, 4, 5), BlockId::GRASS);
        single.set_block(IVec3::new(3, 5, 5), BlockId::SHORT_GRASS);
        let around = neighborhood(&single, IVec3::ZERO);
        let cell = IVec3::new(3, 5, 5) * SUB as i32;
        for origin in 0..64 {
            let decor = build_decor(&around, IVec3::new(origin * 16, 0, origin * 7), &masks);
            assert!(!decor.vertices.is_empty());
            for vertex in &decor.vertices {
                let local = sub_position(vertex) - cell;
                assert!(local.min_element() >= 0 && local.max_element() <= SUB as i32, "{local}");
            }
        }
    }

    #[test]
    fn fences_join_with_rails_and_doors_and_ladders_keep_holes_in_cutout() {
        let mut world = World::default();
        world.set_block(IVec3::new(4, 4, 4), BlockId::FENCE);
        // Одиночный столб — шесть граней.
        assert_eq!(quad_count(&world, IVec3::ZERO), 6);
        // Два забора: у каждого столб и две перекладины без торцов (по 4 грани).
        world.set_block(IVec3::new(5, 4, 4), BlockId::FENCE);
        assert_eq!(quad_count(&world, IVec3::ZERO), 2 * (6 + 2 * 4));

        let mut world = World::default();
        world.set_block(IVec3::new(4, 4, 4), BlockId::ladder(Facing::North));
        world.set_block(
            IVec3::new(8, 4, 4),
            BlockId::door(false, Facing::East, false),
        );
        world.set_block(
            IVec3::new(8, 5, 4),
            BlockId::door(true, Facing::East, false),
        );
        let mesh = build_chunk_mesh(&neighborhood(&world, IVec3::ZERO), None);
        let layers_in = |range: std::ops::Range<usize>| -> Vec<TextureId> {
            mesh.opaque.indices[range]
                .iter()
                .map(|&index| TextureId::ALL[mesh.opaque.vertices[index as usize].layer() as usize])
                .collect()
        };
        let cutout_start = mesh.opaque_parts[CUTOUT_PART - 1] as usize;
        let cutout = layers_in(cutout_start..mesh.opaque_parts[CUTOUT_PART] as usize);
        let solid = layers_in(0..cutout_start);
        assert!(cutout.contains(&TextureId::Ladder));
        assert!(cutout.contains(&TextureId::DoorUpper));
        assert!(solid.contains(&TextureId::DoorLower));
        assert!(solid.iter().all(|texture| !texture.has_holes()));
    }

    #[test]
    fn slab_hides_top_below_and_has_half_height_top() {
        let mut world = World::default();
        world.set_block(IVec3::new(4, 4, 4), BlockId::STONE);
        world.set_block(IVec3::new(4, 5, 4), BlockId::STONE_SLAB);
        let mesh = mesh_of(&world, IVec3::ZERO);

        let tops: Vec<UVec3> = side_quads(&mesh.opaque, Face::PosY)
            .iter()
            .map(|quad| quad[0].position_sub())
            .collect();
        // Верх камня закрыт полублоком; видна одна верхняя грань — на высоте 5.5.
        assert_eq!(tops.len(), 1);
        assert_eq!(tops[0].y, 5 * SUB + SUB / 2);
    }

    #[test]
    fn stairs_side_by_side_share_hidden_sides_and_hide_back_against_wall() {
        let mut world = World::default();
        let stairs = BlockId::STONE.building_forms().unwrap().stairs;
        for x in [4, 5] {
            world.set_block(IVec3::new(x, 5, 4), stairs);
            world.set_block(IVec3::new(x, 5, 3), BlockId::STONE);
        }
        let mesh = mesh_of(&world, IVec3::ZERO);
        // Грани ступенек (и стены, если бы она торчала к ним): все вершины в z ≥ 4.
        let count = |face| {
            side_quads(&mesh.opaque, face)
                .iter()
                .filter(|quad| quad.iter().all(|v| v.position_sub().z >= 4 * SUB))
                .count()
        };
        // Ступень на северной (−Z) стороне: спереди — грань низа и ступени у каждой.
        assert_eq!(count(Face::PosZ), 4);
        // Зад ступенек закрыт стеной, а стена — ступеньками.
        assert_eq!(count(Face::NegZ), 0, "зад ступенек закрыт стеной");
        assert_eq!(count(Face::PosX), 2, "общие бока скрыты");
        assert_eq!(count(Face::NegX), 2);
        assert_eq!(count(Face::PosY), 4);
        assert_eq!(count(Face::NegY), 2, "низ ступени лежит на нижней половине");
    }

    #[test]
    fn vertex_packing_round_trips() {
        let corner = CornerLight {
            sky: 53,
            block: 38,
            occlusion: 2,
        };
        let vertex = BlockVertex::new(
            IVec3::new(256, 0, 9 * SUB as i32),
            [256, 3 * SUB],
            Face::NegZ.index() as u32,
            7,
            corner,
            true,
        );
        assert_eq!(vertex.lighting >> 18 & 1, 1);
        assert_eq!(vertex.position(), UVec3::new(16, 0, 9));
        assert_eq!(vertex.uv(), [16, 3]);
        assert_eq!(vertex.face(), Face::NegZ.index());
        assert_eq!(vertex.layer(), 7);
        assert_eq!(vertex.corner(), corner);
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
        let neighborhood = neighborhood(&world, IVec3::ZERO);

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

        let mesh = expanded(build_chunk_mesh(&neighborhood, None));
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

                *actual.entry((face, quad[0].layer())).or_default() += size[u_axis] * size[v_axis];
            }
        }

        assert_eq!(actual, expected);
    }

    fn face_axis(index: usize) -> usize {
        Face::ALL[index].axis()
    }
}




