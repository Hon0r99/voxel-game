//! Плитки дальнего рельефа на GPU: общий пул буферов, как у чанков, отсечение по пирамиде
//! видимости и один multi-draw на все видимые плитки — сотни отдельных вызовов дорого
//! обходились CPU при завершении записи команд.

use std::collections::HashMap;

use glam::{IVec2, Vec3};

use super::{
    camera::Frustum,
    chunk_pool::{ChunkPool, MeshRange},
    texture::DEPTH_FORMAT,
};
use crate::world::{
    WORLD_HEIGHT, WORLD_MIN_Y,
    lod::{LodMesh, LodVertex, TILE_BLOCKS},
};

const SHADER: &str = include_str!("../../shaders/lod.wgsl");

struct GpuTile {
    range: MeshRange,
    min: Vec3,
    max: Vec3,
}

pub struct LodRenderer {
    pipeline: wgpu::RenderPipeline,
    pool: ChunkPool,
    tiles: HashMap<IVec2, GpuTile>,
    /// Сколько плиток подготовлено к отрисовке в этом кадре.
    draw_count: usize,
}

impl LodRenderer {
    pub fn new(
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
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
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<LodVertex>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3, 1 => Uint32, 2 => Float32
                    ],
                })],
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
            // Обход граней в мешере не согласован, а стенки видны только с одной стороны.
            primitive: Default::default(),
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
        Self {
            pipeline,
            pool: ChunkPool::absolute(device, std::mem::size_of::<LodVertex>() as u64),
            tiles: HashMap::new(),
            draw_count: 0,
        }
    }

    pub fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tile: IVec2,
        mesh: &LodMesh,
    ) {
        self.remove(tile);
        let Some(range) = self
            .pool
            .upload(device, queue, &mesh.vertices, &mesh.indices)
        else {
            return;
        };
        let origin = tile * TILE_BLOCKS;
        let min = Vec3::new(origin.x as f32, WORLD_MIN_Y as f32, origin.y as f32);
        self.tiles.insert(
            tile,
            GpuTile {
                range,
                min,
                max: min + Vec3::new(TILE_BLOCKS as f32, WORLD_HEIGHT as f32, TILE_BLOCKS as f32),
            },
        );
    }

    pub fn remove(&mut self, tile: IVec2) {
        if let Some(gpu) = self.tiles.remove(&tile) {
            self.pool.release(gpu.range);
        }
    }

    /// Отбирает видимые плитки и пишет их аргументы отрисовки (до начала прохода).
    /// Возвращает число треугольников.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frustum: &Frustum,
    ) -> u32 {
        let draws: Vec<_> = self
            .tiles
            .values()
            .filter(|tile| frustum.intersects_aabb(tile.min, tile.max))
            .map(|tile| tile.range.draw_args(0))
            .collect();
        let triangles = draws.iter().map(|args| args.index_count / 3).sum();
        self.draw_count = draws.len();
        self.pool.prepare_draws(device, queue, draws);
        triangles
    }

    /// Рисует подготовленные плитки при уже установленных группах привязок мира.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.draw_count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        self.pool.draw(pass, 0..self.draw_count);
    }
}
