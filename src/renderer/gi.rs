//! Локальное непрямое освещение: лучи по блокам, один отскок, без истории кадров.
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

pub(super) const SHADER: &str = include_str!("../../shaders/gi.wgsl");
const SIDE: i32 = 64;
const CHUNKS: i32 = SIDE / 16;
const CELLS: usize = (SIDE * SIDE * SIDE) as usize;
const UNKNOWN: u32 = u32::MAX;
const UPLOADS: usize = 8;
/// Флаги слова клетки (как в `gi.wgsl`): у блока есть геометрия для лучей, он сплошной
/// куб без вырезов, весь кирпич 4³ вокруг известен и без геометрии.
const GEOMETRY: u32 = 1 << 20;
const FULL_CUBE: u32 = 1 << 21;
const EMPTY_BRICK: u32 = 1 << 22;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniform {
    inverse: [[f32; 4]; 4],
    camera: [f32; 4],
    origin: [i32; 4],
    sun: [f32; 4],
    sun_color: [f32; 4],
    params: [f32; 4],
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
    chunk: Option<Arc<Chunk>>,
    light: Option<Arc<ColumnLight>>,
    initialized: bool,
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
    bind: wgpu::BindGroup,
    filter_bind: wgpu::BindGroup,
    snapshots: Vec<Snapshot>,
    origin: Option<IVec3>,
}

pub(super) struct Gi {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
    filter: wgpu::ComputePipeline,
    uniform: wgpu::Buffer,
    materials: wgpu::Buffer,
    /// `GEOMETRY` / `FULL_CUBE` по номеру `BlockId`.
    cell_flags: Vec<u32>,
    pub view: wgpu::TextureView,
    active: Option<Active>,
    size: (u32, u32),
    quality: u32,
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
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gi-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("gi-pipeline"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("gi-pipeline-layout"),
                    bind_group_layouts: &[Some(&layout)],
                    immediate_size: 0,
                }),
            ),
            module: &shader,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let filter = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("gi-filter"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("gi-filter-layout"),
                    bind_group_layouts: &[Some(&layout)],
                    immediate_size: 0,
                }),
            ),
            module: &shader,
            entry_point: Some("filter_light"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self {
            layout,
            pipeline,
            filter,
            uniform,
            materials,
            cell_flags,
            view: target(device, (1, 1)),
            active: None,
            size: (1, 1),
            quality: 0,
        }
    }

    /// Пересоздание только при смене качества/размера; выключение освобождает сетку мира.
    pub fn configure(
        &mut self,
        device: &wgpu::Device,
        depth: &wgpu::TextureView,
        textures: &wgpu::TextureView,
        size: (u32, u32),
        quality: u32,
    ) {
        self.quality = quality.min(3);
        let divisor = if quality == 1 { 8 } else { 4 };
        self.size = if quality == 0 {
            (1, 1)
        } else {
            (
                size.0.div_ceil(divisor).max(1),
                size.1.div_ceil(divisor).max(1),
            )
        };
        self.view = target(device, self.size);
        if quality == 0 {
            self.active = None;
            return;
        }
        let voxels = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("gi-voxels"),
            contents: bytemuck::cast_slice(&vec![UNKNOWN; CELLS]),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        let raw = target(device, self.size);
        let bind = |output: &wgpu::TextureView, input: &wgpu::TextureView| {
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
                        resource: wgpu::BindingResource::TextureView(output),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::TextureView(input),
                    },
                ],
            })
        };
        let main_bind = bind(&raw, &self.view);
        let filter_bind = bind(&self.view, &raw);
        self.active = Some(Active {
            voxels,
            bind: main_bind,
            filter_bind,
            snapshots: (0..64).map(|_| Snapshot::default()).collect(),
            origin: None,
        });
    }

    /// Копирование компактных данных, без расчёта света на CPU; не более восьми секций за кадр.
    pub fn update_world(&mut self, queue: &wgpu::Queue, world: &World, camera: Vec3) {
        let Some(active) = &mut self.active else {
            return;
        };
        let center = camera.floor().as_ivec3().div_euclid(IVec3::splat(16));
        let origin = center - IVec3::splat(CHUNKS / 2);
        if active.origin != Some(origin) {
            queue.write_buffer(
                &active.voxels,
                0,
                bytemuck::cast_slice(&vec![UNKNOWN; CELLS]),
            );
            active.snapshots = (0..64).map(|_| Snapshot::default()).collect();
            active.origin = Some(origin);
        }
        let mut order: Vec<usize> = (0..64).collect();
        order.sort_by_key(|&i| (chunk_offset(i) - IVec3::splat(2)).length_squared());
        let mut uploaded = 0;
        for index in order {
            let pos = ChunkPos(origin + chunk_offset(index));
            let chunk = world.chunk_arc(pos);
            let light = world.column_light(pos.column()).cloned();
            let previous = &active.snapshots[index];
            if previous.initialized
                && same(&previous.chunk, &chunk)
                && same(&previous.light, &light)
            {
                continue;
            }
            let offset = (index * 4096 * 4) as u64;
            if uploaded >= UPLOADS {
                // Устаревшая геометрия никогда не остаётся источником света ещё на кадр.
                if previous.initialized {
                    queue.write_buffer(
                        &active.voxels,
                        offset,
                        bytemuck::cast_slice(&[UNKNOWN; 4096]),
                    );
                    active.snapshots[index] = Snapshot::default();
                }
                continue;
            }
            let mut data = [UNKNOWN; 4096];
            if chunk.is_some() || light.is_some() {
                for y in 0..16 {
                    for z in 0..16 {
                        for x in 0..16 {
                            let local = IVec3::new(x, y, z);
                            let sky = light
                                .as_ref()
                                .map_or(0, |l| l.packed(x, pos.origin().y + y, z) & 15);
                            let id = chunk
                                .as_ref()
                                .map_or(BlockId::AIR, |c| c.get_local(local))
                                .0;
                            data[((y * 16 + z) * 16 + x) as usize] = u32::from(id)
                                | ((sky as u32) << 16)
                                | self.cell_flags.get(usize::from(id)).copied().unwrap_or(0);
                        }
                    }
                }
            }
            mark_empty_bricks(&mut data);
            queue.write_buffer(&active.voxels, offset, bytemuck::cast_slice(&data));
            active.snapshots[index] = Snapshot {
                chunk,
                light,
                initialized: true,
            };
            uploaded += 1;
        }
    }

    pub fn prepare(
        &self,
        queue: &wgpu::Queue,
        inverse: Mat4,
        camera: Vec3,
        sun: Vec3,
        color: Vec3,
        lighting: (f32, f32),
    ) {
        let Some(origin) = self.active.as_ref().and_then(|a| a.origin) else {
            return;
        };
        let (rays, reach) = match self.quality {
            1 => (4.0, 16.0),
            2 => (8.0, 24.0),
            _ => (16.0, 32.0),
        };
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&Uniform {
                inverse: inverse.to_cols_array_2d(),
                camera: camera.extend(1.0).to_array(),
                origin: (origin * 16).extend(SIDE).to_array(),
                sun: sun.extend(lighting.0).to_array(),
                sun_color: color.extend(lighting.1).to_array(),
                params: [rays, reach, self.size.0 as f32, self.size.1 as f32],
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
        let Some(active) = self.active.as_ref().filter(|a| a.origin.is_some()) else {
            return;
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gi-pass"),
            timestamp_writes: timestamps.0,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &active.bind, &[]);
        pass.dispatch_workgroups(self.size.0.div_ceil(8), self.size.1.div_ceil(8), 1);
        drop(pass);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gi-filter-pass"),
            timestamp_writes: timestamps.1,
        });
        pass.set_pipeline(&self.filter);
        pass.set_bind_group(0, &active.filter_bind, &[]);
        pass.dispatch_workgroups(self.size.0.div_ceil(8), self.size.1.div_ceil(8), 1);
    }

    pub fn ready(&self) -> bool {
        self.active.as_ref().is_some_and(|a| a.origin.is_some())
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
