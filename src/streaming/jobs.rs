use std::sync::Arc;

use super::{ColumnPos, column_of};
use crate::{
    tasks::TaskPool,
    world::{
        chunk::{Chunk, ChunkPos},
        generation::TerrainGenerator,
        lighting::{self, ColumnLight, LightRegion},
        meshing::{self, ChunkMesh, NeighborhoodSnapshot},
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
    },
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
        } => WorldJobResult::Meshed {
            pos,
            revision,
            mesh: meshing::build_chunk_mesh(&neighborhood.build()),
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
    };
    (column - center).length_squared() as u32 * 3 + rank
}
