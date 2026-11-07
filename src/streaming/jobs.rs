use std::sync::Arc;

use glam::IVec2;

use super::{ColumnPos, column_of};
use crate::{
    tasks::TaskPool,
    world::{
        chunk::{Chunk, ChunkPos},
        generation::{TINT_MAP_SIZE, TINT_SCALE, TINT_TEXEL, TerrainGenerator},
        lighting::{self, ColumnLight, LightRegion},
        lod::{self, EditedColumn, LodEdits, LodMesh, LodTile},
        meshing::{self, ChunkMesh, NeighborhoodSnapshot},
        pixel_plate::PixelMasks,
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
        /// Чанк рядом с игроком: травяной декор и пиксельные растения по маскам текстур.
        decor: Option<Arc<PixelMasks>>,
    },
    /// Плитка дальнего рельефа; `edits` — сжатые правки на её площади с рамкой.
    Lod {
        tile: LodTile,
        revision: u64,
        edits: LodEdits,
    },
    /// Сжать столбец с правками игроков для дальнего рельефа.
    LodEdit {
        column: ColumnPos,
        revision: u64,
        chunks: Vec<(ChunkPos, Arc<Chunk>)>,
    },
    /// Сжать дальний столбец для дальнего рельефа: генерация плюс изменённые чанки с сервера.
    LodFar {
        column: ColumnPos,
        revision: u64,
        stored: Vec<(ChunkPos, Chunk)>,
    },
    /// Карта оттенков травы и листвы с углом в этой точке (блоки x, z).
    FoliageTint(IVec2),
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
        tile: LodTile,
        revision: u64,
        mesh: LodMesh,
    },
    LodEdit {
        column: ColumnPos,
        revision: u64,
        edit: Box<EditedColumn>,
    },
    FoliageTint {
        origin: IVec2,
        pixels: Vec<u8>,
    },
}

pub type WorldTasks = TaskPool<WorldJob, WorldJobResult>;

/// Пул на все ядра, кроме одного: главному потоку нужно ядро для ввода, кадра и загрузки на GPU.
pub fn spawn_world_tasks(generator: Arc<TerrainGenerator>) -> WorldTasks {
    let threads = std::thread::available_parallelism()
        .map_or(2, |count| count.get())
        .saturating_sub(1)
        .max(1);
    spawn_world_tasks_with("world", generator, threads)
}

/// Пул с заданным числом потоков: встроенному серверу хватает пары — он держит только
/// радиус симуляции, а ядра нужны клиенту.
pub fn spawn_world_tasks_with(
    name: &str,
    generator: Arc<TerrainGenerator>,
    threads: usize,
) -> WorldTasks {
    TaskPool::new(name, threads, move |job| match job {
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
            let mut mesh = meshing::build_chunk_mesh(&neighborhood, decor.as_deref());
            if let Some(masks) = &decor {
                mesh.decor = meshing::build_decor(&neighborhood, pos.origin(), masks);
            }
            if let Some(chunk) = snapshot.center() {
                mesh.visibility = ChunkVisibility::of(chunk);
            }
            WorldJobResult::Meshed {
                pos,
                revision,
                mesh,
                decor: decor.is_some(),
            }
        }
        WorldJob::Lod {
            tile,
            revision,
            edits,
        } => WorldJobResult::Lod {
            tile,
            revision,
            mesh: lod::build_tile(&generator, tile, &edits),
        },
        WorldJob::LodEdit {
            column,
            revision,
            chunks,
        } => WorldJobResult::LodEdit {
            column,
            revision,
            edit: Box::new(EditedColumn::from_chunks(
                &generator,
                column,
                chunks.iter().map(|(pos, chunk)| (*pos, &**chunk)),
            )),
        },
        WorldJob::LodFar {
            column,
            revision,
            stored,
        } => {
            let mut chunks = generator.generate_column(column.x, column.y);
            chunks.retain(|(pos, _)| !stored.iter().any(|(stored, _)| stored == pos));
            WorldJobResult::LodEdit {
                column,
                revision,
                edit: Box::new(EditedColumn::from_chunks(
                    &generator,
                    column,
                    chunks.iter().chain(&stored).map(|(pos, chunk)| (*pos, chunk)),
                )),
            }
        }
        WorldJob::FoliageTint(origin) => WorldJobResult::FoliageTint {
            origin,
            pixels: generator.climate_tint_maps(origin, TINT_MAP_SIZE, TINT_TEXEL, TINT_SCALE),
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
        WorldJob::Lod { tile, .. } => (tile.center_column(), 2),
        WorldJob::LodEdit { column, .. } | WorldJob::LodFar { column, .. } => (*column, 2),
        // Оттенки нужны сразу: без них трава нейтральная.
        WorldJob::FoliageTint(_) => (center, 0),
    };
    (column - center).length_squared() as u32 * 3 + rank
}
