//! Морды из пикселей: пиксельная картинка строками символов на передней грани головы (рыла,
//! морды) — глаза с белками и зрачками, ноздри, рот, брови, румянец. Пиксели одного цвета
//! подряд в строке сливаются в одну тонкую коробку; веки строятся по пикселям глаз.

use super::rig::{BoneBox, part};

/// Толщина пикселя морды: чуть выступает над гранью.
const DEPTH: f32 = 0.012;
/// Символы глаз: по ним строятся веки.
const EYE_CHARS: &[u8] = b"ewiy";

/// Пиксельная картинка на плоской грани кости.
#[derive(Clone, Copy, Debug)]
pub struct Face {
    pub bone: usize,
    /// Середина верхнего края картинки: x, y и z передней грани (перед — по −Z).
    pub top: [f32; 3],
    /// Сторона пикселя, блоки.
    pub pixel: f32,
    /// Строки сверху вниз, первый символ — слева для того, кто смотрит мобу в лицо
    /// (правая сторона моба, +X); `.` — пусто.
    pub rows: &'static [&'static str],
    /// Цвет каждого символа.
    pub colors: &'static [(u8, [u8; 3])],
    /// Веки: кость (опора — верхний край глаз) и цвет кожи; `None` — глаз на картинке нет.
    pub lids: Option<(usize, [u8; 3])>,
}

impl Face {
    /// Середина пикселя в столбце `column` и строке `row`.
    fn center(&self, column: f32, row: f32) -> (f32, f32) {
        let width = self.rows[0].len() as f32;
        (
            self.top[0] + (width * 0.5 - column - 0.5) * self.pixel,
            self.top[1] - (row + 0.5) * self.pixel,
        )
    }

    fn color(&self, symbol: u8) -> [u8; 3] {
        self.colors
            .iter()
            .find(|(key, _)| *key == symbol)
            .map(|(_, color)| *color)
            .unwrap_or_else(|| panic!("в морде нет цвета для «{}»", symbol as char))
    }

    /// Верхний край глаз — сюда ставится опора кости век.
    #[cfg(test)]
    pub fn eye_top(&self) -> Option<f32> {
        let row = self
            .rows
            .iter()
            .position(|row| row.bytes().any(|symbol| EYE_CHARS.contains(&symbol)))?;
        Some(self.top[1] - row as f32 * self.pixel)
    }

    /// Коробки картинки, затем веки: по одному на глаз в левой и правой половине.
    pub fn boxes(&self, out: &mut Vec<BoneBox>) {
        let z = self.top[2] - DEPTH * 0.5;
        for (row, line) in self.rows.iter().enumerate() {
            let bytes = line.as_bytes();
            let mut start = 0;
            while start < bytes.len() {
                let symbol = bytes[start];
                let end = start
                    + bytes[start..]
                        .iter()
                        .take_while(|&&next| next == symbol)
                        .count();
                if symbol != b'.' {
                    let (x, y) = self.center((start + end - 1) as f32 * 0.5, row as f32);
                    let width = (end - start) as f32 * self.pixel;
                    out.push(part(
                        self.bone,
                        [x, y, z],
                        [width, self.pixel, DEPTH],
                        self.color(symbol),
                    ));
                }
                start = end;
            }
        }
        let Some((bone, skin)) = self.lids else {
            return;
        };
        let width = self.rows[0].len();
        for half in [0..width / 2, width / 2..width] {
            // Прямоугольник пикселей глаза в этой половине.
            let mut bounds: Option<(usize, usize, usize, usize)> = None;
            for (row, line) in self.rows.iter().enumerate() {
                for column in half.clone() {
                    if EYE_CHARS.contains(&line.as_bytes()[column]) {
                        let (c0, c1, r0, r1) = bounds.unwrap_or((column, column, row, row));
                        bounds = Some((c0.min(column), c1.max(column), r0.min(row), r1.max(row)));
                    }
                }
            }
            let Some((c0, c1, r0, r1)) = bounds else {
                continue;
            };
            let (x, y) = self.center((c0 + c1) as f32 * 0.5, (r0 + r1) as f32 * 0.5);
            let size = [
                (c1 - c0 + 1) as f32 * self.pixel + 0.01,
                (r1 - r0 + 1) as f32 * self.pixel,
                0.008,
            ];
            out.push(part(bone, [x, y, self.top[2] - DEPTH - 0.004], size, skin));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FACE: Face = Face {
        bone: 1,
        top: [0.0, 1.0, -0.5],
        pixel: 0.1,
        rows: &["....", "e..w", ".mm."],
        colors: &[(b'e', [0; 3]), (b'w', [255; 3]), (b'm', [9; 3])],
        lids: Some((2, [7; 3])),
    };

    /// Пиксели одного цвета подряд сливаются, глаза получают веки, левый столбец — справа
    /// у моба (+X).
    #[test]
    fn face_rows_become_merged_boxes_and_lids() {
        let mut boxes = Vec::new();
        FACE.boxes(&mut boxes);
        // Глаз, глаз, рот одной коробкой, два века.
        assert_eq!(boxes.len(), 5);
        assert_eq!(boxes[0].center[0], 0.15);
        assert!((boxes[2].size[0] - 0.2).abs() < 1e-6);
        assert!(boxes[3..].iter().all(|lid| lid.bone == 2 && lid.color == [7; 3]));
        assert!((FACE.eye_top().unwrap() - 0.9).abs() < 1e-6);
    }
}
