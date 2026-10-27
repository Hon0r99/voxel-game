//! Пластина из пикселей текстуры: объём строится из непрозрачных пикселей слоя, как у
//! объёмных иконок предметов. Формат вершин не знает — отдаёт квады в своих координатах,
//! их переводят в свои вершины предметы (`renderer::items`) и мешинг.

/// Пикселей в стороне маски (размер слоя текстуры).
pub const PLATE_SIZE: usize = 16;

/// На сколько текселей концы стенки по её длине сдвинуты внутрь в UV: ровно на шве с
/// прозрачным соседом выборка смешивается с ним (альфа 0.5 — на грани отбрасывания).
/// Шестнадцатая доля — её точно хранит вершина мира (`BlockVertex`).
const UV_INSET: f32 = 1.0 / 16.0;

/// Маска непрозрачных пикселей: бит `x` в строке `y` (строка 0 — верх текстуры).
pub type PixelMask = [u16; PLATE_SIZE];

/// Маски непрозрачных пикселей всех слоёв текстур по номеру слоя — из загруженных
/// текстур рендера (`BlockTextures::opaque_masks`); по ним мешинг строит пиксельные
/// растения рядом с игроком.
#[derive(Clone, Debug, Default)]
pub struct PixelMasks(pub Vec<PixelMask>);

impl PixelMasks {
    pub fn get(&self, layer: u32) -> Option<&PixelMask> {
        self.0.get(layer as usize)
    }
}

/// Сторона пластины: лицевая (+Z), задняя (−Z) и стенки по краям пикселей.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlateSide {
    Front,
    Back,
    /// −X.
    Left,
    /// +X.
    Right,
    /// +Y.
    Top,
    /// −Y.
    Bottom,
}

impl PlateSide {
    /// Лицевая или задняя сторона (не стенка по краю пикселей).
    pub fn is_face(self) -> bool {
        matches!(self, PlateSide::Front | PlateSide::Back)
    }

    /// Наружная нормаль в координатах пластины.
    #[cfg(test)]
    pub const fn normal(self) -> [i32; 3] {
        match self {
            PlateSide::Front => [0, 0, 1],
            PlateSide::Back => [0, 0, -1],
            PlateSide::Left => [-1, 0, 0],
            PlateSide::Right => [1, 0, 0],
            PlateSide::Top => [0, 1, 0],
            PlateSide::Bottom => [0, -1, 0],
        }
    }
}

/// Квад пластины. Координаты углов: x вправо и y вверх — в пикселях (0..=16, y = 16 — верх
/// текстуры), z — 0 у задней стороны, 1 у лицевой (в толщинах пластины). Углы — против
/// часовой стрелки снаружи. `uv` — в текселях (0..=16, v вниз); у стенки одна из координат —
/// центр крайнего ряда пикселей, другая идёт вдоль ряда (концы — внутрь на `UV_INSET`), и
/// стенка повторяет цвета его пикселей.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlateQuad {
    pub side: PlateSide,
    pub corners: [[u8; 3]; 4],
    pub uv: [[f32; 2]; 4],
}

fn opaque(mask: &PixelMask, x: i32, y: i32) -> bool {
    let size = PLATE_SIZE as i32;
    (0..size).contains(&x) && (0..size).contains(&y) && mask[y as usize] >> x & 1 == 1
}

/// Квады пластины из маски: лицевая и задняя стороны — по прямоугольнику вокруг
/// непрозрачных пикселей (прозрачное внутри отбрасывает шейдер), стенки — по краям
/// непрозрачных пикселей; стенки одного ряда (или столбца) подряд сливаются в одну.
pub fn pixel_plate(mask: &PixelMask) -> Vec<PlateQuad> {
    let size = PLATE_SIZE as i32;
    let rows: Vec<i32> = (0..size).filter(|&y| mask[y as usize] != 0).collect();
    let (Some(&first_row), Some(&last_row)) = (rows.first(), rows.last()) else {
        return Vec::new();
    };
    let columns = mask.iter().fold(0u16, |all, row| all | row);
    let first_column = columns.trailing_zeros() as u8;
    let last_column = 15 - columns.leading_zeros() as u8;

    let mut quads = Vec::new();
    // Лицевая и задняя: x0..x1 по столбцам, y0..y1 снизу вверх.
    let (x0, x1) = (first_column, last_column + 1);
    let (y0, y1) = ((size - 1 - last_row) as u8, (size - first_row) as u8);
    let face_uv = |x: u8, y: u8| [x as f32, (PLATE_SIZE as u8 - y) as f32];
    let front = [[x0, y0, 1], [x1, y0, 1], [x1, y1, 1], [x0, y1, 1]];
    let back = [[x0, y0, 0], [x0, y1, 0], [x1, y1, 0], [x1, y0, 0]];
    for (side, corners) in [(PlateSide::Front, front), (PlateSide::Back, back)] {
        quads.push(PlateQuad {
            side,
            corners,
            uv: corners.map(|[x, y, _]| face_uv(x, y)),
        });
    }

    // Верхние и нижние стенки — отрезки строки, где сосед сверху (снизу) прозрачен.
    for row in first_row..=last_row {
        for (side, neighbor, y) in [
            (PlateSide::Top, row - 1, (size - row) as u8),
            (PlateSide::Bottom, row + 1, (size - 1 - row) as u8),
        ] {
            let v = row as f32 + 0.5;
            for (start, end) in runs(|x| opaque(mask, x, row) && !opaque(mask, x, neighbor)) {
                let corners = if side == PlateSide::Top {
                    [[start, y, 0], [start, y, 1], [end, y, 1], [end, y, 0]]
                } else {
                    [[start, y, 0], [end, y, 0], [end, y, 1], [start, y, 1]]
                };
                quads.push(PlateQuad {
                    side,
                    corners,
                    uv: corners.map(|[x, _, _]| [inset(x, start, end), v]),
                });
            }
        }
    }

    // Боковые стенки — отрезки столбца, где сосед слева (справа) прозрачен; отрезок —
    // строки сверху вниз, в координатах пластины — y сверху вниз.
    for column in first_column as i32..=last_column as i32 {
        for (side, neighbor, x) in [
            (PlateSide::Left, column - 1, column as u8),
            (PlateSide::Right, column + 1, (column + 1) as u8),
        ] {
            let u = column as f32 + 0.5;
            for (start, end) in runs(|y| opaque(mask, column, y) && !opaque(mask, neighbor, y)) {
                let (top, bottom) = (PLATE_SIZE as u8 - start, PLATE_SIZE as u8 - end);
                let corners = if side == PlateSide::Right {
                    [[x, bottom, 0], [x, top, 0], [x, top, 1], [x, bottom, 1]]
                } else {
                    [[x, bottom, 0], [x, bottom, 1], [x, top, 1], [x, top, 0]]
                };
                quads.push(PlateQuad {
                    side,
                    corners,
                    uv: corners.map(|[_, y, _]| [u, inset(PLATE_SIZE as u8 - y, start, end)]),
                });
            }
        }
    }
    quads
}

/// Координата конца отрезка `[start, end)` в текселях, сдвинутая внутрь на `UV_INSET`.
fn inset(at: u8, start: u8, end: u8) -> f32 {
    if at == start {
        at as f32 + UV_INSET
    } else {
        debug_assert_eq!(at, end);
        at as f32 - UV_INSET
    }
}

/// Отрезки `[начало, конец)` подряд идущих `i` в 0..16, где `edge(i)`.
fn runs(edge: impl Fn(i32) -> bool) -> Vec<(u8, u8)> {
    let mut runs = Vec::new();
    let mut start = None;
    for i in 0..=PLATE_SIZE as i32 {
        let on = i < PLATE_SIZE as i32 && edge(i);
        match (on, start) {
            (true, None) => start = Some(i as u8),
            (false, Some(s)) => {
                runs.push((s, i as u8));
                start = None;
            }
            _ => {}
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn count(quads: &[PlateQuad], side: PlateSide) -> usize {
        quads.iter().filter(|q| q.side == side).count()
    }

    #[test]
    fn empty_mask_has_no_quads() {
        assert!(pixel_plate(&[0; PLATE_SIZE]).is_empty());
    }

    #[test]
    fn single_pixel_has_four_walls() {
        let mut mask = [0; PLATE_SIZE];
        mask[0] = 1;
        assert_eq!(pixel_plate(&mask).len(), 2 + 4);
        // Два соседних пикселя: общая стенка не строится, верхние и нижние сливаются.
        mask[0] = 0b11;
        assert_eq!(pixel_plate(&mask).len(), 2 + 4);
        // Сплошная маска — тоже четыре стенки по краям.
        assert_eq!(pixel_plate(&[u16::MAX; PLATE_SIZE]).len(), 2 + 4);
    }

    #[test]
    fn faces_cover_only_the_opaque_bounds() {
        let mut mask = [0; PLATE_SIZE];
        mask[3] = 0b0110_0000;
        mask[5] = 0b0010_0000;
        let quads = pixel_plate(&mask);
        let front = quads.iter().find(|q| q.side == PlateSide::Front).unwrap();
        // Столбцы 5..7, строки 3..5 → y от 16 − 6 = 10 до 16 − 3 = 13.
        assert_eq!(front.corners, [[5, 10, 1], [7, 10, 1], [7, 13, 1], [5, 13, 1]]);
        assert_eq!(front.uv[0], [5.0, 6.0]);
        assert_eq!(front.uv[2], [7.0, 3.0]);
        // Строки 3 и 5 разделены пустой строкой: у каждой свои верх и низ.
        assert_eq!(count(&quads, PlateSide::Top), 2);
        assert_eq!(count(&quads, PlateSide::Bottom), 2);
    }

    /// Псевдослучайные маски: слитые стенки покрывают ровно те рёбра пикселей, за которыми
    /// прозрачно, — как стенки по одному пикселю.
    #[test]
    fn merged_walls_cover_the_same_edges_as_per_pixel_walls() {
        let mut state = 0x2545_f491_u32;
        for _ in 0..200 {
            let mut mask = [0u16; PLATE_SIZE];
            for row in &mut mask {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                *row = (state & (state >> 7)) as u16;
            }
            let mut expected = HashSet::new();
            for y in 0..16 {
                for x in 0..16 {
                    if !opaque(&mask, x, y) {
                        continue;
                    }
                    for (side, nx, ny) in [
                        (PlateSide::Left, x - 1, y),
                        (PlateSide::Right, x + 1, y),
                        (PlateSide::Top, x, y - 1),
                        (PlateSide::Bottom, x, y + 1),
                    ] {
                        if !opaque(&mask, nx, ny) {
                            expected.insert((side as u8, x, y));
                        }
                    }
                }
            }
            let mut actual = HashSet::new();
            for quad in pixel_plate(&mask) {
                let xs = quad.corners.map(|c| c[0] as i32);
                let ys = quad.corners.map(|c| c[1] as i32);
                let (x_min, x_max) = (*xs.iter().min().unwrap(), *xs.iter().max().unwrap());
                let (y_min, y_max) = (*ys.iter().min().unwrap(), *ys.iter().max().unwrap());
                // Пиксель стенки: строка = 15 − y (у верхней — 16 − y), столбец = x (у правой — x − 1).
                match quad.side {
                    PlateSide::Top | PlateSide::Bottom => {
                        let row = if quad.side == PlateSide::Top { 16 - y_min } else { 15 - y_min };
                        for x in x_min..x_max {
                            assert!(actual.insert((quad.side as u8, x, row)), "двойная стенка");
                        }
                    }
                    PlateSide::Left | PlateSide::Right => {
                        let column = if quad.side == PlateSide::Left { x_min } else { x_min - 1 };
                        for y in y_min..y_max {
                            assert!(actual.insert((quad.side as u8, column, 15 - y)), "двойная стенка");
                        }
                    }
                    PlateSide::Front | PlateSide::Back => {}
                }
            }
            assert_eq!(actual, expected, "{mask:?}");
        }
    }

    #[test]
    fn corners_wind_counterclockwise_from_outside() {
        let mut mask = [0; PLATE_SIZE];
        mask[2] = 0b1011_0110;
        mask[3] = 0b0001_1100;
        for quad in pixel_plate(&mask) {
            let p = quad.corners.map(|c| c.map(|v| v as i32));
            let e1 = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]];
            let e2 = [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]];
            let cross = [
                e1[1] * e2[2] - e1[2] * e2[1],
                e1[2] * e2[0] - e1[0] * e2[2],
                e1[0] * e2[1] - e1[1] * e2[0],
            ];
            let normal = quad.side.normal();
            let dot: i32 = cross.iter().zip(normal).map(|(a, b)| a * b).sum();
            assert!(dot > 0, "{quad:?}");
            assert!(cross.iter().zip(normal).all(|(a, b)| b != 0 || *a == 0), "{quad:?}");
        }
    }

    /// У стенки цвет своих пикселей: координата поперёк стенки — центр крайнего ряда.
    #[test]
    fn walls_sample_their_own_pixels() {
        let mut mask = [0; PLATE_SIZE];
        mask[4] = 0b1110;
        for quad in pixel_plate(&mask) {
            match quad.side {
                PlateSide::Top | PlateSide::Bottom => {
                    assert!(quad.uv.iter().all(|uv| uv[1] == 4.5));
                }
                PlateSide::Left => assert!(quad.uv.iter().all(|uv| uv[0] == 1.5)),
                PlateSide::Right => assert!(quad.uv.iter().all(|uv| uv[0] == 3.5)),
                PlateSide::Front | PlateSide::Back => {}
            }
        }
    }
}
