//! Аппаратная трассировка лучей (ray query wgpu, на Apple — Metal RT): структуры ускорения
//! из мешей чанков рядом с камерой. BLAS чанка строится на GPU: `rt_geometry.wgsl`
//! разворачивает упакованные квады и вершины пула мешей в треугольники, затем wgpu строит
//! из них BLAS. TLAS собирается каждый кадр из готовых BLAS в радиусе `REACH`. Лучи пускают
//! проход теней от факелов (`local_light.rs`, `local_light_rt.wgsl`) и отражения воды
//! «Лучи» (`water_rays.wgsl`); попадание в треугольник меша разбирает `rt_mesh.wgsl`.
use std::collections::HashMap;

use glam::Vec3;

use super::chunk_pool::ChunkPool;
use crate::world::{
    chunk::{CHUNK_SIZE, ChunkPos},
    meshing::{CUTOUT_PART, DETAIL_PART, OPAQUE_PARTS},
};

pub(super) const SHADER: &str = include_str!("../../shaders/rt_geometry.wgsl");
/// Фича устройства для ray query. Экспериментальная в wgpu 30: устройство запрашивает её
/// вместе с `ExperimentalFeatures::enabled`.
pub(super) const FEATURES: wgpu::Features = wgpu::Features::EXPERIMENTAL_RAY_QUERY;
/// Чанки ближе этого к камере попадают в TLAS: источники теней факелов берутся до 40
/// блоков (`local_light.rs`), отражения воды растворяются к 46 (`RAYS_FADE` в water_rays.wgsl).
const REACH: f32 = 48.0;
/// Готовые BLAS дальше `REACH` + `KEEP` забываются (запас — без перестройки на границе).
const KEEP: f32 = CHUNK_SIZE as f32;
const MAX_INSTANCES: u32 = 2048;
/// Вершин треугольников, разбираемых за кадр (буфер `staging`, 12 байт на вершину):
/// загрузка мира растягивается на несколько кадров.
const BUILD_BUDGET: u32 = 1 << 20;
const MAX_JOBS: u32 = 256;
const WORKGROUP: u32 = 64;

/// Где меш чанка лежит в пуле (`GpuChunkMesh`): квады, первая вершина и индекс непрозрачного
/// меша, концы его порций.
pub(super) struct ChunkGeometry {
    pub pos: ChunkPos,
    pub quads: Option<(u32, u32)>,
    pub mesh: Option<(u32, u32)>,
    pub parts: [u32; OPAQUE_PARTS],
}

impl ChunkGeometry {
    /// Индексы непрозрачных порций без выреза: стороны и стенки пластин.
    fn solid_index_ranges(&self) -> [(u32, u32); 2] {
        let sides_end = self.parts[CUTOUT_PART - 1];
        [
            (0, sides_end),
            (self.parts[CUTOUT_PART], self.parts[DETAIL_PART]),
        ]
    }

    /// Индексы вырезанного (листва, растения, стекло) — проверяются по альфе текстуры.
    fn cutout_index_range(&self) -> (u32, u32) {
        (self.parts[CUTOUT_PART - 1], self.parts[CUTOUT_PART])
    }

    /// Сведения экземпляра для разбора попаданий (`RtInstance` в rt_mesh.wgsl).
    fn instance_info(&self, solid: bool) -> InstanceInfo {
        let (first_quad, quad_triangles) = self.quads.map_or((0, 0), |(start, count)| (start, count * 2));
        let (first_vertex, first_index) = self.mesh.unwrap_or((0, 0));
        let (sides_end, detail_start, detail_end) = match self.mesh {
            Some(_) => (
                self.parts[CUTOUT_PART - 1],
                self.parts[CUTOUT_PART],
                self.parts[DETAIL_PART],
            ),
            None => (0, 0, 0),
        };
        InstanceInfo {
            first_quad,
            quad_triangles,
            first_vertex,
            first_index,
            sides_end,
            detail_start,
            detail_end,
            solid: u32::from(solid),
        }
    }

    /// Вершин треугольников: сплошных и с вырезом.
    fn vertex_counts(&self) -> (u32, u32) {
        let quads = self.quads.map_or(0, |(_, count)| count * 6);
        let (solid, cutout) = match self.mesh {
            Some(_) => {
                let [a, b] = self.solid_index_ranges();
                let (c0, c1) = self.cutout_index_range();
                ((a.1 - a.0) + (b.1 - b.0), c1 - c0)
            }
            None => (0, 0),
        };
        (quads + solid, cutout)
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Job {
    kind: u32,
    source: u32,
    count: u32,
    destination: u32,
    base: u32,
    _pad: [u32; 3],
}

/// Где в пуле лежат треугольники экземпляра TLAS — по ним шейдер находит вершины
/// попадания (`RtInstance` в rt_mesh.wgsl).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct InstanceInfo {
    first_quad: u32,
    quad_triangles: u32,
    first_vertex: u32,
    first_index: u32,
    sides_end: u32,
    detail_start: u32,
    detail_end: u32,
    /// 1 — у BLAS есть сплошная геометрия (тогда вырезанная — вторая).
    solid: u32,
}

/// BLAS чанка и то, что нужно для разбора попаданий в него.
struct Built {
    blas: wgpu::Blas,
    info: InstanceInfo,
}

/// BLAS, который строится в этом кадре: размеры геометрий и их первые вершины в `staging`.
struct Pending {
    blas: wgpu::Blas,
    sizes: Vec<wgpu::BlasTriangleGeometrySizeDescriptor>,
    firsts: Vec<u32>,
}

pub(super) struct RayTracing {
    unpack: wgpu::ComputePipeline,
    unpack_layout: wgpu::BindGroupLayout,
    /// Группа лучей (`local_light_rt.wgsl` — группа 1, `water_rays.wgsl` — группа 4): TLAS,
    /// вершины и индексы пула, сведения экземпляров, квады пула.
    pub trace_layout: wgpu::BindGroupLayout,
    jobs: wgpu::Buffer,
    staging: wgpu::Buffer,
    instance_info: wgpu::Buffer,
    tlas: wgpu::Tlas,
    built: HashMap<ChunkPos, Built>,
    pending: Vec<Pending>,
    job_count: u32,
    /// Наибольшее число треугольников в задании кадра (ширина запуска).
    widest: u32,
    instances: u32,
    unpack_bind: Option<wgpu::BindGroup>,
    trace_bind: Option<wgpu::BindGroup>,
}

impl RayTracing {
    /// `None` — устройство без ray query.
    pub fn new(device: &wgpu::Device) -> Option<Self> {
        if !device.features().contains(FEATURES) {
            return None;
        }
        let storage = |binding, read_only| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE | wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let unpack_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rt-unpack-layout"),
            entries: &[
                storage(0, true),
                storage(1, true),
                storage(2, true),
                storage(3, true),
                storage(4, false),
            ],
        });
        let trace_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rt-trace-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::AccelerationStructure {
                        vertex_return: false,
                    },
                    count: None,
                },
                storage(1, true),
                storage(2, true),
                storage(3, true),
                storage(4, true),
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rt-geometry-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rt-unpack-pipeline-layout"),
            bind_group_layouts: &[Some(&unpack_layout)],
            immediate_size: 0,
        });
        let unpack = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("rt-unpack"),
            layout: Some(&layout),
            module: &shader,
            entry_point: Some("unpack"),
            compilation_options: Default::default(),
            cache: None,
        });
        let buffer = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let copy_storage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
        Some(Self {
            unpack,
            unpack_layout,
            trace_layout,
            jobs: buffer(
                "rt-jobs",
                u64::from(MAX_JOBS) * std::mem::size_of::<Job>() as u64,
                copy_storage,
            ),
            staging: buffer(
                "rt-staging",
                u64::from(BUILD_BUDGET) * 12,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::BLAS_INPUT,
            ),
            instance_info: buffer(
                "rt-instances",
                u64::from(MAX_INSTANCES) * std::mem::size_of::<InstanceInfo>() as u64,
                copy_storage,
            ),
            tlas: device.create_tlas(&wgpu::CreateTlasDescriptor {
                label: Some("rt-tlas"),
                max_instances: MAX_INSTANCES,
                flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                update_mode: wgpu::AccelerationStructureUpdateMode::Build,
            }),
            built: HashMap::new(),
            pending: Vec::new(),
            job_count: 0,
            widest: 0,
            instances: 0,
            unpack_bind: None,
            trace_bind: None,
        })
    }

    /// Меш чанка поменялся или выгружен: его BLAS устарел.
    pub fn forget(&mut self, pos: ChunkPos) {
        self.built.remove(&pos);
    }

    /// Забывает все BLAS, TLAS отпускает их.
    pub fn clear(&mut self) {
        self.built.clear();
        self.pending.clear();
        for instance in 0..self.instances as usize {
            self.tlas[instance] = None;
        }
        self.instances = 0;
        self.unpack_bind = None;
        self.trace_bind = None;
    }

    /// Готовых BLAS (для замеров).
    pub fn built_count(&self) -> usize {
        self.built.len()
    }

    /// Выбирает чанки кадра: недостающие BLAS ближних чанков — в разбор и построение (в
    /// пределах `BUILD_BUDGET`), готовые — в TLAS; пишет задания и сведения экземпляров.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        pool: &ChunkPool,
        chunks: impl Iterator<Item = ChunkGeometry>,
        camera: Vec3,
    ) {
        self.pending.clear();
        let nearest = |pos: ChunkPos| {
            let min = pos.origin().as_vec3();
            let max = min + Vec3::splat(CHUNK_SIZE as f32);
            (min - camera).max(camera - max).max(Vec3::ZERO).length()
        };
        self.built.retain(|&pos, _| nearest(pos) < REACH + KEEP);
        let mut near: Vec<(f32, ChunkGeometry)> = chunks
            .filter_map(|chunk| {
                let distance = nearest(chunk.pos);
                (distance < REACH).then_some((distance, chunk))
            })
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));

        let mut jobs: Vec<Job> = Vec::new();
        let mut used = 0u32;
        let mut info: Vec<InstanceInfo> = Vec::new();
        let mut instance = 0usize;
        for (_, chunk) in near {
            if instance as u32 >= MAX_INSTANCES {
                break;
            }
            if !self.built.contains_key(&chunk.pos) {
                let (solid, cutout) = chunk.vertex_counts();
                let total = solid + cutout;
                if total == 0
                    || total > BUILD_BUDGET - used
                    || jobs.len() as u32 + 4 > MAX_JOBS
                {
                    continue;
                }
                let first = used;
                used += total;
                // Сплошное подряд, затем вырезанное.
                let mut target = first;
                if let Some((start, count)) = chunk.quads {
                    jobs.push(Job::new(0, start, count * 2, target, 0));
                    target += count * 6;
                }
                if let Some((vertex, index)) = chunk.mesh {
                    for (begin, end) in chunk.solid_index_ranges() {
                        if end > begin {
                            jobs.push(Job::new(1, index + begin, (end - begin) / 3, target, vertex));
                            target += end - begin;
                        }
                    }
                    let (begin, end) = chunk.cutout_index_range();
                    if end > begin {
                        jobs.push(Job::new(1, index + begin, (end - begin) / 3, target, vertex));
                    }
                }
                let geometry = |count: u32, flags| wgpu::BlasTriangleGeometrySizeDescriptor {
                    vertex_format: wgpu::VertexFormat::Float32x3,
                    vertex_count: count,
                    index_format: None,
                    index_count: None,
                    flags,
                };
                let mut sizes = Vec::new();
                let mut firsts = Vec::new();
                if solid > 0 {
                    sizes.push(geometry(solid, wgpu::AccelerationStructureGeometryFlags::OPAQUE));
                    firsts.push(first);
                }
                if cutout > 0 {
                    // Не `OPAQUE`: каждое попадание проверяет шейдер (альфа текстуры).
                    sizes.push(geometry(cutout, wgpu::AccelerationStructureGeometryFlags::empty()));
                    firsts.push(first + solid);
                }
                let blas = device.create_blas(
                    &wgpu::CreateBlasDescriptor {
                        label: Some("rt-chunk-blas"),
                        flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                        update_mode: wgpu::AccelerationStructureUpdateMode::Build,
                    },
                    wgpu::BlasGeometrySizeDescriptors::Triangles {
                        descriptors: sizes.clone(),
                    },
                );
                self.pending.push(Pending {
                    blas: blas.clone(),
                    sizes,
                    firsts,
                });
                self.built.insert(
                    chunk.pos,
                    Built {
                        blas,
                        info: chunk.instance_info(solid > 0),
                    },
                );
            }
            let built = &self.built[&chunk.pos];
            let [x, y, z] = chunk.pos.origin().as_vec3().to_array();
            self.tlas[instance] = Some(wgpu::TlasInstance::new(
                &built.blas,
                [1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, y, 0.0, 0.0, 1.0, z],
                instance as u32,
                0xff,
            ));
            info.push(built.info);
            instance += 1;
        }
        for stale in instance..self.instances as usize {
            self.tlas[stale] = None;
        }
        self.instances = instance as u32;
        if !info.is_empty() {
            queue.write_buffer(&self.instance_info, 0, bytemuck::cast_slice(&info));
        }

        let (vertices, indices, quads) = pool.mesh_buffers();
        self.job_count = jobs.len() as u32;
        self.widest = jobs.iter().map(|job| job.count).max().unwrap_or(0);
        self.unpack_bind = (!jobs.is_empty()).then(|| {
            queue.write_buffer(&self.jobs, 0, bytemuck::cast_slice(&jobs));
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("rt-unpack-bind"),
                layout: &self.unpack_layout,
                entries: &[
                    entry(0, quads.unwrap_or(vertices)),
                    entry(1, vertices),
                    entry(2, indices),
                    entry(3, &self.jobs),
                    entry(4, &self.staging),
                ],
            })
        });
        self.trace_bind = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rt-trace-bind"),
            layout: &self.trace_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.tlas.as_binding(),
                },
                entry(1, vertices),
                entry(2, indices),
                entry(3, &self.instance_info),
                entry(4, quads.unwrap_or(vertices)),
            ],
        }));
    }

    /// Разбор мешей, построение новых BLAS и TLAS кадра.
    pub fn encode(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(bind) = &self.unpack_bind {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rt-unpack-pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.unpack);
            pass.set_bind_group(0, bind, &[]);
            pass.dispatch_workgroups(self.widest.div_ceil(WORKGROUP).max(1), self.job_count, 1);
        }
        let entries: Vec<wgpu::BlasBuildEntry<'_>> = self
            .pending
            .iter()
            .map(|pending| wgpu::BlasBuildEntry {
                blas: &pending.blas,
                geometry: wgpu::BlasGeometries::TriangleGeometries(
                    pending
                        .sizes
                        .iter()
                        .zip(&pending.firsts)
                        .map(|(size, &first)| wgpu::BlasTriangleGeometry {
                            size,
                            vertex_buffer: &self.staging,
                            first_vertex: first,
                            vertex_stride: 12,
                            index_buffer: None,
                            first_index: None,
                            transform_buffer: None,
                            transform_buffer_offset: None,
                        })
                        .collect(),
                ),
            })
            .collect();
        encoder.build_acceleration_structures(entries.iter(), std::iter::once(&self.tlas));
    }

    /// Группа лучей этого кадра (после `prepare`).
    pub fn trace_bind(&self) -> Option<&wgpu::BindGroup> {
        self.trace_bind.as_ref()
    }
}

impl Job {
    fn new(kind: u32, source: u32, count: u32, destination: u32, base: u32) -> Self {
        Self {
            kind,
            source,
            count,
            destination,
            base,
            _pad: [0; 3],
        }
    }
}

fn entry(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: buffer.as_entire_binding(),
    }
}
