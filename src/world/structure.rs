//! Шаблон постройки: прямоугольный кусок мира, который генератор и дев-режим ставят в мир
//! с поворотом. Клетка шаблона — блок или «не трогать» (там остаётся то, что было).
//! Устройство и формат файла — docs/structures.md.

use std::collections::{HashMap, VecDeque};

use glam::IVec3;
use serde::{Deserialize, Serialize};

use super::block::{BlockId, Facing};

/// Каталог шаблонов относительно рабочего каталога: `cargo run` из корня репозитория
/// пишет и читает прямо ассеты игры (дев-режим).
pub const STRUCTURES_DIR: &str = "assets/structures";
pub const TEMPLATE_EXTENSION: &str = "vxs";
/// Больше по любой оси шаблон не бывает: столько помещается в сетку построек генератора
/// и столько разумно править командами.
pub const MAX_TEMPLATE_SIDE: i32 = 64;
/// Версия формата файла шаблона: 2 — блоки палитрой ключей (`BlockId::key`).
const TEMPLATE_VERSION: u16 = 2;
/// Версия 1 — сырые `BlockId` (по `storage::legacy::BLOCK_KEYS`).
const RAW_IDS_VERSION: u16 = 1;
/// Клетка «не трогать» в файле — не блок.
const KEEP: u16 = u16::MAX;
const ZSTD_LEVEL: i32 = 19;

/// Поворот вокруг вертикали на `0..4` четверти по часовой стрелке (если смотреть сверху):
/// север → восток → юг → запад.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rotation(pub u8);

impl Rotation {
    pub fn quarters(self) -> u8 {
        self.0 & 3
    }

    /// Направление после поворота.
    pub fn facing(self, facing: Facing) -> Facing {
        (0..self.quarters()).fold(facing, |facing, _| match facing {
            Facing::North => Facing::East,
            Facing::East => Facing::South,
            Facing::South => Facing::West,
            Facing::West => Facing::North,
        })
    }

    /// Блок после поворота: меняется только направление (двери, кровати, лестницы, люки).
    pub fn block(self, block: BlockId) -> BlockId {
        match block.get::<Facing>() {
            Some(facing) => block.with(self.facing(facing)),
            None => block,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    size: IVec3,
    /// Порядок `(y · size.z + z) · size.x + x`; `None` — не трогать.
    cells: Vec<Option<BlockId>>,
    /// Сколько нижних слоёв уходит под землю: слой `ground` ставится на высоту поверхности.
    pub ground: i32,
}

/// Файл шаблона до сжатия.
#[derive(Serialize, Deserialize)]
struct TemplateFile {
    version: u16,
    size: [u16; 3],
    ground: u16,
    /// Ключи блоков шаблона; клетка — индекс в палитре.
    palette: Vec<String>,
    /// Индекс в `palette`, `KEEP` — не трогать.
    cells: Vec<u16>,
}

/// Файл версии 1: клетки — сырые `BlockId`.
#[derive(Deserialize)]
struct RawIdsFile {
    #[allow(dead_code)]
    version: u16,
    size: [u16; 3],
    ground: u16,
    cells: Vec<u16>,
}

impl Template {
    /// Пустой шаблон: все клетки — «не трогать».
    pub fn new(size: IVec3) -> Self {
        assert!(
            size.cmpge(IVec3::ONE).all() && size.cmple(IVec3::splat(MAX_TEMPLATE_SIDE)).all(),
            "размер шаблона {size}"
        );
        Self {
            size,
            cells: vec![None; (size.x * size.y * size.z) as usize],
            ground: 0,
        }
    }

    pub fn size(&self) -> IVec3 {
        self.size
    }

    fn index(&self, pos: IVec3) -> Option<usize> {
        (pos.cmpge(IVec3::ZERO).all() && pos.cmplt(self.size).all())
            .then(|| ((pos.y * self.size.z + pos.z) * self.size.x + pos.x) as usize)
    }

    /// Клетка шаблона; `None` — «не трогать» или вне шаблона.
    pub fn get(&self, pos: IVec3) -> Option<BlockId> {
        self.index(pos).and_then(|index| self.cells[index])
    }

    pub fn set(&mut self, pos: IVec3, cell: Option<BlockId>) {
        if let Some(index) = self.index(pos) {
            self.cells[index] = cell;
        }
    }

    /// Все клетки с блоками: позиция в шаблоне и блок.
    pub fn blocks(&self) -> impl Iterator<Item = (IVec3, BlockId)> + '_ {
        let size = self.size;
        self.cells
            .iter()
            .enumerate()
            .filter_map(move |(index, cell)| {
                let index = index as i32;
                let pos = IVec3::new(
                    index % size.x,
                    index / (size.x * size.z),
                    index / size.x % size.z,
                );
                cell.map(|block| (pos, block))
            })
    }

    /// Шаблон, повёрнутый на `rotation`: клетка `(x, z)` за четверть уходит в
    /// `(size.z − 1 − z, x)`, направления блоков поворачиваются вместе с ней.
    pub fn rotated(&self, rotation: Rotation) -> Template {
        let mut template = self.clone();
        for _ in 0..rotation.quarters() {
            let size = template.size;
            let mut turned = Template::new(IVec3::new(size.z, size.y, size.x));
            turned.ground = template.ground;
            for (pos, block) in template.blocks() {
                let target = IVec3::new(size.z - 1 - pos.z, pos.y, pos.x);
                turned.set(target, Some(Rotation(1).block(block)));
            }
            // Воздух — тоже блок; «не трогать» в новом шаблоне уже стоит.
            template = turned;
        }
        template
    }

    /// Шаблон из куска мира `min..=max`. Воздух, связанный с краем куска, становится «не
    /// трогать» (там останется рельеф), замкнутый внутри постройки — воздухом, который
    /// очищает место (комнаты).
    pub fn capture(min: IVec3, max: IVec3, block_at: impl Fn(IVec3) -> BlockId) -> Template {
        let (min, max) = (min.min(max), min.max(max));
        let mut template = Template::new(max - min + IVec3::ONE);
        let size = template.size;
        let mut outside = vec![false; template.cells.len()];
        let mut queue = VecDeque::new();
        for (index, cell) in template.cells.iter_mut().enumerate() {
            let i = index as i32;
            let pos = IVec3::new(i % size.x, i / (size.x * size.z), i / size.x % size.z);
            let block = block_at(min + pos);
            *cell = Some(block);
            let edge = pos.cmpeq(IVec3::ZERO).any() || pos.cmpeq(size - IVec3::ONE).any();
            if edge && block == BlockId::AIR {
                outside[index] = true;
                queue.push_back(pos);
            }
        }
        const SIDES: [IVec3; 6] = [
            IVec3::X,
            IVec3::NEG_X,
            IVec3::Y,
            IVec3::NEG_Y,
            IVec3::Z,
            IVec3::NEG_Z,
        ];
        while let Some(pos) = queue.pop_front() {
            for side in SIDES {
                let next = pos + side;
                let Some(index) = template.index(next) else {
                    continue;
                };
                if !outside[index] && template.cells[index] == Some(BlockId::AIR) {
                    outside[index] = true;
                    queue.push_back(next);
                }
            }
        }
        for (cell, outside) in template.cells.iter_mut().zip(outside) {
            if outside {
                *cell = None;
            }
        }
        template
    }

    /// Файл шаблона: postcard, сжатый zstd. Блоки — ключами: порядок таблицы блоков потом
    /// можно менять.
    pub fn encode(&self) -> Vec<u8> {
        let mut palette = Vec::new();
        let mut index: HashMap<BlockId, u16> = HashMap::new();
        let cells = self
            .cells
            .iter()
            .map(|cell| {
                cell.map_or(KEEP, |block| {
                    *index.entry(block).or_insert_with(|| {
                        palette.push(block.key().to_string());
                        (palette.len() - 1) as u16
                    })
                })
            })
            .collect();
        let file = TemplateFile {
            version: TEMPLATE_VERSION,
            size: self.size.to_array().map(|side| side as u16),
            ground: self.ground as u16,
            palette,
            cells,
        };
        let bytes = postcard::to_stdvec(&file).expect("шаблон сериализуется");
        zstd::encode_all(bytes.as_slice(), ZSTD_LEVEL).expect("zstd в памяти не ошибается")
    }

    pub fn decode(data: &[u8]) -> Result<Template, String> {
        let bytes = zstd::decode_all(data).map_err(|err| format!("шаблон не распакован: {err}"))?;
        let damaged = |err: postcard::Error| format!("шаблон повреждён: {err}");
        let (version, _) = postcard::take_from_bytes::<u16>(&bytes).map_err(damaged)?;
        let (size, ground, cells, palette) = match version {
            TEMPLATE_VERSION => {
                let file: TemplateFile = postcard::from_bytes(&bytes).map_err(damaged)?;
                let palette = file
                    .palette
                    .iter()
                    .map(|key| BlockId::from_key(key).ok_or_else(|| format!("нет блока «{key}»")))
                    .collect::<Result<Vec<_>, _>>()?;
                (file.size, file.ground, file.cells, palette)
            }
            RAW_IDS_VERSION => {
                let file: RawIdsFile = postcard::from_bytes(&bytes).map_err(damaged)?;
                let palette = (0..crate::storage::legacy::BLOCK_KEYS.len() as u16)
                    .map(|raw| crate::storage::legacy::block(raw).unwrap_or(BlockId::AIR))
                    .collect();
                (file.size, file.ground, file.cells, palette)
            }
            version => return Err(format!("неизвестная версия шаблона {version}")),
        };
        let size = IVec3::from_array(size.map(i32::from));
        if size.cmplt(IVec3::ONE).any() || size.cmpgt(IVec3::splat(MAX_TEMPLATE_SIDE)).any() {
            return Err(format!("размер шаблона {size}"));
        }
        if cells.len() != (size.x * size.y * size.z) as usize {
            return Err("число клеток не совпадает с размером".into());
        }
        let cells = cells
            .into_iter()
            .map(|cell| match cell {
                KEEP => Ok(None),
                cell => palette
                    .get(usize::from(cell))
                    .copied()
                    .map(Some)
                    .ok_or_else(|| format!("нет блока {cell} в палитре")),
            })
            .collect::<Result<_, _>>()?;
        Ok(Template {
            size,
            cells,
            ground: i32::from(ground).min(size.y - 1),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    /// Домик 5×4×3: стены из досок, комната внутри, дверь на южной стене, кровать.
    fn hut() -> (HashMap<IVec3, BlockId>, IVec3, IVec3) {
        let mut world = HashMap::new();
        let (min, max) = (IVec3::new(10, 64, -3), IVec3::new(14, 67, -1));
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                for x in min.x..=max.x {
                    let wall = x == min.x || x == max.x || z == min.z || z == max.z;
                    let block = if y == min.y || y == max.y || wall {
                        BlockId::PLANKS
                    } else {
                        BlockId::AIR
                    };
                    world.insert(IVec3::new(x, y, z), block);
                }
            }
        }
        world.insert(
            IVec3::new(12, 65, -1),
            BlockId::door(false, Facing::North, false),
        );
        world.insert(
            IVec3::new(12, 66, -1),
            BlockId::door(true, Facing::North, false),
        );
        world.insert(IVec3::new(11, 65, -2), BlockId::bed(true, Facing::East));
        // Воздух снаружи на уровне крыши — по краю куска.
        world.insert(IVec3::new(10, 67, -3), BlockId::AIR);
        (world, min, max)
    }

    fn capture_hut() -> Template {
        let (world, min, max) = hut();
        Template::capture(min, max, |pos| world.get(&pos).copied().unwrap_or_default())
    }

    #[test]
    fn capture_keeps_outer_air_and_clears_rooms() {
        let template = capture_hut();
        assert_eq!(template.size(), IVec3::new(5, 4, 3));
        // Угол крыши — воздух снаружи: «не трогать».
        assert_eq!(template.get(IVec3::new(0, 3, 0)), None);
        // Комната за закрытой дверью — воздух, который очищает место.
        assert_eq!(template.get(IVec3::new(2, 1, 1)), Some(BlockId::AIR));
        assert_eq!(
            template.get(IVec3::new(1, 1, 1)),
            Some(BlockId::bed(true, Facing::East))
        );
    }

    #[test]
    fn template_round_trips_through_file() {
        let mut template = capture_hut();
        template.ground = 1;
        let decoded = Template::decode(&template.encode()).unwrap();
        assert_eq!(decoded, template);
        assert!(Template::decode(b"not a template").is_err());
    }

    /// Шаблон версии 1 (сырые ID) читается; вшитые шаблоны уже версии 2 — с ключами.
    #[test]
    fn raw_id_templates_are_read_and_assets_use_keys() {
        #[derive(Serialize)]
        struct RawIds {
            version: u16,
            size: [u16; 3],
            ground: u16,
            cells: Vec<u16>,
        }
        let file = RawIds {
            version: RAW_IDS_VERSION,
            size: [2, 1, 1],
            ground: 0,
            cells: vec![BlockId::PLANKS.0, KEEP],
        };
        let bytes = zstd::encode_all(postcard::to_stdvec(&file).unwrap().as_slice(), 3).unwrap();
        let template = Template::decode(&bytes).unwrap();
        assert_eq!(template.get(IVec3::ZERO), Some(BlockId::PLANKS));
        assert_eq!(template.get(IVec3::X), None);

        for entry in std::fs::read_dir(STRUCTURES_DIR).unwrap() {
            let path = entry.unwrap().path();
            let bytes = zstd::decode_all(std::fs::read(&path).unwrap().as_slice()).unwrap();
            let (version, _) = postcard::take_from_bytes::<u16>(&bytes).unwrap();
            assert_eq!(version, TEMPLATE_VERSION, "{}", path.display());
        }
    }

    #[test]
    fn four_quarter_turns_are_identity() {
        let template = capture_hut();
        let mut turned = template.clone();
        for _ in 0..4 {
            turned = turned.rotated(Rotation(1));
        }
        assert_eq!(turned, template);
        assert_eq!(
            template.rotated(Rotation(2)),
            template.rotated(Rotation(1)).rotated(Rotation(1))
        );
    }

    /// Поворот переносит клетки и поворачивает направления: кровать изголовьем на восток
    /// после четверти смотрит на юг, а её клетка уходит туда, куда повернулась постройка.
    #[test]
    fn rotation_moves_cells_and_turns_facing() {
        let template = capture_hut();
        let turned = template.rotated(Rotation(1));
        assert_eq!(turned.size(), IVec3::new(3, 4, 5));
        // (x, z) = (1, 1) → (size.z − 1 − z, x) = (1, 1).
        assert_eq!(
            turned.get(IVec3::new(1, 1, 1)),
            Some(BlockId::bed(true, Facing::South))
        );
        // Дверь (2, 2) → (0, 2), смотрела на север — теперь на восток.
        assert_eq!(
            turned.get(IVec3::new(0, 1, 2)),
            Some(BlockId::door(false, Facing::East, false))
        );
        assert_eq!(Rotation(3).facing(Facing::North), Facing::West);
    }
}
