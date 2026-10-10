use std::sync::Arc;

use glam::IVec2;

use super::{ColumnPos, column_of};
use crate::{
    tasks::TaskPool,
    world::{
        chunk::{Chunk, ChunkPos},
        generation::TerrainGenerator,
        lighting::{self, ColumnLight, LightRegion},
        lod::{self, LodMesh},
        meshing::{self, ChunkMesh, NeighborhoodSnapshot},
        visibility::ChunkVisibility,
    },
};

/// Работа, которую главный поток отдаёт рабочим потокам.
pub enum WorldJob {
    Generate(ColumnPos),
    Light {
        column: ColumnPos,
        revision: u64,
        region: Box<LightRegion>,
    },
    Mesh {
        pos: ChunkPos,
        revision: u64,
        neighborhood: Box<NeighborhoodSnapshot>,
        /// Строить ли травяной декор (чанк рядом с игроком).
        decor: bool,
    },
    /// Плитка дальнего рельефа.
    Lod(IVec2),
}

pub enum WorldJobResult {
    Generated {
        column: ColumnPos,
        chunks: Vec<(ChunkPos, Chunk)>,
    },
    Lit {
        column: ColumnPos,
        revision: u64,
        light: ColumnLight,
    },
    Meshed {
        pos: ChunkPos,
        revision: u64,
        mesh: ChunkMesh,
        /// Меш построен с травяным декором.
        decor: bool,
    },
    Lod {
        tile: IVec2,
        mesh: LodMesh,
    },
}

pub type WorldTasks = TaskPool<WorldJob, WorldJobResult>;

/// Пул на все ядра, кроме одного: главному потоку нужно ядро для ввода, кадра и загрузки на GPU.
pub fn spawn_world_tasks(generator: Arc<TerrainGenerator>) -> WorldTasks {
    let threads = std::thread::available_parallelism()
        .map_or(2, |count| count.get())
        .saturating_sub(1)
        .max(1);

    TaskPool::new("world", threads, move |job| match job {
        WorldJob::Generate(column) => WorldJobResult::Generated {
            column,
            chunks: generator.generate_column(column.x, column.y),
        },
        WorldJob::Light {
            column,
            revision,
            region,
        } => WorldJobResult::Lit {
            column,
            revision,
            light: lighting::compute_column_light(&region),
        },
        WorldJob::Mesh {
            pos,
            revision,
            neighborhood,
            decor,
        } => {
            let snapshot = neighborhood;
            let neighborhood = snapshot.build();
            let mut mesh = meshing::build_chunk_mesh(&neighborhood);
            if decor {
                mesh.decor = meshing::build_decor(&neighborhood, pos.origin());
            }
            if let Some(chunk) = snapshot.center() {
                mesh.visibility = ChunkVisibility::of(chunk);
            }
            WorldJobResult::Meshed {
                pos,
                revision,
                mesh,
                decor,
            }
        }
        WorldJob::Lod(tile) => WorldJobResult::Lod {
            tile,
            mesh: lod::build_tile(&generator, tile),
        },
    })
}

/// Приоритет задачи (меньше — раньше) по горизонтальному расстоянию от столбца камеры.
/// На одинаковом расстоянии свет идёт раньше мешинга (меш его использует), мешинг —
/// раньше генерации (он сразу даёт картинку).
pub fn job_priority(job: &WorldJob, center: ColumnPos) -> u32 {
    let (column, rank) = match job {
        WorldJob::Light { column, .. } => (*column, 0),
        WorldJob::Mesh { pos, .. } => (column_of(*pos), 1),
        WorldJob::Generate(column) => (*column, 2),
        WorldJob::Lod(tile) => (
            *tile * lod::TILE_COLUMNS + IVec2::splat(lod::TILE_COLUMNS / 2),
            2,
        ),
    };
    (column - center).length_squared() as u32 * 3 + rank
}
