mod atmosphere;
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
mod frame;
mod gi;
mod local_light;
mod gpu_timer;
mod hzb;
mod items;
mod map_view;
mod models;
mod occlusion;
mod outline;
mod palette;
mod particles;
mod material_maps;
mod metalfx;
mod placeholder_textures;
mod pipelines;
mod post;
mod ray_tracing;
mod reflection_rays;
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
pub use camera::Camera;
#[cfg(test)]
pub use texture::pixel_masks_from_pack;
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
    meshing::{
        BlockVertex, CUTOUT_PART, ChunkMesh, DECOR_DISTANCE, DETAIL_PART, OPAQUE_PARTS, SIDE_ORDER,
    },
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
use pipelines::{
    ChunkDraws, PipelinePair, WorldPipelines, block_vertex_layout, chunk_instance_layout,
    frame_bind_group,
};
use post::{GradeInput, HDR_FORMAT, PostProcess};
use shadows::{CASCADE_COUNT, CASCADE_RADII, RING_CASCADE, SHADOW_TILES_FROM, ShadowMap};
use sky::SkyRenderer;
use ssao::Ssao;
use terrain_lod::{LodFrame, LodRenderer};
use texture::{BlockTextures, DEPTH_FORMAT, DepthTexture};
use ui::UiRenderer;
pub use ui::{Color, UiBuilder};
use water::SceneCopy;
use weather::WeatherRenderer;
pub use weather::{WeatherKind, WeatherStrip};

const SHADER: &str = concat!(
    include_str!("../../shaders/atmosphere.wgsl"),
    include_str!("../../shaders/frame.wgsl"),
    include_str!("../../shaders/block.wgsl"),
    include_str!("../../shaders/shadow.wgsl"),
    include_str!("../../shaders/surface.wgsl"),
    include_str!("../../shaders/water.wgsl"),
    include_str!("../../shaders/volume.wgsl"),
    include_str!("../../shaders/voxel_trace.wgsl")
);
/// Шейдер мира с проходом лучей отражения воды по TLAS (`cs_reflection_rays`,
/// `reflection_rays.rs`); директива `enable` — в начале модуля.
const RAYS_SHADER: &str = concat!(
    "enable wgpu_ray_query;\n",
    include_str!("../../shaders/atmosphere.wgsl"),
    include_str!("../../shaders/frame.wgsl"),
    include_str!("../../shaders/block.wgsl"),
    include_str!("../../shaders/shadow.wgsl"),
    include_str!("../../shaders/surface.wgsl"),
    include_str!("../../shaders/water.wgsl"),
    include_str!("../../shaders/volume.wgsl"),
    include_str!("../../shaders/voxel_trace.wgsl"),
    include_str!("../../shaders/water_rays.wgsl"),
    include_str!("../../shaders/rt_mesh.wgsl")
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
    /// На сколько уровней свет в руке слабеет за блок: 1 — как у блоков, у фонаря меньше —
    /// он светит дальше факела.
    pub held_falloff: f32,
    /// Облачность непогоды (0 — ясно, 1 — ливень): гасит прямой свет, солнце и звёзды,
    /// сгущает облака.
    pub overcast: f32,
    /// Насколько намокли открытые небу поверхности (0..1): темнее и с бликами.
    pub wetness: f32,
    /// Сила дождя у игрока (0..1): круги от капель на воде.
    pub rain: f32,
    /// Северное сияние ночью (0..1): в холодных биомах (`Biome::aurora`).
    pub aurora: f32,
    /// Туманное утро (0..1): густой туман в низинах сверх обычного рассветного.
    pub mist: f32,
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
            held_falloff: 1.0,
            overcast: 0.0,
            wetness: 0.0,
            rain: 0.0,
            aurora: 0.0,
            mist: 0.0,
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

/// Данные кадра для шейдера блоков. Раскладка совпадает со структурой `Frame` в `frame.wgsl`.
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
    /// x = 1 — карты материалов включены (рельеф пикселей, `material_maps`).
    materials: [f32; 4],
    /// x — GI рассчитано, y — дальность эффекта в блоках.
    gi: [f32; 4],
    /// x — отражения воды (`RenderQuality::reflections`, 2 — только при готовой сетке, 3 —
    /// только с пайплайном воды с лучами), yzw — угол объёма сетки блоков в блоках
    /// (`water.wgsl`).
    reflections: [f32; 4],
    /// Объёмный свет (`volume.wgsl`): x — сила прямого света (0 — выключен), y — плотность
    /// на блок, z — шагов, w — дальность в блоках.
    volume: [f32; 4],
    /// x = 1 — тени от факелов посчитаны (`local_light.wgsl`, читает `local_light_at`).
    local_light: [f32; 4],
    /// Небо по направлению (atmosphere.wgsl): туман, дымка, отражения.
    sky: atmosphere::SkyLook,
    /// Дымка (`atmosphere::haze`): плотность воздуха и тумана низин, его основание и спад.
    haze: [f32; 4],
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
    /// Карты материалов: гладкость — красный, высота пикселя — зелёный.
    Materials,
}

impl DebugView {
    const ALL: [Self; 8] = [
        Self::Normal,
        Self::Normals,
        Self::Occlusion,
        Self::SkyLight,
        Self::BlockLight,
        Self::Lighting,
        Self::Materials,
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
            Self::Materials => "материалы",
        }
    }
}

/// Текстуры, которые светятся сами: не темнеют ночью, а их яркие пиксели (огонь, лава)
/// выходят за порог свечения bloom.
const EMISSIVE_TEXTURES: [TextureId; 9] = [
    TextureId::Lava,
    TextureId::Torch,
    TextureId::FurnaceFrontLit,
    TextureId::CampfireFlame,
    TextureId::Lantern,
    TextureId::GlowMark,
    TextureId::CaveVineBerries,
    TextureId::AmethystCluster,
    TextureId::GlowMushroom,
];

/// Направление на солнце: дуга с восхода на +X через зенит, с наклоном по Z, чтобы тени
/// не шли строго вдоль осей блоков. Общее для неба и прямого света.
fn sun_direction(sun_angle: f32) -> Vec3 {
    Vec3::new(sun_angle.cos(), sun_angle.sin(), 0.35).normalize()
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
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
    let sky_tint = normalized(Vec3::ONE.lerp(normalized(sky).min(Vec3::splat(2.5)), 0.4));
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
    if sun.y > 0.0 {
        // От багрового у горизонта через золотой час к тёплому белому полудню.
        let sunset = Vec3::new(1.05, 0.42, 0.16);
        let golden = Vec3::new(1.2, 0.80, 0.46);
        let noon = Vec3::new(1.16, 1.08, 0.94);
        let color = sunset
            .lerp(golden, smoothstep(0.02, 0.25, sun.y))
            .lerp(noon, smoothstep(0.22, 0.65, sun.y));
        (sun, smoothstep(0.0, 0.12, sun.y), color)
    } else {
        let moon = -sun;
        (
            moon,
            smoothstep(0.0, 0.15, moon.y) * 0.35,
            Vec3::new(0.50, 0.66, 1.0) * 0.5,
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
    /// у части граней чанка, вырезанное (оно рисуется с обеих сторон) и стенки пластин.
    fn sides_seen_from(&self, eye: Vec3) -> u32 {
        let min = self.origin;
        let max = self.origin + Vec3::splat(CHUNK_SIZE as f32);
        SIDE_ORDER
            .iter()
            .enumerate()
            .fold(1 << CUTOUT_PART | 1 << DETAIL_PART, |mask, (part, face)| {
                let seen = match face {
                    Face::PosX => eye.x > min.x,
                    Face::NegX => eye.x < max.x,
                    Face::PosY => eye.y > min.y,
                    Face::NegY => eye.y < max.y,
                    Face::PosZ => eye.z > min.z,
                    Face::NegZ => eye.z < max.z,
                };
                mask | (seen as u32) << part
            },
        )
    }

    /// Расстояние по горизонтали от точки (x, z) до ближайшей точки столбца чанка.
    fn horizontal_nearest(&self, point: glam::Vec2) -> f32 {
        let min = glam::Vec2::new(self.origin.x, self.origin.z);
        point.clamp(min, min + CHUNK_SIZE as f32).distance(point)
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

/// Все порции сплошных граней (без вырезанного и стенок пластин).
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

/// Качество кадра — всё, что меняют настройки графики. Собирает `Settings::render_quality`,
/// применяет `Renderer::set_quality`: новая настройка графики — поле здесь и строка там.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderQuality {
    /// Затенение углов (SSAO) и контактные тени; проход глубины также нужен GI.
    pub ssao: bool,
    /// Непрямое освещение: 0 — выкл, 1–3 — качество.
    pub gi: u32,
    /// Отражения воды: 0 — только небо, 1 — экранные (SSR), 2 — экранные и мир по сетке
    /// блоков вокруг камеры, 3 — экранные и мир аппаратными лучами по TLAS (без них — как 2).
    pub reflections: u32,
    /// Объёмный свет: 0 — выкл (экранные лучи `shafts`), 1–3 — качество (шаги и дальность).
    pub volumetric_light: u32,
    /// Тени от факелов и фонарей: 0 — выкл (свет блоков обходит стены), 1–3 — качество.
    pub local_shadows: u32,
    /// Лучи теней от факелов — аппаратные (`ray_tracing.rs`), если устройство умеет; иначе
    /// по сетке блоков.
    pub hardware_rays: bool,
    /// Апскейл кадра мира MetalFX вместо билинейного с повышением резкости (при доле
    /// разрешения 3D меньше 100 %), если устройство умеет.
    pub metalfx: bool,
    /// Объёмные облака с тенями на земле или плоский слой `clouds`.
    pub volumetric_clouds: bool,
    /// Цветокоррекция в финальном проходе (дизеринг работает всегда).
    pub color_grading: bool,
    /// Сглаживание краёв FXAA после тональной кривой (до интерфейса).
    pub antialiasing: bool,
    /// Растительность качается на ветру.
    pub wind: bool,
    /// Карты материалов: рельеф пикселей в прямом свете.
    pub materials: bool,
    /// Доля разрешения 3D (0.5–1, `set_render_scale`); `None` — «авто» по времени GPU.
    pub render_scale: Option<f32>,
    /// Сколько каскадов теней рисуется (0 — тени выключены, `CASCADE_COUNT` — все).
    pub shadow_cascades: usize,
}

impl Default for RenderQuality {
    fn default() -> Self {
        Self {
            ssao: true,
            gi: 0,
            reflections: 1,
            volumetric_light: 0,
            local_shadows: 0,
            hardware_rays: false,
            metalfx: false,
            volumetric_clouds: true,
            color_grading: true,
            antialiasing: false,
            wind: true,
            materials: true,
            render_scale: Some(1.0),
            shadow_cascades: CASCADE_COUNT,
        }
    }
}

impl RenderQuality {
    /// С какого радиуса дальний каскад теней берёт рельеф плитками (`SHADOW_TILES_FROM`):
    /// только когда он рисуется. Плитки под чанками заказывает приложение
    /// (`streaming::LodReach`), рендерер узнаёт радиус через `set_shadow_tiles`.
    pub fn shadow_tiles(&self) -> Option<f32> {
        (self.shadow_cascades > RING_CASCADE).then_some(SHADOW_TILES_FROM)
    }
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
    gi: gi::Gi,
    local_light: local_light::LocalLight,
    /// Структуры ускорения аппаратных лучей; `None` — устройство без ray query.
    ray_tracing: Option<ray_tracing::RayTracing>,
    /// Проход лучей отражения воды «Лучи».
    reflection_rays: reflection_rays::ReflectionRays,
    /// Командные буферы кадра, которые отправляются перед кодировщиком из `encode_frame`
    /// (кадр мира и апскейл MetalFX).
    frame_buffers: Vec<wgpu::CommandBuffer>,
    /// Отсечение перекрытого по глубине прохода глубины.
    hzb: Hzb,
    /// Что включено настройками графики (`set_quality`).
    quality: RenderQuality,
    /// Доля разрешения экрана для кадра мира (`set_render_scale`).
    render_scale: f32,
    /// «Разрешение 3D: авто» — доля подбирается по времени GPU (`set_auto_render_scale`).
    dynamic_resolution: Option<DynamicResolution>,
    /// Объёмные облака; без них — плоский слой `clouds`.
    cloud_volume: CloudVolume,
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
    /// Дальше этого радиуса от центра дальнего рельефа чанки в дальний каскад теней не
    /// рисуются — там плитки (`set_shadow_tiles`).
    shadow_tiles: Option<f32>,
}

/// Что умеет GPU из необязательного: интерфейс настроек показывает недоступное
/// (`gpu_capabilities`). Записывается при создании рендерера.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuCapabilities {
    /// Аппаратные лучи (ray query) для теней от факелов.
    pub hardware_rays: bool,
    /// Отражения воды аппаратными лучами.
    pub rays_reflections: bool,
    /// Апскейл кадра мира MetalFX.
    pub metalfx: bool,
}

static CAPABILITIES: std::sync::OnceLock<GpuCapabilities> = std::sync::OnceLock::new();

/// Возможности GPU игры; до создания рендерера — ничего необязательного.
pub fn gpu_capabilities() -> GpuCapabilities {
    CAPABILITIES.get().copied().unwrap_or_default()
}

/// Разрешение экспериментальных фич wgpu — нужно для ray query (`ray_tracing::FEATURES`).
pub(super) fn experimental_features() -> wgpu::ExperimentalFeatures {
    // SAFETY: из экспериментальных фич запрашивается только `EXPERIMENTAL_RAY_QUERY`, и
    // только если адаптер её заявляет; её использует один проход (`ray_tracing.rs`,
    // `local_light_rt.wgsl`), включаемый настройкой «Лучи факелов: аппаратные».
    unsafe { wgpu::ExperimentalFeatures::enabled() }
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
                    & (GpuTimer::FEATURES
                        | ChunkPool::FEATURES
                        | WorldPipelines::FEATURES
                        | ray_tracing::FEATURES),
                // Общие буферы мешей при большой дальности больше лимитов WebGPU по умолчанию.
                required_limits: adapter.limits(),
                experimental_features: experimental_features(),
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
        let renderer = Self::build(
            device,
            queue,
            config,
            scale_factor,
            Some(Presentation { window, surface }),
        );
        let _ = CAPABILITIES.set(GpuCapabilities {
            hardware_rays: renderer.supports_hardware_rays(),
            rays_reflections: renderer.supports_rays_reflections(),
            metalfx: metalfx::MetalFx::supported(&renderer.device),
        });
        renderer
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
        let ray_tracing = ray_tracing::RayTracing::new(&device);
        let pipelines = WorldPipelines::new(
            &device,
            &block_textures,
            HDR_FORMAT,
            ray_tracing.as_ref().map(|rt| &rt.trace_layout),
        );
        let biome_tint = BiomeTint::new(&device);
        let depth = DepthTexture::new(&device, config.width, config.height);
        let ssao = Ssao::new(&device, &depth.view, config.width, config.height);
        let gi = gi::Gi::new(&device);
        let local_light = local_light::LocalLight::new(
            &device,
            ray_tracing.as_ref().map(|rt| &rt.trace_layout),
        );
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
            [&gi.view, &local_light.view],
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
                [&gi.view, &local_light.view],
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
            [&gi.view, &local_light.view],
        );

        let gpu_timer = GpuTimer::new(&device, &queue);
        if gpu_timer.is_none() {
            tracing::warn!("Адаптер не поддерживает timestamp queries — время GPU не измеряется");
        }

        let reflection_rays = reflection_rays::ReflectionRays::new(&device);
        let scene = SceneCopy::new(
            &device,
            &pipelines.scene_layout,
            &depth.view,
            gi.world_buffers(),
            reflection_rays.output_view(),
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
            gi,
            local_light,
            ray_tracing,
            reflection_rays,
            frame_buffers: Vec::new(),
            hzb,
            quality: RenderQuality::default(),
            render_scale: 1.0,
            dynamic_resolution: None,
            cloud_volume,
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
            shadow_tiles: None,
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

    /// Всё, что меняют настройки графики, одним вызовом (`Settings::render_quality`).
    pub fn set_quality(&mut self, quality: RenderQuality) {
        let world_changed = self.reflections_need_grid(quality.reflections)
            != self.reflections_need_grid(self.quality.reflections)
            || quality.local_shadows != self.quality.local_shadows;
        let gi_changed = quality.gi != self.quality.gi
            || world_changed
            || (quality.reflections == 3) != (self.quality.reflections == 3);
        self.quality = quality;
        // Без аппаратных лучей их BLAS не нужны: память освобождается.
        if !(quality.hardware_rays && quality.local_shadows > 0)
            && quality.reflections != 3
            && let Some(rt) = &mut self.ray_tracing
        {
            rt.clear();
        }
        if gi_changed {
            self.configure_gi();
        }
        self.post.antialiasing = quality.antialiasing;
        self.post.set_metalfx(&self.device, quality.metalfx);
        self.set_auto_render_scale(quality.render_scale.is_none());
        if let Some(scale) = quality.render_scale {
            self.set_render_scale(scale);
        }
    }

    /// Умеет ли устройство аппаратные лучи (настройка «Лучи факелов»).
    pub fn supports_hardware_rays(&self) -> bool {
        self.ray_tracing.is_some() && self.local_light.supports_hardware()
    }

    /// Апскейл MetalFX идёт (для F3).
    pub fn metalfx_active(&self) -> bool {
        self.post.metalfx_active()
    }

    /// Умеет ли устройство отражения воды аппаратными лучами (настройка «Отражения: лучи»).
    pub fn supports_rays_reflections(&self) -> bool {
        self.ray_tracing.is_some() && self.pipelines.reflection_rays.is_some()
    }

    /// Готовых BLAS чанков, если аппаратные лучи идут (для F3).
    pub fn hardware_rays_blas(&self) -> Option<usize> {
        self.rays_needed()
            .then(|| self.ray_tracing.as_ref().map(|rt| rt.built_count()))
            .flatten()
    }

    /// Отражениям воды нужна сетка блоков: режим «мир» или «лучи» без аппаратных лучей.
    fn reflections_need_grid(&self, reflections: u32) -> bool {
        reflections == 2 || (reflections == 3 && !self.supports_rays_reflections())
    }

    /// Вода в этом кадре отражает мир аппаратными лучами.
    fn rays_reflections_active(&self) -> bool {
        self.quality.reflections == 3 && self.supports_rays_reflections()
    }

    /// Структуры ускорения нужны этому кадру: тени от факелов или отражения лучами.
    fn rays_needed(&self) -> bool {
        self.hardware_rays_active() || self.rays_reflections_active()
    }

    /// Тени от факелов в этом кадре идут аппаратными лучами.
    fn hardware_rays_active(&self) -> bool {
        self.quality.hardware_rays && self.local_light.ready() && self.supports_hardware_rays()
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
            self.gi.world_buffers(),
            self.reflection_rays.output_view(),
            width,
            height,
        );
        self.ssao
            .resize(&self.device, &self.depth.view, width, height);
        self.hzb
            .resize(&self.device, &self.depth.view, width, height);
        self.cloud_volume
            .resize(&self.device, &self.depth.view, width, height);
        self.configure_gi();
    }

    /// Пересоздаёт сетку и цели GI под качество и размер кадра; с ними — привязки кадра и
    /// воды (сетка нужна и отражениям «Мир», и теням от факелов).
    fn configure_gi(&mut self) {
        self.gi.configure(
            &self.device,
            &self.depth.view,
            &self.block_textures.view,
            self.scene_size(),
            self.quality.gi,
            self.reflections_need_grid(self.quality.reflections) || self.quality.local_shadows > 0,
        );
        let [voxels, materials, _] = self.gi.world_buffers();
        self.local_light.configure(
            &self.device,
            &self.depth.view,
            &self.block_textures.view,
            [voxels, materials],
            self.scene_size(),
            self.quality.local_shadows,
        );
        let rays_scene = self.rays_reflections_active().then(|| self.scene_size());
        self.reflection_rays.configure(
            &self.device,
            &self.pipelines,
            rays_scene,
            self.gi.world_buffers(),
        );
        self.rebuild_frame_bind_groups();
        self.scene.rebind(
            &self.device,
            &self.pipelines.scene_layout,
            &self.depth.view,
            self.gi.world_buffers(),
            self.reflection_rays.output_view(),
        );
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
            [&self.gi.view, &self.local_light.view],
        );
        self.hand_bind_group = frame_bind_group(
            &self.device,
            layout,
            &self.hand_buffer,
            &self.biome_tint,
            self.ssao.output(),
            &self.cloud_volume,
            [&self.gi.view, &self.local_light.view],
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
                [&self.gi.view, &self.local_light.view],
            );
        }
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

    /// Плитки дальнего рельефа загружены и под чанками дальше `from` блоков от центра
    /// (`set_lod_clip`): там дальний каскад теней берёт рельеф ими (`RenderQuality::shadow_tiles`);
    /// `None` — плиток под чанками нет.
    pub fn set_shadow_tiles(&mut self, from: Option<f32>) {
        if from != self.shadow_tiles {
            self.shadow_tiles = from;
            self.pipelines
                .shadows
                .invalidate(Vec3::splat(-1.0e9), Vec3::splat(1.0e9));
        }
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
        if let Some(rt) = &mut self.ray_tracing {
            rt.forget(pos);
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

    /// Обновляет локальную сетку GI из текущего мира клиента.
    pub fn update_gi_world(&mut self, world: &crate::world::World, camera: Vec3) {
        self.gi.update_world(&self.queue, world, camera);
    }

    /// Забывает меши, локальный свет, дальний рельеф, спрайты и карту текущего мира.
    pub fn clear_world(&mut self) {
        self.configure_gi();
        for chunk in std::mem::take(&mut self.chunk_meshes) {
            self.release(chunk);
        }
        self.chunk_index.clear();
        if let Some(rt) = &mut self.ray_tracing {
            rt.clear();
        }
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

    /// Маски непрозрачных пикселей слоёв текстур — для пиксельных растений в мешинге.
    pub fn pixel_masks(&self) -> crate::world::pixel_plate::PixelMasks {
        crate::world::pixel_plate::PixelMasks(self.block_textures.opaque_masks.clone())
    }

    /// Нужно ли перестроить меш чанка с травяным декором: он есть на GPU, но без декора.
    pub fn needs_decor(&self, pos: ChunkPos) -> bool {
        self.chunk_index
            .get(&pos)
            .is_some_and(|&index| !self.chunk_meshes[index].decor_built)
    }

    /// Чанки с декором и пиксельными растениями, чей столбец дальше `radius` от `center`, —
    /// их перестраивают без них: дорогая геометрия не копится там, где игрок уже прошёл.
    pub fn decor_chunks_outside(&self, center: glam::IVec2, radius: i32) -> Vec<ChunkPos> {
        self.chunk_index
            .iter()
            .filter(|(pos, index)| {
                let column = glam::IVec2::new(pos.0.x, pos.0.z);
                self.chunk_meshes[**index].decor_built
                    && (column - center).length_squared() > radius * radius
            })
            .map(|(pos, _)| *pos)
            .collect()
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
}

#[cfg(test)]
mod tests;
