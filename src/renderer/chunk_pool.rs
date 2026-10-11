//! Общие буферы мешей чанков. Вершины и индексы всех чанков лежат в двух больших буферах,
//! смещения чанков — в общем буфере экземпляров (слот на чанк), а видимые чанки рисуются
//! одним `multi_draw_indexed_indirect` на проход: без смены буферов и вызова на каждый чанк.

use std::{collections::BTreeMap, ops::Range};

use glam::Vec3;

use crate::world::meshing::BlockVertex;

/// Начальная ёмкость: примерно мир с дальностью 12, дальше буферы растут удвоением.
const INITIAL_VERTICES: u32 = 4 << 20;
const INITIAL_INDICES: u32 = 6 << 20;
const INITIAL_SLOTS: u32 = 4096;

/// Свободные участки буфера (first-fit со слиянием соседних при освобождении).
#[derive(Debug)]
pub struct RangeAllocator {
    /// Начало → длина.
    free: BTreeMap<u32, u32>,
    capacity: u32,
}

impl RangeAllocator {
    pub fn new(capacity: u32) -> Self {
        Self {
            free: BTreeMap::from([(0, capacity)]),
            capacity,
        }
    }

    pub fn allocate(&mut self, size: u32) -> Option<u32> {
        let (&start, &length) = self.free.iter().find(|&(_, &length)| length >= size)?;
        self.free.remove(&start);
        if length > size {
            self.free.insert(start + size, length - size);
        }
        Some(start)
    }

    pub fn release(&mut self, mut start: u32, mut size: u32) {
        if let Some(next) = self.free.remove(&(start + size)) {
            size += next;
        }
        if let Some((&previous, &length)) = self.free.range(..start).next_back()
            && previous + length == start
        {
            start = previous;
            size += length;
        }
        self.free.insert(start, size);
    }

    /// Свободно элементов всего, число свободных участков и самый большой из них.
    pub fn free_space(&self) -> (u64, usize, u32) {
        let total = self.free.values().map(|&length| u64::from(length)).sum();
        let largest = self.free.values().copied().max().unwrap_or(0);
        (total, self.free.len(), largest)
    }

    /// Добавляет в конец свободное место до новой ёмкости.
    pub fn grow(&mut self, capacity: u32) {
        let added = capacity - self.capacity;
        self.release(self.capacity, added);
        self.capacity = capacity;
    }
}

/// Занятость общих буферов пула (вершины + индексы) — для F3 и замеров: нужна ли
/// дефрагментация (много мелких дыр при большой ёмкости).
#[derive(Clone, Copy, Debug, Default)]
pub struct PoolMemory {
    pub used_bytes: u64,
    pub capacity_bytes: u64,
    /// Свободных участков в буфере вершин (между мешами и хвост).
    pub holes: usize,
    /// Доля свободного места, которое не помещается в самый большой свободный участок.
    pub fragmentation: f32,
}

/// GPU-буфер, который при нехватке места пересоздаётся вдвое больше с копированием содержимого.
struct GrowableBuffer {
    buffer: wgpu::Buffer,
    /// Ёмкость в элементах.
    capacity: u32,
    element_size: u64,
    usage: wgpu::BufferUsages,
    label: &'static str,
}

impl GrowableBuffer {
    fn new(
        device: &wgpu::Device,
        label: &'static str,
        usage: wgpu::BufferUsages,
        element_size: u64,
        capacity: u32,
    ) -> Self {
        let usage = usage | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
        Self {
            buffer: create_buffer(device, label, usage, element_size * capacity as u64),
            capacity,
            element_size,
            usage,
            label,
        }
    }

    /// Новая ёмкость не меньше `required`; `None` — буфер такого размера GPU не позволяет.
    fn grow(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, required: u32) -> Option<u32> {
        let capacity = (self.capacity * 2).max(required);
        if capacity as u64 * self.element_size > device.limits().max_buffer_size {
            return None;
        }
        let buffer = create_buffer(
            device,
            self.label,
            self.usage,
            capacity as u64 * self.element_size,
        );
        // Отложенные записи `write_buffer` в старый буфер выполнятся до этой копии.
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("pool-grow"),
        });
        encoder.copy_buffer_to_buffer(
            &self.buffer,
            0,
            &buffer,
            0,
            self.capacity as u64 * self.element_size,
        );
        queue.submit([encoder.finish()]);
        self.buffer = buffer;
        self.capacity = capacity;
        Some(capacity)
    }
}

fn create_buffer(
    device: &wgpu::Device,
    label: &str,
    usage: wgpu::BufferUsages,
    size: u64,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage,
        mapped_at_creation: false,
    })
}

/// Аргументы одной непрямой отрисовки — та же раскладка, что у
/// `wgpu::util::DrawIndexedIndirectArgs`, но `Pod`: массив пишется в буфер одним куском.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct DrawIndexedIndirectArgs {
    pub index_count: u32,
    pub instance_count: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    pub first_instance: u32,
}

const _: () = assert!(
    std::mem::size_of::<DrawIndexedIndirectArgs>()
        == std::mem::size_of::<wgpu::util::DrawIndexedIndirectArgs>()
);

/// Место меша в общих буферах.
#[derive(Clone, Copy, Debug)]
pub struct MeshRange {
    vertex: u32,
    vertex_count: u32,
    index: u32,
    pub index_count: u32,
}

impl MeshRange {
    /// Аргументы отрисовки этого меша со смещением из слота `slot`.
    pub fn draw_args(&self, slot: u32) -> DrawIndexedIndirectArgs {
        DrawIndexedIndirectArgs {
            index_count: self.index_count,
            instance_count: 1,
            first_index: self.index,
            base_vertex: self.vertex as i32,
            first_instance: slot,
        }
    }

    /// Отрисовки порций меша, отмеченных в `mask` (бит на порцию), с концами порций `ends`
    /// в индексах меша. Отмеченные порции подряд сливаются в одну отрисовку; невыбранные между
    /// ними тоже, если в них не больше `MERGE_GAP` индексов — лишняя отрисовка дороже.
    pub fn push_parts(
        &self,
        draws: &mut Vec<DrawIndexedIndirectArgs>,
        slot: u32,
        ends: &[u32],
        mask: u32,
    ) {
        let mut open: Option<(u32, u32)> = None;
        let mut start = 0;
        for (part, &end) in ends.iter().enumerate() {
            let part_start = std::mem::replace(&mut start, end);
            if mask & (1 << part) == 0 || part_start == end {
                continue;
            }
            open = match open {
                Some((first, last)) if part_start - last <= MERGE_GAP => Some((first, end)),
                _ => {
                    if let Some(range) = open {
                        draws.push(self.sub_args(slot, range));
                    }
                    Some((part_start, end))
                }
            };
        }
        if let Some(range) = open {
            draws.push(self.sub_args(slot, range));
        }
    }

    fn sub_args(&self, slot: u32, (first, last): (u32, u32)) -> DrawIndexedIndirectArgs {
        DrawIndexedIndirectArgs {
            index_count: last - first,
            first_index: self.index + first,
            ..self.draw_args(slot)
        }
    }
}

/// Сколько лишних индексов (невидимых граней) дешевле, чем ещё одна отрисовка.
const MERGE_GAP: u32 = 6 * 32;

pub struct ChunkPool {
    vertices: GrowableBuffer,
    vertex_space: RangeAllocator,
    indices: GrowableBuffer,
    index_space: RangeAllocator,
    origins: GrowableBuffer,
    free_slots: Vec<u32>,
    next_slot: u32,
    indirect: GrowableBuffer,
    /// Аргументы отрисовки текущего кадра (копия того, что лежит в `indirect`).
    draws: Vec<DrawIndexedIndirectArgs>,
    /// GPU умеет `first_instance` в непрямой отрисовке; иначе чанки рисуются по одному.
    multi_draw: bool,
    /// Меши в мировых координатах (дальний рельеф): буфер смещений не привязывается.
    absolute: bool,
}

impl ChunkPool {
    /// Фичи устройства, при которых работает multi-draw.
    pub const FEATURES: wgpu::Features = wgpu::Features::INDIRECT_FIRST_INSTANCE;

    /// Пул мешей чанков: вершины `BlockVertex`, смещение чанка — из слота.
    pub fn new(device: &wgpu::Device) -> Self {
        Self::with_capacity(
            device,
            std::mem::size_of::<BlockVertex>() as u64,
            false,
            [INITIAL_VERTICES, INITIAL_INDICES, INITIAL_SLOTS],
        )
    }

    /// Пул мешей в мировых координатах с вершинами размера `vertex_size` (дальний рельеф).
    pub fn absolute(device: &wgpu::Device, vertex_size: u64) -> Self {
        Self::with_capacity(
            device,
            vertex_size,
            true,
            [INITIAL_VERTICES / 4, INITIAL_INDICES / 4, 1024],
        )
    }

    /// `capacity` — начальное число вершин, индексов и слотов.
    pub(super) fn with_capacity(
        device: &wgpu::Device,
        vertex_size: u64,
        absolute: bool,
        [vertices, indices, slots]: [u32; 3],
    ) -> Self {
        let multi_draw = device.features().contains(Self::FEATURES);
        Self {
            vertices: GrowableBuffer::new(
                device,
                "mesh-vertices",
                wgpu::BufferUsages::VERTEX,
                vertex_size,
                vertices,
            ),
            vertex_space: RangeAllocator::new(vertices),
            indices: GrowableBuffer::new(
                device,
                "mesh-indices",
                wgpu::BufferUsages::INDEX,
                2,
                indices,
            ),
            index_space: RangeAllocator::new(indices),
            origins: GrowableBuffer::new(
                device,
                "chunk-origins",
                wgpu::BufferUsages::VERTEX,
                12,
                slots,
            ),
            free_slots: Vec::new(),
            next_slot: 0,
            indirect: GrowableBuffer::new(
                device,
                "mesh-draws",
                wgpu::BufferUsages::INDIRECT,
                std::mem::size_of::<DrawIndexedIndirectArgs>() as u64,
                slots,
            ),
            draws: Vec::new(),
            multi_draw,
            absolute,
        }
    }

    pub fn memory(&self) -> PoolMemory {
        let (vertex_free, holes, largest) = self.vertex_space.free_space();
        let (index_free, _, _) = self.index_space.free_space();
        let vertex_bytes = self.vertices.element_size;
        let index_bytes = self.indices.element_size;
        let capacity_bytes = u64::from(self.vertices.capacity) * vertex_bytes
            + u64::from(self.indices.capacity) * index_bytes;
        let free_bytes = vertex_free * vertex_bytes + index_free * index_bytes;
        PoolMemory {
            used_bytes: capacity_bytes - free_bytes,
            capacity_bytes,
            holes,
            fragmentation: if vertex_free == 0 {
                0.0
            } else {
                1.0 - largest as f32 / vertex_free as f32
            },
        }
    }

    /// Кладёт меш в общие буферы. `None` — меш пуст или для него нет места.
    pub fn upload<V: bytemuck::Pod>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        vertices: &[V],
        indices: &[u16],
    ) -> Option<MeshRange> {
        if indices.is_empty() {
            return None;
        }
        debug_assert_eq!(std::mem::size_of::<V>() as u64, self.vertices.element_size);
        let vertex_count = vertices.len() as u32;
        // Число индексов кратно 6, поэтому смещения в байтах выровнены на 4, как требует запись.
        let index_count = indices.len() as u32;

        let vertex = allocate(
            &mut self.vertex_space,
            &mut self.vertices,
            device,
            queue,
            vertex_count,
        )?;
        let Some(index) = allocate(
            &mut self.index_space,
            &mut self.indices,
            device,
            queue,
            index_count,
        ) else {
            self.vertex_space.release(vertex, vertex_count);
            return None;
        };

        queue.write_buffer(
            &self.vertices.buffer,
            vertex as u64 * self.vertices.element_size,
            bytemuck::cast_slice(vertices),
        );
        queue.write_buffer(
            &self.indices.buffer,
            index as u64 * 2,
            bytemuck::cast_slice(indices),
        );
        Some(MeshRange {
            vertex,
            vertex_count,
            index,
            index_count,
        })
    }

    pub fn release(&mut self, range: MeshRange) {
        self.vertex_space.release(range.vertex, range.vertex_count);
        self.index_space.release(range.index, range.index_count);
    }

    /// Слот смещения чанка в буфере экземпляров.
    pub fn allocate_slot(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        origin: Vec3,
    ) -> u32 {
        let slot = self.free_slots.pop().unwrap_or_else(|| {
            self.next_slot += 1;
            self.next_slot - 1
        });
        if slot >= self.origins.capacity {
            self.origins
                .grow(device, queue, slot + 1)
                .expect("буфер смещений чанков слишком велик");
        }
        queue.write_buffer(
            &self.origins.buffer,
            slot as u64 * self.origins.element_size,
            bytemuck::cast_slice(&origin.to_array()),
        );
        slot
    }

    pub fn release_slot(&mut self, slot: u32) {
        self.free_slots.push(slot);
    }

    /// Записывает аргументы всех отрисовок кадра; проходы потом рисуют их диапазоны.
    pub fn prepare_draws(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        draws: Vec<DrawIndexedIndirectArgs>,
    ) {
        if draws.len() as u32 > self.indirect.capacity {
            self.indirect
                .grow(device, queue, draws.len() as u32)
                .expect("буфер аргументов отрисовки слишком велик");
        }
        if self.multi_draw && !draws.is_empty() {
            queue.write_buffer(&self.indirect.buffer, 0, bytemuck::cast_slice(&draws));
        }
        self.draws = draws;
    }

    /// Рисует отрисовки `range` из подготовленных, пайплайн и группы привязок уже заданы.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        pass.set_vertex_buffer(0, self.vertices.buffer.slice(..));
        if !self.absolute {
            pass.set_vertex_buffer(1, self.origins.buffer.slice(..));
        }
        pass.set_index_buffer(self.indices.buffer.slice(..), wgpu::IndexFormat::Uint16);
        if self.multi_draw {
            pass.multi_draw_indexed_indirect(
                &self.indirect.buffer,
                range.start as u64 * self.indirect.element_size,
                range.len() as u32,
            );
        } else {
            for args in &self.draws[range] {
                pass.draw_indexed(
                    args.first_index..args.first_index + args.index_count,
                    args.base_vertex,
                    args.first_instance..args.first_instance + 1,
                );
            }
        }
    }
}

/// Место в буфере, при нехватке — с ростом буфера.
fn allocate(
    space: &mut RangeAllocator,
    buffer: &mut GrowableBuffer,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    size: u32,
) -> Option<u32> {
    if let Some(start) = space.allocate(size) {
        return Some(start);
    }
    let Some(capacity) = buffer.grow(device, queue, buffer.capacity + size) else {
        tracing::error!(buffer = buffer.label, "Нет места для меша чанка");
        return None;
    };
    space.grow(capacity);
    space.allocate(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_space_counts_holes() {
        let mut space = RangeAllocator::new(100);
        let a = space.allocate(10).unwrap();
        let _b = space.allocate(10).unwrap();
        assert_eq!(space.free_space(), (80, 1, 80));
        space.release(a, 10);
        assert_eq!(space.free_space(), (90, 2, 80));
    }

    #[test]
    fn parts_merge_across_small_gaps_only() {
        let range = MeshRange {
            vertex: 100,
            vertex_count: 0,
            index: 1000,
            index_count: 2000,
        };
        // Порции: 0..600, пустая, 600..612 (мелкая), 612..1212, 1212..2000.
        let ends = [600, 600, 612, 1212, 2000];
        let parts = |mask| {
            let mut draws = Vec::new();
            range.push_parts(&mut draws, 7, &ends, mask);
            draws
                .iter()
                .map(|args| {
                    assert_eq!((args.base_vertex, args.first_instance), (100, 7));
                    (args.first_index - 1000, args.index_count)
                })
                .collect::<Vec<_>>()
        };
        // Подряд (пустая порция между ними не мешает) — одна отрисовка.
        assert_eq!(parts(0b00111), [(0, 612)]);
        // Мелкая невыбранная порция между выбранными сливается с ними.
        assert_eq!(parts(0b01001), [(0, 1212)]);
        // Крупная — нет.
        assert_eq!(parts(0b10001), [(0, 600), (1212, 788)]);
        assert_eq!(parts(0), []);
    }

    #[test]
    fn allocator_reuses_and_merges_freed_ranges() {
        let mut space = RangeAllocator::new(100);
        let a = space.allocate(30).unwrap();
        let b = space.allocate(30).unwrap();
        let c = space.allocate(30).unwrap();
        assert_eq!((a, b, c), (0, 30, 60));
        assert_eq!(space.allocate(20), None);

        space.release(a, 30);
        space.release(c, 30);
        space.release(b, 30);
        // Все три участка слились с хвостом обратно в один.
        assert_eq!(space.allocate(100), Some(0));

        space.release(0, 100);
        space.grow(150);
        assert_eq!(space.allocate(150), Some(0));
    }
}
