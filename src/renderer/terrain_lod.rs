//! Плитки дальнего рельефа на GPU: общий пул буферов, как у чанков, отсечение по пирамиде
//! видимости и один multi-draw на все видимые плитки — сотни отдельных вызовов дорого
//! обходились CPU при завершении записи команд.

use std::{collections::HashMap, ops::Range};

use glam::Vec3;

use super::{
    camera::Frustum,
    chunk_pool::{ChunkPool, MeshRange},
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
    pipeline: wgpu::RenderPipeline,
    /// Глубина плиток в дальние каскады теней: горы затеняют долины.
    shadow_pipeline: wgpu::RenderPipeline,
    pool: ChunkPool,
    tiles: HashMap<LodTile, GpuTile>,
    /// Подготовленные в этом кадре отрисовки: видимые плитки и плитки каждого каскада.
    draws: Range<usize>,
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
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lod-pipeline"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(vertex_layout())],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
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
        });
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
            shadow_pipeline,
            pool: ChunkPool::absolute(device, std::mem::size_of::<LodVertex>() as u64),
            tiles: HashMap::new(),
            draws: 0..0,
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
    /// (стороны к светилу, `SIDE_ORDER`). Возвращает число треугольников видимых плиток.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frustum: &Frustum,
        eye: Vec3,
        cascades: &[Option<Frustum>; CASCADE_COUNT],
        light_sides: u32,
    ) -> u32 {
        let mut draws = Vec::new();
        let push_tiles =
            |draws: &mut Vec<_>, frustum: &Frustum, sides: &dyn Fn(&GpuTile) -> u32| {
                for tile in self.tiles.values() {
                    if frustum.intersects_aabb(tile.min - TREE_REACH, tile.max + TREE_REACH) {
                        tile.range
                            .push_parts(draws, 0, &tile.side_ends, sides(tile));
                    }
                }
            };
        push_tiles(&mut draws, frustum, &|tile| tile.sides_seen_from(eye));
        let triangles = draws.iter().map(|args| args.index_count / 3).sum();
        self.draws = 0..draws.len();
        for (index, cascade) in cascades.iter().enumerate() {
            let start = draws.len();
            if let Some(cascade) = cascade
                && index >= shadows::FIRST_LOD_CASCADE
            {
                push_tiles(&mut draws, cascade, &|_| light_sides);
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
        if self.draws.is_empty() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        self.pool.draw(pass, self.draws.clone());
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
