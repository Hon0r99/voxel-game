use std::sync::Arc;

use super::{ColumnPos, column_of};
use crate::{
    tasks::TaskPool,
    world::{
        chunk::{Chunk, ChunkPos},
        generation::TerrainGenerator,
        meshing::{self, ChunkMesh, ChunkNeighborhood},
    },
};

/// Работа, которую главный поток отдаёт рабочим потокам.
pub enum WorldJob {
    Generate(ColumnPos),
    Mesh {
        pos: ChunkPos,
        revision: u64,
        neighborhood: Box<ChunkNeighborhood>,
    },
}

pub enum WorldJobResult {
    Generated {
        column: ColumnPos,
        chunks: Vec<(ChunkPos, Chunk)>,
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
        WorldJob::Mesh {
            pos,
            revision,
            neighborhood,
        } => WorldJobResult::Meshed {
            pos,
            revision,
            mesh: meshing::build_chunk_mesh(&neighborhood),
        },
    })
}

/// Приоритет задачи (меньше — раньше) по горизонтальному расстоянию от столбца камеры.
/// На одинаковом расстоянии мешинг идёт раньше генерации: он сразу даёт картинку.
pub fn job_priority(job: &WorldJob, center: ColumnPos) -> u32 {
    let (column, generation) = match job {
        WorldJob::Generate(column) => (*column, 1),
        WorldJob::Mesh { pos, .. } => (column_of(*pos), 0),
    };
    (column - center).length_squared() as u32 * 2 + generation
}
