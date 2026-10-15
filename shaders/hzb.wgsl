// Отсечение перекрытого по глубине (renderer/hzb.rs). Пирамида глубины (HZB): уровень 0 —
// половина кадра, каждый тексель — самая дальняя (обратная глубина: наименьшая) глубина
// своего квадрата 2×2 из прохода глубины; следующие уровни — вдвое меньше. Затем
// проход отсечения (`fs_cull`, пиксель — отрисовка) проверяет коробку каждой отрисовки
// основного прохода: если вся геометрия кадра на её прямоугольнике ближе ближайшей точки
// коробки, у копии отрисовки в отдельном буфере `instance_count` = 0. Основной проход только добавляет глубину поверх прохода глубины,
// поэтому закрытое по ней закрыто и там — картинка та же.

// Глубина прохода глубины — вход уровня 0.
@group(0) @binding(0)
var source_depth: texture_depth_2d;

// Предыдущий уровень пирамиды — вход следующих.
@group(0) @binding(1)
var source_level: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

// Квадрат 2×2 источника; у нечётного размера крайний тексель повторяется — размер уровня
// округлён вверх, и каждый тексель источника попадает в какой-то тексель уровня.
@fragment
fn fs_first(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let last = vec2<i32>(textureDimensions(source_depth)) - 1;
    let base = vec2<i32>(pixel.xy) * 2;
    let a = textureLoad(source_depth, min(base, last), 0);
    let b = textureLoad(source_depth, min(base + vec2<i32>(1, 0), last), 0);
    let c = textureLoad(source_depth, min(base + vec2<i32>(0, 1), last), 0);
    let d = textureLoad(source_depth, min(base + vec2<i32>(1, 1), last), 0);
    return vec4<f32>(min(min(a, b), min(c, d)), 0.0, 0.0, 1.0);
}

@fragment
fn fs_down(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let last = vec2<i32>(textureDimensions(source_level)) - 1;
    let base = vec2<i32>(pixel.xy) * 2;
    let a = textureLoad(source_level, min(base, last), 0).r;
    let b = textureLoad(source_level, min(base + vec2<i32>(1, 0), last), 0).r;
    let c = textureLoad(source_level, min(base + vec2<i32>(0, 1), last), 0).r;
    let d = textureLoad(source_level, min(base + vec2<i32>(1, 1), last), 0).r;
    return vec4<f32>(min(min(a, b), min(c, d)), 0.0, 0.0, 1.0);
}

struct Cull {
    view_proj: mat4x4<f32>,
    // xy — размер кадра (глубины) в пикселях, z — число уровней пирамиды.
    screen: vec4<f32>,
    // x — первая отрисовка, y — их число, z — откуда коробки (`BOUNDS_*`).
    range: vec4<u32>,
};

@group(0) @binding(2)
var<uniform> cull: Cull;

// Аргументы отрисовок пула: по 5 слов (`DrawIndexedIndirectArgs`): число индексов, число
// экземпляров, первый индекс, сдвиг вершин, первый экземпляр. Только чтение: из этого буфера
// рисуют и тени с проходом глубины, запись в него ждала бы их.
@group(0) @binding(3)
var<storage, read> draws: array<u32>;

// Итог: те же отрисовки на тех же местах, у закрытых — 0 экземпляров.
@group(0) @binding(6)
var<storage, read_write> culled: array<u32>;

// Треугольники LOD кадра: всего и закрытых — по ним CPU решает, выгодно ли отсечение.
@group(0) @binding(7)
var<storage, read_write> lod_triangles: array<atomic<u32>, 2>;

// Коробки: у чанков — смещения слотов (3 числа на слот, `first_instance` — слот), у плиток
// LOD — min и max (6 чисел, `first_instance` — номер плитки кадра).
@group(0) @binding(4)
var<storage, read> bounds: array<f32>;

@group(0) @binding(5)
var hzb: texture_2d<f32>;

const BOUNDS_CHUNK: u32 = 0u;
const CHUNK_SIZE: f32 = 16.0;
// Запас вокруг чанка: колыхание листвы и травы выводит вершины за его границы.
const CHUNK_MARGIN: f32 = 1.0;
// Относительный запас глубины против расхождения округлений с вершинным шейдером.
const DEPTH_MARGIN: f32 = 1e-4;

// Вся геометрия кадра на прямоугольнике коробки ближе её ближайшей точки.
fn box_hidden(low: vec3<f32>, high: vec3<f32>) -> bool {
    let size = cull.screen.xy;
    var screen_min = vec2<f32>(1e30);
    var screen_max = vec2<f32>(-1e30);
    var nearest = 0.0;
    for (var i = 0u; i < 8u; i += 1u) {
        let corner = select(low, high, vec3<bool>((i & 1u) != 0u, (i & 2u) != 0u, (i & 4u) != 0u));
        let clip = cull.view_proj * vec4<f32>(corner, 1.0);
        // Угол у камеры или за ней — коробка видна.
        if clip.w <= 1e-3 {
            return false;
        }
        let ndc = clip.xyz / clip.w;
        let point = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * size;
        screen_min = min(screen_min, point);
        screen_max = max(screen_max, point);
        nearest = max(nearest, ndc.z);
    }
    screen_min = clamp(screen_min, vec2<f32>(0.0), size - 1.0);
    screen_max = clamp(screen_max, vec2<f32>(0.0), size - 1.0);
    // Уровень, где тексель (2^(level+1) пикселей) не меньше прямоугольника: тот накрывают
    // не больше 2×2 текселей.
    let extent = max(screen_max.x - screen_min.x, screen_max.y - screen_min.y);
    let levels = i32(cull.screen.z);
    var level = 0;
    while level < levels - 1 && f32(2 << u32(level)) < extent {
        level += 1;
    }
    let texel = f32(2 << u32(level));
    let last = vec2<i32>(textureDimensions(hzb, level)) - 1;
    let first = min(vec2<i32>(floor(screen_min / texel)), last);
    let second = min(vec2<i32>(floor(screen_max / texel)), last);
    let farthest = min(
        min(textureLoad(hzb, first, level).r, textureLoad(hzb, vec2<i32>(second.x, first.y), level).r),
        min(textureLoad(hzb, vec2<i32>(first.x, second.y), level).r, textureLoad(hzb, second, level).r),
    );
    return farthest > nearest * (1.0 + DEPTH_MARGIN);
}

// Отрисовка на пиксель: проход в маленькую цель `CULL_WIDTH` × N, ничего не пишет в цвет.
@fragment
fn fs_cull(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let index = u32(pixel.y) * CULL_WIDTH + u32(pixel.x);
    if index < cull.range.y {
        cull_draw(cull.range.x + index);
    }
    return vec4<f32>(0.0);
}

const CULL_WIDTH: u32 = 256u;

fn cull_draw(index: u32) {
    let draw = index * 5u;
    let instance = draws[draw + 4u];
    var low: vec3<f32>;
    var high: vec3<f32>;
    if cull.range.z == BOUNDS_CHUNK {
        let origin = vec3<f32>(bounds[instance * 3u], bounds[instance * 3u + 1u], bounds[instance * 3u + 2u]);
        low = origin - CHUNK_MARGIN;
        high = origin + CHUNK_SIZE + CHUNK_MARGIN;
    } else {
        let at = instance * 6u;
        low = vec3<f32>(bounds[at], bounds[at + 1u], bounds[at + 2u]);
        high = vec3<f32>(bounds[at + 3u], bounds[at + 4u], bounds[at + 5u]);
    }
    let hidden = box_hidden(low, high);
    if cull.range.z != BOUNDS_CHUNK {
        let triangles = draws[draw] / 3u;
        atomicAdd(&lod_triangles[0], triangles);
        if hidden {
            atomicAdd(&lod_triangles[1], triangles);
        }
    }
    culled[draw] = draws[draw];
    culled[draw + 1u] = select(draws[draw + 1u], 0u, hidden);
    culled[draw + 2u] = draws[draw + 2u];
    culled[draw + 3u] = draws[draw + 3u];
    culled[draw + 4u] = instance;
}
