//! Запланированные шаги клеток (жидкости, опадание листвы): клетка → тик, когда её
//! обновить; ранний срок побеждает, повторная запись не дублирует клетку.

use std::{cmp::Reverse, collections::BinaryHeap};

use glam::IVec3;

use crate::world::CoordMap;

#[derive(Default)]
pub struct Schedule {
    due: CoordMap<IVec3, u64>,
    /// Те же сроки по порядку; устаревшие записи пропускаются.
    queue: BinaryHeap<Reverse<(u64, [i32; 3])>>,
}

impl Schedule {
    /// Обновить клетку не позже тика `tick`.
    pub fn insert(&mut self, pos: IVec3, tick: u64) {
        let due = self.due.entry(pos).or_insert(u64::MAX);
        if tick < *due {
            *due = tick;
            self.queue.push(Reverse((tick, pos.to_array())));
        }
    }

    /// Следующая клетка, чей срок наступил к тику `tick` (и снимается с учёта).
    pub fn pop_due(&mut self, tick: u64) -> Option<IVec3> {
        while let Some(&Reverse((at, pos))) = self.queue.peek() {
            if at > tick {
                return None;
            }
            self.queue.pop();
            let pos = IVec3::from_array(pos);
            if self.due.get(&pos) == Some(&at) {
                self.due.remove(&pos);
                return Some(pos);
            }
        }
        None
    }

    /// Сколько клеток ждёт.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.due.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earliest_due_wins_and_cells_come_out_once_in_order() {
        let mut schedule = Schedule::default();
        schedule.insert(IVec3::X, 10);
        schedule.insert(IVec3::Y, 5);
        schedule.insert(IVec3::X, 3);
        schedule.insert(IVec3::X, 8);
        assert_eq!(schedule.len(), 2);
        assert_eq!(schedule.pop_due(2), None);
        assert_eq!(schedule.pop_due(20), Some(IVec3::X));
        assert_eq!(schedule.pop_due(20), Some(IVec3::Y));
        assert_eq!(schedule.pop_due(20), None);
        assert_eq!(schedule.len(), 0);
    }
}
