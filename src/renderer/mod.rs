mod biome_tint;
mod camera;
mod chunk_pool;
mod cloud_volume;
mod clouds;
mod cracks;
mod crosshair;
mod cull_regions;
mod dynamic_resolution;
mod font;
mod gpu_timer;
mod hzb;
mod items;
mod map_view;
mod models;
mod occlusion;
mod outline;
mod particles;
mod placeholder_textures;
mod post;
#[cfg(test)]
mod render_bench;
mod shadows;
mod shafts;
mod sky;
mod ssao;
mod terrain_lod;
mod texture;
mod texture_pack;
mod ui;
mod water;
mod weather;

use biome_tint::BiomeTint;
pub use biome_tint::{TINT_MAP_SIZE, TINT_SCALE, TINT_TEXEL};
pub use camera::Camera;
use camera::{Cull, Frustum};
pub use chunk_pool::PoolMemory;
use chunk_pool::{ChunkPool, DrawIndexedIndirectArgs, MeshRange, QuadRange};
use cull_regions::CullRegions;

use std::{
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};

use glam::Vec3;
use winit::{event_loop::OwnedDisplayHandle, window::Window};

use crate::world::{
    CoordMap, WORLD_HEIGHT, WORLD_MIN_Y,
    block::Face,
    block::TextureId,
    chunk::{CHUNK_SIZE, ChunkPos},
    lod::{LodMesh, LodTile},
    meshing::{BlockVertex, CUTOUT_PART, ChunkMesh, DECOR_DISTANCE, OPAQUE_PARTS, SIDE_ORDER},
    visibility::ChunkVisibility,
};
use cloud_volume::{CloudLight, CloudVolume};
use clouds::CloudLayer;
pub use cracks::CrackBox;
use cracks::CrackRenderer;
use crosshair::Crosshair;
use dynamic_resolution::DynamicResolution;
pub use font::has_glyph;
pub use gpu_timer::{GpuFrameTime, SECTION_NAMES, SECTIONS as GPU_SECTIONS};
use gpu_timer::{GpuTimer, Mark};
use hzb::{Bounds, CullTarget, Hzb};
use items::ItemRenderer;
pub use items::{ItemDraw, ItemShape};
pub use map_view::MAP_SIZE;
use map_view::MapOverlay;
pub use models::ModelBox;
use models::ModelRenderer;
use occlusion::OcclusionCuller;
use outline::{BlockOutline, ChunkBorders, SelectionBox};
pub use particles::ParticleInstance;
use particles::ParticleRenderer;
use post::{GradeInput, HDR_FORMAT, PostProcess};
use shadows::{CASCADE_COUNT, CASCADE_RADII, ShadowMap};
use sky::SkyRenderer;
use ssao::Ssao;
use terrain_lod::LodRenderer;
use texture::{BlockTextures, DEPTH_FORMAT, DepthTexture};
use ui::UiRenderer;
pub use ui::{Color, UiBuilder};
use water::SceneCopy;
use weather::WeatherRenderer;
pub use weather::{WeatherKind, WeatherStrip};

const SHADER: &str = concat!(
    include_str!("../../shaders/block.wgsl"),
    include_str!("../../shaders/shadow.wgsl"),
    include_str!("../../shaders/surface.wgsl"),
    include_str!("../../shaders/water.wgsl")
);

/// Цвет и дальность тумана под водой.
const UNDERWATER_FOG_COLOR: [f32; 3] = [0.03, 0.09, 0.2];
const UNDERWATER_FOG_RANGE: (f32, f32) = (0.5, 22.0);

/// Состояние неба на кадр — задаётся игрой по времени суток.
#[derive(Clone, Copy, Debug)]
pub struct Atmosphere {
    /// Линейный цвет неба; им же окрашивается туман, чтобы дальние блоки растворялись в небе.
    pub sky_color: [f32; 3],
    /// Множитель небесного света: 1 днём, ~0.2 ночью.
    pub daylight: f32,
    /// Секунды с начала мира — для анимаций (в шейдер идут по модулю часа: f32 иначе теряет
    /// точность за сотни часов, и анимации пошли бы рывками).
    pub time: f64,
    /// Угол солнца: 0 — восход на востоке (+X), π/2 — полдень, π — закат.
    pub sun_angle: f32,
    /// Камера под водой: короткий синий туман.
    pub underwater: bool,
    /// Высота поверхности воды над камерой под водой — каустика на дне.
    pub water_surface: f32,
    /// Плотность тумана биома: 1 — обычная, меньше — туман ближе (см. `Biome::haze`).
    pub haze_density: f32,
    /// Свет предмета в руке игрока (уровень 0–15, как у блока): факел освещает пещеру
    /// вокруг камеры.
    pub held_light: u8,
    /// Облачность непогоды (0 — ясно, 1 — ливень): гасит прямой свет, солнце и звёзды,
    /// сгущает облака.
    pub overcast: f32,
    /// Насколько намокли открытые небу поверхности (0..1): темнее и с бликами.
    pub wetness: f32,
    /// Сила дождя у игрока (0..1): круги от капель на воде.
    pub rain: f32,
    /// Северное сияние ночью (0..1): в холодных биомах (`Biome::aurora`).
    pub aurora: f32,
}

impl Default for Atmosphere {
    fn default() -> Self {
        Self {
            sky_color: [0.35, 0.65, 0.9],
            daylight: 1.0,
            time: 0.0,
            sun_angle: std::f32::consts::FRAC_PI_2,
            underwater: false,
            water_surface: 0.0,
            haze_density: 1.0,
            held_light: 0,
            overcast: 0.0,
            wetness: 0.0,
            rain: 0.0,
            aurora: 0.0,
        }
    }
}

/// Период времени анимаций в шейдерах, секунды: кратен периодам волн, качания и течения
/// воды, поэтому переход через ноль незаметен.
const ANIMATION_PERIOD: f64 = 3600.0;

/// Дальше этого расстояния облака не строятся.
const MAX_CLOUD_RADIUS: f32 = 512.0;

/// Туман по умолчанию, пока приложение не задало дальность обзора.
const DEFAULT_FOG_RANGE: (f32, f32) = (110.0, 170.0);

const BLOCK_VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Uint32, 1 => Uint32, 2 => Uint32];

const CHUNK_INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 1] =
    wgpu::vertex_attr_array![3 => Float32x3];

fn block_vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<BlockVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &BLOCK_VERTEX_ATTRIBUTES,
    }
}

/// Смещение чанка — per-instance атрибут из общего буфера смещений; слот чанка задаётся
/// через `first_instance` отрисовки.
fn chunk_instance_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<[f32; 3]>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &CHUNK_INSTANCE_ATTRIBUTES,
    }
}

/// Данные кадра для шейдера блоков. Раскладка совпадает со структурой `Frame` в `block.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct FrameUniform {
    view_proj: [[f32; 4]; 4],
    camera_position: [f32; 4],
    fog_color: [f32; 4],
    fog_start: f32,
    fog_end: f32,
    daylight: f32,
    time: f32,
    /// Центр загруженного мира (x, z), край чанков (z) и ширина полосы перед ним (w), где
    /// чанки растворяются в дальнем рельефе (`block.wgsl`, `lod.wgsl`).
    lod: [f32; 4],
    /// Вид-проекция карты теней.
    shadow_view_proj: [[f32; 4]; 4],
    /// xyz — направление на светило (солнце или луну), w — сила прямого света.
    light_direction: [f32; 4],
    /// rgb — цвет прямого света, a — радиус области теней.
    light_color: [f32; 4],
    /// Карта оттенков травы и листвы: угол (x, z) и сторона в блоках (0 — карты нет).
    tint_rect: [f32; 4],
    /// Матрицы каскадов теней, с которыми нарисованы их карты (`shadow_view_proj` — матрица
    /// прохода теней: в кадре это ближний каскад, в буферах каскадов — свой).
    shadow_cascades: [[[f32; 4]; 4]; CASCADE_COUNT],
    /// Полуширины областей каскадов (`CASCADE_RADII`).
    shadow_radii: [f32; CASCADE_COUNT],
    /// x — уровень света предмета в руке у камеры (0 — нет).
    held_light: [f32; 4],
    /// x = 1 — плитки дальнего рельефа окрашены по уровню детализации (`lod.wgsl`).
    lod_view: [f32; 4],
    /// x — намокание открытых поверхностей, y — облачность непогоды, z — дождь у игрока.
    weather: [f32; 4],
    /// Обратная к `view_proj`: мировая точка по пикселю и глубине (water.wgsl).
    inverse_view_proj: [[f32; 4]; 4],
    /// xy — размер кадра в пикселях, z = 1 — затенение SSAO посчитано в этом кадре.
    screen: [f32; 4],
    /// x — сдвиг ветра облаков, y — облачность, z = 1 — объёмные облака (и их тени).
    clouds: [f32; 4],
    /// Рассеянный свет (`ambient_tints`): rgb — оттенок неба для верхних граней.
    ambient_sky: [f32; 4],
    /// rgb — оттенок отражённого от земли для нижних граней, a — сила тёплого отскока.
    ambient_ground: [f32; 4],
    /// xyz — направление отскока от освещённой земли (от солнца по горизонтали).
    ambient_bounce: [f32; 4],
    /// x — отладочный режим отображения чанков (`DebugView`).
    debug_view: [f32; 4],
    /// x = 1 — камера под водой, y — высота поверхности воды над ней (каустика).
    underwater: [f32; 4],
    /// x — сила ветра в растительности (0 — настройка «Эффекты: минимум»).
    wind: [f32; 4],
}

/// Отладочный режим отображения чанков (F5): что рисует `debug_color` в block.wgsl.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DebugView {
    #[default]
    Normal,
    Normals,
    Occlusion,
    SkyLight,
    BlockLight,
    Lighting,
    Chunks,
}

impl DebugView {
    const ALL: [Self; 7] = [
        Self::Normal,
        Self::Normals,
        Self::Occlusion,
        Self::SkyLight,
        Self::BlockLight,
        Self::Lighting,
        Self::Chunks,
    ];

    pub fn next(self) -> Self {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Normal => "обычный",
            Self::Normals => "нормали",
            Self::Occlusion => "AO",
            Self::SkyLight => "свет неба",
            Self::BlockLight => "свет блоков",
            Self::Lighting => "освещение",
            Self::Chunks => "чанки",
        }
    }
}

/// Текстуры, которые светятся сами: не темнеют ночью, а их яркие пиксели (огонь, лава)
/// выходят за порог свечения bloom.
const EMISSIVE_TEXTURES: [TextureId; 5] = [
    TextureId::Lava,
    TextureId::Torch,
    TextureId::FurnaceFrontLit,
    TextureId::CampfireFlame,
    TextureId::Lantern,
];

/// Направление на солнце: дуга с восхода на +X через зенит, с наклоном по Z, чтобы тени
/// не шли строго вдоль осей блоков. Общее для неба и прямого света.
fn sun_direction(sun_angle: f32) -> Vec3 {
    Vec3::new(sun_angle.cos(), sun_angle.sin(), 0.35).normalize()
}

/// Яркость цвета (линейного), веса Rec. 709.
fn luminance(color: Vec3) -> f32 {
    color.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

/// Оттенки рассеянного света (`ambient_tint` в surface.wgsl), каждый с яркостью 1: сверху —
/// цвет неба, приглушённый к белому; снизу — тёплый отражённый от земли с примесью травы
/// (ночью нейтральный); на боках со стороны от солнца — тёплый отскок, днём и не в непогоду.
fn ambient_tints(sky_color: [f32; 3], sun_angle: f32, overcast: f32) -> [[f32; 4]; 3] {
    let normalized = |color: Vec3| color / luminance(color).max(1e-4);
    let sky = Vec3::from(sky_color).max(Vec3::splat(1e-4));
    let sky_tint = normalized(Vec3::ONE.lerp(normalized(sky).min(Vec3::splat(2.0)), 0.35));
    let sun = sun_direction(sun_angle);
    let day = (sun.y / 0.25).clamp(0.0, 1.0);
    let ground_tint = normalized(Vec3::ONE.lerp(Vec3::new(1.1, 1.02, 0.8), day));
    let bounce = Vec3::new(-sun.x, 0.0, -sun.z).normalize_or_zero();
    let strength = 0.5 * day * (1.0 - overcast);
    [
        sky_tint.extend(0.0).to_array(),
        ground_tint.extend(strength).to_array(),
        bounce.extend(0.0).to_array(),
    ]
}

/// Прямой свет: направление на светило, сила и цвет. Днём — солнце (к закату теплее),
/// ночью — слабая голубоватая луна напротив; в сумерках сила уходит в ноль.
fn direct_light(sun_angle: f32) -> (Vec3, f32, Vec3) {
    let sun = sun_direction(sun_angle);
    let smoothstep = |edge: f32, x: f32| {
        let t = (x / edge).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    if sun.y > 0.0 {
        let noon = Vec3::new(1.0, 0.95, 0.85);
        let sunset = Vec3::new(1.0, 0.55, 0.3);
        let color = sunset.lerp(noon, smoothstep(0.4, sun.y));
        (sun, smoothstep(0.15, sun.y), color)
    } else {
        let moon = -sun;
        (
            moon,
            smoothstep(0.15, moon.y) * 0.35,
            Vec3::new(0.55, 0.65, 1.0) * 0.4,
        )
    }
}

struct GpuChunkMesh {
    pos: ChunkPos,
    /// Номер региона отсечения (`CullRegions`).
    region: u32,
    /// Слот смещения чанка в общем буфере.
    slot: u32,
    origin: Vec3,
    opaque: Option<MeshRange>,
    /// Концы порций непрозрачного меша: стороны (`SIDE_ORDER`) и вырезанное.
    opaque_parts: [u32; OPAQUE_PARTS],
    /// Упакованные квады сплошных граней кубов и концы их порций по сторонам.
    quads: Option<QuadRange>,
    quad_parts: [u32; 6],
    translucent: Option<MeshRange>,
    decor: Option<MeshRange>,
    /// Меш строился с декором (даже если травы в чанке нет).
    decor_built: bool,
    /// У непрозрачных граней есть небесный свет. Чанк без него (глубоко под землёй)
    /// не может затенить освещённую солнцем поверхность и в проходы теней не идёт.
    casts_shadow: bool,
}

impl GpuChunkMesh {
    fn center(&self) -> Vec3 {
        self.origin + Vec3::splat(CHUNK_SIZE as f32 / 2.0)
    }

    fn is_visible(&self, frustum: &Frustum) -> bool {
        frustum.intersects_aabb(self.origin, self.origin + Vec3::splat(CHUNK_SIZE as f32))
    }

    /// `is_visible` с ответом по региону, если он целиком внутри или снаружи пирамиды
    /// (`regions` — `CullRegions::classify` для неё же).
    fn is_visible_in(&self, frustum: &Frustum, regions: &[Cull]) -> bool {
        regions[self.region as usize].admits(|| self.is_visible(frustum))
    }

    /// Порции непрозрачного меша, видимые из точки `eye`: стороны, повёрнутые к ней хотя бы
    /// у части граней чанка, и вырезанное (оно рисуется с обеих сторон).
    fn sides_seen_from(&self, eye: Vec3) -> u32 {
        let min = self.origin;
        let max = self.origin + Vec3::splat(CHUNK_SIZE as f32);
        SIDE_ORDER
            .iter()
            .enumerate()
            .fold(1 << CUTOUT_PART, |mask, (part, face)| {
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

    /// Квадрат расстояния от `eye` до ближайшей точки чанка.
    fn nearest_distance_squared(&self, eye: Vec3) -> f32 {
        let min = self.origin;
        let max = self.origin + Vec3::splat(CHUNK_SIZE as f32);
        (min - eye).max(eye - max).max(Vec3::ZERO).length_squared()
    }

    /// Чанк целиком ближе полосы перехода к дальнему рельефу: `far_terrain_here` в нём
    /// ничего не отбрасывает (`lod_clip` — как в `Renderer::set_lod_clip`).
    fn inside_lod_clip(&self, lod_clip: [f32; 4]) -> bool {
        let [x, z, edge, blend] = lod_clip;
        let size = CHUNK_SIZE as f32;
        let dx = (self.origin.x - x)
            .abs()
            .max((self.origin.x + size - x).abs());
        let dz = (self.origin.z - z)
            .abs()
            .max((self.origin.z + size - z).abs());
        dx * dx + dz * dz < (edge - blend).max(0.0).powi(2)
    }
}

/// Порции сплошных граней, повёрнутых к светилу (`toward_light`).
fn sides_toward_light(toward_light: Vec3) -> u32 {
    SIDE_ORDER.iter().enumerate().fold(0, |mask, (part, face)| {
        let normal = Vec3::from(face.normal().map(|c| c as f32));
        mask | ((normal.dot(toward_light) > 0.0) as u32) << part
    })
}

/// Все порции сплошных граней (без вырезанного).
const SOLID_PARTS: u32 = (1 << CUTOUT_PART) - 1;

/// Глубина прохода глубины нужна только затенению SSAO, а его нет дальше `AO_DISTANCE`.
/// Чанки, целиком лежащие дальше этого расстояния, в проход глубины не идут: в основном
/// проходе они сами пишут глубину. Запас — размытие SSAO берёт соседей по весу близости
/// расстояний, и у пикселей на этом расстоянии вес дальних соседей ничтожен.
const PREPASS_DISTANCE: f32 = ssao::AO_DISTANCE + 64.0;
const _: () = assert!(DECOR_DISTANCE + 2.0 * CHUNK_SIZE as f32 <= PREPASS_DISTANCE);

/// Чем закончилась попытка нарисовать кадр.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FrameOutcome {
    #[default]
    Presented,
    /// Поверхность пересоздана — следующий кадр можно рисовать сразу.
    Retry,
    /// Окно сейчас не видно (закрыто, свёрнуто) — рисовать нет смысла, повторить позже.
    Unavailable,
}

/// Что было нарисовано за кадр.
#[derive(Clone, Copy, Default)]
pub struct RenderStats {
    pub outcome: FrameOutcome,
    /// Чанки, прошедшие frustum culling, из всех загруженных на GPU.
    pub visible_chunks: u32,
    pub total_chunks: u32,
    /// Чанки в поле зрения, отсечённые как недостижимые из чанка камеры (пещеры за камнем).
    pub occluded_chunks: u32,
    /// Время обхода связности, если он был в этом кадре.
    pub occlusion_time: Option<Duration>,
    pub triangles: u32,
    /// Отрисовок (чанков и плиток LOD) во всех проходах теней этого кадра.
    pub shadow_draws: u32,
    /// Ожидание свободного кадра поверхности. При vsync сюда уходит почти весь запас кадра,
    /// поэтому для оценки нагрузки его вычитают из времени кадра.
    pub surface_wait: Duration,
    /// Время кадра на GPU и его участков по последнему готовому замеру (запаздывает на 1–2 кадра).
    pub gpu_time: Option<GpuFrameTime>,
    /// Занятость общих буферов мешей чанков.
    pub mesh_memory: PoolMemory,
}

/// Окно и его поверхность. Без них (в тестах) рендерер рисует в текстуру.
struct Presentation {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
}

pub struct Renderer {
    presentation: Option<Presentation>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,

    pipelines: WorldPipelines,
    frame_buffer: wgpu::Buffer,
    frame_bind_group: wgpu::BindGroup,
    /// Данные кадра для проходов каскадов теней: та же структура, но `shadow_view_proj` —
    /// матрица своего каскада.
    cascade_buffers: [wgpu::Buffer; CASCADE_COUNT],
    cascade_bind_groups: [wgpu::BindGroup; CASCADE_COUNT],
    biome_tint: BiomeTint,
    block_textures: BlockTextures,
    depth: DepthTexture,
    /// Копия кадра непрозрачного мира для прохода воды.
    scene: SceneCopy,
    /// Затенение углов и контактные тени по проходу глубины.
    ssao: Ssao,
    /// Отсечение перекрытого по глубине прохода глубины.
    hzb: Hzb,
    ssao_enabled: bool,
    /// Доля разрешения экрана для кадра мира (`set_render_scale`).
    render_scale: f32,
    /// «Разрешение 3D: авто» — доля подбирается по времени GPU (`set_auto_render_scale`).
    dynamic_resolution: Option<DynamicResolution>,
    /// Объёмные облака; без них — плоский слой `clouds`.
    cloud_volume: CloudVolume,
    volumetric_clouds: bool,
    /// Цветокоррекция в финальном проходе.
    color_grading: bool,
    /// Растительность качается на ветру (`set_wind`).
    wind: bool,
    crosshair: Crosshair,
    /// Прицел рисуется только в мире, в главном меню его нет.
    crosshair_visible: bool,
    ui: UiRenderer,
    outline: BlockOutline,
    cracks: CrackRenderer,
    /// Отладка: границы чанков (F7), режим отображения (F5), каркас (F6).
    chunk_borders: ChunkBorders,
    selection: SelectionBox,
    debug_view: DebugView,
    wireframe: bool,
    sky: SkyRenderer,
    post: PostProcess,
    map: MapOverlay,
    clouds: CloudLayer,
    weather: WeatherRenderer,
    weather_strips: Vec<WeatherStrip>,
    particles: ParticleRenderer,
    particle_list: Vec<ParticleInstance>,
    models: ModelRenderer,
    model_list: Vec<ModelBox>,
    /// Объёмные предметы: в руках других игроков (`item_list`) и в своей руке (`hand_list`,
    /// отдельный проход со своей матрицей в `hand_buffer`).
    items: ItemRenderer,
    item_list: Vec<ItemDraw>,
    hand_list: Vec<ItemDraw>,
    hand_buffer: wgpu::Buffer,
    hand_bind_group: wgpu::BindGroup,
    gpu_timer: Option<GpuTimer>,
    /// Горизонтальное расстояние от камеры, на котором туман начинается и полностью сгущается.
    fog_range: (f32, f32),
    atmosphere: Atmosphere,

    chunk_pool: ChunkPool,
    /// Меши чанков плотным массивом (обход каждый кадр) и индекс в нём по позиции.
    chunk_meshes: Vec<GpuChunkMesh>,
    chunk_index: CoordMap<ChunkPos, usize>,
    /// Регионы чанков для отсечения пирамидой камеры и каскадов (`GpuChunkMesh::region`).
    cull_regions: CullRegions,
    /// Положение регионов относительно пирамиды камеры и каждого каскада в этом кадре.
    region_cull: [Vec<Cull>; 1 + CASCADE_COUNT],
    /// Какие чанки вообще могут быть видны из чанка камеры (пещеры за камнем — нет).
    occlusion: OcclusionCuller,
    /// Отсечение по связности включено (камера не внутри непрозрачного блока).
    occlusion_enabled: bool,
    lod: LodRenderer,
    lod_clip: [f32; 4],
    lod_highlight: bool,
}

/// Флаги wgpu: по умолчанию, но без проверки аргументов непрямых отрисовок
/// (`VALIDATION_INDIRECT_CALL`, включена wgpu и в release). Аргументы пишут только `ChunkPool`,
/// плитки LOD и отсечение по глубине (`hzb.wgsl` лишь обнуляет число экземпляров), и они всегда
/// в границах буферов, а проверка — это вычислительный проход перед проходами отрисовки и
/// работа CPU на каждую из тысяч отрисовок кадра. Тесты (`headless_device`) проверяют
/// аргументы по-прежнему; в игре проверку включает `WGPU_VALIDATION_INDIRECT_CALL=1`.
pub(super) fn instance_flags() -> wgpu::InstanceFlags {
    wgpu::InstanceFlags::default()
        .difference(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL)
        .with_env()
}

impl Renderer {
    /// `vsync` — ждать обновления экрана (FPS не выше частоты монитора, без разрывов кадра);
    /// без него кадры показываются сразу — режим для замера реального запаса производительности.
    pub async fn new(display: OwnedDisplayHandle, window: Arc<Window>, vsync: bool) -> Self {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            flags: instance_flags(),
            ..wgpu::InstanceDescriptor::new_with_display_handle(Box::new(display))
        });

        let surface = instance
            .create_surface(window.clone())
            .expect("Не удалось создать GPU surface");

        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
                apply_limit_buckets: true,
            })
            .await
            .expect("Не удалось найти GPU");

        let info = adapter.get_info();
        tracing::info!(gpu = %info.name, backend = ?info.backend, "GPU выбран");

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                // Замер времени GPU, если адаптер его поддерживает.
                // Каркас для отладки (F6), если есть линии вместо треугольников.
                required_features: adapter.features()
                    & (GpuTimer::FEATURES | ChunkPool::FEATURES | WorldPipelines::FEATURES),
                // Общие буферы мешей при большой дальности больше лимитов WebGPU по умолчанию.
                required_limits: adapter.limits(),
                ..Default::default()
            })
            .await
            .expect("Не удалось создать GPU device");

        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .expect("Не удалось настроить поверхность");
        config.present_mode = if vsync {
            wgpu::PresentMode::AutoVsync
        } else {
            wgpu::PresentMode::AutoNoVsync
        };
        surface.configure(&device, &config);

        let refresh_hz = window
            .current_monitor()
            .and_then(|monitor| monitor.refresh_rate_millihertz())
            .map(|millihertz| millihertz as f32 / 1000.0);
        tracing::info!(
            format = ?config.format,
            present_mode = ?config.present_mode,
            supported = ?surface.get_capabilities(&adapter).present_modes,
            monitor_hz = ?refresh_hz,
            "Surface настроен"
        );

        let scale_factor = window.scale_factor();
        Self::build(
            device,
            queue,
            config,
            scale_factor,
            Some(Presentation { window, surface }),
        )
    }

    /// Всё, что не зависит от окна: пайплайны, буферы, текстуры.
    fn build(
        device: wgpu::Device,
        queue: wgpu::Queue,
        config: wgpu::SurfaceConfiguration,
        scale_factor: f64,
        presentation: Option<Presentation>,
    ) -> Self {
        let frame_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame-uniforms"),
            size: std::mem::size_of::<FrameUniform>() as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let block_textures = BlockTextures::new(&device, &queue);
        let pipelines = WorldPipelines::new(&device, &block_textures, HDR_FORMAT);
        let biome_tint = BiomeTint::new(&device);
        let depth = DepthTexture::new(&device, config.width, config.height);
        let ssao = Ssao::new(&device, &depth.view, config.width, config.height);
        let hzb = Hzb::new(&device, &depth.view, config.width, config.height);
        let cloud_volume =
            CloudVolume::new(&device, &queue, &depth.view, config.width, config.height);
        let frame_bind_group = frame_bind_group(
            &device,
            &pipelines.frame_layout,
            &frame_buffer,
            &biome_tint,
            ssao.output(),
            &cloud_volume,
        );
        let cascade_buffers: [_; CASCADE_COUNT] = std::array::from_fn(|_| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("shadow-cascade-uniforms"),
                size: std::mem::size_of::<FrameUniform>() as wgpu::BufferAddress,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let cascade_bind_groups = std::array::from_fn(|index| {
            self::frame_bind_group(
                &device,
                &pipelines.frame_layout,
                &cascade_buffers[index],
                &biome_tint,
                ssao.output(),
                &cloud_volume,
            )
        });

        let hand_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hand-frame-uniforms"),
            size: std::mem::size_of::<FrameUniform>() as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let hand_bind_group = self::frame_bind_group(
            &device,
            &pipelines.frame_layout,
            &hand_buffer,
            &biome_tint,
            ssao.output(),
            &cloud_volume,
        );

        let gpu_timer = GpuTimer::new(&device, &queue);
        if gpu_timer.is_none() {
            tracing::warn!("Адаптер не поддерживает timestamp queries — время GPU не измеряется");
        }

        let scene = SceneCopy::new(
            &device,
            &pipelines.scene_layout,
            &depth.view,
            config.width,
            config.height,
        );
        let crosshair = Crosshair::new(&device, config.format);
        crosshair.resize(&queue, config.width, config.height, scale_factor);
        let mut ui = UiRenderer::new(&device, &queue, config.format, &block_textures);
        ui.resize(&queue, config.width, config.height, scale_factor);
        let outline = BlockOutline::new(&device, &pipelines.frame_layout, HDR_FORMAT);
        let cracks = CrackRenderer::new(&device, &pipelines.layout, HDR_FORMAT);
        let chunk_borders = ChunkBorders::new(&device, &pipelines.frame_layout, HDR_FORMAT);
        let selection = SelectionBox::new(&device, &pipelines.frame_layout, HDR_FORMAT);
        let sky = SkyRenderer::new(&device, HDR_FORMAT);
        let clouds = CloudLayer::new(&device, &pipelines.frame_layout, HDR_FORMAT);
        let post = PostProcess::new(
            &device,
            &queue,
            config.format,
            &depth.view,
            (config.width, config.height),
            (config.width, config.height),
        );
        let map = MapOverlay::new(&device, config.format);
        let chunk_pool = ChunkPool::new(&device, &pipelines.quad_layout);
        let weather = WeatherRenderer::new(&device, &pipelines.layout, HDR_FORMAT);
        let particles = ParticleRenderer::new(&device, &pipelines.layout, HDR_FORMAT);
        let models = ModelRenderer::new(
            &device,
            &pipelines.layout,
            &pipelines.shadow_layout,
            HDR_FORMAT,
        );
        let lod = LodRenderer::new(
            &device,
            &pipelines.layout,
            &pipelines.shadow_layout,
            HDR_FORMAT,
        );
        let items = ItemRenderer::new(
            &device,
            &pipelines.layout,
            HDR_FORMAT,
            block_textures.opaque_masks.clone(),
        );

        Self {
            presentation,
            device,
            queue,
            config,
            pipelines,
            frame_buffer,
            frame_bind_group,
            cascade_buffers,
            cascade_bind_groups,
            biome_tint,
            block_textures,
            depth,
            scene,
            ssao,
            hzb,
            ssao_enabled: true,
            render_scale: 1.0,
            dynamic_resolution: None,
            cloud_volume,
            volumetric_clouds: true,
            color_grading: true,
            wind: true,
            crosshair,
            crosshair_visible: true,
            ui,
            outline,
            cracks,
            chunk_borders,
            selection,
            debug_view: DebugView::Normal,
            wireframe: false,
            sky,
            post,
            map,
            clouds,
            weather,
            weather_strips: Vec::new(),
            particles,
            particle_list: Vec::new(),
            models,
            model_list: Vec::new(),
            items,
            item_list: Vec::new(),
            hand_list: Vec::new(),
            hand_buffer,
            hand_bind_group,
            gpu_timer,
            fog_range: DEFAULT_FOG_RANGE,
            atmosphere: Atmosphere::default(),
            chunk_pool,
            chunk_meshes: Vec::new(),
            chunk_index: CoordMap::default(),
            cull_regions: CullRegions::default(),
            region_cull: Default::default(),
            occlusion: OcclusionCuller::new(crate::settings::Settings::VIEW_DISTANCE_RANGE.1),
            occlusion_enabled: true,
            lod,
            lod_clip: [0.0; 4],
            lod_highlight: false,
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }

        self.config.width = width;
        self.config.height = height;
        let mut scale_factor = 1.0;
        if let Some(presentation) = &self.presentation {
            presentation.surface.configure(&self.device, &self.config);
            scale_factor = presentation.window.scale_factor();
        }
        self.resize_scene_targets();
        self.crosshair
            .resize(&self.queue, width, height, scale_factor);
        self.ui.resize(&self.queue, width, height, scale_factor);
    }

    /// Доля разрешения экрана, в которой рисуется мир (0.5–1): глубина, HDR, SSAO, облака,
    /// вода и bloom — в уменьшенном размере, финальный проход растягивает кадр с повышением
    /// резкости, интерфейс — в родном разрешении.
    pub fn set_render_scale(&mut self, scale: f32) {
        let scale = scale.clamp(0.5, 1.0);
        if scale != self.render_scale {
            self.render_scale = scale;
            self.resize_scene_targets();
        }
    }

    /// «Разрешение 3D» из настроек: ручная доля или «авто».
    pub fn apply_render_scale(&mut self, settings: &crate::settings::Settings) {
        self.set_auto_render_scale(settings.auto_render_scale);
        if !settings.auto_render_scale {
            self.set_render_scale(settings.render_scale_fraction());
        }
    }

    /// Подбирать долю разрешения кадра мира по времени GPU, чтобы кадр укладывался в период
    /// монитора (`dynamic_resolution`); начинает с текущей доли. Выключение оставляет
    /// текущую — ручную задаёт `set_render_scale`.
    pub fn set_auto_render_scale(&mut self, auto: bool) {
        if auto != self.dynamic_resolution.is_some() {
            self.dynamic_resolution =
                auto.then(|| DynamicResolution::new((self.render_scale * 100.0).round() as i32));
        }
    }

    /// Текущая доля разрешения кадра мира в процентах.
    pub fn render_scale_percent(&self) -> i32 {
        (self.render_scale * 100.0).round() as i32
    }

    /// Бюджет кадра для динамического разрешения: период монитора окна (60 Гц, если он
    /// неизвестен).
    fn frame_budget_ms(&self) -> f64 {
        let refresh = self
            .presentation
            .as_ref()
            .and_then(|presentation| presentation.window.current_monitor())
            .and_then(|monitor| monitor.refresh_rate_millihertz())
            .unwrap_or(60_000);
        1.0e6 / f64::from(refresh.max(1))
    }

    /// Размер кадра мира: экран, умноженный на `render_scale`.
    fn scene_size(&self) -> (u32, u32) {
        let scaled = |size: u32| ((size as f32 * self.render_scale).round() as u32).max(1);
        (scaled(self.config.width), scaled(self.config.height))
    }

    /// Пересоздаёт цели кадра мира под `scene_size`.
    fn resize_scene_targets(&mut self) {
        let (width, height) = self.scene_size();
        self.depth = DepthTexture::new(&self.device, width, height);
        self.post.resize(
            &self.device,
            &self.depth.view,
            (width, height),
            (self.config.width, self.config.height),
        );
        self.scene = SceneCopy::new(
            &self.device,
            &self.pipelines.scene_layout,
            &self.depth.view,
            width,
            height,
        );
        self.ssao
            .resize(&self.device, &self.depth.view, width, height);
        self.hzb
            .resize(&self.device, &self.depth.view, width, height);
        self.cloud_volume
            .resize(&self.device, &self.depth.view, width, height);
        self.rebuild_frame_bind_groups();
    }

    /// Пустой кадр интерфейса под текущий размер окна.
    pub fn ui_begin(&self) -> UiBuilder {
        self.ui.begin()
    }

    /// Интерфейс, который будет нарисован в следующих кадрах поверх мира.
    pub fn set_ui(&mut self, ui: &UiBuilder) {
        self.ui.upload(&self.device, &self.queue, ui);
    }

    /// Новая картинка карты мира (RGBA8 `MAP_SIZE²`).
    pub fn set_map_image(&self, pixels: &[u8]) {
        self.map.set_image(&self.queue, pixels);
    }

    /// Где показать карту: `[x, y, ширина, высота]` в пикселях интерфейса; `None` — скрыть.
    pub fn set_map_rect(&mut self, rect: Option<[f32; 4]>) {
        let size = self.ui.begin().size();
        let ndc = rect.map(|[x, y, w, h]| {
            (
                [x / size.0 * 2.0 - 1.0, 1.0 - (y + h) / size.1 * 2.0],
                [(x + w) / size.0 * 2.0 - 1.0, 1.0 - y / size.1 * 2.0],
            )
        });
        self.map.set_rect(&self.queue, ndc);
    }

    pub fn set_crosshair_visible(&mut self, visible: bool) {
        self.crosshair_visible = visible;
    }

    /// Блок под прицелом, вокруг которого рисуется контур.
    pub fn set_outline(&mut self, target: Option<glam::IVec3>) {
        self.outline.set_target(&self.queue, target);
    }

    /// Трещины добычи: свои и других игроков.
    pub fn set_cracks(&mut self, boxes: &[CrackBox]) {
        self.cracks.prepare(&self.device, &self.queue, boxes);
    }

    /// Рамка выделения дев-режима `(min, max)` включительно; `None` — нет рамки.
    pub fn set_selection(&mut self, selection: Option<(glam::IVec3, glam::IVec3)>) {
        self.selection.set(&self.queue, selection);
    }

    /// Отладка: границы чанков вокруг чанка камеры (`None` — выключены).
    pub fn set_chunk_borders(&mut self, chunk: Option<glam::IVec3>) {
        self.chunk_borders.set_chunk(&self.queue, chunk);
    }

    /// Отладка: режим отображения чанков.
    pub fn set_debug_view(&mut self, view: DebugView) {
        self.debug_view = view;
    }

    /// Отладка: каркас поверх чанков. `false`, если устройство не умеет рисовать линиями.
    pub fn set_wireframe(&mut self, enabled: bool) -> bool {
        self.wireframe = enabled && self.pipelines.wireframe.is_some();
        self.wireframe || !enabled
    }

    /// Вертикальная синхронизация; применяется сразу, пересозданием поверхности.
    /// Группы привязок данных кадра: затенение SSAO пересоздаётся вместе с размером окна.
    fn rebuild_frame_bind_groups(&mut self) {
        let layout = &self.pipelines.frame_layout;
        self.frame_bind_group = frame_bind_group(
            &self.device,
            layout,
            &self.frame_buffer,
            &self.biome_tint,
            self.ssao.output(),
            &self.cloud_volume,
        );
        self.hand_bind_group = frame_bind_group(
            &self.device,
            layout,
            &self.hand_buffer,
            &self.biome_tint,
            self.ssao.output(),
            &self.cloud_volume,
        );
        for (group, buffer) in self
            .cascade_bind_groups
            .iter_mut()
            .zip(&self.cascade_buffers)
        {
            *group = frame_bind_group(
                &self.device,
                layout,
                buffer,
                &self.biome_tint,
                self.ssao.output(),
                &self.cloud_volume,
            );
        }
    }

    /// Качание растительности на ветру (настройка «Эффекты»).
    pub fn set_wind(&mut self, enabled: bool) {
        self.wind = enabled;
    }

    /// Объёмные облака с тенями на земле или прежний плоский слой.
    pub fn set_volumetric_clouds(&mut self, enabled: bool) {
        self.volumetric_clouds = enabled;
    }

    /// Сглаживание краёв FXAA после тональной кривой (до интерфейса).
    pub fn set_antialiasing(&mut self, enabled: bool) {
        self.post.antialiasing = enabled;
    }

    /// Цветокоррекция в финальном проходе (дизеринг работает всегда).
    pub fn set_color_grading(&mut self, enabled: bool) {
        self.color_grading = enabled;
    }

    /// Затенение углов (SSAO) и контактные тени; без них нет и прохода глубины.
    pub fn set_ssao(&mut self, enabled: bool) {
        self.ssao_enabled = enabled;
    }

    pub fn set_vsync(&mut self, vsync: bool) {
        self.config.present_mode = if vsync {
            wgpu::PresentMode::AutoVsync
        } else {
            wgpu::PresentMode::AutoNoVsync
        };
        if let Some(presentation) = &self.presentation {
            presentation.surface.configure(&self.device, &self.config);
        }
    }

    /// Спрайты (выпавшие предметы), которые будут нарисованы в следующих кадрах.
    /// Объёмные предметы: в руках других игроков и в своей руке от первого лица.
    pub fn set_items(&mut self, world: Vec<ItemDraw>, hand: Vec<ItemDraw>) {
        self.item_list = world;
        self.hand_list = hand;
    }

    /// Модели мобов для следующих кадров.
    pub fn set_models(&mut self, models: Vec<ModelBox>) {
        self.model_list = models;
    }

    /// Частицы для следующих кадров.
    pub fn set_particles(&mut self, particles: Vec<ParticleInstance>) {
        self.particle_list = particles;
    }

    /// Полосы дождя, снега и молний для следующих кадров.
    pub fn set_weather(&mut self, strips: Vec<WeatherStrip>) {
        self.weather_strips = strips;
    }

    pub fn set_atmosphere(&mut self, atmosphere: Atmosphere) {
        self.atmosphere = atmosphere;
    }

    pub fn set_fog_range(&mut self, start: f32, end: f32) {
        self.fog_range = (start, end);
    }

    pub fn upload_lod_tile(&mut self, tile: LodTile, mesh: &LodMesh) {
        self.lod.upload(&self.device, &self.queue, tile, mesh);
        self.invalidate_shadows_of_tile(tile);
    }

    pub fn remove_lod_tile(&mut self, tile: LodTile) {
        self.lod.remove(tile);
        self.invalidate_shadows_of_tile(tile);
    }

    /// Плитка поменялась: дальние каскады, в коробку которых она попадает, перерисуются.
    fn invalidate_shadows_of_tile(&mut self, tile: LodTile) {
        let (origin, size) = (tile.origin().as_vec2(), tile.blocks() as f32);
        let min = Vec3::new(origin.x, WORLD_MIN_Y as f32, origin.y);
        let max = min + Vec3::new(size, WORLD_HEIGHT as f32, size);
        self.pipelines.shadows.invalidate(min, max);
    }

    /// Круг радиуса `edge`, внутри которого мир нарисован чанками, а не дальним рельефом;
    /// в полосе шириной `blend` перед краем чанки растворяются в нём.
    pub fn set_lod_clip(&mut self, center: glam::Vec2, edge: f32, blend: f32) {
        self.lod_clip = [center.x, center.y, edge, blend];
    }

    /// Окрашивать плитки дальнего рельефа по уровню детализации.
    pub fn set_lod_highlight(&mut self, highlight: bool) {
        self.lod_highlight = highlight;
    }

    /// Карта оттенков травы и листвы с углом в `origin` (см. `biome_tint`).
    pub fn set_biome_tint(&mut self, origin: glam::IVec2, pixels: &[u8]) {
        self.biome_tint.upload(&self.queue, origin, pixels);
    }

    /// Радиус загрузки мира в столбцах — дальше чанков нет, обход отсечения туда не идёт.
    pub fn set_view_distance(&mut self, view_distance: i32) {
        self.occlusion.set_radius(view_distance);
    }

    /// Камера внутри непрозрачного блока (полёт сквозь стены) — отсечение по связности
    /// выключается: из толщи камня иначе не было бы видно ничего.
    pub fn set_occlusion_enabled(&mut self, enabled: bool) {
        self.occlusion_enabled = enabled;
    }

    /// Связность сторон чанка без меша (воздух, толща камня, выгруженный чанк).
    pub fn set_chunk_visibility(&mut self, pos: ChunkPos, visibility: ChunkVisibility) {
        self.occlusion.set(pos, visibility);
    }

    pub fn remove_chunk_mesh(&mut self, pos: ChunkPos) {
        let Some(index) = self.chunk_index.remove(&pos) else {
            return;
        };
        let chunk = self.chunk_meshes.swap_remove(index);
        if let Some(moved) = self.chunk_meshes.get(index) {
            self.chunk_index.insert(moved.pos, index);
        }
        self.release(chunk);
    }

    fn release(&mut self, chunk: GpuChunkMesh) {
        self.cull_regions.remove(chunk.region);
        if chunk.casts_shadow {
            self.invalidate_shadows_of_chunk(chunk.origin);
        }
        for range in [chunk.opaque, chunk.translucent, chunk.decor]
            .into_iter()
            .flatten()
        {
            self.chunk_pool.release(range);
        }
        if let Some(quads) = chunk.quads {
            self.chunk_pool.release_quads(quads);
        }
        self.chunk_pool.release_slot(chunk.slot);
    }

    /// Забывает всё, что относится к миру: меши чанков, дальний рельеф, оттенки, спрайты,
    /// модели, карту. Пайплайны и текстуры остаются — следующий мир открывается без них.
    pub fn clear_world(&mut self) {
        for chunk in std::mem::take(&mut self.chunk_meshes) {
            self.release(chunk);
        }
        self.chunk_index.clear();
        self.cull_regions.clear();
        self.occlusion = OcclusionCuller::new(crate::settings::Settings::VIEW_DISTANCE_RANGE.1);
        self.lod.clear();
        self.lod_clip = [0.0; 4];
        self.lod_highlight = false;
        self.biome_tint.clear();
        self.weather_strips.clear();
        self.particle_list.clear();
        self.model_list.clear();
        self.set_outline(None);
        self.set_cracks(&[]);
        self.set_items(Vec::new(), Vec::new());
        self.set_map_rect(None);
    }

    /// Нужно ли перестроить меш чанка с травяным декором: он есть на GPU, но без декора.
    pub fn needs_decor(&self, pos: ChunkPos) -> bool {
        self.chunk_index
            .get(&pos)
            .is_some_and(|&index| !self.chunk_meshes[index].decor_built)
    }

    /// Загружает меш чанка на GPU, заменяя предыдущий. Пустой меш удаляет чанк из отрисовки.
    pub fn upload_chunk_mesh(&mut self, pos: ChunkPos, mesh: &ChunkMesh, with_decor: bool) {
        self.remove_chunk_mesh(pos);
        self.occlusion.set(pos, mesh.visibility);
        let pool = &mut self.chunk_pool;
        let opaque = pool.upload(
            &self.device,
            &self.queue,
            &mesh.opaque.vertices,
            &mesh.opaque.indices,
        );
        let translucent = pool.upload(
            &self.device,
            &self.queue,
            &mesh.translucent.vertices,
            &mesh.translucent.indices,
        );
        let decor = pool.upload(
            &self.device,
            &self.queue,
            &mesh.decor.vertices,
            &mesh.decor.indices,
        );
        let quads = pool.upload_quads(&self.device, &self.queue, &mesh.quads);
        if opaque.is_none() && translucent.is_none() && decor.is_none() && quads.is_none() {
            return;
        }
        let origin = pos.origin().as_vec3();
        let slot = pool.allocate_slot(&self.device, &self.queue, origin);
        let casts_shadow = mesh
            .opaque
            .vertices
            .iter()
            .any(|vertex| vertex.sky_light() > 0)
            || mesh.quads.iter().any(|quad| quad.has_sky_light());
        if casts_shadow {
            self.invalidate_shadows_of_chunk(origin);
        }
        self.chunk_index.insert(pos, self.chunk_meshes.len());
        let region = self.cull_regions.add(pos);
        self.chunk_meshes.push(GpuChunkMesh {
            pos,
            region,
            slot,
            origin,
            opaque,
            opaque_parts: mesh.opaque_parts,
            quads,
            quad_parts: mesh.quad_parts,
            translucent,
            decor,
            decor_built: with_decor,
            casts_shadow,
        });
    }

    /// Меш чанка в `origin` поменялся: каскады теней с ним в коробке перерисуются.
    fn invalidate_shadows_of_chunk(&mut self, origin: Vec3) {
        self.pipelines
            .shadows
            .invalidate(origin, origin + Vec3::splat(CHUNK_SIZE as f32));
    }

    pub fn render(&mut self, camera: &Camera) -> RenderStats {
        let mut stats = RenderStats::default();
        let Some(presentation) = &self.presentation else {
            return stats;
        };

        let acquire_started = Instant::now();
        let acquired = presentation.surface.get_current_texture();
        stats.surface_wait = acquire_started.elapsed();

        let frame = match acquired {
            wgpu::CurrentSurfaceTexture::Success(frame) => frame,
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,

            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                presentation.surface.configure(&self.device, &self.config);
                stats.outcome = FrameOutcome::Retry;
                return stats;
            }

            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                stats.outcome = FrameOutcome::Unavailable;
                return stats;
            }

            wgpu::CurrentSurfaceTexture::Validation => {
                panic!("Ошибка валидации GPU surface");
            }
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        self.submit_frame(camera, &view, &mut stats);

        if let Some(presentation) = &self.presentation {
            presentation.window.pre_present_notify();
        }
        self.queue.present(frame);
        self.adjust_render_scale(&stats);
        stats
    }

    /// Динамическое разрешение: время GPU кадра → новая доля, если пора.
    fn adjust_render_scale(&mut self, stats: &RenderStats) {
        let Some(gpu_time) = stats.gpu_time.filter(|_| self.dynamic_resolution.is_some()) else {
            return;
        };
        let budget = self.frame_budget_ms();
        let Some(control) = &mut self.dynamic_resolution else {
            return;
        };
        if let Some(percent) = control.record(gpu_time.total.as_secs_f64() * 1000.0, budget) {
            self.render_scale = percent as f32 / 100.0;
            self.resize_scene_targets();
        }
    }

    /// Записывает и отправляет кадр в `view` с замером времени GPU; показ — у вызывающего.
    fn submit_frame(
        &mut self,
        camera: &Camera,
        view: &wgpu::TextureView,
        stats: &mut RenderStats,
    ) -> wgpu::SubmissionIndex {
        let timer_slot = self.gpu_timer.as_ref().and_then(GpuTimer::begin_frame);
        let mut encoder = self.encode_frame(camera, view, timer_slot, stats);
        let resolved = self
            .gpu_timer
            .as_ref()
            .map(|timer| timer.resolve_previous(&mut encoder, timer_slot))
            .unwrap_or_default();
        let submission = self.queue.submit([encoder.finish()]);
        if let Some(timer) = &self.gpu_timer {
            timer.map(&resolved);
        }
        self.hzb.after_submit();
        self.hzb.collect(&self.device);
        stats.gpu_time = self
            .gpu_timer
            .as_ref()
            .and_then(|timer| timer.collect(&self.device));
        submission
    }

    /// Записывает кадр мира и интерфейса в `view`; отправку и показ делает вызывающий.
    fn encode_frame(
        &mut self,
        camera: &Camera,
        view: &wgpu::TextureView,
        timer_slot: Option<usize>,
        stats: &mut RenderStats,
    ) -> wgpu::CommandEncoder {
        let aspect = self.config.width as f32 / self.config.height as f32;
        let (scene_width, scene_height) = self.scene_size();
        let view_projection = camera.view_projection(aspect);
        let frustum = Frustum::from_view_projection(view_projection);
        let atmosphere = self.atmosphere;
        let (fog_color, fog_range) = if atmosphere.underwater {
            (UNDERWATER_FOG_COLOR, UNDERWATER_FOG_RANGE)
        } else {
            // Густая дымка биома приближает туман, но не к самой камере.
            let density = atmosphere.haze_density;
            let (start, end) = self.fog_range;
            (
                atmosphere.sky_color,
                (start * density, end * (0.5 + 0.5 * density)),
            )
        };
        let [r, g, b] = fog_color;
        let (toward_light, light_strength, light_color) = direct_light(atmosphere.sun_angle);
        // Тучи закрывают светило: тени и прямой свет почти пропадают.
        let light_strength = light_strength * (1.0 - 0.85 * atmosphere.overcast);
        // Лучи солнца сквозь кроны и просветы; под водой их нет.
        let shaft_strength = if atmosphere.underwater {
            0.0
        } else {
            light_strength
        };
        self.ssao.prepare(
            &self.queue,
            view_projection,
            camera.position,
            toward_light,
            light_strength,
        );
        self.cloud_volume.prepare(
            &self.queue,
            view_projection,
            camera.position,
            atmosphere.time,
            &CloudLight {
                toward_light,
                strength: light_strength,
                color: light_color,
                sky: atmosphere.sky_color,
                daylight: atmosphere.daylight,
                overcast: atmosphere.overcast,
            },
        );
        self.post.prepare_shafts(
            &self.queue,
            view_projection,
            camera,
            aspect,
            (toward_light, shaft_strength, light_color),
        );
        self.post.prepare_grade(
            &self.queue,
            GradeInput {
                sun_height: atmosphere.sun_angle.sin(),
                overcast: atmosphere.overcast,
                underwater: atmosphere.underwater,
                time: (atmosphere.time % ANIMATION_PERIOD) as f32,
                enabled: self.color_grading,
                output: [self.config.width as f32, self.config.height as f32],
            },
        );
        // Какие каскады теней перерисовать в этом кадре (дальние — через кадр).
        let cascade_updates = self.pipelines.shadows.plan(
            camera.position,
            camera.forward(),
            toward_light,
            light_strength > 0.0,
        );
        let cascade_matrices = *self.pipelines.shadows.matrices();
        let cascade_frustums: [Option<Frustum>; CASCADE_COUNT] = std::array::from_fn(|index| {
            cascade_updates
                .is_some_and(|updates| updates[index])
                .then(|| {
                    Frustum::from_view_projection(cascade_matrices[index]).without_near_plane()
                })
        });
        let [ambient_sky, ambient_ground, ambient_bounce] = ambient_tints(
            atmosphere.sky_color,
            atmosphere.sun_angle,
            atmosphere.overcast,
        );
        let uniform = FrameUniform {
            view_proj: view_projection.to_cols_array_2d(),
            camera_position: camera.position.extend(1.0).to_array(),
            fog_color: [r, g, b, 1.0],
            fog_start: fog_range.0,
            fog_end: fog_range.1,
            daylight: atmosphere.daylight,
            time: (atmosphere.time % ANIMATION_PERIOD) as f32,
            lod: self.lod_clip,
            shadow_view_proj: cascade_matrices[0].to_cols_array_2d(),
            light_direction: toward_light.extend(light_strength).to_array(),
            light_color: light_color
                .extend(CASCADE_RADII[CASCADE_COUNT - 1])
                .to_array(),
            tint_rect: self.biome_tint.rect(),
            shadow_cascades: cascade_matrices.map(|matrix| matrix.to_cols_array_2d()),
            shadow_radii: CASCADE_RADII,
            held_light: [atmosphere.held_light as f32, 0.0, 0.0, 0.0],
            lod_view: [f32::from(u8::from(self.lod_highlight)), 0.0, 0.0, 0.0],
            weather: [
                atmosphere.wetness,
                atmosphere.overcast,
                atmosphere.rain,
                0.0,
            ],
            inverse_view_proj: view_projection.inverse().to_cols_array_2d(),
            screen: [
                scene_width as f32,
                scene_height as f32,
                f32::from(u8::from(self.ssao_enabled)),
                0.0,
            ],
            clouds: [
                CloudVolume::wind(atmosphere.time),
                atmosphere.overcast,
                f32::from(u8::from(self.volumetric_clouds)),
                0.0,
            ],
            ambient_sky,
            ambient_ground,
            ambient_bounce,
            debug_view: [self.debug_view as u32 as f32, 0.0, 0.0, 0.0],
            underwater: [
                f32::from(u8::from(atmosphere.underwater)),
                atmosphere.water_surface,
                0.0,
                0.0,
            ],
            wind: [f32::from(u8::from(self.wind)), 0.0, 0.0, 0.0],
        };
        for ((buffer, matrix), frustum) in self
            .cascade_buffers
            .iter()
            .zip(cascade_matrices)
            .zip(&cascade_frustums)
        {
            if frustum.is_none() {
                continue;
            }
            let cascade = FrameUniform {
                shadow_view_proj: matrix.to_cols_array_2d(),
                ..uniform
            };
            self.queue
                .write_buffer(buffer, 0, bytemuck::bytes_of(&cascade));
        }
        self.queue
            .write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&uniform));
        if !self.hand_list.is_empty() {
            let hand = FrameUniform {
                view_proj: items::hand_projection(camera.position, camera.forward(), aspect)
                    .to_cols_array_2d(),
                ..uniform
            };
            self.queue
                .write_buffer(&self.hand_buffer, 0, bytemuck::bytes_of(&hand));
        }
        self.items.prepare(
            &self.device,
            &self.queue,
            &self.item_list,
            &self.hand_list,
        );
        self.sky
            .prepare(&self.queue, camera.sky_view_projection(aspect), &atmosphere);
        self.weather
            .prepare(&self.device, &self.queue, &self.weather_strips);
        self.particles
            .prepare(&self.device, &self.queue, &self.particle_list);
        self.models
            .prepare(&self.device, &self.queue, &self.model_list);
        // Облака пересчитываются каждый кадр на CPU: радиус слоя ограничен, дальше их скрывает туман.
        self.clouds.prepare(
            &self.device,
            &self.queue,
            camera.position,
            self.fog_range.1.min(MAX_CLOUD_RADIUS),
            &atmosphere,
        );

        stats.total_chunks = self.chunk_meshes.len() as u32;
        let camera_chunk = ChunkPos::split(camera.position.floor().as_ivec3()).0;
        let traverse_started = Instant::now();
        if self.occlusion.update(camera_chunk, self.occlusion_enabled) {
            stats.occlusion_time = Some(traverse_started.elapsed());
        }
        // Регионы чанков — относительно пирамиды камеры и перерисовываемых каскадов.
        let [camera_regions, cascade_regions @ ..] = &mut self.region_cull;
        self.cull_regions.classify(&frustum, camera_regions);
        for (regions, frustum) in cascade_regions.iter_mut().zip(&cascade_frustums) {
            if let Some(frustum) = frustum {
                self.cull_regions.classify(frustum, regions);
            }
        }
        let in_frustum: Vec<&GpuChunkMesh> = self
            .chunk_meshes
            .iter()
            .filter(|chunk| chunk.is_visible_in(&frustum, camera_regions))
            .collect();
        let visible: Vec<&GpuChunkMesh> = in_frustum
            .iter()
            .copied()
            .filter(|chunk| self.occlusion.is_reachable(chunk.pos))
            .collect();
        stats.visible_chunks = visible.len() as u32;
        stats.occluded_chunks = (in_frustum.len() - visible.len()) as u32;

        // Списки отрисовок кадра подряд в одном буфере: основной проход, проход глубины,
        // полупрозрачное, тени. Непрозрачное — только стороны, видимые из камеры.
        let mut draws = Vec::new();
        // Травяной декор — тем же непрозрачным пайплайном, только у ближних чанков.
        let decor_reach = (DECOR_DISTANCE + CHUNK_SIZE as f32).powi(2);
        let decor: Vec<_> = visible
            .iter()
            .filter(|chunk| {
                (chunk.center() - camera.position)
                    .with_y(0.0)
                    .length_squared()
                    < decor_reach
            })
            .filter_map(|chunk| Some(chunk.decor?.draw_args(chunk.slot)))
            .collect();
        let seen: Vec<(&GpuChunkMesh, u32)> = visible
            .iter()
            .map(|chunk| (*chunk, chunk.sides_seen_from(camera.position)))
            .collect();

        // Проход глубины (с SSAO) — только у чанков ближе `PREPASS_DISTANCE`: сплошные грани
        // вне полосы перехода к LOD — без фрагментного шейдера, остальное (вырезанное, полоса,
        // декор) — с `fs_depth`; основной проход — по готовой глубине. Дальние чанки в проход
        // глубины не идут (затенения там нет): в основном проходе они пишут глубину сами —
        // сплошные грани вне полосы без `discard` (перекрытое отсекает HSR), остальное — с ним.
        let mut depth_plain = ChunkDraws::default();
        let mut depth_shaded = ChunkDraws::default();
        let mut far_plain = ChunkDraws::default();
        let mut far_shaded = ChunkDraws::default();
        let mut far_cutout = ChunkDraws::default();
        // Отсекать ли закрытое по глубине в этом кадре (только с проходом глубины).
        let cull_wanted = self.ssao_enabled && self.hzb.wanted();
        let opaque_draws = if self.ssao_enabled {
            let reach = PREPASS_DISTANCE * PREPASS_DISTANCE;
            let mut prepassed = Vec::with_capacity(seen.len());
            let mut near_plain = Vec::new();
            let mut near_shaded = Vec::with_capacity(seen.len());
            let mut far = Vec::new();
            let mut far_rest = Vec::new();
            let mut far_cut = Vec::new();
            for &(chunk, sides) in &seen {
                let inside = chunk.inside_lod_clip(self.lod_clip);
                let (plain, rest) = if inside {
                    (sides & SOLID_PARTS, sides & !SOLID_PARTS)
                } else {
                    (0, sides)
                };
                if chunk.nearest_distance_squared(camera.position) < reach {
                    prepassed.push((chunk, sides));
                    near_plain.push((chunk, plain));
                    near_shaded.push((chunk, rest));
                } else if inside {
                    // Дальняя листва и растения — с цветом по готовой глубине (с `discard`
                    // прямо в основном проходе их слои шейдились бы каждый — вид сверху на
                    // лес). Глубина — в проходе глубины, а в кадрах с отсечением по глубине
                    // — в начале основного прохода: закрытое отсекается и там.
                    prepassed.push((chunk, rest));
                    if cull_wanted {
                        far_cut.push((chunk, rest));
                    } else {
                        near_shaded.push((chunk, rest));
                    }
                    far.push((chunk, plain));
                } else {
                    far_rest.push((chunk, rest));
                }
            }
            depth_plain = ChunkDraws::collect(&mut draws, &near_plain, &[]);
            depth_shaded = ChunkDraws::collect(&mut draws, &near_shaded, &decor);
            far_plain = ChunkDraws::collect(&mut draws, &far, &[]);
            far_shaded = ChunkDraws::collect(&mut draws, &far_rest, &[]);
            far_cutout = ChunkDraws::collect(&mut draws, &far_cut, &[]);
            ChunkDraws::collect(&mut draws, &prepassed, &decor)
        } else {
            ChunkDraws::collect(&mut draws, &seen, &decor)
        };

        // Полупрозрачные — от дальних к ближним, чтобы смешивание было корректным.
        let mut translucent: Vec<_> = visible
            .iter()
            .filter_map(|chunk| Some((*chunk, chunk.translucent?)))
            .collect();
        translucent.sort_by(|(a, _), (b, _)| {
            let distance = |chunk: &GpuChunkMesh| chunk.center().distance_squared(camera.position);
            distance(b).total_cmp(&distance(a))
        });
        let translucent_start = draws.len();
        draws.extend(
            translucent
                .iter()
                .map(|(chunk, range)| range.draw_args(chunk.slot)),
        );
        let translucent_draws = translucent_start..draws.len();
        stats.triangles = [&opaque_draws, &far_plain, &far_shaded]
            .into_iter()
            .flat_map(|list| [list.vertices.clone(), list.quads.clone()])
            .chain([translucent_draws.clone()])
            .flat_map(|range| &draws[range])
            .map(|args| args.index_count / 3)
            .sum();
        let draw_count = draws.len();
        // Тени отбрасывают непрозрачные чанки в коробке света — и те, что вне поля зрения,
        // кроме подземных без небесного света. Сплошные грани — только повёрнутые к светилу
        // (ближайшая к нему поверхность замкнутого тела всегда такая), вырезанное — отдельно.
        let light_sides = sides_toward_light(toward_light);
        let shadow_draws: [_; CASCADE_COUNT] = std::array::from_fn(|cascade| {
            let frustum = cascade_frustums[cascade].as_ref()?;
            let regions = &self.region_cull[1 + cascade];
            let casters: Vec<&GpuChunkMesh> = self
                .chunk_meshes
                .iter()
                .filter(|chunk| chunk.casts_shadow && chunk.is_visible_in(frustum, regions))
                .collect();
            let solid: Vec<_> = casters.iter().map(|&chunk| (chunk, light_sides)).collect();
            let cutout: Vec<_> = casters
                .iter()
                .map(|&chunk| (chunk, 1 << CUTOUT_PART))
                .collect();
            Some((
                ChunkDraws::collect(&mut draws, &solid, &[]),
                ChunkDraws::collect(&mut draws, &cutout, &[]),
            ))
        });
        stats.shadow_draws = (draws.len() - draw_count) as u32;
        stats.mesh_memory = self.chunk_pool.memory();
        stats.triangles += self.lod.prepare(
            &self.device,
            &self.queue,
            &frustum,
            camera.position,
            self.lod_clip,
            &cascade_frustums,
            light_sides,
        );
        stats.shadow_draws += self.lod.shadow_draw_count();
        self.chunk_pool
            .prepare_draws(&self.device, &self.queue, draws);

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame-encoder"),
            });

        // Метки времени GPU (`gpu_timer::Mark`): начало кадра — на первом проходе.
        let timer = timer_slot.zip(self.gpu_timer.as_ref());
        let marks = |begin: Option<Mark>, end: Option<Mark>| {
            timer.map(|(slot, timer)| timer.timestamp_writes(slot, begin, end))
        };
        let first_shadow = shadow_draws.iter().position(Option::is_some);
        let last_shadow = shadow_draws.iter().rposition(Option::is_some);

        // Каскады теней: глубина из положения светила. Каскад без перерисовки хранит карту
        // прошлого кадра (его матрица — в `ShadowMap`).
        for (cascade, draws) in shadow_draws.into_iter().enumerate() {
            let Some(draws) = draws else {
                continue;
            };
            let begin = (first_shadow == Some(cascade)).then_some(Mark::Start);
            let end = (last_shadow == Some(cascade)).then_some(Mark::ShadowsEnd);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow-pass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: self.pipelines.shadows.view(cascade),
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: (begin.is_some() || end.is_some())
                    .then(|| marks(begin, end))
                    .flatten(),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let (solid, cutout) = draws;
            pass.set_bind_group(0, &self.cascade_bind_groups[cascade], &[]);
            pass.set_bind_group(1, &self.block_textures.bind_group, &[]);
            solid.draw(
                &self.chunk_pool,
                &mut pass,
                self.pipelines.shadows.solid_pipelines(),
            );
            pass.set_pipeline(self.pipelines.shadows.pipeline());
            self.chunk_pool.draw(&mut pass, cutout.vertices);
            if cascade >= shadows::FIRST_LOD_CASCADE {
                self.lod.draw_shadow(&mut pass, cascade);
            }
            if cascade < shadows::MODEL_CASCADES {
                self.models.draw_shadow(&mut pass);
            }
        }

        // Проход глубины непрозрачных чанков и затенение по нему; основной проход берёт
        // готовую глубину.
        let mut frame_started = first_shadow.is_some();
        if self.ssao_enabled {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("depth-prepass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth.view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: marks(
                    (!frame_started).then_some(Mark::Start),
                    Some(Mark::PrepassEnd),
                ),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            frame_started = true;
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            pass.set_bind_group(1, &self.block_textures.bind_group, &[]);
            pass.set_bind_group(2, &self.pipelines.shadows.bind_group, &[]);
            depth_plain.draw(&self.chunk_pool, &mut pass, &self.pipelines.depth_plain);
            depth_shaded.draw(&self.chunk_pool, &mut pass, &self.pipelines.depth_prepass);
            drop(pass);
            // Закрытое по готовой глубине — чанки основного прохода (сплошные дальние, по
            // готовой глубине, полупрозрачные) и плитки LOD — не рисуется. До SSAO: вершины
            // основного прохода ждут итога отсечения и иначе не шли бы параллельно с SSAO.
            let chunk_range = far_plain.vertices.start..translucent_draws.end;
            let chunks = self
                .chunk_pool
                .indirect_buffers()
                .map(|(draws, culled)| CullTarget {
                    draws,
                    culled,
                    bounds: self.chunk_pool.origins_buffer(),
                    kind: Bounds::Chunks,
                    range: chunk_range.clone(),
                });
            let targets: Vec<_> = chunks
                .into_iter()
                .chain(self.lod.cull_target())
                .filter(|target| cull_wanted && target.range.len() <= hzb::MAX_DRAWS)
                .collect();
            let (cull_chunks, cull_lod) = (
                targets
                    .iter()
                    .any(|target| matches!(target.kind, Bounds::Chunks)),
                targets
                    .iter()
                    .any(|target| matches!(target.kind, Bounds::Tiles)),
            );
            self.hzb.cull(
                &self.device,
                &self.queue,
                &mut encoder,
                view_projection,
                &targets,
            );
            if cull_chunks {
                self.chunk_pool.use_culled(chunk_range);
            }
            if cull_lod {
                self.lod.use_culled();
            }
            self.ssao
                .encode(&mut encoder, marks(None, Some(Mark::SsaoEnd)));
        }

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("world-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.post.hdr_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: r as f64,
                            g: g as f64,
                            b: b as f64,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth.view,
                    depth_ops: Some(wgpu::Operations {
                        load: if self.ssao_enabled {
                            wgpu::LoadOp::Load
                        } else {
                            wgpu::LoadOp::Clear(0.0)
                        },
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: marks(
                    (!frame_started).then_some(Mark::Start),
                    Some(Mark::WorldEnd),
                ),
                occlusion_query_set: None,
                multiview_mask: None,
            });

            // Небо первым и без глубины: всё остальное рисуется поверх.
            if !atmosphere.underwater {
                self.sky.draw(&mut pass);
            }

            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            pass.set_bind_group(1, &self.block_textures.bind_group, &[]);
            pass.set_bind_group(2, &self.pipelines.shadows.bind_group, &[]);

            far_cutout.draw(&self.chunk_pool, &mut pass, &self.pipelines.depth_in_world);
            opaque_draws.draw(
                &self.chunk_pool,
                &mut pass,
                if self.ssao_enabled {
                    &self.pipelines.opaque_prepassed
                } else {
                    &self.pipelines.opaque
                },
            );
            far_plain.draw(&self.chunk_pool, &mut pass, &self.pipelines.opaque_plain);
            far_shaded.draw(&self.chunk_pool, &mut pass, &self.pipelines.opaque);
            // Дальний рельеф после чанков: ближний мир уже закрыл часть пикселей.
            self.lod.draw(&mut pass);
            if self.wireframe
                && let Some(wireframe) = &self.pipelines.wireframe
            {
                for list in [&opaque_draws, &far_plain, &far_shaded] {
                    list.draw(&self.chunk_pool, &mut pass, wireframe);
                }
            }

            self.cracks.draw(&mut pass);
            self.models.draw(&mut pass);
            self.items.draw_world(&mut pass);
            self.particles.draw_solid(&mut pass);

            // Облака — после непрозрачного мира (горы их закрывают), до воды.
            if !atmosphere.underwater && !self.volumetric_clouds {
                self.clouds.draw(&mut pass, &self.frame_bind_group);
            }
        }

        // Объёмные облака: луч по глубине кадра и наложение — до копии кадра, чтобы вода
        // их отражала.
        if self.volumetric_clouds && !atmosphere.underwater {
            self.cloud_volume.encode_march(&mut encoder);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("cloud-composite-pass"),
                timestamp_writes: marks(None, Some(Mark::CloudsEnd)),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.post.hdr_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.cloud_volume.draw_composite(&mut pass);
        }

        // Вода видит кадр под собой: копия цвета, глубина — только для чтения. Копия нужна,
        // только если в кадре есть полупрозрачные чанки.
        if !translucent_draws.is_empty() {
            self.scene.copy(&mut encoder, &self.post.hdr_view);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("world-translucent-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.post.hdr_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth.view,
                    depth_ops: None,
                    stencil_ops: None,
                }),
                timestamp_writes: marks(None, Some(Mark::TranslucentEnd)),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipelines.translucent);
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            pass.set_bind_group(1, &self.block_textures.bind_group, &[]);
            pass.set_bind_group(2, &self.pipelines.shadows.bind_group, &[]);
            pass.set_bind_group(3, &self.scene.bind_group, &[]);
            self.chunk_pool.draw(&mut pass, translucent_draws);
            // Дождь и снег — поверх воды, за ними дым, искры и капли.
            self.weather.draw(&mut pass);
            self.particles.draw_soft(&mut pass);

            self.outline.draw(&mut pass, &self.frame_bind_group);
            self.chunk_borders.draw(&mut pass, &self.frame_bind_group);
            self.selection.draw(&mut pass, &self.frame_bind_group);
        }

        // Рука от первого лица: своя матрица, глубина у ближней плоскости (не уходит в
        // стены) пишется в кадр — лучи солнца видят руку. Свечение — по кадру с рукой.
        if self.items.has_hand() {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("hand-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.post.hdr_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth.view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.hand_bind_group, &[]);
            pass.set_bind_group(1, &self.block_textures.bind_group, &[]);
            pass.set_bind_group(2, &self.pipelines.shadows.bind_group, &[]);
            self.items.draw_hand(&mut pass);
        }

        self.post
            .encode_effects(&mut encoder, marks(None, Some(Mark::EffectsEnd)));

        // Тональная кривая в цвета экрана, поверх — прицел и интерфейс (они уже в sRGB).
        {
            self.post.encode_tonemap(&mut encoder);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("post-pass"),
                timestamp_writes: marks(None, Some(Mark::End)),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.post.draw(&mut pass);
            if self.crosshair_visible {
                self.crosshair.draw(&mut pass);
            }
            self.map.draw(&mut pass);
            self.ui.draw(&mut pass);
        }
        encoder
    }
}

/// Раскладка данных кадра и пайплайны мира. Не зависят от окна, поэтому создаются и в тестах.
/// Группа 0 мира: данные кадра и карта оттенков.
fn frame_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    frame_buffer: &wgpu::Buffer,
    tint: &BiomeTint,
    occlusion: &wgpu::TextureView,
    clouds: &CloudVolume,
) -> wgpu::BindGroup {
    let (noise, noise_sampler) = clouds.noise();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("frame-bind-group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: frame_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&tint.view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(&tint.sampler),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(occlusion),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(noise),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::Sampler(noise_sampler),
            },
        ],
    })
}

/// Пайплайн одного прохода для вершинных мешей чанков и для упакованных квадов.
struct PipelinePair {
    vertices: wgpu::RenderPipeline,
    quads: wgpu::RenderPipeline,
}

/// Отрисовки одного списка чанков: вершинные меши (с декором) и упакованные квады — два
/// диапазона в общем буфере аргументов.
#[derive(Clone, Default)]
struct ChunkDraws {
    vertices: Range<usize>,
    quads: Range<usize>,
}

impl ChunkDraws {
    /// Порции чанков по маскам (`chunks` — чанк и маска его порций), затем `decor`.
    fn collect(
        draws: &mut Vec<DrawIndexedIndirectArgs>,
        chunks: &[(&GpuChunkMesh, u32)],
        decor: &[DrawIndexedIndirectArgs],
    ) -> Self {
        let start = draws.len();
        for &(chunk, mask) in chunks {
            if let Some(range) = chunk.opaque {
                range.push_parts(draws, chunk.slot, &chunk.opaque_parts, mask);
            }
        }
        draws.extend_from_slice(decor);
        let middle = draws.len();
        for &(chunk, mask) in chunks {
            if let Some(range) = chunk.quads {
                range.push_parts(draws, chunk.slot, &chunk.quad_parts, mask);
            }
        }
        Self {
            vertices: start..middle,
            quads: middle..draws.len(),
        }
    }

    fn draw(&self, pool: &ChunkPool, pass: &mut wgpu::RenderPass<'_>, pipelines: &PipelinePair) {
        if !self.vertices.is_empty() {
            pass.set_pipeline(&pipelines.vertices);
            pool.draw(pass, self.vertices.clone());
        }
        if !self.quads.is_empty() {
            pass.set_pipeline(&pipelines.quads);
            pool.draw_quads(pass, self.quads.clone());
        }
    }
}

struct WorldPipelines {
    frame_layout: wgpu::BindGroupLayout,
    shadows: ShadowMap,
    /// Привязки проходов теней: кадр каскада + текстуры блоков (для альфа-выреза).
    shadow_layout: wgpu::PipelineLayout,
    /// Привязки мира (кадр + текстуры блоков) — общие и для спрайтов.
    layout: wgpu::PipelineLayout,
    /// Группа 3 полупрозрачного прохода: копия кадра и глубина (`water.rs`).
    scene_layout: wgpu::BindGroupLayout,
    /// Группа упакованных квадов (`chunk_pool::quad_layout`).
    quad_layout: wgpu::BindGroupLayout,
    /// Проход глубины непрозрачных чанков (для SSAO): без цвета.
    depth_prepass: PipelinePair,
    /// Проход глубины сплошных граней, где отбрасывать нечего: без фрагментного шейдера.
    depth_plain: PipelinePair,
    /// Глубина вырезанного у дальних чанков в начале основного прохода (после отсечения по
    /// глубине): цвет не пишется.
    depth_in_world: PipelinePair,
    /// Основной проход без прохода глубины: сам решает перекрытия и пишет глубину.
    opaque: PipelinePair,
    /// Основной проход по готовой глубине: сравнение на равенство, без записи и `discard`.
    opaque_prepassed: PipelinePair,
    /// Основной проход для сплошных граней без прохода глубины (дальние чанки при SSAO):
    /// пишет глубину, без `discard`.
    opaque_plain: PipelinePair,
    translucent: wgpu::RenderPipeline,
    /// Каркас чанков (F6); `None`, если нет `POLYGON_MODE_LINE`.
    wireframe: Option<PipelinePair>,
}

impl WorldPipelines {
    /// Необязательные возможности устройства: каркас для отладки и тени без отсечения по
    /// глубине (`shadows::primitive`).
    pub const FEATURES: wgpu::Features =
        wgpu::Features::POLYGON_MODE_LINE.union(wgpu::Features::DEPTH_CLIP_CONTROL);

    fn new(
        device: &wgpu::Device,
        block_textures: &BlockTextures,
        color_format: wgpu::TextureFormat,
    ) -> Self {
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        // Пайплайн проверит, что структура `Frame` в шейдере не больше
                        // `FrameUniform`.
                        min_binding_size: wgpu::BufferSize::new(
                            std::mem::size_of::<FrameUniform>() as u64,
                        ),
                    },
                    count: None,
                },
                // Карта оттенков травы и листвы и её сэмплер (`biome_tint`).
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                // Затенение SSAO (`ssao.rs`).
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // Шум облаков и сэмплер с повтором — тени облаков (`cloud_volume.rs`).
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("block-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        let shadow_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow-pipeline-layout"),
            bind_group_layouts: &[Some(&frame_layout), Some(&block_textures.bind_group_layout)],
            immediate_size: 0,
        });
        let quad_layout = chunk_pool::quad_layout(device);
        // Квады в тенях: группа квадов — третья, как в основном проходе (группы 2 нет).
        let shadow_quad_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow-quad-pipeline-layout"),
            bind_group_layouts: &[
                Some(&frame_layout),
                Some(&block_textures.bind_group_layout),
                None,
                Some(&quad_layout),
            ],
            immediate_size: 0,
        });
        let shadows = ShadowMap::new(device, &shadow_layout, &shadow_quad_layout, &shader);

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("block-pipeline-layout"),
            bind_group_layouts: &[
                Some(&frame_layout),
                Some(&block_textures.bind_group_layout),
                Some(&shadows.bind_group_layout),
            ],
            immediate_size: 0,
        });
        let quad_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("block-quad-pipeline-layout"),
            bind_group_layouts: &[
                Some(&frame_layout),
                Some(&block_textures.bind_group_layout),
                Some(&shadows.bind_group_layout),
                Some(&quad_layout),
            ],
            immediate_size: 0,
        });

        let scene_layout = water::scene_layout(device);
        let translucent_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("block-translucent-pipeline-layout"),
            bind_group_layouts: &[
                Some(&frame_layout),
                Some(&block_textures.bind_group_layout),
                Some(&shadows.bind_group_layout),
                Some(&scene_layout),
            ],
            immediate_size: 0,
        });

        let pair = |pass| PipelinePair {
            vertices: create_block_pipeline(device, &layout, &shader, color_format, pass, false),
            quads: create_block_pipeline(
                device,
                &quad_pipeline_layout,
                &shader,
                color_format,
                pass,
                true,
            ),
        };
        Self {
            depth_prepass: pair(BlockPass::Depth),
            depth_plain: pair(BlockPass::DepthPlain),
            depth_in_world: pair(BlockPass::DepthInWorld),
            opaque: pair(BlockPass::Opaque),
            opaque_prepassed: pair(BlockPass::OpaquePrepassed),
            opaque_plain: pair(BlockPass::OpaquePlain),
            translucent: create_block_pipeline(
                device,
                &translucent_layout,
                &shader,
                color_format,
                BlockPass::Translucent,
                false,
            ),
            wireframe: device
                .features()
                .contains(wgpu::Features::POLYGON_MODE_LINE)
                .then(|| pair(BlockPass::Wireframe)),
            quad_layout,
            scene_layout,
            frame_layout,
            shadows,
            shadow_layout,
            layout,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockPass {
    /// Только глубина (проход глубины перед основным).
    Depth,
    /// Только глубина без фрагментного шейдера — для граней, где отбрасывать нечего.
    DepthPlain,
    /// Только глубина (`fs_depth`) внутри основного прохода: цвет не пишется.
    DepthInWorld,
    Opaque,
    /// Основной проход после прохода глубины.
    OpaquePrepassed,
    /// Основной проход сплошных граней без прохода глубины: пишет глубину, без `discard`.
    OpaquePlain,
    Translucent,
    /// Отладочный каркас поверх непрозрачного: линии, без записи глубины.
    Wireframe,
}

/// `quads` — для упакованных квадов (`vs_quad`, группа квадов в `layout`): из вершинных
/// буферов только смещения чанков.
fn create_block_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    color_format: wgpu::TextureFormat,
    pass: BlockPass,
    quads: bool,
) -> wgpu::RenderPipeline {
    let translucent = pass == BlockPass::Translucent;
    let color_target = [Some(wgpu::ColorTargetState {
        format: color_format,
        blend: translucent.then_some(wgpu::BlendState::ALPHA_BLENDING),
        write_mask: wgpu::ColorWrites::ALL,
    })];
    let depth_only_target = [Some(wgpu::ColorTargetState {
        format: color_format,
        blend: None,
        write_mask: wgpu::ColorWrites::empty(),
    })];
    let (label, entry, targets): (_, _, &[Option<wgpu::ColorTargetState>]) = match pass {
        BlockPass::Depth => ("block-depth-pipeline", "fs_depth", &[]),
        BlockPass::DepthInWorld => ("block-depth-in-world-pipeline", "fs_depth", &depth_only_target),
        BlockPass::DepthPlain => ("block-depth-plain-pipeline", "", &[]),
        BlockPass::Opaque => ("block-opaque-pipeline", "fs_main", &color_target),
        BlockPass::OpaquePrepassed => (
            "block-opaque-prepassed-pipeline",
            "fs_main_prepassed",
            &color_target,
        ),
        BlockPass::OpaquePlain => (
            "block-opaque-plain-pipeline",
            "fs_main_prepassed",
            &color_target,
        ),
        BlockPass::Translucent => (
            "block-translucent-pipeline",
            "fs_translucent",
            &color_target,
        ),
        BlockPass::Wireframe => ("block-wireframe-pipeline", "fs_wire", &color_target),
    };
    let wireframe = pass == BlockPass::Wireframe;
    let buffers = [Some(block_vertex_layout()), Some(chunk_instance_layout())];

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(if quads { "vs_quad" } else { "vs_main" }),
            compilation_options: Default::default(),
            buffers: &buffers[usize::from(quads)..],
        },
        fragment: (pass != BlockPass::DepthPlain).then_some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets,
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            // Поверхность воды должна быть видна и снизу.
            cull_mode: (!translucent).then_some(wgpu::Face::Back),
            polygon_mode: if wireframe {
                wgpu::PolygonMode::Line
            } else {
                wgpu::PolygonMode::Fill
            },
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            // Полупрозрачные грани не пишут глубину, чтобы не скрывать друг друга; каркас и
            // основной проход после прохода глубины — поверх готовой глубины.
            depth_write_enabled: Some(matches!(
                pass,
                BlockPass::Depth
                    | BlockPass::DepthPlain
                    | BlockPass::DepthInWorld
                    | BlockPass::Opaque
                    | BlockPass::OpaquePlain
            )),
            // Основной проход по готовой глубине совпадает с ней до бита (позиции
            // `@invariant`) — сравнение на равенство; каркас лежит на тех же гранях.
            depth_compare: Some(match pass {
                BlockPass::OpaquePrepassed => wgpu::CompareFunction::Equal,
                BlockPass::Opaque | BlockPass::OpaquePlain | BlockPass::Wireframe => {
                    wgpu::CompareFunction::GreaterEqual
                }
                _ => wgpu::CompareFunction::Greater,
            }),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::lod;

    #[test]
    fn water_layer_in_shader_matches_texture_table() {
        let expected = format!(
            "const WATER_LAYER: u32 = {}u;",
            crate::world::block::TextureId::Water.layer()
        );
        assert!(SHADER.contains(&expected), "{expected}");
        assert!(
            include_str!("../../shaders/lod.wgsl").contains(&expected),
            "lod.wgsl: {expected}"
        );
    }

    #[test]
    fn ambient_tints_keep_brightness() {
        for sun_angle in [0.1_f32, 0.9, 1.57, 3.0, 4.5] {
            for sky in [
                [0.35, 0.65, 0.9],
                [0.9, 0.5, 0.3],
                [0.01, 0.01, 0.03],
                [0.0; 3],
            ] {
                let [top, bottom, bounce] = ambient_tints(sky, sun_angle, 0.0);
                for tint in [top, bottom] {
                    let luma = luminance(Vec3::new(tint[0], tint[1], tint[2]));
                    assert!((luma - 1.0).abs() < 1e-3, "{tint:?}");
                    assert!(tint[..3].iter().all(|&c| c > 0.0));
                }
                assert!(bounce[1] == 0.0 && (0.0..=0.5).contains(&bottom[3]));
            }
        }
    }

    #[test]
    fn chunk_sides_face_the_viewer_and_the_light() {
        use crate::world::meshing::side_part;
        let bit = |face: Face| 1 << side_part(face);
        // Солнце сверху-сбоку: верх, +X и −Z.
        let light = Vec3::new(0.6, 0.7, -0.2);
        assert_eq!(
            sides_toward_light(light),
            bit(Face::PosY) | bit(Face::PosX) | bit(Face::NegZ)
        );
        let chunk = GpuChunkMesh {
            pos: ChunkPos(glam::IVec3::ZERO),
            region: 0,
            slot: 0,
            origin: Vec3::ZERO,
            opaque: None,
            opaque_parts: [0; OPAQUE_PARTS],
            quads: None,
            quad_parts: [0; 6],
            translucent: None,
            decor: None,
            decor_built: false,
            casts_shadow: false,
        };
        // Камера выше и правее чанка, по Z — в его пределах: обе стороны по Z.
        let seen = chunk.sides_seen_from(Vec3::new(30.0, 40.0, 8.0));
        assert_eq!(
            seen,
            bit(Face::PosX)
                | bit(Face::PosY)
                | bit(Face::PosZ)
                | bit(Face::NegZ)
                | 1 << CUTOUT_PART
        );
        assert!(chunk.inside_lod_clip([0.0, 0.0, 40.0, 10.0]));
        assert!(!chunk.inside_lod_clip([0.0, 0.0, 30.0, 10.0]));
        assert!(chunk.inside_lod_clip([0.0, 0.0, f32::INFINITY, 0.0]));
        assert!(!chunk.inside_lod_clip([0.0; 4]));
    }

    #[test]
    fn decor_constants_in_shader_match_mesher() {
        let distance = format!("const DECOR_DISTANCE: f32 = {:.1};", DECOR_DISTANCE);
        assert!(SHADER.contains(&distance), "{distance}");
        assert!(SHADER.contains("const DECOR_FACE: u32 = 7u;"));
    }

    /// Флаги слоёв в шейдерах совпадают с `texture::LAYER_*`, все слои помещаются в буфер.
    #[test]
    fn layer_flags_in_shaders_match_textures() {
        assert!(TextureId::ALL.len() <= texture::MAX_LAYERS);
        let shaders = [
            SHADER,
            include_str!("../../shaders/lod.wgsl"),
            include_str!("../../shaders/particles.wgsl"),
            include_str!("../../shaders/items.wgsl"),
        ];
        for shader in shaders {
            for (name, value) in [
                ("LAYER_TINTED", texture::LAYER_TINTED),
                ("LAYER_TINT_MASK", texture::LAYER_TINT_MASK),
            ] {
                let line = format!("const {name}: u32 = {value}u;");
                assert!(shader.contains(&line), "{line}");
            }
        }
        for shader in &shaders[..2] {
            for (name, value) in [
                ("LAYER_EMISSIVE", texture::LAYER_EMISSIVE),
                ("LAYER_FLOWING", texture::LAYER_FLOWING),
            ] {
                let line = format!("const {name}: u32 = {value}u;");
                assert!(shader.contains(&line), "{line}");
            }
        }
        let flags = texture::layer_flags();
        assert_ne!(flags[TextureId::Clover.layer() as usize] & texture::LAYER_TINTED, 0);
        assert_ne!(flags[TextureId::GrassSide.layer() as usize] & texture::LAYER_TINT_MASK, 0);
        assert_ne!(flags[TextureId::Lava.layer() as usize] & texture::LAYER_EMISSIVE, 0);
        assert_ne!(flags[TextureId::Lava.layer() as usize] & texture::LAYER_FLOWING, 0);
    }

    #[test]
    fn shadow_constants_in_shader_match_cascades() {
        let count = format!("const CASCADE_COUNT: i32 = {CASCADE_COUNT};");
        let size = format!(
            "const SHADOW_SIZE: f32 = {:.1};",
            shadows::SHADOW_SIZE as f32
        );
        assert!(SHADER.contains(&count), "{count}");
        assert!(SHADER.contains(&size), "{size}");
        assert!(SHADER.contains(&format!("array<mat4x4<f32>, {CASCADE_COUNT}>")));
    }

    /// GPU-устройство без окна; `None`, если подходящего адаптера нет (например, в CI без GPU).
    pub(super) fn headless_device() -> Option<(wgpu::Device, wgpu::Queue)> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::default(),
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: true,
        }))
        .ok()?;
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: adapter.features()
                & (ChunkPool::FEATURES | WorldPipelines::FEATURES),
            ..Default::default()
        }))
        .ok()
    }

    /// Пул с крошечными буферами: загрузка растит их с копированием, multi-draw проходит
    /// валидацию в настоящем проходе отрисовки.
    #[test]
    fn chunk_pool_grows_and_draws() {
        use crate::world::meshing::MeshData;

        let Some((device, queue)) = headless_device() else {
            eprintln!("GPU недоступен — проверка пула пропущена");
            return;
        };
        let format = wgpu::TextureFormat::Bgra8UnormSrgb;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let block_textures = BlockTextures::new(&device, &queue);
        let pipelines = WorldPipelines::new(&device, &block_textures, format);
        let frame_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: std::mem::size_of::<FrameUniform>() as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: false,
        });
        let occlusion_depth = DepthTexture::new(&device, 64, 64);
        let ssao = Ssao::new(&device, &occlusion_depth.view, 64, 64);
        let cloud_volume = CloudVolume::new(&device, &queue, &occlusion_depth.view, 64, 64);
        let frame_bind_group = frame_bind_group(
            &device,
            &pipelines.frame_layout,
            &frame_buffer,
            &BiomeTint::new(&device),
            ssao.output(),
            &cloud_volume,
        );

        let vertex_size = std::mem::size_of::<BlockVertex>() as u64;
        let mut pool = ChunkPool::with_capacity(&device, vertex_size, false, [8, 12, 1]);
        let quad = MeshData {
            vertices: vec![
                BlockVertex {
                    position: 0,
                    uv: 0,
                    lighting: 0
                };
                4
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
        };
        let mut draws = Vec::new();
        let mut ranges = Vec::new();
        for i in 0..10 {
            let range = pool
                .upload(&device, &queue, &quad.vertices, &quad.indices)
                .unwrap();
            let slot = pool.allocate_slot(&device, &queue, Vec3::splat(i as f32));
            draws.push(range.draw_args(slot));
            ranges.push(range);
        }
        // Освобождённое место переиспользуется.
        pool.release(ranges[3]);
        let reused = pool
            .upload(&device, &queue, &quad.vertices, &quad.indices)
            .unwrap();
        assert_eq!(reused.draw_args(0).base_vertex, draws[3].base_vertex);
        pool.prepare_draws(&device, &queue, draws);

        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let depth = DepthTexture::new(&device, 64, 64);
        // Глубина для воды — своя: буфер этого прохода пишется.
        let scene_depth = DepthTexture::new(&device, 64, 64);
        let scene = SceneCopy::new(&device, &pipelines.scene_layout, &scene_depth.view, 64, 64);
        let mut encoder = device.create_command_encoder(&Default::default());
        // Отсечение по глубине (пустой глубине — ничего не закрыто) на тех же отрисовках.
        let mut hzb = Hzb::new(&device, &depth.view, 64, 64);
        if let Some((draws, culled)) = pool.indirect_buffers() {
            hzb.cull(
                &device,
                &queue,
                &mut encoder,
                glam::Mat4::IDENTITY,
                &[CullTarget {
                    draws,
                    culled,
                    bounds: pool.origins_buffer(),
                    kind: Bounds::Chunks,
                    range: 0..10,
                }],
            );
            pool.use_culled(0..10);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth.view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &frame_bind_group, &[]);
            pass.set_bind_group(1, &block_textures.bind_group, &[]);
            pass.set_bind_group(2, &pipelines.shadows.bind_group, &[]);
            pass.set_pipeline(&pipelines.opaque.vertices);
            pool.draw(&mut pass, 0..6);
            pass.set_bind_group(3, &scene.bind_group, &[]);
            pass.set_pipeline(&pipelines.translucent);
            pool.draw(&mut pass, 6..10);
        }
        queue.submit([encoder.finish()]);
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "{error:?}");
    }

    impl Renderer {
        /// Рендерер без окна: кадр рисуется в текстуру `width × height`.
        pub(in crate::renderer) fn headless(
            device: wgpu::Device,
            queue: wgpu::Queue,
            width: u32,
            height: u32,
        ) -> Self {
            let config = wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                color_space: wgpu::SurfaceColorSpace::Auto,
                width,
                height,
                present_mode: wgpu::PresentMode::Fifo,
                desired_maximum_frame_latency: 2,
                alpha_mode: wgpu::CompositeAlphaMode::Auto,
                view_formats: Vec::new(),
            };
            Self::build(device, queue, config, 1.0, None)
        }

        /// Кадр в текстуру и её RGBA-пиксели.
        fn render_to_pixels(&mut self, camera: &Camera) -> Vec<u8> {
            let (width, height) = (self.config.width, self.config.height);
            let target = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("preview-target"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.config.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = target.create_view(&Default::default());
            let mut stats = RenderStats::default();
            let mut encoder = self.encode_frame(camera, &view, None, &mut stats);

            // Ширина строки должна быть кратна 256 байтам.
            let bytes_per_row = width * 4;
            assert_eq!(bytes_per_row % 256, 0);
            let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("preview-readback"),
                size: (bytes_per_row * height) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                target.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(bytes_per_row),
                        rows_per_image: Some(height),
                    },
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            self.queue.submit([encoder.finish()]);
            self.hzb.after_submit();
            readback.map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
            self.device
                .poll(wgpu::PollType::wait_indefinitely())
                .expect("GPU не завершил работу");
            self.hzb.collect(&self.device);
            readback.get_mapped_range(..).unwrap().to_vec()
        }
    }

    /// Отсечение по глубине не меняет кадр: у земли, сверху и в пещере кадры с отсечением и
    /// без совпадают до пикселя, а в пещере дальний рельеф действительно отсекается.
    #[test]
    fn occlusion_culling_keeps_the_image() {
        use crate::world::generation::TerrainGenerator;

        let Some((device, queue)) = headless_device() else {
            eprintln!("GPU недоступен — тест пропущен");
            return;
        };
        let mut renderer = Renderer::headless(device, queue, 512, 288);
        if renderer.chunk_pool.indirect_buffers().is_none() {
            eprintln!("нет multi-draw — отсечения нет");
            return;
        }
        let generator = TerrainGenerator::new(42);
        let radius = 10;
        let world = load_preview_world(
            &mut renderer,
            &generator,
            glam::IVec2::ZERO,
            radius,
            true,
            &[],
        );
        let edge = (radius as f32 - 1.75) * CHUNK_SIZE as f32;
        load_preview_lod(
            &mut renderer,
            &generator,
            glam::IVec2::ZERO,
            PREVIEW_RINGS,
            (edge, CHUNK_SIZE as f32 * 2.0),
            3,
        );
        renderer.set_view_distance(radius);
        renderer.set_fog_range(600.0, 2400.0);
        renderer.set_atmosphere(Atmosphere {
            sun_angle: 0.9,
            ..Atmosphere::default()
        });
        let ground = |x: i32, z: i32| generator.height(x, z) as f32;
        let cave = (crate::world::WORLD_MIN_Y + 8..generator.height(0, 0) - 20)
            .rev()
            .find(|&y| {
                let at = glam::IVec3::new(0, y, 0);
                !world.block(at).is_opaque() && !world.block(at + glam::IVec3::Y).is_opaque()
            })
            .map(|y| Vec3::new(0.5, y as f32 + 1.6, 0.5));
        let mut views = vec![
            (
                Vec3::new(0.5, ground(0, 0) + 1.7, 0.5),
                Vec3::new(300.0, ground(0, 0) - 10.0, -400.0),
            ),
            (
                Vec3::new(0.5, ground(0, 0) + 90.0, 0.5),
                Vec3::new(120.0, ground(0, 0), -160.0),
            ),
        ];
        views.extend(cave.map(|eye| (eye, eye + Vec3::new(20.0, -3.0, 14.0))));
        for (index, &(eye, target)) in views.iter().enumerate() {
            let camera = Camera::looking_at(eye, target);
            renderer.hzb.force(Some(false));
            let plain = renderer.render_to_pixels(&camera);
            renderer.hzb.force(Some(true));
            let culled = renderer.render_to_pixels(&camera);
            assert!(plain == culled, "вид {index}: кадр с отсечением отличается");
            if Some(index) == views.len().checked_sub(1).filter(|_| cave.is_some()) {
                let (total, hidden) = renderer.hzb.last_counters().expect("счётчики прочитаны");
                assert!(
                    total > 0 && hidden * 2 > total,
                    "в пещере LOD не отсечён: {hidden}/{total}"
                );
            }
        }
    }

    /// Кольца дальнего рельефа по умолчанию (как в игре).
    const PREVIEW_RINGS: lod::LodRings = lod::LodRings {
        first: 16,
        horizon: 256,
    };

    /// Плитки дальнего рельефа первых `levels` уровней колец `rings` вокруг столбца `center`
    /// (строятся параллельно) и граница с чанками, как в игре (`app::lod_blend`): край чанков
    /// `edge` и полоса перехода `blend` в блоках. Возвращает загруженные плитки.
    pub(super) fn load_preview_lod(
        renderer: &mut Renderer,
        generator: &crate::world::generation::TerrainGenerator,
        center: glam::IVec2,
        rings: lod::LodRings,
        (edge, blend): (f32, f32),
        levels: usize,
    ) -> Vec<LodTile> {
        let middle = (center.as_vec2() + 0.5) * CHUNK_SIZE as f32;
        renderer.set_lod_clip(middle, edge, blend);
        let inner = (edge - blend - CHUNK_SIZE as f32 / 2.0).max(0.0);
        let tiles: Vec<LodTile> = crate::streaming::tiles_around(center, inner, rings)
            .into_iter()
            .filter(|tile| (tile.level as usize) < levels)
            .collect();
        let threads = std::thread::available_parallelism().map_or(4, |count| count.get());
        let meshes: Vec<(LodTile, LodMesh)> = std::thread::scope(|scope| {
            tiles
                .chunks(tiles.len().div_ceil(threads).max(1))
                .map(|part| {
                    scope.spawn(move || {
                        part.iter()
                            .map(|&tile| (tile, lod::build_tile(generator, tile)))
                            .collect::<Vec<_>>()
                    })
                })
                .collect::<Vec<_>>()
                .into_iter()
                .flat_map(|handle| handle.join().unwrap())
                .collect()
        });
        for (tile, mesh) in &meshes {
            renderer.upload_lod_tile(*tile, mesh);
        }
        tiles
    }

    /// Граница чанков и LOD превью: чанки в квадрате `radius` столбцов, полоса в два чанка.
    fn preview_lod_edge(radius: i32) -> (f32, f32) {
        (
            (radius as f32 - 1.75) * CHUNK_SIZE as f32,
            2.0 * CHUNK_SIZE as f32,
        )
    }

    /// `f` для каждого элемента в потоках по числу ядер; порядок результатов — как у `items`.
    pub(super) fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let f = &f;
        std::thread::scope(|scope| {
            let handles: Vec<_> = items
                .chunks(items.len().div_ceil(threads).max(1))
                .map(|part| scope.spawn(move || part.iter().map(f).collect::<Vec<_>>()))
                .collect();
            handles
                .into_iter()
                .flat_map(|handle| handle.join().unwrap())
                .collect()
        })
    }

    /// Мир превью: столбцы в квадрате `radius` вокруг `center` (`round` — в круге, как
    /// загружает игра) — генерация, свет и меши в потоках; на GPU — меши всех столбцов,
    /// кроме крайних.
    pub(super) fn load_preview_world(
        renderer: &mut Renderer,
        generator: &crate::world::generation::TerrainGenerator,
        center: glam::IVec2,
        radius: i32,
        round: bool,
        edits: &[(glam::IVec3, crate::world::block::BlockId)],
    ) -> crate::world::World {
        use crate::world::{
            World,
            lighting::{LightRegion, compute_column_light},
            meshing::{NeighborhoodSnapshot, build_chunk_mesh},
            visibility::ChunkVisibility,
        };

        // Круг на столбец шире: у крайних столбцов внутри круга есть соседи для света.
        let within = |offset: glam::IVec2, radius: i32| {
            if round {
                offset.length_squared() <= radius * radius
            } else {
                offset.abs().max_element() <= radius
            }
        };
        let columns: Vec<glam::IVec2> = (-radius - 1..=radius + 1)
            .flat_map(|z| (-radius - 1..=radius + 1).map(move |x| glam::IVec2::new(x, z)))
            .filter(|&offset| within(offset, radius + i32::from(round)))
            .map(|offset| center + offset)
            .collect();
        let generated = par_map(&columns, |column| {
            generator.generate_column(column.x, column.y)
        });
        let mut world = World::default();
        for (pos, chunk) in generated.into_iter().flatten() {
            world.insert_chunk(pos, chunk);
        }
        for &(pos, block) in edits {
            world.set_block(pos, block);
        }
        let inner: Vec<glam::IVec2> = columns
            .iter()
            .copied()
            .filter(|column| {
                let offset = *column - center;
                if round {
                    within(offset, radius)
                } else {
                    offset.abs().max_element() < radius
                }
            })
            .collect();
        let lights = par_map(&inner, |&column| {
            compute_column_light(&LightRegion::gather(&world, column))
        });
        for (&column, light) in inner.iter().zip(lights) {
            world.set_column_light(column, light);
        }
        // Меши — порциями: все сразу заняли бы гигабайты памяти при большой дальности.
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        for part in inner.chunks(threads * 8) {
            let meshes = par_map(part, |&column| {
                let light = world.column_light(column).unwrap().clone();
                (crate::world::MIN_CHUNK_Y..crate::world::MAX_CHUNK_Y)
                    .filter_map(|cy| {
                        let pos = ChunkPos(glam::IVec3::new(column.x, cy, column.y));
                        let chunk = world.chunk(pos)?;
                        let visibility = ChunkVisibility::of(chunk);
                        let snapshot = NeighborhoodSnapshot::gather(&world, pos, light.clone());
                        let neighborhood = snapshot.build();
                        let mut mesh = build_chunk_mesh(&neighborhood);
                        mesh.decor =
                            crate::world::meshing::build_decor(&neighborhood, pos.origin());
                        mesh.visibility = visibility;
                        Some((pos, mesh))
                    })
                    .collect::<Vec<_>>()
            });
            for (pos, mesh) in meshes.into_iter().flatten() {
                renderer.upload_chunk_mesh(pos, &mesh, true);
            }
        }
        world
    }

    /// Пейзаж вокруг точки `LANDSCAPE=x,z` (по умолчанию — горы у начала мира; камера ближе
    /// или дальше — `LANDSCAPE_DISTANCE`, например `0.15`): вид сверху
    /// наискосок на рельеф с дальностью 16 столбцов и дальним рельефом за ней →
    /// `target/landscape-preview.png`. `cargo test --release landscape_preview -- --ignored`.
    #[test]
    #[ignore]
    fn landscape_preview() {
        use crate::world::generation::TerrainGenerator;

        let Some((device, queue)) = headless_device() else {
            eprintln!("GPU недоступен — превью не построено");
            return;
        };
        let (width, height) = (1280, 720);
        let mut renderer = Renderer::headless(device, queue, width, height);
        let target = std::env::var("LANDSCAPE")
            .ok()
            .and_then(|value| {
                let (x, z) = value.split_once(',')?;
                Some(glam::IVec2::new(
                    x.trim().parse().ok()?,
                    z.trim().parse().ok()?,
                ))
            })
            .unwrap_or(glam::IVec2::new(224, 1024));
        let generator = TerrainGenerator::new(42);
        let center = target.div_euclid(glam::IVec2::splat(CHUNK_SIZE as i32));
        let radius = 16;
        load_preview_world(&mut renderer, &generator, center, radius, false, &[]);
        load_preview_lod(
            &mut renderer,
            &generator,
            center,
            PREVIEW_RINGS,
            preview_lod_edge(radius),
            lod::MAX_LEVELS,
        );
        // Туман как в игре: до края дальнего рельефа (app.rs, `apply_lod`).
        let fog_end = (PREVIEW_RINGS.horizon * CHUNK_SIZE as i32) as f32 * 0.95;
        renderer.set_fog_range(fog_end * 0.25, fog_end);
        let side = TINT_MAP_SIZE as i32 * TINT_TEXEL;
        let tint_origin = target - glam::IVec2::splat(side / 2);
        let pixels = generator.foliage_tint_map(tint_origin, TINT_MAP_SIZE, TINT_TEXEL, TINT_SCALE);
        renderer.set_biome_tint(tint_origin, &pixels);
        // `LANDSCAPE_SUN` — угол солнца (0 — восход, π/2 — полдень).
        let sun_angle = std::env::var("LANDSCAPE_SUN")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0.9);
        renderer.set_atmosphere(Atmosphere {
            sun_angle,
            ..Atmosphere::default()
        });

        // `LANDSCAPE_DISTANCE` — во сколько раз ближе или дальше обычного стоит камера.
        let distance: f32 = std::env::var("LANDSCAPE_DISTANCE")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(1.0);
        let ground = generator.height(target.x, target.y) as f32;
        let (eye_x, eye_z) = (
            target.x + (200.0 * distance) as i32,
            target.y + (260.0 * distance) as i32,
        );
        let eye_ground = generator.height(eye_x, eye_z).max(ground as i32) as f32;
        // Под облаками (192), если рельеф позволяет.
        let eye_height = (eye_ground + 70.0 * distance)
            .min(185.0)
            .max(eye_ground + 6.0);
        let eye = Vec3::new(eye_x as f32, eye_height, eye_z as f32);
        let mut camera =
            Camera::looking_at(eye, Vec3::new(target.x as f32, ground, target.y as f32));
        camera.z_far = fog_end * 1.5;
        let pixels = renderer.render_to_pixels(&camera);
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/landscape-preview.png");
        std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
        println!("пейзаж: {}", path.display());
    }

    /// Все породы деревьев в ряд на ровной траве → `target/trees-preview-1.png`, `-2.png`.
    /// `cargo test --release trees_preview -- --ignored`.
    #[test]
    #[ignore]
    fn trees_preview() {
        use crate::world::{
            World,
            block::BlockId,
            lighting::{LightRegion, compute_column_light},
            meshing::{NeighborhoodSnapshot, build_chunk_mesh},
        };

        let Some((device, queue)) = headless_device() else {
            eprintln!("GPU недоступен — превью не построено");
            return;
        };
        let (width, height) = (1600, 800);
        let mut renderer = Renderer::headless(device, queue, width, height);
        let mut world = World::default();
        for z in -24..24 {
            for x in -24..184 {
                for y in 60..64 {
                    world.set_block(glam::IVec3::new(x, y, z), BlockId::DIRT);
                }
                world.set_block(glam::IVec3::new(x, 64, z), BlockId::GRASS);
            }
        }
        for (pos, block) in crate::world::generation::tree_gallery(glam::IVec3::new(0, 65, 0)) {
            let leaves = block.def().waves;
            if !leaves || world.block(pos) == BlockId::AIR {
                world.set_block(pos, block);
            }
        }
        for cz in -2..=1 {
            for cx in -2..=11 {
                let column = glam::IVec2::new(cx, cz);
                let light = compute_column_light(&LightRegion::gather(&world, column));
                world.set_column_light(column, light);
            }
        }
        for cz in -1..=0 {
            for cx in -1..=10 {
                let column = glam::IVec2::new(cx, cz);
                let light = world.column_light(column).unwrap().clone();
                for cy in 3..6 {
                    let pos = ChunkPos(glam::IVec3::new(cx, cy, cz));
                    if world.chunk(pos).is_some() {
                        let snapshot = NeighborhoodSnapshot::gather(&world, pos, light.clone());
                        renderer.upload_chunk_mesh(
                            pos,
                            &build_chunk_mesh(&snapshot.build()),
                            false,
                        );
                    }
                }
            }
        }
        // Без дальнего рельефа: чанки видны до тумана.
        renderer.set_lod_clip(glam::Vec2::new(80.0, 0.0), 1000.0, 32.0);
        renderer.set_fog_range(300.0, 620.0);
        renderer.set_atmosphere(Atmosphere {
            sun_angle: 1.1,
            ..Atmosphere::default()
        });
        // Два кадра: первые пять пород и остальные.
        for (half, center) in [(1, 32.0), (2, 112.0)] {
            let camera =
                Camera::looking_at(Vec3::new(center, 78.0, 38.0), Vec3::new(center, 72.0, 0.0));
            let pixels = renderer.render_to_pixels(&camera);
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("target/trees-preview-{half}.png"));
            std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
            println!("деревья: {}", path.display());
        }
    }

    /// Все шаблоны построек в ряд на ровной траве — так же, как их ставит генерация, —
    /// → `target/structures-preview.png`. `cargo test --release structures_preview -- --ignored`.
    #[test]
    #[ignore]
    fn structures_preview() {
        use crate::world::{
            block::BlockId,
            generation::{
                BlockAccess, STRUCTURE_KINDS, Siting, TerrainGenerator, WorldOptions,
                build_structure,
            },
            structure::Rotation,
        };

        /// Правки поверх плоского мира: трава на 64, ниже — земля.
        struct Edits(std::collections::HashMap<glam::IVec3, BlockId>);
        impl BlockAccess for Edits {
            fn get(&self, pos: glam::IVec3) -> Option<BlockId> {
                let flat = match pos.y {
                    65.. => BlockId::AIR,
                    64 => BlockId::GRASS,
                    _ => BlockId::DIRT,
                };
                Some(self.0.get(&pos).copied().unwrap_or(flat))
            }
            fn set(&mut self, pos: glam::IVec3, block: BlockId) {
                self.0.insert(pos, block);
            }
        }

        let Some((device, queue)) = headless_device() else {
            eprintln!("GPU недоступен — превью не построено");
            return;
        };
        let (width, height) = (1600, 800);
        let mut renderer = Renderer::headless(device, queue, width, height);
        let options = WorldOptions {
            flat: true,
            dev: false,
        };
        let flat = TerrainGenerator::with_options(1, options);
        let templates = TerrainGenerator::new(1);
        let mut edits = Edits(std::collections::HashMap::new());
        let mut x = 0;
        for (kind, def) in STRUCTURE_KINDS.iter().enumerate() {
            let template = templates.structure_template(kind, Rotation(0));
            let size = template.size();
            // Подземелье — тоже на траве: превью показывает шаблон, а не место.
            let origin = glam::IVec3::new(x, 64 - template.ground, -size.z / 2);
            let columns = (glam::IVec2::splat(-1000), glam::IVec2::splat(1000));
            let siting = Siting::Surface { max_drop: 0 };
            build_structure(template, siting, def.foundation, origin, columns, &mut edits);
            x += size.x + 4;
        }
        let edits: Vec<_> = edits.0.into_iter().collect();
        let center = x / 2;
        load_preview_world(
            &mut renderer,
            &flat,
            glam::IVec2::new(center / 16, 0),
            4,
            false,
            &edits,
        );
        let center = center as f32;
        // Без дальнего рельефа: чанки видны до тумана.
        renderer.set_lod_clip(glam::Vec2::new(center, 0.0), 1000.0, 32.0);
        renderer.set_fog_range(300.0, 620.0);
        renderer.set_atmosphere(Atmosphere {
            sun_angle: 1.1,
            ..Atmosphere::default()
        });
        let camera =
            Camera::looking_at(Vec3::new(center, 76.0, 24.0), Vec3::new(center, 67.0, 0.0));
        let pixels = renderer.render_to_pixels(&camera);
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/structures-preview.png");
        std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
        println!("постройки: {}", path.display());
    }

    /// Превью мира без запуска игры: генерация, свет и меши синхронно, кадр — настоящим
    /// рендерером в `target/world-preview.png`. Запуск: `cargo test world_preview -- --ignored`.
    #[test]
    #[ignore]
    fn world_preview() {
        use crate::world::generation::TerrainGenerator;

        let Some((device, queue)) = headless_device() else {
            eprintln!("GPU недоступен — превью не построено");
            return;
        };
        let (width, height) = (1280, 720);
        let mut renderer = Renderer::headless(device, queue, width, height);
        // `PREVIEW_RENDER_SCALE=0.7` — превью с уменьшенным разрешением 3D.
        if let Some(scale) = std::env::var("PREVIEW_RENDER_SCALE")
            .ok()
            .and_then(|scale| scale.parse().ok())
        {
            renderer.set_render_scale(scale);
        }

        let radius = 8;
        let generator = TerrainGenerator::new(42);
        // Ночная сцена шестого кадра: лавовая яма, факелы и горящая печь в стороне от остальных.
        use crate::world::block::BlockId;
        let sea = crate::world::generation::SEA_LEVEL;
        let camp = (0..40)
            .map(|step| glam::IVec2::new(-90 + step * 4, -90))
            .find(|column| generator.height(column.x, column.y) > sea + 3)
            .unwrap_or(glam::IVec2::new(-60, -60));
        let camp_ground = generator.height(camp.x, camp.y);
        let mut edits = Vec::new();
        for z in -10..=10 {
            for x in -10..=10 {
                // Площадка на уровне земли: над ней воздух, под ней камень.
                let column = camp + glam::IVec2::new(x, z);
                for y in camp_ground + 1..camp_ground + 12 {
                    edits.push((glam::IVec3::new(column.x, y, column.y), BlockId::AIR));
                }
                let pit = x.abs() <= 1 && (0..=2).contains(&z);
                let top = if pit { BlockId::LAVA } else { BlockId::STONE };
                edits.push((glam::IVec3::new(column.x, camp_ground, column.y), top));
            }
        }
        for (x, z, block) in [
            (-3, -1, BlockId::TORCH),
            (3, -1, BlockId::TORCH),
            (0, -3, BlockId::TORCH),
            (-2, 3, BlockId::FURNACE_LIT),
            (3, 3, BlockId::CAMPFIRE),
        ] {
            let pos = glam::IVec3::new(camp.x + x, camp_ground + 1, camp.y + z);
            edits.push((pos, block));
        }
        // Постройка тринадцатого кадра на своей площадке у центра (у ночной площадки чанки
        // уже растворяются в дальнем рельефе): стена из досок с закрытой и открытой дверью,
        // лестница на стене, забор с углом.
        // Суша не дальше ~45 блоков от центра: дальше чанки переходят в дальний рельеф.
        let yard = (-40..=0)
            .flat_map(|z| (-40..=0).map(move |x| glam::IVec2::new(x, z)))
            .filter(|column| generator.height(column.x, column.y) > sea + 3)
            .min_by_key(|column| (*column - glam::IVec2::new(-25, -25)).length_squared())
            .unwrap_or(glam::IVec2::new(-25, -25));
        let yard_ground = generator.height(yard.x, yard.y);
        {
            use crate::world::block::Facing;
            let at = |x: i32, y: i32, z: i32| {
                glam::IVec3::new(yard.x + x, yard_ground + 1 + y, yard.y + z)
            };
            for z in -10..=4 {
                for x in -8..=8 {
                    for y in 0..12 {
                        edits.push((at(x, y, z), BlockId::AIR));
                    }
                    edits.push((at(x, -1, z), BlockId::GRASS));
                }
            }
            for x in -7..=7 {
                for y in 0..4 {
                    edits.push((at(x, y, -8), BlockId::PLANKS));
                }
            }
            for (x, open) in [(0, false), (3, true)] {
                edits.push((at(x, 0, -8), BlockId::door(false, Facing::North, open)));
                edits.push((at(x, 1, -8), BlockId::door(true, Facing::North, open)));
            }
            for y in 0..4 {
                edits.push((at(-4, y, -7), BlockId::ladder(Facing::South)));
            }
            for x in 2..=6 {
                edits.push((at(x, 0, -5), BlockId::FENCE));
            }
            edits.push((at(6, 0, -6), BlockId::FENCE));
            edits.push((at(6, 0, -7), BlockId::FENCE));
            // Декоративные блоки у стены: полка, бочка, люки, фонари, цепь под навесом.
            edits.push((at(-6, 0, -7), BlockId::BOOKSHELF));
            edits.push((at(-6, 1, -7), BlockId::BOOKSHELF));
            edits.push((at(-5, 0, -7), BlockId::BARREL));
            edits.push((at(-2, 0, -6), BlockId::trapdoor(Facing::North, false)));
            edits.push((at(-1, 0, -6), BlockId::trapdoor(Facing::North, true)));
            edits.push((at(4, 1, -5), BlockId::LANTERN));
            edits.push((at(-3, 3, -7), BlockId::PLANKS));
            edits.push((at(-3, 2, -7), BlockId::CHAIN));
            edits.push((at(-3, 1, -7), BlockId::LANTERN_HANGING));
            // Окно 3 × 2 из стекла — без рамок между стёклами.
            for x in 4..=6 {
                for y in 1..=2 {
                    edits.push((at(x, y, -8), BlockId::GLASS));
                }
            }
        }
        let world = load_preview_world(
            &mut renderer,
            &generator,
            glam::IVec2::ZERO,
            radius,
            false,
            &edits,
        );

        // Дальний рельеф — ближние уровни (до километра).
        load_preview_lod(
            &mut renderer,
            &generator,
            glam::IVec2::ZERO,
            PREVIEW_RINGS,
            preview_lod_edge(radius),
            3,
        );

        let ground = generator.height(8, 8) as f32;
        // Камера смотрит на берег и мобов на нём, за ними — дальний рельеф.
        let mut camera = Camera::looking_at(
            Vec3::new(10.0, ground + 6.0, 12.0),
            Vec3::new(40.0, ground - 2.0, -30.0),
        );
        camera.z_far = 1500.0;
        renderer.set_fog_range(300.0, 620.0);
        // Солнце после полудня: тени длинные и видны.
        renderer.set_atmosphere(Atmosphere {
            sun_angle: 2.35,
            ..Atmosphere::default()
        });

        // Мобы перед камерой: проверка моделей.
        use crate::simulation::mobs::{Mob, MobKind};
        let mut boxes = Vec::new();
        for (index, kind) in [MobKind::Pig, MobKind::Sheep, MobKind::Cow, MobKind::Zombie]
            .into_iter()
            .enumerate()
        {
            // В 7 блоках перед камерой, цепочкой вправо по берегу.
            let side = 2.0 + index as f32 * 1.8;
            let (x, z) = (
                10.0 + 0.58 * 7.0 + 0.81 * side,
                12.0 - 0.81 * 7.0 + 0.58 * side,
            );
            let ground = generator
                .height(x.floor() as i32, z.floor() as i32)
                .max(crate::world::generation::SEA_LEVEL);
            let mut mob = Mob::new(kind, Vec3::new(x, ground as f32 + 1.0, z));
            mob.yaw = -2.0;
            mob.walk_phase = 0.6;
            // Овца и корова на месте пасутся (голова опущена), остальные смотрят вперёд.
            let idle = crate::mob_models::Idle {
                time: 7.0,
                still: 5.0,
            };
            crate::mob_models::mob_boxes(&mob.view(), 1.0, idle, &mut boxes);
        }
        renderer.set_models(boxes);
        let pixels = renderer.render_to_pixels(&camera);

        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/world-preview.png");
        std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
        println!("превью: {}", path.display());

        // Второй кадр: лес сбоку при утреннем солнце — видны тени крон на траве.
        renderer.set_models(Vec::new());
        renderer.set_atmosphere(Atmosphere {
            sun_angle: 0.6,
            ..Atmosphere::default()
        });
        let forest = generator.height(60, 20) as f32;
        let camera = Camera::looking_at(
            Vec3::new(38.0, forest + 14.0, 48.0),
            Vec3::new(64.0, forest, 14.0),
        );
        let pixels = renderer.render_to_pixels(&camera);
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/world-preview-2.png");
        std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
        println!("превью: {}", path.display());

        // Третий кадр: закат над океаном, камера смотрит на солнце — небо, зарево, блики.
        let sun_angle = std::f32::consts::PI - 0.12;
        let daylight = 0.75;
        renderer.set_atmosphere(Atmosphere {
            sun_angle,
            daylight,
            sky_color: [0.55, 0.45, 0.45],
            ..Atmosphere::default()
        });
        let camera = Camera::looking_at(
            Vec3::new(10.0, ground + 4.0, 12.0),
            Vec3::new(10.0, ground + 4.0, 12.0)
                + sun_direction(sun_angle) * Vec3::new(1.0, 0.4, 1.0),
        );
        let pixels = renderer.render_to_pixels(&camera);
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/world-preview-3.png");
        std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
        println!("превью: {}", path.display());

        // Четвёртый кадр: склон вблизи — полублоки рельефа, деревья, трава на полублоках.
        renderer.set_atmosphere(Atmosphere {
            sun_angle: 0.9,
            ..Atmosphere::default()
        });
        let slope = generator.height(30, 30) as f32;
        let camera = Camera::looking_at(
            Vec3::new(22.0, slope + 5.0, 40.0),
            Vec3::new(38.0, slope - 1.0, 22.0),
        );
        let pixels = renderer.render_to_pixels(&camera);
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/world-preview-4.png");
        std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
        println!("превью: {}", path.display());

        // Тринадцатый кадр (снят после четвёртого, при том же солнце): у постройки на площадке —
        // двери, лестница, забор.
        let ground = yard_ground as f32;
        let pixels = renderer.render_to_pixels(&Camera::looking_at(
            Vec3::new(yard.x as f32 + 1.5, ground + 3.2, yard.y as f32 + 1.0),
            Vec3::new(yard.x as f32 + 0.5, ground + 1.5, yard.y as f32 - 8.0),
        ));
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/world-preview-13.png");
        std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
        println!("превью: {}", path.display());

        // Четырнадцатый и пятнадцатый кадры там же: кирка и блок в руке, перед камерой —
        // другой игрок с мечом посреди замаха.
        let camera = Camera::looking_at(
            Vec3::new(yard.x as f32 + 1.5, ground + 1.62, yard.y as f32 + 1.0),
            Vec3::new(yard.x as f32 + 0.5, ground + 1.0, yard.y as f32 - 8.0),
        );
        let other = crate::net::protocol::PlayerView {
            id: 2,
            position: Vec3::new(yard.x as f32 - 1.0, ground + 1.0, yard.y as f32 - 2.5),
            yaw: 2.6,
            pitch: 0.2,
            sleeping: false,
            walk_phase: 0.0,
            mining: None,
            held: Some(crate::items::ItemId::tool(
                crate::items::ToolKind::Sword,
                crate::items::ToolTier::Iron,
            )),
            swings: 0,
            armor: [
                Some(crate::items::ItemId::armor(
                    crate::items::ArmorSlot::Head,
                    crate::items::ArmorTier::Iron,
                )),
                Some(crate::items::ItemId::armor(
                    crate::items::ArmorSlot::Chest,
                    crate::items::ArmorTier::Diamond,
                )),
                None,
                Some(crate::items::ItemId::armor(
                    crate::items::ArmorSlot::Feet,
                    crate::items::ArmorTier::Leather,
                )),
            ],
        };
        let mut boxes = Vec::new();
        crate::mob_models::player_boxes(&other, Some(0.35), 1.0, &mut boxes);
        renderer.set_models(boxes);
        let mut held = crate::mob_models::player_item(&other, Some(0.35), 1.0)
            .into_iter()
            .collect::<Vec<_>>();
        // Выпавшие предметы на траве перед камерой: блок, стопка блоков, инструмент, яблоко.
        for (index, (item, count)) in [
            (crate::items::ItemId::DIRT, 1),
            (crate::items::ItemId::STONE, 20),
            (
                crate::items::ItemId::tool(
                    crate::items::ToolKind::Axe,
                    crate::items::ToolTier::Diamond,
                ),
                1,
            ),
            (crate::items::ItemId::STICK, 3),
        ]
        .into_iter()
        .enumerate()
        {
            let view = crate::net::protocol::ItemView {
                id: index as u32,
                item,
                count,
                position: Vec3::new(
                    yard.x as f32 + 0.3 + index as f32 * 0.7,
                    ground + 1.13,
                    yard.y as f32 - 1.5,
                ),
                age: 0.4 * index as f32,
            };
            held.extend(crate::hand::dropped_item(&view, 1.0));
        }
        for (index, item) in [
            crate::items::ItemId::tool(crate::items::ToolKind::Pickaxe, crate::items::ToolTier::Iron),
            crate::items::ItemId::DIRT,
        ]
        .into_iter()
        .enumerate()
        {
            let mut hand = crate::hand::Hand::default();
            hand.update(1.0, Some(item), 0.0, false);
            hand.update(1.0, Some(item), 0.0, false);
            renderer.set_items(held.clone(), hand.draws(camera.position, camera.forward(), 1.0));
            let pixels = renderer.render_to_pixels(&camera);
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("target/world-preview-{}.png", 14 + index));
            std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
            println!("превью: {}", path.display());
        }
        renderer.set_items(Vec::new(), Vec::new());
        renderer.set_models(Vec::new());

        // Пятый кадр: открытый экран карты мира поверх игры.
        let view = crate::world::map::MapView {
            center: glam::IVec2::new(8, 8),
            scale: 4,
            size: MAP_SIZE,
        };
        renderer.set_map_image(&crate::world::map::render(&generator, view));
        let mut ui = renderer.ui_begin();
        renderer.set_map_rect(Some(crate::hud::map_rect(ui.size())));
        crate::hud::draw_preview(&mut ui, 5);
        renderer.set_ui(&ui);
        let pixels = renderer.render_to_pixels(&camera);
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/world-preview-5.png");
        std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
        println!("превью: {}", path.display());

        // Шестой кадр: ночь у лавовой ямы — светящиеся лава, факелы и печь.
        renderer.set_map_rect(None);
        renderer.set_ui(&renderer.ui_begin());
        renderer.set_atmosphere(Atmosphere {
            sky_color: [0.01, 0.015, 0.04],
            daylight: 0.2,
            sun_angle: std::f32::consts::PI + 1.2,
            // Факел в руке освещает площадку перед камерой.
            held_light: 14,
            ..Atmosphere::default()
        });
        let ground = camp_ground as f32;
        let camera = Camera::looking_at(
            Vec3::new(camp.x as f32 + 0.5, ground + 4.0, camp.y as f32 + 8.0),
            Vec3::new(camp.x as f32 + 0.5, ground, camp.y as f32),
        );
        // Частицы: дым факелов и печи, искры лавы, крошки только что разбитого блока.
        let mut particles = crate::simulation::particles::Particles::new(3);
        for step in 0..240 {
            if step == 228 {
                let broken = glam::IVec3::new(camp.x + 2, camp_ground, camp.y + 4);
                particles.break_block(broken, BlockId::STONE);
            }
            particles.update(&world, camera.position, 1.0 / 60.0);
        }
        renderer.set_particles(
            particles
                .list
                .iter()
                .map(|particle| {
                    // Как `State::brightness_at`: ночь, свет от блоков.
                    use crate::world::lighting;
                    let light = world.light_at(particle.position.floor().as_ivec3());
                    let sky = 0.8f32.powi(15 - lighting::sky_of(light) as i32) * 0.2;
                    let block = 0.8f32.powi(15 - lighting::block_of(light) as i32);
                    ParticleInstance::of(particle, sky.max(block).max(0.06))
                })
                .collect(),
        );
        let pixels = renderer.render_to_pixels(&camera);
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/world-preview-6.png");
        std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
        println!("превью: {}", path.display());

        // Седьмой кадр: тёмная стена выемки вдали от лавы — её освещает только факел в руке.
        renderer.set_particles(Vec::new());
        let camera = Camera::looking_at(
            Vec3::new(camp.x as f32 + 0.5, ground + 2.6, camp.y as f32 + 5.0),
            Vec3::new(camp.x as f32 + 0.5, ground + 2.0, camp.y as f32 + 11.0),
        );
        let pixels = renderer.render_to_pixels(&camera);
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/world-preview-7.png");
        std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
        println!("превью: {}", path.display());

        // Восьмой кадр: гроза над склоном четвёртого кадра — тучи, дождь, мокрая земля, молния.
        renderer.set_atmosphere(Atmosphere {
            sun_angle: 0.9,
            daylight: 0.4,
            sky_color: [0.16, 0.18, 0.21],
            haze_density: 0.6,
            overcast: 1.0,
            wetness: 1.0,
            rain: 1.0,
            ..Atmosphere::default()
        });
        let eye = Vec3::new(22.0, slope + 5.0, 40.0);
        let mut strips = Vec::new();
        for dz in -10..=10 {
            for dx in -10..=10 {
                let (x, z) = (eye.x as i32 + dx, eye.z as i32 + dz);
                let bottom = (generator.height(x, z) + 1) as f32;
                strips.push(WeatherStrip::column(
                    x,
                    z,
                    bottom.max(eye.y - 10.0),
                    eye.y + 12.0,
                    WeatherKind::Rain,
                    1.0,
                ));
            }
        }
        let strike = Vec3::new(70.0, generator.height(70, -10) as f32, -10.0);
        let mut point = strike + Vec3::Y * 110.0;
        for step in 0..22 {
            let next = if step == 21 {
                strike
            } else {
                Vec3::new(
                    strike.x + ((step * 7) % 5) as f32 - 2.0,
                    point.y - 5.0,
                    strike.z + ((step * 3) % 4) as f32 - 1.5,
                )
            };
            strips.push(WeatherStrip::bolt(point, next, 0.35, 1.0));
            point = next;
        }
        renderer.set_weather(strips);
        let camera = Camera::looking_at(eye, Vec3::new(38.0, slope - 1.0, 22.0));
        let pixels = renderer.render_to_pixels(&camera);
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/world-preview-8.png");
        std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
        println!("превью: {}", path.display());

        // Девятый кадр: вода у берега низко над ней — отражение холма, дно на мелководье,
        // пена у кромки.
        renderer.set_weather(Vec::new());
        renderer.set_atmosphere(Atmosphere {
            sun_angle: 1.1,
            ..Atmosphere::default()
        });
        let sea_level = crate::world::generation::SEA_LEVEL;
        let sea = sea_level as f32;
        // Точка над водой в загруженной области, откуда в 20–45 блоках виден берег.
        let (eye, land) = (-90..=90)
            .step_by(6)
            .flat_map(|z| (-90..=90).step_by(6).map(move |x| glam::IVec2::new(x, z)))
            .filter(|point| generator.height(point.x, point.y) < sea_level - 3)
            .find_map(|point| {
                (0..8).find_map(|direction| {
                    let angle = direction as f32 * std::f32::consts::FRAC_PI_4;
                    let step = glam::Vec2::new(angle.cos(), angle.sin());
                    (20..=45).find_map(|distance| {
                        let target = point.as_vec2() + step * distance as f32;
                        let height = generator.height(target.x as i32, target.y as i32);
                        (height > sea_level + 4).then_some((point, target.extend(height as f32)))
                    })
                })
            })
            .expect("в превью есть берег");
        let camera = Camera::looking_at(
            Vec3::new(eye.x as f32 + 0.5, sea + 2.0, eye.y as f32 + 0.5),
            Vec3::new(land.x, sea + 2.0 + (land.z - sea) * 0.3, land.y),
        );
        let pixels = renderer.render_to_pixels(&camera);
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/world-preview-9.png");
        std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
        println!("превью: {}", path.display());

        // Десятый кадр: ночное небо в холодном биоме — северное сияние, мерцающие звёзды и
        // падающая звезда (момент, когда она в середине полёта; камера смотрит на неё).
        let (time, head) = (0..20_000)
            .map(|step| f64::from(step) * 0.05)
            .find_map(|time| {
                sky::meteor(time).and_then(|(head, _, fade)| (fade > 0.4).then_some((time, head)))
            })
            .expect("падающая звезда за 1000 с");
        renderer.set_atmosphere(Atmosphere {
            sky_color: [0.012, 0.016, 0.04],
            daylight: 0.2,
            time,
            sun_angle: 4.6,
            aurora: 1.0,
            ..Atmosphere::default()
        });
        let eye = Vec3::new(0.0, 150.0, 0.0);
        let look = Vec3::new(head.x, head.y.min(0.35), head.z).normalize();
        let pixels = renderer.render_to_pixels(&Camera::looking_at(eye, eye + look));
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/world-preview-10.png");
        std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
        println!("превью: {}", path.display());

        // Одиннадцатый кадр: радуга после дождя — земля мокрая, тучи ушли, солнце низко за
        // спиной (на востоке), взгляд на запад.
        renderer.set_atmosphere(Atmosphere {
            sun_angle: 0.3,
            wetness: 0.9,
            ..Atmosphere::default()
        });
        let pixels =
            renderer.render_to_pixels(&Camera::looking_at(eye, eye + Vec3::new(-1.0, 0.25, -0.2)));
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/world-preview-11.png");
        std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
        println!("превью: {}", path.display());

        // Двенадцатый кадр: отладка — чанки разными цветами, каркас и границы чанков.
        renderer.set_atmosphere(Atmosphere::default());
        renderer.set_debug_view(DebugView::Chunks);
        renderer.set_wireframe(true);
        let low = Vec3::new(4.0, 110.0, 4.0);
        renderer.set_chunk_borders(Some(
            low.floor().as_ivec3().div_euclid(glam::IVec3::splat(16)),
        ));
        let pixels =
            renderer.render_to_pixels(&Camera::looking_at(low, low + Vec3::new(1.0, -0.8, 0.6)));
        renderer.set_debug_view(DebugView::Normal);
        renderer.set_wireframe(false);
        renderer.set_chunk_borders(None);
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/world-preview-12.png");
        std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
        println!("превью: {}", path.display());
    }

    /// Шейдеры компилируются только при запуске, поэтому их совместимость с раскладками вершин,
    /// uniform-структурой и привязками проверяется созданием всех пайплайнов на реальном устройстве.
    #[test]
    fn shaders_and_pipelines_pass_validation() {
        let Some((device, queue)) = headless_device() else {
            eprintln!("GPU недоступен — проверка пайплайнов пропущена");
            return;
        };
        let format = wgpu::TextureFormat::Bgra8UnormSrgb;

        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let block_textures = BlockTextures::new(&device, &queue);
        let pipelines = WorldPipelines::new(&device, &block_textures, format);
        let crosshair = Crosshair::new(&device, format);
        crosshair.resize(&queue, 1280, 800, 2.0);
        let _sky = SkyRenderer::new(&device, format);
        let _clouds = CloudLayer::new(&device, &pipelines.frame_layout, format);
        let mut items = ItemRenderer::new(
            &device,
            &pipelines.layout,
            format,
            block_textures.opaque_masks.clone(),
        );
        items.prepare(
            &device,
            &queue,
            &[ItemDraw {
                shape: ItemShape::Flat {
                    layer: TextureId::IronPickaxe.layer(),
                },
                transform: glam::Mat4::IDENTITY,
                brightness: 1.0,
            }],
            &[ItemDraw {
                shape: ItemShape::Solid { color: [200, 150, 120] },
                transform: glam::Mat4::IDENTITY,
                brightness: 1.0,
            }],
        );
        let mut cracks = CrackRenderer::new(&device, &pipelines.layout, format);
        cracks.prepare(
            &device,
            &queue,
            &[CrackBox {
                min: glam::Vec3::new(1.0, 2.0, 3.0),
                max: glam::Vec3::new(2.0, 2.5, 4.0),
                stage: 9,
            }],
        );
        let _weather = WeatherRenderer::new(&device, &pipelines.layout, format);
        let _particles = ParticleRenderer::new(&device, &pipelines.layout, format);
        let ssao_depth = DepthTexture::new(&device, 64, 64);
        let ssao = Ssao::new(&device, &ssao_depth.view, 64, 64);
        let mut ssao_encoder = device.create_command_encoder(&Default::default());
        ssao.encode(&mut ssao_encoder, None);
        let clouds = CloudVolume::new(&device, &queue, &ssao_depth.view, 64, 64);
        clouds.encode_march(&mut ssao_encoder);
        queue.submit([ssao_encoder.finish()]);
        let _models =
            ModelRenderer::new(&device, &pipelines.layout, &pipelines.shadow_layout, format);
        let _lod = LodRenderer::new(&device, &pipelines.layout, &pipelines.shadow_layout, format);
        let depth = DepthTexture::new(&device, 1280, 800);
        let _post = PostProcess::new(
            &device,
            &queue,
            format,
            &depth.view,
            (1280, 800),
            (1280, 800),
        );
        let _map = MapOverlay::new(&device, format);
        let mut outline = BlockOutline::new(&device, &pipelines.frame_layout, format);
        outline.set_target(&queue, Some(glam::IVec3::new(1, 2, 3)));
        let mut borders = ChunkBorders::new(&device, &pipelines.frame_layout, format);
        borders.set_chunk(&queue, Some(glam::IVec3::new(-1, 2, 3)));
        let mut ui = UiRenderer::new(&device, &queue, format, &block_textures);
        ui.resize(&queue, 1280, 800, 2.0);
        let mut frame = ui.begin();
        frame.text(1.0, 1.0, "FPS 60 кадр 16.6 мс", [1.0; 4]);
        frame.icon(1.0, 10.0, 16.0, 3);
        ui.upload(&device, &queue, &frame);
        let error = pollster::block_on(scope.pop());

        assert!(error.is_none(), "{error:?}");
    }

    /// Превью интерфейса без запуска игры: рисует экраны на GPU без окна и пишет
    /// `target/hud-preview-N.png` (инвентарь, палитра, пауза, игра).
    /// Запуск: `cargo test hud_preview -- --ignored`.
    #[test]
    #[ignore]
    fn hud_preview() {
        let Some((device, queue)) = headless_device() else {
            eprintln!("GPU недоступен — превью не построено");
            return;
        };
        // 10 и дальше — экраны главного меню.
        for variant in (0..7).filter(|&variant| variant != 5).chain(10..14) {
            render_hud_preview(&device, &queue, variant);
        }
    }

    fn render_hud_preview(device: &wgpu::Device, queue: &wgpu::Queue, variant: usize) {
        let (device, queue) = (device.clone(), queue.clone());
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        // Как окно 1280×800 на экране Retina: 2 физических пикселя на логический.
        // Ширина строки 2560 · 4 байта кратна 256, как требует копирование текстуры в буфер.
        let (width, height) = (2560, 1600);

        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hud-preview"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());

        let block_textures = BlockTextures::new(&device, &queue);
        let mut ui = UiRenderer::new(&device, &queue, format, &block_textures);
        ui.resize(&queue, width, height, 2.0);
        let mut frame = ui.begin();
        if variant >= 10 {
            crate::menu::draw_preview(&mut frame, variant - 10);
        } else {
            crate::hud::draw_preview(&mut frame, variant);
        }
        ui.upload(&device, &queue, &frame);

        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("hud-preview-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.35,
                            g: 0.65,
                            b: 0.90,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            ui.draw(&mut pass);
        }

        let bytes_per_row = width * 4;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hud-preview-readback"),
            size: (bytes_per_row * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);

        readback.map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("GPU не завершил работу");
        let pixels = readback.get_mapped_range(..).unwrap().to_vec();

        // Текст должен быть: заметная доля пикселей — белая.
        let white = pixels
            .chunks(4)
            .filter(|p| p[0] > 240 && p[1] > 240 && p[2] > 240)
            .count();
        assert!(white > 1000, "белых пикселей {white}");

        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("target/hud-preview-{variant}.png"));
        std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
        println!("превью: {}", path.display());
    }

    /// Минимальный кодировщик PNG для превью в тестах: RGBA 8 бит, deflate без сжатия.
    /// Сетка всех текстур блоков ×8 на шахматном фоне (видна прозрачность) —
    /// `target/textures-preview.png`. Запуск: `cargo test textures_preview -- --ignored`.
    #[test]
    #[ignore]
    fn textures_preview() {
        use crate::world::block::TextureId;

        const SIZE: u32 = 16;
        const ZOOM: u32 = 8;
        const COLUMNS: u32 = 7;
        let cell = SIZE * ZOOM + 4;
        let rows = (TextureId::ALL.len() as u32).div_ceil(COLUMNS);
        let (width, height) = (COLUMNS * cell, rows * cell);

        let mut pixels = vec![0u8; (width * height * 4) as usize];
        for y in 0..height {
            for x in 0..width {
                let light = ((x / 8 + y / 8) % 2) as u8 * 60 + 120;
                let i = ((y * width + x) * 4) as usize;
                pixels[i..i + 4].copy_from_slice(&[light, light, light, 255]);
            }
        }
        for (index, texture) in TextureId::ALL.into_iter().enumerate() {
            let texels = texture_pack::load(
                std::path::Path::new(texture_pack::TEXTURES_DIR),
                texture,
                SIZE,
            )
            .unwrap_or_else(|| placeholder_textures::generate(texture, SIZE));
            let (ox, oy) = (
                (index as u32 % COLUMNS) * cell,
                (index as u32 / COLUMNS) * cell,
            );
            for y in 0..SIZE * ZOOM {
                for x in 0..SIZE * ZOOM {
                    let t = (((y / ZOOM) * SIZE + x / ZOOM) * 4) as usize;
                    if texels[t + 3] == 0 {
                        continue;
                    }
                    let i = (((oy + y) * width + ox + x) * 4) as usize;
                    pixels[i..i + 3].copy_from_slice(&texels[t..t + 3]);
                }
            }
        }

        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/textures-preview.png");
        std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
        println!("{}", path.display());
    }

    mod png {
        pub fn encode_rgba(width: u32, height: u32, pixels: &[u8]) -> Vec<u8> {
            // Каждая строка изображения начинается с байта фильтра (0 — без фильтра).
            let mut raw = Vec::with_capacity(pixels.len() + height as usize);
            for row in pixels.chunks(width as usize * 4) {
                raw.push(0);
                raw.extend_from_slice(row);
            }

            // zlib: заголовок, блоки deflate «без сжатия» по 65535 байт, Adler-32.
            let mut zlib = vec![0x78, 0x01];
            let blocks: Vec<&[u8]> = raw.chunks(65535).collect();
            for (index, block) in blocks.iter().enumerate() {
                let last = index + 1 == blocks.len();
                zlib.push(last as u8);
                let length = block.len() as u16;
                zlib.extend_from_slice(&length.to_le_bytes());
                zlib.extend_from_slice(&(!length).to_le_bytes());
                zlib.extend_from_slice(block);
            }
            zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

            let mut header = Vec::new();
            header.extend_from_slice(&width.to_be_bytes());
            header.extend_from_slice(&height.to_be_bytes());
            // 8 бит на канал, RGBA, стандартные сжатие, фильтры и без чересстрочности.
            header.extend_from_slice(&[8, 6, 0, 0, 0]);

            let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
            chunk(&mut png, b"IHDR", &header);
            chunk(&mut png, b"IDAT", &zlib);
            chunk(&mut png, b"IEND", &[]);
            png
        }

        fn chunk(png: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
            png.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let start = png.len();
            png.extend_from_slice(kind);
            png.extend_from_slice(data);
            let crc = crc32(&png[start..]);
            png.extend_from_slice(&crc.to_be_bytes());
        }

        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc = !0u32;
            for &byte in bytes {
                crc ^= byte as u32;
                for _ in 0..8 {
                    crc = if crc & 1 == 1 {
                        (crc >> 1) ^ 0xedb8_8320
                    } else {
                        crc >> 1
                    };
                }
            }
            !crc
        }

        fn adler32(bytes: &[u8]) -> u32 {
            let (mut a, mut b) = (1u32, 0u32);
            for &byte in bytes {
                a = (a + byte as u32) % 65521;
                b = (b + a) % 65521;
            }
            (b << 16) | a
        }
    }
}
