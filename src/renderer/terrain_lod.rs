//! Плитки дальнего рельефа на GPU: общий пул буферов, как у чанков, отсечение по пирамиде
//! видимости и один multi-draw на все видимые плитки — сотни отдельных вызовов дорого
//! обходились CPU при завершении записи команд.

use std::{collections::HashMap, ops::Range};

use glam::{Vec2, Vec3};

use super::{
    camera::Frustum,
    chunk_pool::{ChunkPool, DrawIndexedIndirectArgs, MeshRange},
    hzb::{Bounds, CullTarget},
    shadows::{self, CASCADE_COUNT, RingCover},
    texture::DEPTH_FORMAT,
};
use crate::world::{
    block::Face,
    lod::{LodMesh, LodTile, LodVertex},
    meshing::SIDE_ORDER,
};

const SHADER: &str = concat!(
    include_str!("../../shaders/atmosphere.wgsl"),
    include_str!("../../shaders/frame.wgsl"),
    include_str!("../../shaders/lod.wgsl"),
    include_str!("../../shaders/shadow.wgsl"),
    include_str!("../../shaders/surface.wgsl")
);

struct GpuTile {
    range: MeshRange,
    /// Площадь плитки по x, z (без крон, выступающих за край).
    area: [Vec2; 2],
    /// Концы порций сторон (`SIDE_ORDER`) в индексах меша.
    side_ends: [u32; 6],
    /// Коробка вершин плитки (с кронами деревьев, выступающими за плитку).
    min: Vec3,
    max: Vec3,
}

impl GpuTile {
    fn is_visible(&self, frustum: &Frustum) -> bool {
        frustum.intersects_aabb(self.min, self.max)
    }

    /// Расстояние по горизонтали от точки (x, z) до ближайшей точки плитки с кронами.
    fn nearest_distance(&self, x: f32, z: f32) -> f32 {
        let (min, max) = (self.min, self.max);
        let dx = (min.x - x).max(x - max.x).max(0.0);
        let dz = (min.z - z).max(z - max.z).max(0.0);
        dx.hypot(dz)
    }

    /// Плитка с кронами целиком ближе полосы перехода — там рисуют чанки: она нужна только
    /// дальнему каскаду теней (`LodFrame::shadow_tiles`).
    fn under_chunks(&self, lod_clip: [f32; 4]) -> bool {
        let [x, z, edge, blend] = lod_clip;
        let dx = (self.min.x - x).abs().max((self.max.x - x).abs());
        let dz = (self.min.z - z).abs().max((self.max.z - z).abs());
        dx.hypot(dz) < edge - blend
    }

    /// Рисуется ли плитка в каскад `cascade` (`cascade_frustum` — его коробка).
    fn casts_into(&self, frame: &LodFrame<'_>, cascade: usize, cascade_frustum: &Frustum) -> bool {
        if !self.is_visible(cascade_frustum) {
            return false;
        }
        if !self.under_chunks(frame.lod_clip) {
            return cascade != shadows::RING_CASCADE || !frame.ring.covers(self.min, self.max);
        }
        // Под чанками — только в дальний каскад и только там, где чанков в нём нет: площадь
        // плитки нулевого уровня совпадает со столбцом чанков.
        let center = Vec2::new(frame.lod_clip[0], frame.lod_clip[1]);
        let [min, max] = self.area;
        cascade == shadows::RING_CASCADE
            && frame
                .shadow_tiles
                .is_some_and(|from| center.clamp(min, max).distance(center) >= from)
            && !frame.ring.covers(self.min, self.max)
    }

    /// Отрисовки сторон плитки, отмеченных в `sides` (`SIDE_ORDER`); `index` — номер
    /// плитки кадра в `first_instance` (коробка для отсечения по глубине; сам LOD экземпляры
    /// не читает).
    fn push_parts(&self, draws: &mut Vec<DrawIndexedIndirectArgs>, sides: u32, index: u32) {
        self.range.push_parts(draws, index, &self.side_ends, sides);
    }

    /// Стороны (`SIDE_ORDER`), повёрнутые к точке `eye` хотя бы у части граней плитки.
    fn sides_seen_from(&self, eye: Vec3) -> u32 {
        let (min, max) = (self.min, self.max);
        SIDE_ORDER.iter().enumerate().fold(0, |mask, (part, face)| {
            let seen = match face {
                Face::PosX => eye.x > min.x,
                Face::NegX => eye.x < max.x,
                Face::PosY => eye.y > min.y,
                Face::NegY => eye.y < max.y,
                Face::PosZ => eye.z > min.z,
                Face::NegZ => eye.z < max.z,
            };
            mask | (seen as u32) << part
        })
    }
}

/// Что нужно `LodRenderer::prepare` от кадра.
pub struct LodFrame<'a> {
    pub frustum: &'a Frustum,
    pub eye: Vec3,
    /// Как в `Renderer::set_lod_clip`: плитки целиком за краем чанков рисуются без
    /// отбрасывания пикселей, целиком ближе полосы перехода — только в тени.
    pub lod_clip: [f32; 4],
    /// Коробки перерисовываемых каскадов (`None` — каскад в этом кадре не рисуется).
    pub cascades: &'a [Option<Frustum>; CASCADE_COUNT],
    /// Стороны к светилу (`SIDE_ORDER`).
    pub light_sides: u32,
    /// Что не рисовать в каскад `RING_CASCADE`.
    pub ring: RingCover,
    /// Дальше этого радиуса от центра дальний каскад берёт рельеф плитками и под чанками.
    pub shadow_tiles: Option<f32>,
}

pub struct LodRenderer {
    /// Плитки в полосе перехода к чанкам: `fs_main` с отбрасыванием пикселей.
    pipeline: wgpu::RenderPipeline,
    /// Плитки целиком за краем чанков: `fs_beyond` без `discard`.
    beyond_pipeline: wgpu::RenderPipeline,
    /// Глубина плиток в дальние каскады теней: горы затеняют долины.
    shadow_pipeline: wgpu::RenderPipeline,
    pool: ChunkPool,
    tiles: HashMap<LodTile, GpuTile>,
    /// Подготовленные в этом кадре отрисовки: видимые плитки в полосе перехода и за ней
    /// (от ближних к дальним) и плитки каждого каскада.
    draws: Range<usize>,
    beyond_draws: Range<usize>,
    shadow_draws: [Range<usize>; CASCADE_COUNT],
    /// Коробки видимых плиток кадра (min, max) по номерам в `first_instance` — для
    /// отсечения по глубине (`hzb.rs`).
    bounds: wgpu::Buffer,
}

impl LodRenderer {
    /// `shadow_layout` — привязки проходов теней (кадр каскада + текстуры блоков).
    pub fn new(
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
        shadow_layout: &wgpu::PipelineLayout,
        color_format: wgpu::TextureFormat,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lod-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = |label, fragment_entry| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[Some(vertex_layout())],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment_entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: Some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Greater),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let (pipeline, beyond_pipeline) = (
            pipeline("lod-pipeline", "fs_main"),
            pipeline("lod-beyond-pipeline", "fs_beyond"),
        );
        let shadow_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lod-shadow-pipeline"),
            layout: Some(shadow_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_shadow"),
                compilation_options: Default::default(),
                buffers: &[Some(vertex_layout())],
            },
            fragment: None,
            primitive: shadows::primitive(device),
            depth_stencil: Some(shadows::depth_state()),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            beyond_pipeline,
            shadow_pipeline,
            pool: ChunkPool::absolute(device, std::mem::size_of::<LodVertex>() as u64),
            tiles: HashMap::new(),
            draws: 0..0,
            beyond_draws: 0..0,
            shadow_draws: std::array::from_fn(|_| 0..0),
            bounds: bounds_buffer(device, 1024),
        }
    }

    pub fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tile: LodTile,
        mesh: &LodMesh,
    ) {
        self.remove(tile);
        let Some(range) = self
            .pool
            .upload(device, queue, &mesh.vertices, &mesh.indices)
        else {
            return;
        };
        let (min, max) = mesh.vertices.iter().fold(
            (Vec3::INFINITY, Vec3::NEG_INFINITY),
            |(min, max), vertex| {
                let position = Vec3::from(vertex.position);
                (min.min(position), max.max(position))
            },
        );
        let origin = tile.origin().as_vec2();
        self.tiles.insert(
            tile,
            GpuTile {
                range,
                area: [origin, origin + tile.blocks() as f32],
                side_ends: mesh.side_ends,
                min,
                max,
            },
        );
    }

    /// Занятость буферов плиток.
    #[cfg(test)]
    pub fn memory(&self) -> super::PoolMemory {
        self.pool.memory()
    }

    /// Убирает все плитки (выход из мира).
    pub fn clear(&mut self) {
        for (_, gpu) in self.tiles.drain() {
            self.pool.release(gpu.range);
        }
    }

    pub fn remove(&mut self, tile: LodTile) {
        if let Some(gpu) = self.tiles.remove(&tile) {
            self.pool.release(gpu.range);
        }
    }

    /// Отбирает видимые плитки и плитки в коробках обновляемых каскадов теней и пишет
    /// аргументы отрисовки (до начала проходов): в основной проход — стороны, видимые из
    /// `eye`, в тени — `light_sides`. Плитки под чанками идут только в дальний каскад
    /// (`GpuTile::casts_into`). Возвращает число треугольников видимых плиток.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &LodFrame<'_>,
    ) -> u32 {
        let LodFrame {
            frustum,
            eye,
            lod_clip,
            cascades,
            light_sides,
            ..
        } = *frame;
        let mut visible: Vec<(&GpuTile, f32)> = self
            .tiles
            .values()
            .filter(|tile| tile.is_visible(frustum) && !tile.under_chunks(lod_clip))
            .map(|tile| (tile, tile.nearest_distance(eye.x, eye.z)))
            .collect();
        // От ближних к дальним: перекрытое дальше отсекается тестом глубины до шейдера.
        visible.sort_unstable_by(|(_, a), (_, b)| a.total_cmp(b));
        let [x, z, edge, _] = lod_clip;
        let (band, beyond): (Vec<_>, Vec<_>) = visible
            .into_iter()
            .map(|(tile, _)| tile)
            .partition(|tile| tile.nearest_distance(x, z) < edge);
        let mut draws = Vec::new();
        let mut bounds = Vec::with_capacity((band.len() + beyond.len()) * 6);
        let mut push = |draws: &mut Vec<_>, tile: &GpuTile| {
            tile.push_parts(draws, tile.sides_seen_from(eye), (bounds.len() / 6) as u32);
            bounds.extend(tile.min.to_array());
            bounds.extend(tile.max.to_array());
        };
        for tile in band {
            push(&mut draws, tile);
        }
        self.draws = 0..draws.len();
        for tile in beyond {
            push(&mut draws, tile);
        }
        self.beyond_draws = self.draws.end..draws.len();
        let bytes = (bounds.len() * 4) as u64;
        if bytes > self.bounds.size() {
            self.bounds = bounds_buffer(device, (bytes as usize / 4).next_power_of_two());
        }
        if !bounds.is_empty() {
            queue.write_buffer(&self.bounds, 0, bytemuck::cast_slice(&bounds));
        }
        let triangles = draws.iter().map(|args| args.index_count / 3).sum();
        for (index, cascade) in cascades.iter().enumerate() {
            let start = draws.len();
            if let Some(cascade) = cascade
                && index >= shadows::FIRST_LOD_CASCADE
            {
                for tile in self
                    .tiles
                    .values()
                    .filter(|tile| tile.casts_into(frame, index, cascade))
                {
                    tile.push_parts(&mut draws, light_sides, 0);
                }
            }
            self.shadow_draws[index] = start..draws.len();
        }
        self.pool.prepare_draws(device, queue, draws);
        triangles
    }

    /// Отрисовки основного прохода для отсечения по глубине (`None` — отрисовки с CPU).
    pub fn cull_target(&self) -> Option<CullTarget<'_>> {
        let (draws, culled) = self.pool.indirect_buffers()?;
        Some(CullTarget {
            draws,
            culled,
            bounds: &self.bounds,
            kind: Bounds::Tiles,
            range: self.cull_range(),
        })
    }

    fn cull_range(&self) -> Range<usize> {
        0..self.beyond_draws.end
    }

    /// Отрисовки основного прохода — из буфера после отсечения (`cull_target` обработан).
    pub fn use_culled(&mut self) {
        let range = self.cull_range();
        self.pool.use_culled(range);
    }

    /// Сколько плиток подготовлено для всех каскадов теней.
    pub fn shadow_draw_count(&self) -> u32 {
        self.shadow_draws
            .iter()
            .map(|range| range.len() as u32)
            .sum()
    }

    /// Рисует подготовленные плитки при уже установленных группах привязок мира.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        for (pipeline, draws) in [
            (&self.pipeline, &self.draws),
            (&self.beyond_pipeline, &self.beyond_draws),
        ] {
            if !draws.is_empty() {
                pass.set_pipeline(pipeline);
                self.pool.draw(pass, draws.clone());
            }
        }
    }

    /// Рисует плитки каскада `cascade` в его проходе теней (привязки кадра каскада уже стоят).
    pub fn draw_shadow(&self, pass: &mut wgpu::RenderPass<'_>, cascade: usize) {
        let draws = self.shadow_draws[cascade].clone();
        if draws.is_empty() {
            return;
        }
        pass.set_pipeline(&self.shadow_pipeline);
        self.pool.draw(pass, draws);
    }
}

/// Буфер коробок плиток на `floats` чисел.
fn bounds_buffer(device: &wgpu::Device, floats: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("lod-tile-bounds"),
        size: (floats * 4) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

const VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 2] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Uint32];

fn vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<LodVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &VERTEX_ATTRIBUTES,
    }
}
