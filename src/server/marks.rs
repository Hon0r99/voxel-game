//! Метки на карте, общие для всех игроков: флажки, которые игроки ставят на экране карты, и
//! стоянки — костры, поставленные в мире (метка живёт, пока костёр стоит). Файл
//! `marks.txt`: строки `flag x y z` / `camp x y z`.

use glam::{IVec2, IVec3};

use crate::{
    net::protocol::{MarkKind, WorldMark},
    world::{World, block::BlockId},
};

/// Больше флажков на карте не бывает.
pub const MAX_FLAGS: usize = 128;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    list: Vec<WorldMark>,
}

/// Костёр, горящий или потухший, — стоянка.
fn is_campfire(block: BlockId) -> bool {
    matches!(block, BlockId::CAMPFIRE | BlockId::CAMPFIRE_OFF)
}

impl Marks {
    pub fn list(&self) -> &[WorldMark] {
        &self.list
    }

    /// Флажок в столбце `(x, z)`; `false` — уже есть или флажков слишком много.
    pub fn add_flag(&mut self, column: IVec2) -> bool {
        let flags = self
            .list
            .iter()
            .filter(|mark| mark.kind == MarkKind::Flag)
            .count();
        let pos = IVec3::new(column.x, 0, column.y);
        if flags >= MAX_FLAGS || self.list.iter().any(|mark| mark.pos == pos) {
            return false;
        }
        self.list.push(WorldMark {
            pos,
            kind: MarkKind::Flag,
        });
        true
    }

    /// Убирает флажок в столбце `(x, z)`; `false` — его не было.
    pub fn remove_flag(&mut self, column: IVec2) -> bool {
        let pos = IVec3::new(column.x, 0, column.y);
        let before = self.list.len();
        self.list
            .retain(|mark| !(mark.kind == MarkKind::Flag && mark.pos == pos));
        self.list.len() != before
    }

    /// Изменённые клетки мира: поставленный костёр — новая стоянка, сломанный — убрать.
    /// `true` — метки изменились.
    pub fn track_camps(&mut self, world: &World, changed: &[IVec3]) -> bool {
        let mut dirty = false;
        for &cell in changed {
            let camp = is_campfire(world.block(cell));
            let known = self
                .list
                .iter()
                .position(|mark| mark.kind == MarkKind::Camp && mark.pos == cell);
            match (camp, known) {
                (true, None) => {
                    self.list.push(WorldMark {
                        pos: cell,
                        kind: MarkKind::Camp,
                    });
                    dirty = true;
                }
                (false, Some(index)) => {
                    self.list.remove(index);
                    dirty = true;
                }
                _ => {}
            }
        }
        dirty
    }

    pub fn serialize(&self) -> String {
        self.list
            .iter()
            .map(|mark| {
                let kind = match mark.kind {
                    MarkKind::Flag => "flag",
                    MarkKind::Camp => "camp",
                };
                format!("{kind} {} {} {}\n", mark.pos.x, mark.pos.y, mark.pos.z)
            })
            .collect()
    }

    /// Разбор `serialize`; испорченные строки пропускаются.
    pub fn parse(text: &str) -> Self {
        let list = text
            .lines()
            .filter_map(|line| {
                let mut fields = line.split_whitespace();
                let kind = match fields.next()? {
                    "flag" => MarkKind::Flag,
                    "camp" => MarkKind::Camp,
                    _ => return None,
                };
                let mut number = || fields.next()?.parse::<i32>().ok();
                let pos = IVec3::new(number()?, number()?, number()?);
                Some(WorldMark { pos, kind })
            })
            .collect();
        Self { list }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_toggle_and_campfires_become_camps() {
        let mut marks = Marks::default();
        assert!(marks.add_flag(IVec2::new(10, -4)));
        assert!(!marks.add_flag(IVec2::new(10, -4)), "второй флажок в том же месте");
        let mut world = World::default();
        let fire = IVec3::new(3, 70, 5);
        world.set_block(fire, BlockId::CAMPFIRE);
        assert!(marks.track_camps(&world, &[fire, IVec3::ZERO]));
        assert!(!marks.track_camps(&world, &[fire]), "уже известна");
        // Потушенный костёр — всё ещё стоянка, сломанный — нет.
        world.set_block(fire, BlockId::CAMPFIRE_OFF);
        assert!(!marks.track_camps(&world, &[fire]));
        assert_eq!(Marks::parse(&marks.serialize()), marks);
        world.set_block(fire, BlockId::AIR);
        assert!(marks.track_camps(&world, &[fire]));
        assert!(marks.remove_flag(IVec2::new(10, -4)));
        assert!(marks.list().is_empty());
        assert_eq!(Marks::parse("мусор\nflag 1 2"), Marks::default());
    }
}
