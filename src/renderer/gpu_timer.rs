//! Замер времени GPU на кадр и его участки через timestamp queries.
//!
//! Метки (`Mark`) ставятся в начале или конце проходов кадра по порядку; участок — время
//! между соседними записанными метками. Отметки внутри прохода на GPU Apple недоступны,
//! поэтому работа вне проходов (копии, вычисления между ними) попадает в следующий участок.
//! На тайловом GPU проходы частично перекрываются — разбивка приблизительная, сумма точна.
//!
//! Результаты читаются асинхронно с задержкой в несколько кадров: кадр никогда не ждёт GPU.
//! У каждого слота свой набор меток, а разрешаются они только в следующем кадре: на тайловых
//! GPU Apple отметка конца прохода записывается позже, чем выполняется resolve в том же кадре
//! (даже в отдельном command buffer), — без задержки читалась бы метка предыдущего кадра.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU8, AtomicU16, Ordering},
    },
    time::Duration,
};

/// Метки кадра в порядке записи. `Start` — начало первого прохода, остальные — концы
/// проходов: начало прохода на тайловом GPU отмечается раньше, чем закончился предыдущий
/// (проходы перекрываются), и делить кадр по нему нельзя.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Start,
    ShadowsEnd,
    PrepassEnd,
    SsaoEnd,
    GiEnd,
    WorldEnd,
    CloudsEnd,
    TranslucentEnd,
    EffectsEnd,
    End,
    /// Дополнительная граница начала compute: не отдельный участок кадра.
    GiStart,
}

const MARKS: usize = 11;

/// Участки кадра: участок `i` — от предыдущей записанной метки до метки `i + 1`.
pub const SECTIONS: usize = Mark::End as usize;
pub const SECTION_NAMES: [&str; SECTIONS] = [
    "тени",
    "глубина",
    "SSAO",
    "GI",
    "мир",
    "облака",
    "копия+вода",
    "bloom+лучи",
    "пост+UI",
];

/// Время GPU одного кадра: всего и по участкам (отсутствующий в кадре участок — ноль).
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuFrameTime {
    pub total: Duration,
    pub sections: [Duration; SECTIONS],
}

const TIMESTAMPS_SIZE: wgpu::BufferAddress =
    (MARKS * std::mem::size_of::<u64>()) as wgpu::BufferAddress;
const SLOTS: usize = 4;

const FREE: u8 = 0;
/// Метки записываются проходом этого или прошлого кадра, ещё не разрешены.
const WRITTEN: u8 = 1;
const MAPPING: u8 = 2;
const READY: u8 = 3;

pub struct GpuTimer {
    slots: Vec<Slot>,
    /// Наносекунд в одном тике счётчика GPU.
    period_ns: f64,
}

struct Slot {
    query_set: wgpu::QuerySet,
    resolve_buffer: wgpu::Buffer,
    readback: wgpu::Buffer,
    state: Arc<AtomicU8>,
    /// Какие метки записаны в кадре этого слота (бит на `Mark`).
    written: AtomicU16,
}

impl GpuTimer {
    /// Возможность, которую нужно запросить у устройства для замеров.
    pub const FEATURES: wgpu::Features = wgpu::Features::TIMESTAMP_QUERY;

    /// `None`, если устройство не поддерживает timestamp queries.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        if !device.features().contains(Self::FEATURES) {
            return None;
        }

        let slots = (0..SLOTS)
            .map(|_| Slot {
                query_set: device.create_query_set(&wgpu::QuerySetDescriptor {
                    label: Some("gpu-timer-queries"),
                    ty: wgpu::QueryType::Timestamp,
                    count: MARKS as u32,
                }),
                resolve_buffer: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("gpu-timer-resolve"),
                    size: TIMESTAMPS_SIZE,
                    usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                }),
                readback: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("gpu-timer-readback"),
                    size: TIMESTAMPS_SIZE,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                state: Arc::new(AtomicU8::new(FREE)),
                written: AtomicU16::new(0),
            })
            .collect();

        Some(Self {
            slots,
            period_ns: queue.get_timestamp_period() as f64,
        })
    }

    /// Занимает свободный слот под замер этого кадра; `None` — все заняты, кадр без замера.
    pub fn begin_frame(&self) -> Option<usize> {
        let slot = self
            .slots
            .iter()
            .position(|slot| slot.state.load(Ordering::Acquire) == FREE)?;
        self.slots[slot].state.store(WRITTEN, Ordering::Release);
        self.slots[slot].written.store(0, Ordering::Relaxed);
        Some(slot)
    }

    /// Метки в начале (`begin`) и конце (`end`) прохода кадра слота `slot`.
    pub fn timestamp_writes(
        &self,
        slot: usize,
        begin: Option<Mark>,
        end: Option<Mark>,
    ) -> wgpu::RenderPassTimestampWrites<'_> {
        let slot = &self.slots[slot];
        for mark in begin.into_iter().chain(end) {
            slot.written.fetch_or(1 << mark as u16, Ordering::Relaxed);
        }
        wgpu::RenderPassTimestampWrites {
            query_set: &slot.query_set,
            beginning_of_pass_write_index: begin.map(|mark| mark as u32),
            end_of_pass_write_index: end.map(|mark| mark as u32),
        }
    }

    /// Разрешает метки, записанные в прошлых кадрах (кроме `current`), в буферы чтения.
    /// Возвращает слоты, которые после `submit` нужно передать в `map`.
    pub fn resolve_previous(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        current: Option<usize>,
    ) -> Vec<usize> {
        let mut resolved = Vec::new();
        for (index, slot) in self.slots.iter().enumerate() {
            if Some(index) == current || slot.state.load(Ordering::Acquire) != WRITTEN {
                continue;
            }
            encoder.resolve_query_set(&slot.query_set, 0..MARKS as u32, &slot.resolve_buffer, 0);
            encoder.copy_buffer_to_buffer(
                &slot.resolve_buffer,
                0,
                &slot.readback,
                0,
                TIMESTAMPS_SIZE,
            );
            resolved.push(index);
        }
        resolved
    }

    /// Запрашивает чтение разрешённых слотов. Вызывается после `submit`.
    pub fn map(&self, slots: &[usize]) {
        for &index in slots {
            let state = self.slots[index].state.clone();
            state.store(MAPPING, Ordering::Release);
            self.slots[index]
                .readback
                .map_async(wgpu::MapMode::Read, .., move |result| {
                    let next = if result.is_ok() { READY } else { FREE };
                    state.store(next, Ordering::Release);
                });
        }
    }

    /// Последний готовый замер, если появились новые. Не блокирует.
    pub fn collect(&self, device: &wgpu::Device) -> Option<GpuFrameTime> {
        let _ = device.poll(wgpu::PollType::Poll);

        let mut latest = None;
        for slot in &self.slots {
            if slot.state.load(Ordering::Acquire) != READY {
                continue;
            }
            // Метки читаются побайтно: отображённая память не обязана быть выровнена под u64.
            if let Ok(view) = slot.readback.get_mapped_range(..) {
                let ticks: [u64; MARKS] = std::array::from_fn(|index| {
                    let bytes = &view[index * 8..index * 8 + 8];
                    u64::from_le_bytes(bytes.try_into().expect("8 байт"))
                });
                let written = slot.written.load(Ordering::Relaxed);
                latest = frame_time(&ticks, written, self.period_ns).or(latest);
            }
            slot.readback.unmap();
            slot.state.store(FREE, Ordering::Release);
        }
        latest
    }
}

/// Время кадра по меткам: участок без своей метки — ноль, следующий считается от последней
/// записанной; метка раньше предыдущей (перекрытие проходов) тоже даёт ноль. `None` — нет
/// начала или конца.
fn frame_time(ticks: &[u64; MARKS], written: u16, period_ns: f64) -> Option<GpuFrameTime> {
    let is_written = |index: usize| written & (1 << index) != 0;
    if !is_written(Mark::Start as usize) || !is_written(Mark::End as usize) {
        return None;
    }
    let duration = |from: u64, to: u64| {
        Duration::from_nanos((to.saturating_sub(from) as f64 * period_ns) as u64)
    };
    let mut sections = [Duration::ZERO; SECTIONS];
    let mut previous = ticks[Mark::Start as usize];
    for index in 1..=Mark::End as usize {
        if !is_written(index) {
            continue;
        }
        // На Metal конец SSAO может записаться после начала следующего compute.
        // Начало GI отделяет его стоимость от предыдущих перекрывающихся проходов.
        let tick = if index < Mark::GiEnd as usize && is_written(Mark::GiStart as usize) {
            ticks[index].min(ticks[Mark::GiStart as usize])
        } else { ticks[index] };
        sections[index - 1] = duration(previous, tick);
        previous = previous.max(tick);
    }
    Some(GpuFrameTime {
        total: duration(ticks[Mark::Start as usize], ticks[Mark::End as usize]),
        sections,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_start_keeps_gi_out_of_overlapping_ssao_time() {
        let mut ticks = [0; MARKS];
        for (mark, value) in [(Mark::Start, 10), (Mark::PrepassEnd, 30), (Mark::SsaoEnd, 80), (Mark::GiStart, 50), (Mark::GiEnd, 90), (Mark::End, 110)] { ticks[mark as usize] = value; }
        let written = (1 << Mark::Start as u16) | (1 << Mark::PrepassEnd as u16) | (1 << Mark::SsaoEnd as u16) | (1 << Mark::GiStart as u16) | (1 << Mark::GiEnd as u16) | (1 << Mark::End as u16);
        let time = frame_time(&ticks, written, 1.0).unwrap();
        assert_eq!(time.sections[Mark::SsaoEnd as usize - 1], Duration::from_nanos(20));
        assert_eq!(time.sections[Mark::GiEnd as usize - 1], Duration::from_nanos(40));
        assert_eq!(time.sections.iter().sum::<Duration>(), time.total);
    }

    #[test]
    fn missing_marks_fold_into_the_next_section() {
        let mut ticks = [0; MARKS];
        ticks[Mark::Start as usize] = 100;
        ticks[Mark::WorldEnd as usize] = 400;
        ticks[Mark::End as usize] = 500;
        let written = 1 << Mark::Start as u16 | 1 << Mark::WorldEnd as u16 | 1 << Mark::End as u16;
        let time = frame_time(&ticks, written, 1.0).unwrap();
        assert_eq!(time.total, Duration::from_nanos(400));
        assert_eq!(
            time.sections[Mark::WorldEnd as usize - 1],
            Duration::from_nanos(300)
        );
        assert_eq!(
            time.sections[Mark::End as usize - 1],
            Duration::from_nanos(100)
        );
        assert_eq!(time.sections[0], Duration::ZERO);
        assert!(frame_time(&ticks, written & !(1 << Mark::End as u16), 1.0).is_none());
    }
}
