//! Замер времени GPU на проход отрисовки через timestamp queries.
//!
//! Результаты читаются асинхронно с задержкой в несколько кадров: кадр никогда не ждёт GPU.
//! У каждого слота свой набор меток, а разрешаются они только в следующем кадре: на тайловых
//! GPU Apple отметка конца прохода записывается позже, чем выполняется resolve в том же кадре
//! (даже в отдельном command buffer), — без задержки читалась бы метка предыдущего кадра.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    time::Duration,
};

const TIMESTAMPS_SIZE: wgpu::BufferAddress = 2 * std::mem::size_of::<u64>() as wgpu::BufferAddress;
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
                    count: 2,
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
        Some(slot)
    }

    pub fn timestamp_writes(&self, slot: usize) -> wgpu::RenderPassTimestampWrites<'_> {
        wgpu::RenderPassTimestampWrites {
            query_set: &self.slots[slot].query_set,
            beginning_of_pass_write_index: Some(0),
            end_of_pass_write_index: Some(1),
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
            encoder.resolve_query_set(&slot.query_set, 0..2, &slot.resolve_buffer, 0);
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
    pub fn collect(&self, device: &wgpu::Device) -> Option<Duration> {
        let _ = device.poll(wgpu::PollType::Poll);

        let mut latest = None;
        for slot in &self.slots {
            if slot.state.load(Ordering::Acquire) != READY {
                continue;
            }
            // Метки читаются побайтно: отображённая память не обязана быть выровнена под u64.
            if let Ok(view) = slot.readback.get_mapped_range(..) {
                let begin = u64::from_le_bytes(view[..8].try_into().expect("8 байт"));
                let end = u64::from_le_bytes(view[8..16].try_into().expect("8 байт"));
                if end > begin {
                    let nanos = (end - begin) as f64 * self.period_ns;
                    latest = Some(Duration::from_nanos(nanos as u64));
                }
            }
            slot.readback.unmap();
            slot.state.store(FREE, Ordering::Release);
        }
        latest
    }
}
