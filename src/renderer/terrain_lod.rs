//! Плитки дальнего рельефа на GPU: общий пул буферов, как у чанков, отсечение по пирамиде
//! видимости и один multi-draw на все видимые плитки — сотни отдельных вызовов дорого
//! обходились CPU при завершении записи команд.

use std::{collections::HashMap, ops::Range};

use glam::Vec3;

use super::{
    camera::Frustum,
    chunk_pool::{ChunkPool, DrawIndexedIndirectArgs, MeshRange},
    shadows::{self, CASCADE_COUNT},
    texture::DEPTH_FORMAT,
};
use crate::world::{
    WORLD_HEIGHT, WORLD_MIN_Y,
    block::Face,
    lod::{LodMesh, LodTile, LodVertex},
    meshing::SIDE_ORDER,
};

const SHADER: &str = concat!(
    include_str!("../../shaders/lod.wgsl"),
    include_str!("../../shaders/shadow.wgsl"),
    include_str!("../../shaders/surface.wgsl")
);

struct GpuTile {
    range: MeshRange,
    /// Концы порций сторон (`SIDE_ORDER`) в индексах меша.
    side_ends: [u32; 6],
    min: Vec3,
    max: Vec3,
}

impl GpuTile {
    fn is_visible(&self, frustum: &Frustum) -> bool {
        frustum.intersects_aabb(self.min - TREE_REACH, self.max + TREE_REACH)
    }

    /// Расстояние по горизонтали от точки (x, z) до ближайшей точки плитки с кронами.
    fn nearest_distance(&self, x: f32, z: f32) -> f32 {
        let (min, max) = (self.min - TREE_REACH, self.max + TREE_REACH);
        let dx = (min.x - x).max(x - max.x).max(0.0);
        let dz = (min.z - z).max(z - max.z).max(0.0);
        dx.hypot(dz)
    }

    /// Отрисовки сторон плитки, отмеченных в `sides` (`SIDE_ORDER`).
    fn push_parts(&self, draws: &mut Vec<DrawIndexedIndirectArgs>, sides: u32) {
        self.range.push_parts(draws, 0, &self.side_ends, sides);
    }

    /// Стороны (`SIDE_ORDER`), повёрнутые к точке `eye` хотя бы у части граней плитки.
    fn sides_seen_from(&self, eye: Vec3) -> u32 {
        // Кроны деревьев выступают за плитку — стороны считаются по коробке с запасом.
        let (min, max) = (self.min - TREE_REACH, self.max + TREE_REACH);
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

/// Насколько кроны деревьев выступают за плитку (с запасом).
const TREE_REACH: Vec3 = Vec3::new(10.0, 0.0, 10.0);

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
        let (origin, size) = (tile.origin(), tile.blocks() as f32);
        let min = Vec3::new(origin.x as f32, WORLD_MIN_Y as f32, origin.y as f32);
        self.tiles.insert(
            tile,
            GpuTile {
                range,
                side_ends: mesh.side_ends,
                min,
                max: min + Vec3::new(size, WORLD_HEIGHT as f32, size),
            },
        );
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

    /// Отбирает видимые плитки и плитки в коробках обновляемых каскадов теней (`cascades`,
    /// `None` — каскад в этом кадре не рисуется) и пишет аргументы отрисовки (до начала
    /// проходов): в основной проход — стороны, видимые из `eye`, в тени — `light_sides`
    /// (стороны к светилу, `SIDE_ORDER`). `lod_clip` — как в `Renderer::set_lod_clip`: плитки
    /// целиком за краем чанков рисуются без отбрасывания пикселей. Возвращает число
    /// треугольников видимых плиток.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frustum: &Frustum,
        eye: Vec3,
        lod_clip: [f32; 4],
        cascades: &[Option<Frustum>; CASCADE_COUNT],
        light_sides: u32,
    ) -> u32 {
        let mut visible: Vec<(&GpuTile, f32)> = self
            .tiles
            .values()
            .filter(|tile| tile.is_visible(frustum))
            .map(|tile| (tile, tile.nearest_distance(eye.x, eye.z)))
            .collect();
        // От ближних к дальним: перекрытое дальше отсекается тестом глубины до шейдера.
        visible.sort_by(|(_, a), (_, b)| a.total_cmp(b));
        let [x, z, edge, _] = lod_clip;
        let (band, beyond): (Vec<_>, Vec<_>) = visible
            .into_iter()
            .map(|(tile, _)| tile)
            .partition(|tile| tile.nearest_distance(x, z) < edge);
        let mut draws = Vec::new();
        for tile in band {
            tile.push_parts(&mut draws, tile.sides_seen_from(eye));
        }
        self.draws = 0..draws.len();
        for tile in beyond {
            tile.push_parts(&mut draws, tile.sides_seen_from(eye));
        }
        self.beyond_draws = self.draws.end..draws.len();
        let triangles = draws.iter().map(|args| args.index_count / 3).sum();
        for (index, cascade) in cascades.iter().enumerate() {
            let start = draws.len();
            if let Some(cascade) = cascade
                && index >= shadows::FIRST_LOD_CASCADE
            {
                for tile in self.tiles.values().filter(|tile| tile.is_visible(cascade)) {
                    tile.push_parts(&mut draws, light_sides);
                }
            }
            self.shadow_draws[index] = start..draws.len();
        }
        self.pool.prepare_draws(device, queue, draws);
        triangles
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

const VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 2] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Uint32];

fn vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<LodVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &VERTEX_ATTRIBUTES,
    }
}
