//! Дальний рельеф (LOD): грубые плитки поверхности за пределами загруженных чанков.
//!
//! Уровни детализации: плитка уровня `level` — квадрат из `CELLS × CELLS` клеток со стороной
//! `1 << level` блоков (на уровне 0 — столбец в столбец, как чанки). Каждый следующий уровень
//! вдвое грубее и лежит в своём кольце (`LodRings`): радиус кольца растёт вместе с клеткой,
//! поэтому клетка на экране остаётся примерно одного размера.
//! Плитки уровня — узлы квадродерева (`streaming::lod`): они не перекрываются, а щели на
//! стыке уровней закрывают «юбки» по краю плитки.
//! Высота и верхний блок клетки берутся из чистых функций генератора; в изменённых
//! столбцах — из сжатых правок (`edits`): земля вместо выборки и коробки над ней.
//! Клетка — «столбик»: верхняя грань и стенки к более низким соседям, как у блоков; стенки
//! окрашены по слоям — верхний блок, почва под ним, камень. Соседние одинаковые грани
//! сливаются: текстура в шейдере берётся по мировым координатам, а не по вершинам.
//! Деревья — настоящие (те же клетки и породы, что вблизи), упрощённые до коробок ствола и
//! кроны по габаритам чертежа; на грубых уровнях их нет — они мельче клетки.

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "сжатие правок подключит стриминг (этап Д2 плана lod-from-chunks)")
)]
mod edits;

#[cfg(test)]
pub use edits::set_block_in;
pub use edits::LodEdits;
#[cfg(test)]
pub use edits::EditedColumn;

use glam::{IVec2, IVec3, Vec3Swizzles, Vec3};

use super::{
    block::{BlockId, Face},
    chunk::CHUNK_SIZE,
    generation::TerrainGenerator,
    meshing::side_part,
};

/// Наибольшее число уровней детализации (горизонт 8 км при низкой детализации).
pub const MAX_LEVELS: usize = 8;
/// Клеток вдоль стороны плитки (на любом уровне).
const CELLS: i32 = 16;
/// Уровни, на которых рисуются деревья (клетка до 8 блоков).
const TREE_LEVELS: u8 = 4;
/// Уровни, на которых крона — две коробки крестом (скруглённый силуэт), дальше — одна.
const ROUND_CROWN_LEVELS: u8 = 2;
/// Крона дерева вдали чуть меньше габаритов листвы: у настоящей кроны край рыхлый.
const CROWN_SHRINK: f32 = 0.85;
/// Толщина слоя почвы под верхним блоком на обрыве (как `SOIL_DEPTH` генератора). Полосы
/// стенок выбирает шейдер (`SOIL_LAYERS` в lod.wgsl), здесь — для сверки в тесте.
#[cfg(test)]
const SOIL_LAYERS: f32 = 3.0;
/// Уровни, на которых у стенок отдельная полоса верхнего блока (клетка до 2 блоков;
/// `FINE_WALL_LEVELS` в lod.wgsl).
#[cfg(test)]
const FINE_WALL_LEVELS: u8 = 2;
/// Уровни, на которых у деревьев есть ствол (клетка до 4 блоков): дальше он меньше пикселя.
const TRUNK_LEVELS: u8 = 3;

/// Кольца уровней детализации: уровень `k` лежит до `first << k` столбцов от центра,
/// последний — до горизонта.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LodRings {
    /// Внешний радиус кольца нулевого уровня в столбцах: чем больше, тем подробнее вдали.
    pub first: i32,
    /// Горизонт — внешний радиус последнего уровня в столбцах.
    pub horizon: i32,
}

impl LodRings {
    /// Число уровней: последний доходит до горизонта.
    pub fn levels(self) -> u8 {
        let mut levels = 1;
        while (self.first << (levels - 1)) < self.horizon && (levels as usize) < MAX_LEVELS {
            levels += 1;
        }
        levels
    }

    /// Внешний радиус кольца уровня `level` в столбцах.
    pub fn radius(self, level: u8) -> i32 {
        if level + 1 >= self.levels() {
            self.horizon
        } else {
            self.first << level
        }
    }
}

/// Плитка дальнего рельефа: уровень детализации и позиция в сетке плиток этого уровня.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LodTile {
    pub level: u8,
    pub pos: IVec2,
}

impl LodTile {
    /// Сторона клетки в блоках.
    pub fn step(self) -> i32 {
        1 << self.level
    }

    /// Сторона плитки в блоках.
    pub fn blocks(self) -> i32 {
        Self::blocks_at(self.level)
    }

    pub fn blocks_at(level: u8) -> i32 {
        CELLS << level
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
    /// Биты 0–7 — слой texture array, 8–10 — сторона (`Face`), 11–14 — уровень плитки,
    /// 15–22 и 23–30 — слои почвы и камня стенки (у остального — те же, что 0–7).
    pub data: u32,
}

/// Меш плитки: грани подряд по сторонам (`SIDE_ORDER`, как у чанков) — рендерер рисует
/// только стороны, видимые из камеры (в тенях — повёрнутые к светилу). Обход граней
/// согласован (против часовой стрелки снаружи), задние грани отсекаются.
#[derive(Default)]
pub struct LodMesh {
    pub vertices: Vec<LodVertex>,
    pub indices: Vec<u16>,
    /// Концы порций сторон в `indices` (`SIDE_ORDER`).
    pub side_ends: [u32; 6],
    /// Уровень плитки — пишется в вершины (подсветка уровней).
    level: u8,
    /// Квады по сторонам до `finish`.
    sides: [Vec<[LodVertex; 4]>; 6],
}

/// Верх клетки и блоки, чьи текстуры её окрашивают.
#[derive(Clone, Copy, PartialEq)]
struct Cell {
    /// Верх клетки в блоках (с полублоком — половинный).
    top: f32,
    block: BlockId,
    below: BlockId,
    deep: BlockId,
}

fn sample(generator: &TerrainGenerator, x: i32, z: i32) -> Cell {
    let surface = generator.surface_sample(x, z);
    if surface.height < surface.water {
        return Cell {
            top: (surface.water + 1) as f32,
            block: BlockId::WATER,
            below: BlockId::WATER,
            deep: BlockId::WATER,
        };
    }
    Cell {
        top: surface.height as f32 + if surface.slab { 1.5 } else { 1.0 },
        block: surface.top,
        below: surface.below,
        deep: surface.deep,
    }
}

fn face_layer(block: BlockId, face: Face) -> u32 {
    block
        .def()
        .textures
        .map_or(0, |textures| textures[face.index()].layer())
}

/// Стенка клетки к более низкому соседу: от `bottom` до верха клетки.
#[derive(Clone, Copy, PartialEq)]
struct Wall {
    cell: Cell,
    bottom: f32,
}

/// Столбец чанков, в котором лежит блок (x, z).
fn column_of(block: IVec2) -> IVec2 {
    block.div_euclid(IVec2::splat(CHUNK_SIZE as i32))
}

/// Клетка с центром в (x, z): из правки, если столбец изменён, иначе из генератора.
fn cell_at(generator: &TerrainGenerator, edits: &LodEdits, level: u8, x: i32, z: i32) -> Cell {
    let block = IVec2::new(x, z);
    let column = column_of(block);
    match edits.get(&column) {
        Some(edit) => edit.cell(level, block - column * CHUNK_SIZE as i32),
        None => sample(generator, x, z),
    }
}

/// Плитка из генератора и сжатых правок (`edits` — изменённые столбцы на площади плитки с
/// рамкой в клетку; остальные не нужны). Без правок плитка та же, что из одного генератора.
pub fn build_tile(generator: &TerrainGenerator, tile: LodTile, edits: &LodEdits) -> LodMesh {
    let origin = tile.origin();
    let step = tile.step();
    // Клетки плитки с рамкой в одну клетку: стенки по краю смотрят на соседнюю плитку.
    let side = (CELLS + 2) as usize;
    let mut cells = Vec::with_capacity(side * side);
    for cz in -1..=CELLS {
        for cx in -1..=CELLS {
            let x = origin.x + cx * step + step / 2;
            let z = origin.y + cz * step + step / 2;
            cells.push(cell_at(generator, edits, tile.level, x, z));
        }
    }
    let cell = |cx: i32, cz: i32| cells[((cz + 1) as usize) * side + (cx + 1) as usize];
    // Координата границы клетки `i` вдоль оси в блоках.
    let (bx, bz) = (
        |i: i32| (origin.x + i * step) as f32,
        |i: i32| (origin.y + i * step) as f32,
    );

    let mut mesh = LodMesh {
        level: tile.level,
        ..LodMesh::default()
    };

    // Верхние грани: жадное слияние клеток с одинаковыми высотой и блоком в прямоугольники.
    let mut done = [[false; CELLS as usize]; CELLS as usize];
    for cz in 0..CELLS {
        for cx in 0..CELLS {
            if done[cz as usize][cx as usize] {
                continue;
            }
            let here = cell(cx, cz);
            let same = |x: i32, z: i32, done: &[[bool; 16]; 16]| {
                let other = cell(x, z);
                !done[z as usize][x as usize] && other.top == here.top && other.block == here.block
            };
            let mut width = 1;
            while cx + width < CELLS && same(cx + width, cz, &done) {
                width += 1;
            }
            let mut depth = 1;
            while cz + depth < CELLS && (0..width).all(|i| same(cx + i, cz + depth, &done)) {
                depth += 1;
            }
            for row in &mut done[cz as usize..(cz + depth) as usize] {
                row[cx as usize..(cx + width) as usize].fill(true);
            }
            let (x0, z0, x1, z1) = (bx(cx), bz(cz), bx(cx + width), bz(cz + depth));
            let top = here.top;
            mesh.quad(
                [[x0, top, z0], [x0, top, z1], [x1, top, z1], [x1, top, z0]],
                here.block,
                Face::PosY,
            );
        }
    }

    // Стенки к более низким соседям: от их верха до своего. На краю плитки — «юбка»
    // глубже соседа: соседняя плитка другого уровня может лежать ниже. Одинаковые стенки
    // вдоль линии сливаются в одну.
    let skirt = (2 * step + 2) as f32;
    let wall = |cx: i32, cz: i32, dx: i32, dz: i32| {
        let here = cell(cx, cz);
        let neighbor = cell(cx + dx, cz + dz).top;
        let edge = !(0..CELLS).contains(&(cx + dx)) || !(0..CELLS).contains(&(cz + dz));
        let bottom = if edge {
            neighbor.min(here.top) - skirt
        } else if neighbor < here.top {
            neighbor
        } else {
            return None;
        };
        Some(Wall { cell: here, bottom })
    };
    for face in [Face::PosX, Face::NegX, Face::PosZ, Face::NegZ] {
        let along_x = matches!(face, Face::PosZ | Face::NegZ);
        let (dx, dz) = match face {
            Face::PosX => (1, 0),
            Face::NegX => (-1, 0),
            Face::PosZ => (0, 1),
            _ => (0, -1),
        };
        for line in 0..CELLS {
            let mut run: Option<(i32, Wall)> = None;
            for i in 0..=CELLS {
                let (cx, cz) = if along_x { (i, line) } else { (line, i) };
                let current = (i < CELLS).then(|| wall(cx, cz, dx, dz)).flatten();
                if let Some((start, previous)) = run {
                    if current == Some(previous) {
                        continue;
                    }
                    // Граница стенки поперёк линии и её концы вдоль линии.
                    let across = line + i32::from(dx > 0 || dz > 0);
                    let ends = if along_x {
                        let z = bz(across);
                        [[bx(start), z], [bx(i), z]]
                    } else {
                        let x = bx(across);
                        [[x, bz(start)], [x, bz(i)]]
                    };
                    mesh.wall(ends, previous, face);
                }
                run = current.map(|wall| (i, wall));
            }
        }
    }

    if tile.level >= TREE_LEVELS {
        mesh.finish();
        return mesh;
    }
    // Постройки — коробками по карте высот, на тех же уровнях, что деревья. Деревья и
    // постройки генератора в изменённых столбцах пропускаются: там они — в коробках правок
    // (или срублены и разобраны).
    let edited = |block: IVec3| edits.contains_key(&column_of(block.xz()));
    for part in generator.structure_boxes(origin, origin + IVec2::splat(tile.blocks())) {
        if !edited(part.min) {
            mesh.cuboid(part.min.as_vec3(), part.max.as_vec3(), part.block);
        }
    }
    let round = tile.level < ROUND_CROWN_LEVELS;
    for tree in generator.tree_boxes(origin, origin + IVec2::splat(tile.blocks())) {
        if edited(tree.trunk.0) {
            continue;
        }
        if tile.level < TRUNK_LEVELS {
            let (low, high) = tree.trunk;
            mesh.cuboid(low.as_vec3(), high.as_vec3(), tree.wood);
        }
        let Some((low, high, leaves)) = tree.crown else {
            continue;
        };
        let (low, high) = (low.as_vec3(), high.as_vec3());
        let center = (low + high) * 0.5;
        let half = ((high - low) * 0.5 * CROWN_SHRINK).max(Vec3::splat(0.5));
        if round {
            // Крест из широкой низкой и узкой высокой коробок — силуэт ближе к шару.
            let wide = half * Vec3::new(1.0, 0.6, 1.0);
            let narrow = half * Vec3::new(0.6, 1.0, 0.6);
            let wide_center = center - Vec3::Y * half.y * 0.1;
            mesh.cuboid(wide_center - wide, wide_center + wide, leaves);
            mesh.cuboid(center - narrow, center + narrow, leaves);
        } else {
            mesh.cuboid(center - half, center + half, leaves);
        }
    }

    // Коробки правок: столбцы чанков целиком внутри плитки (сторона плитки кратна столбцу).
    // Индексы u16: коробки сверх предела отбрасываются — так бывает только в густом лесу,
    // где изменена вся плитка.
    let mut room = MAX_QUADS.saturating_sub(mesh.quads());
    let first = column_of(origin);
    let columns = (tile.blocks() / CHUNK_SIZE as i32).max(1);
    'columns: for dz in 0..columns {
        for dx in 0..columns {
            let Some(edit) = edits.get(&(first + IVec2::new(dx, dz))) else {
                continue;
            };
            for part in edit.boxes(tile.level) {
                if room < 6 {
                    break 'columns;
                }
                room -= 6;
                mesh.cuboid(part.min.as_vec3(), part.max.as_vec3(), part.block);
            }
        }
    }
    mesh.finish();
    mesh
}

/// Наибольшее число квадов плитки: индексы вершин — u16.
const MAX_QUADS: usize = (u16::MAX as usize + 1) / 4;

impl LodMesh {
    /// Стенка от `wall.bottom` до верха клетки между точками `ends` (x, z) — один квад;
    /// полосы (верхний блок, почва под ним, глубже — камень; на грубых уровнях верхний блок
    /// тоньше клетки и не рисуется отдельно) выбирает шейдер по высоте (`band_layer` в
    /// lod.wgsl). Первая вершина — верхняя: по ней шейдер знает верх стенки.
    fn wall(&mut self, ends: [[f32; 2]; 2], wall: Wall, face: Face) {
        // Обход против часовой стрелки, если смотреть снаружи (со стороны нормали).
        let [[ax, az], [bx, bz]] = match face {
            Face::PosX | Face::NegZ => [ends[1], ends[0]],
            _ => ends,
        };
        let (top, bottom) = (wall.cell.top, wall.bottom);
        let bands = face_layer(wall.cell.below, face) | face_layer(wall.cell.deep, face) << 8;
        self.quad_with_bands(
            [
                [ax, top, az],
                [ax, bottom, az],
                [bx, bottom, bz],
                [bx, top, bz],
            ],
            wall.cell.block,
            face,
            bands,
        );
    }

    /// Коробка из шести граней с текстурами блока `block`.
    fn cuboid(&mut self, min: Vec3, max: Vec3, block: BlockId) {
        let [x0, y0, z0] = min.to_array();
        let [x1, y1, z1] = max.to_array();
        let faces = [
            (
                Face::PosY,
                [[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]],
            ),
            (
                Face::NegY,
                [[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]],
            ),
            (
                Face::PosX,
                [[x1, y1, z1], [x1, y0, z1], [x1, y0, z0], [x1, y1, z0]],
            ),
            (
                Face::NegX,
                [[x0, y1, z0], [x0, y0, z0], [x0, y0, z1], [x0, y1, z1]],
            ),
            (
                Face::PosZ,
                [[x0, y1, z1], [x0, y0, z1], [x1, y0, z1], [x1, y1, z1]],
            ),
            (
                Face::NegZ,
                [[x1, y1, z0], [x1, y0, z0], [x0, y0, z0], [x0, y1, z0]],
            ),
        ];
        for (face, corners) in faces {
            self.quad(corners, block, face);
        }
    }

    fn quad(&mut self, corners: [[f32; 3]; 4], block: BlockId, face: Face) {
        let layer = face_layer(block, face);
        self.quad_with_bands(corners, block, face, layer | layer << 8);
    }

    /// `bands` — слои почвы и камня (биты 0–7, 8–15) для полос стенки.
    fn quad_with_bands(&mut self, corners: [[f32; 3]; 4], block: BlockId, face: Face, bands: u32) {
        let data = face_layer(block, face)
            | (face.index() as u32) << 8
            | u32::from(self.level) << 11
            | bands << 15;
        self.sides[side_part(face)].push(corners.map(|position| LodVertex { position, data }));
    }

    /// Число квадов до `finish`.
    fn quads(&self) -> usize {
        self.sides.iter().map(Vec::len).sum()
    }

    /// Собирает квады в буферы по сторонам (`SIDE_ORDER`).
    fn finish(&mut self) {
        for (part, quads) in std::mem::take(&mut self.sides).into_iter().enumerate() {
            for quad in quads {
                let base = self.vertices.len() as u16;
                self.vertices.extend(quad);
                self.indices
                    .extend([0, 1, 2, 0, 2, 3].map(|offset| base + offset));
            }
            self.side_ends[part] = self.indices.len() as u32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_covers_its_area_with_tops_and_fits_u16() {
        let generator = TerrainGenerator::new(42);
        for level in 0..MAX_LEVELS as u8 {
            for pos in [IVec2::ZERO, IVec2::new(-7, 12)] {
                let tile = LodTile { level, pos };
                let mesh = build_tile(&generator, tile, &LodEdits::new());
                assert!(mesh.vertices.len() < u16::MAX as usize);
                // Верх плитки закрыт целиком: площадь верхних граней — вся плитка.
                let area: f32 = mesh
                    .indices
                    .as_chunks::<6>()
                    .0
                    .iter()
                    .map(|quad| [quad[0], quad[2]].map(|i| mesh.vertices[i as usize]))
                    .filter(|[corner, _]| {
                        corner.data >> 8 & 7 == Face::PosY.index() as u32
                            && corner.data >> 11 & 15 == u32::from(level)
                    })
                    .map(|[a, b]| {
                        let ([x0, _, z0], [x1, _, z1]) = (a.position, b.position);
                        ((x1 - x0) * (z1 - z0)).abs()
                    })
                    .sum();
                let size = tile.blocks() as f32;
                if level >= TREE_LEVELS {
                    assert_eq!(area, size * size);
                } else {
                    // Верхние грани крон деревьев добавляют площадь.
                    assert!(area >= size * size);
                }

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
        let tile = LodTile::containing(3, IVec2::new(-1, 130));
        assert_eq!(tile.pos, IVec2::new(-1, 1));
        assert_eq!(tile.center_column(), IVec2::new(-4, 12));
    }

    #[test]
    fn tile_faces_wind_outward_and_lie_in_their_side_parts() {
        let generator = TerrainGenerator::new(42);
        for level in [0, 1, 3, 5] {
            let mesh = build_tile(
                &generator,
                LodTile {
                    level,
                    pos: IVec2::new(3, -2),
                },
                &LodEdits::new(),
            );
            assert_eq!(mesh.side_ends[5] as usize, mesh.indices.len());
            for (quad, indices) in mesh.indices.as_chunks::<6>().0.iter().enumerate() {
                let [a, b, c] =
                    [0, 1, 2].map(|i| Vec3::from(mesh.vertices[indices[i] as usize].position));
                let face = Face::ALL[(mesh.vertices[indices[0] as usize].data >> 8 & 7) as usize];
                let normal = Vec3::from(face.normal().map(|c| c as f32));
                assert!((b - a).cross(c - a).dot(normal) > 0.0, "{face:?}");
                let part = side_part(face);
                let start = if part == 0 {
                    0
                } else {
                    mesh.side_ends[part - 1]
                };
                assert!((start..mesh.side_ends[part]).contains(&(6 * quad as u32)));
            }
        }
    }

    #[test]
    fn wall_bands_in_shader_match_tiles() {
        let shader = include_str!("../../shaders/lod.wgsl");
        assert!(shader.contains(&format!("const SOIL_LAYERS: f32 = {SOIL_LAYERS:.1};")));
        assert!(shader.contains(&format!(
            "const FINE_WALL_LEVELS: u32 = {FINE_WALL_LEVELS}u;"
        )));
    }

    #[test]
    fn rings_reach_the_horizon() {
        let rings = LodRings {
            first: 16,
            horizon: 256,
        };
        assert_eq!(rings.levels(), 5);
        assert_eq!(
            (0..5).map(|level| rings.radius(level)).collect::<Vec<_>>(),
            [16, 32, 64, 128, 256]
        );
        // Горизонт не кратен кольцам — последний уровень обрезан по нему.
        let rings = LodRings {
            first: 32,
            horizon: 100,
        };
        assert_eq!(rings.levels(), 3);
        assert_eq!(rings.radius(2), 100);
        // Горизонт ближе первого кольца — один уровень.
        let rings = LodRings {
            first: 32,
            horizon: 16,
        };
        assert_eq!((rings.levels(), rings.radius(0)), (1, 16));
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
        for level in 0..MAX_LEVELS as u8 {
            let started = std::time::Instant::now();
            let mut vertices = 0;
            for i in 0..32 {
                let pos = IVec2::new(i % 8 - 4, i / 8 - 2);
                vertices += build_tile(&generator, LodTile { level, pos }, &LodEdits::new())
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
