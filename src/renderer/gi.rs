//! Локальное непрямое освещение: кэш света по клеткам мира, лучи по блокам, многократный
//! отскок через кэш, накопление во времени. Та же сетка блоков нужна отражениям воды
//! «Мир» (`water.wgsl`) и теням от факелов (`local_light.rs`): тогда она загружается и при
//! выключенном GI, без его проходов.
use std::sync::Arc;

use glam::{IVec3, Mat4, Vec3};
use wgpu::util::DeviceExt;

use crate::world::{
    World,
    block::{BlockId, BlockShape, RenderLayer, Tint},
    chunk::{Chunk, ChunkPos},
    lighting::ColumnLight,
    shape,
};

pub(super) const SHADER: &str = concat!(
    include_str!("../../shaders/gi.wgsl"),
    include_str!("../../shaders/voxel_trace.wgsl")
);
const SIDE: i32 = 64;
const CHUNKS: i32 = SIDE / 16;
const CELLS: usize = (SIDE * SIDE * SIDE) as usize;
const UNKNOWN: u32 = u32::MAX;
const UPLOADS: usize = 8;
/// Дальше этого расстояния от камеры основной проход кэш GI не читает (`FADE_END` · √3).
pub(super) const REACH: f32 = 42.0;
/// Байт кэша на секцию: 4096 клеток × 6 сторон × 8 байт.
const CACHE_SECTION: u64 = 4096 * 6 * 8;
/// Сколько кадров секция и её соседи обновляются каждый кадр после изменения.
const BOOST_FRAMES: u32 = 8;
/// Флаги слова клетки (как в `gi.wgsl`): у блока есть геометрия для лучей, он сплошной
/// куб без вырезов, весь кирпич 4³ вокруг известен и без геометрии.
const GEOMETRY: u32 = 1 << 20;
const FULL_CUBE: u32 = 1 << 21;
const EMPTY_BRICK: u32 = 1 << 22;
/// Свет блоков клетки — биты 24–27.
const BLOCK_LIGHT_SHIFT: u32 = 24;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniform {
    inverse: [[f32; 4]; 4],
    camera: [f32; 4],
    origin: [i32; 4],
    sun: [f32; 4],
    sun_color: [f32; 4],
    params: [f32; 4],
    /// Номер кадра, шаг обновления (каждый n-й кирпич), лучей на клетку.
    frame: [u32; 4],
    /// Секции (по месту в кольце), которые обновляются каждый кадр.
    boost: [[u32; 4]; 16],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Material {
    layers: [u32; 8],
    boxes: [[f32; 4]; 18],
}

fn materials() -> Vec<Material> {
    BlockId::all()
        .map(|id| {
            let def = id.def();
            let mut mat = Material {
                layers: [0; 8],
                boxes: [[0.0; 4]; 18],
            };
            let Some(textures) = def.textures else {
                return mat;
            };
            // Вода и стекло пропускают непрямой свет; растения пока не участвуют в отскоке.
            if def.layer == RenderLayer::Translucent && def.light_emission == 0 {
                return mat;
            }
            let parts = shape::cuboids(def.shape, [0; 6]);
            for (i, part) in parts.iter().enumerate() {
                mat.boxes[i * 2] = [
                    part.min[0] as f32 / 16.0,
                    part.min[1] as f32 / 16.0,
                    part.min[2] as f32 / 16.0,
                    0.0,
                ];
                mat.boxes[i * 2 + 1] = [
                    part.max[0] as f32 / 16.0,
                    part.max[1] as f32 / 16.0,
                    part.max[2] as f32 / 16.0,
                    0.0,
                ];
                mat.layers[6] += 1;
            }
            for (i, texture) in textures.into_iter().enumerate() {
                mat.layers[i] = texture.layer()
                    | (u32::from(texture.tint() != Tint::None) << 16)
                    | (u32::from(texture.tint() == Tint::Masked) << 17);
            }
            // Свечение и маска окраски хранятся отдельно от номера текстуры.
            mat.layers[7] = def.light_emission as u32
                | (u32::from(
                    def.shape == BlockShape::Cube && textures.iter().all(|t| !t.has_holes()),
                ) << 10);
            // Крестики без геометрии не должны становиться сплошным кубом.
            debug_assert!(
                !matches!(def.shape, BlockShape::Cross | BlockShape::Tufts) || mat.layers[6] == 0
            );
            mat
        })
        .collect()
}

#[derive(Default)]
struct Snapshot {
    /// Секция мира, которая сейчас лежит на этом месте кольца.
    pos: Option<IVec3>,
    chunk: Option<Arc<Chunk>>,
    light: Option<Arc<ColumnLight>>,
    initialized: bool,
    /// Светящиеся блоки секции, кроме жидкостей: центр блока и уровень свечения — источники
    /// теней от факелов (`local_light.rs`).
    emitters: Vec<(IVec3, u8)>,
}
fn same<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

struct Active {
    voxels: wgpu::Buffer,
    cache: wgpu::Buffer,
    bind: wgpu::BindGroup,
    snapshots: Vec<Snapshot>,
    origin: Option<IVec3>,
    /// До какого кадра место кольца обновляется каждый кадр.
    boost_until: [u32; 64],
}

pub(super) struct Gi {
    layout: wgpu::BindGroupLayout,
    update: wgpu::ComputePipeline,
    apply: wgpu::ComputePipeline,
    uniform: wgpu::Buffer,
    materials: wgpu::Buffer,
    /// `GEOMETRY` / `FULL_CUBE` по номеру `BlockId`.
    cell_flags: Vec<u32>,
    pub view: wgpu::TextureView,
    active: Option<Active>,
    size: (u32, u32),
    quality: u32,
    frame: u32,
    /// Пустые буферы для привязок воды, пока сетки нет.
    empty_voxels: wgpu::Buffer,
    empty_cache: wgpu::Buffer,
}

impl Gi {
    pub fn new(device: &wgpu::Device) -> Self {
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gi-uniform"),
            size: size_of::<Uniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let table = materials();
        let cell_flags = table
            .iter()
            .map(|m| {
                let geometry = if m.layers[6] > 0 { GEOMETRY } else { 0 };
                let full = if m.layers[7] & 1024 != 0 { FULL_CUBE } else { 0 };
                geometry | full
            })
            .collect();
        let materials = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("gi-materials"),
            contents: bytemuck::cast_slice(&table),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let buffer = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gi-layout"),
            entries: &[
                buffer(0, wgpu::BufferBindingType::Uniform),
                buffer(1, wgpu::BufferBindingType::Storage { read_only: true }),
                buffer(2, wgpu::BufferBindingType::Storage { read_only: true }),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba16Float,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                buffer(6, wgpu::BufferBindingType::Storage { read_only: false }),
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gi-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gi-pipeline-layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let compute = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let update = compute("update");
        let apply = compute("apply");
        Self {
            layout,
            update,
            apply,
            uniform,
            materials,
            cell_flags,
            view: target(device, (1, 1)),
            active: None,
            size: (1, 1),
            quality: 0,
            frame: 0,
            empty_voxels: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("gi-empty-voxels"),
                contents: bytemuck::cast_slice(&[UNKNOWN; 4]),
                usage: wgpu::BufferUsages::STORAGE,
            }),
            empty_cache: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gi-empty-cache"),
                size: 16,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            }),
        }
    }

    /// Пересоздание только при смене качества/размера; выключение освобождает сетку мира.
    /// `world` — сетка нужна отражениям воды и при `quality` = 0.
    pub fn configure(
        &mut self,
        device: &wgpu::Device,
        depth: &wgpu::TextureView,
        textures: &wgpu::TextureView,
        size: (u32, u32),
        quality: u32,
        world: bool,
    ) {
        self.quality = quality.min(3);
        // Кэш гладкий в пределах клетки: четверти размера кадра хватает на любом качестве.
        let divisor = 4;
        self.size = if quality == 0 {
            (1, 1)
        } else {
            (
                size.0.div_ceil(divisor).max(1),
                size.1.div_ceil(divisor).max(1),
            )
        };
        self.view = target(device, self.size);
        if quality == 0 && !world {
            self.active = None;
            return;
        }
        let voxels = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("gi-voxels"),
            contents: bytemuck::cast_slice(&vec![UNKNOWN; CELLS]),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        let cache = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gi-cache"),
            size: CACHE_SECTION * 64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gi-bind"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: voxels.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.materials.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(textures),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::TextureView(&self.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: cache.as_entire_binding(),
                    },
                ],
            })
        };
        self.active = Some(Active {
            voxels,
            cache,
            bind,
            snapshots: (0..64).map(|_| Snapshot::default()).collect(),
            origin: None,
            boost_until: [0; 64],
        });
    }

    /// Копирование компактных данных, без расчёта света на CPU; не более восьми секций за кадр.
    /// Объём — 4³ секции вокруг ближайшего к камере угла секций; секция лежит на месте
    /// «координата по модулю 4», поэтому при смене объёма меняются только ушедшие секции.
    pub fn update_world(&mut self, queue: &wgpu::Queue, world: &World, camera: Vec3) {
        let frame = self.frame;
        let Some(active) = &mut self.active else {
            return;
        };
        let origin = (camera.floor().as_ivec3() + IVec3::splat(8)).div_euclid(IVec3::splat(16))
            - IVec3::splat(CHUNKS / 2);
        let center = origin * 16 + IVec3::splat(SIDE / 2);
        active.origin = Some(origin);
        let mut order: Vec<(usize, IVec3)> = (0..64)
            .map(|i| {
                let pos = origin + (chunk_offset(i) - origin).rem_euclid(IVec3::splat(CHUNKS));
                (i, pos)
            })
            .collect();
        order.sort_by_key(|&(_, pos)| (pos * 16 + IVec3::splat(8) - center).length_squared());
        let mut uploaded = 0;
        for (index, pos) in order {
            let previous = &active.snapshots[index];
            // Секция ушла из объёма: её место займёт другая.
            if previous.pos != Some(pos) {
                reset_section(queue, active, index, false);
                active.snapshots[index].pos = Some(pos);
            }
            let chunk_pos = ChunkPos(pos);
            let chunk = world.chunk_arc(chunk_pos);
            let light = world.column_light(chunk_pos.column()).cloned();
            let previous = &active.snapshots[index];
            if previous.initialized
                && same(&previous.chunk, &chunk)
                && same(&previous.light, &light)
            {
                continue;
            }
            if uploaded >= UPLOADS {
                // Устаревшая геометрия никогда не остаётся источником света ещё на кадр.
                if previous.initialized {
                    reset_section(queue, active, index, false);
                    active.snapshots[index].pos = Some(pos);
                }
                continue;
            }
            let mut data = [UNKNOWN; 4096];
            let mut emitters = Vec::new();
            if chunk.is_some() || light.is_some() {
                for y in 0..16 {
                    for z in 0..16 {
                        for x in 0..16 {
                            let local = IVec3::new(x, y, z);
                            let packed = light
                                .as_ref()
                                .map_or(0, |l| l.packed(x, chunk_pos.origin().y + y, z));
                            let id = chunk
                                .as_ref()
                                .map_or(BlockId::AIR, |c| c.get_local(local))
                                .0;
                            let def = BlockId(id).def();
                            if def.light_emission > 0 && def.liquid.is_none() {
                                emitters.push((chunk_pos.origin() + local, def.light_emission));
                            }
                            data[((y * 16 + z) * 16 + x) as usize] = u32::from(id)
                                | (u32::from(packed & 15) << 16)
                                | (u32::from(packed >> 4) << BLOCK_LIGHT_SHIFT)
                                | self.cell_flags.get(usize::from(id)).copied().unwrap_or(0);
                        }
                    }
                }
            }
            mark_empty_bricks(&mut data);
            reset_section(queue, active, index, true);
            queue.write_buffer(
                &active.voxels,
                (index * 4096 * 4) as u64,
                bytemuck::cast_slice(&data),
            );
            // Свет секции изменился — соседи пересчитываются быстро, а не за секунды истории.
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let near = pos + IVec3::new(dx, dy, dz);
                        if (near - origin).cmplt(IVec3::ZERO).any()
                            || (near - origin).cmpge(IVec3::splat(CHUNKS)).any()
                        {
                            continue;
                        }
                        active.boost_until[slot(near)] = frame + BOOST_FRAMES + 1;
                    }
                }
            }
            active.snapshots[index] = Snapshot {
                pos: Some(pos),
                chunk,
                light,
                initialized: true,
                emitters,
            };
            uploaded += 1;
        }
    }

    pub fn prepare(
        &mut self,
        queue: &wgpu::Queue,
        inverse: Mat4,
        camera: Vec3,
        sun: Vec3,
        color: Vec3,
        lighting: (f32, f32),
    ) {
        self.frame = self.frame.wrapping_add(1);
        let Some(active) = &self.active else {
            return;
        };
        let Some(origin) = active.origin else {
            return;
        };
        // Лучей на клетку, дальность, шаг обновления (каждый n-й кирпич за кадр).
        let (rays, reach, stride) = match self.quality {
            1 => (8, 16.0, 4),
            2 => (16, 24.0, 2),
            _ => (32, 32.0, 1),
        };
        let mut boost = [[0; 4]; 16];
        for (i, &until) in active.boost_until.iter().enumerate() {
            boost[i / 4][i % 4] = u32::from(until > self.frame);
        }
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&Uniform {
                inverse: inverse.to_cols_array_2d(),
                camera: camera.extend(1.0).to_array(),
                origin: (origin * 16).extend(SIDE).to_array(),
                sun: sun.extend(lighting.0).to_array(),
                sun_color: color.extend(lighting.1).to_array(),
                params: [rays as f32, reach, self.size.0 as f32, self.size.1 as f32],
                frame: [self.frame, stride, rays, 0],
                boost,
            }),
        );
    }

    pub fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        timestamps: (
            Option<wgpu::ComputePassTimestampWrites<'_>>,
            Option<wgpu::ComputePassTimestampWrites<'_>>,
        ),
    ) {
        if !self.ready() {
            return;
        }
        let Some(active) = &self.active else {
            return;
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gi-update-pass"),
            timestamp_writes: timestamps.0,
        });
        pass.set_pipeline(&self.update);
        pass.set_bind_group(0, &active.bind, &[]);
        // Одна группа — кирпич 4³ объёма.
        pass.dispatch_workgroups((CELLS / 64) as u32, 1, 1);
        drop(pass);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gi-apply-pass"),
            timestamp_writes: timestamps.1,
        });
        pass.set_pipeline(&self.apply);
        pass.set_bind_group(0, &active.bind, &[]);
        pass.dispatch_workgroups(self.size.0.div_ceil(8), self.size.1.div_ceil(8), 1);
    }

    /// GI включено и сетка заполняется: идут его проходы, кадр читает результат.
    pub fn ready(&self) -> bool {
        self.quality > 0 && self.origin().is_some()
    }

    /// Угол объёма сетки в блоках, если она есть (для отражений воды).
    pub fn origin(&self) -> Option<IVec3> {
        self.active.as_ref().and_then(|a| a.origin).map(|o| o * 16)
    }

    /// Светящиеся блоки загруженных секций (кроме жидкостей): мировые координаты и уровень.
    pub fn emitters(&self) -> impl Iterator<Item = (IVec3, u8)> + '_ {
        self.active
            .iter()
            .flat_map(|a| a.snapshots.iter())
            .flat_map(|s| s.emitters.iter().copied())
    }

    /// Сетка клеток, формы блоков и кэш света — привязки воды (`water::scene_layout`);
    /// без сетки — пустые буферы.
    pub fn world_buffers(&self) -> [&wgpu::Buffer; 3] {
        match &self.active {
            Some(active) => [&active.voxels, &self.materials, &active.cache],
            None => [&self.empty_voxels, &self.materials, &self.empty_cache],
        }
    }
}

/// Ставит `EMPTY_BRICK` всем клеткам кирпича 4³, если все его клетки известны и без
/// геометрии: луч перескакивает такой кирпич одним шагом.
fn mark_empty_bricks(data: &mut [u32; 4096]) {
    let index = |x: usize, y: usize, z: usize| (y * 16 + z) * 16 + x;
    for brick in 0..64 {
        let (bx, by, bz) = (brick % 4 * 4, brick / 16 * 4, brick / 4 % 4 * 4);
        let cells = (0..64).map(|c| index(bx + c % 4, by + c / 16, bz + c / 4 % 4));
        if cells
            .clone()
            .all(|i| data[i] != UNKNOWN && data[i] & GEOMETRY == 0)
        {
            for i in cells {
                data[i] |= EMPTY_BRICK;
            }
        }
    }
}

/// Место секции в кольце (как `slot` в `gi.wgsl`).
fn slot(pos: IVec3) -> usize {
    let c = pos.rem_euclid(IVec3::splat(CHUNKS));
    (c.y * 16 + c.z * 4 + c.x) as usize
}

/// Обнуляет кэш места кольца; без `known` и сетку (неизвестное не пропускает лучи).
fn reset_section(queue: &wgpu::Queue, active: &mut Active, index: usize, known: bool) {
    queue.write_buffer(
        &active.cache,
        index as u64 * CACHE_SECTION,
        &vec![0; CACHE_SECTION as usize],
    );
    if !known {
        queue.write_buffer(
            &active.voxels,
            (index * 4096 * 4) as u64,
            bytemuck::cast_slice(&[UNKNOWN; 4096]),
        );
        active.snapshots[index] = Snapshot::default();
    }
}

fn chunk_offset(i: usize) -> IVec3 {
    IVec3::new((i % 4) as i32, (i / 16) as i32, ((i / 4) % 4) as i32)
}
fn target(device: &wgpu::Device, size: (u32, u32)) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("gi-output"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
        .create_view(&Default::default())
}
