// Объёмные облака (renderer/cloud_volume.rs): луч от камеры через слой облаков, в половинном
// разрешении, до рельефа по глубине кадра. Облака — блочные колонки на сетке ячеек (высота
// ступенями по бесшовному 3D-шуму), луч обходит ячейки точно; свет — короткий луч к светилу
// (самозатенение), фазовая функция и свет неба.
// Результат (rgb — рассеянный свет, a — пропускание) накладывается на HDR-кадр.

struct Clouds {
    inverse_view_proj: mat4x4<f32>,
    camera_position: vec4<f32>,
    // xyz — направление на светило, w — сила прямого света.
    light_direction: vec4<f32>,
    // rgb — цвет прямого света.
    light_color: vec4<f32>,
    // rgb — рассеянный свет неба на облаках, a — яркость дня.
    sky: vec4<f32>,
    // x — сдвиг ветра в блоках, y — облачность непогоды, zw — размер кадра в пикселях.
    params: vec4<f32>,
    // Цвет неба по направлению (atmosphere.wgsl): в нём облака тают к горизонту.
    look: SkyLook,
    // x — плотность воздуха на блок (`FrameUniform::haze`).
    haze: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> clouds: Clouds;

@group(0) @binding(1)
var depth_texture: texture_depth_2d;

@group(0) @binding(2)
var noise: texture_3d<f32>;

@group(0) @binding(3)
var noise_sampler: sampler;

// Число ступеней колонки в каждой ячейке периода (`fs_columns`, раз в кадр): лучу хватает
// одной выборки на ячейку вместо двух выборок 3D-шума.
@group(0) @binding(4)
var column_table: texture_2d<f32>;

// Слой облаков и масштабы шума — те же, что у теней облаков в block.wgsl.
const CLOUD_BOTTOM: f32 = 180.0;
const CLOUD_TOP: f32 = 250.0;
const SHAPE_SCALE: f32 = 768.0;
const DETAIL_SCALE: f32 = 128.0;
// Облака — колонки на сетке ячеек CELL × CELL блоков (768 / 12 = 64 — ячейка совпадает
// с текселем шума формы, ветер по модулю 768 не рвёт сетку), высота — ступенями по LAYER.
const CELL: f32 = 12.0;
const LAYER: f32 = 10.0;
const LEVELS: f32 = 7.0;
// Плотность на блок внутри облака.
const DENSITY: f32 = 0.055;
// Предел ячеек на луч (луч внутри слоя у горизонта — до ~2700 блоков).
const MAX_CELLS: i32 = 224;
const LIGHT_STEPS: i32 = 3;
const LIGHT_STEP: f32 = 14.0;
// Дальше этого луч не идёт; облака растворяются в небе к горизонту.
const MAX_DISTANCE: f32 = 3200.0;
const FADE_START: f32 = 1400.0;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

fn world_at(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let point = clouds.inverse_view_proj * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
    return point.xyz / point.w;
}

// Покрытие неба: ясная погода — отдельные облака, ливень — сплошные тучи.
fn coverage() -> f32 {
    return mix(0.42, 0.85, clouds.params.y);
}

// Ячеек в периоде формы вдоль оси (SHAPE_SCALE / CELL): сторона `column_table`.
const PERIOD_CELLS: i32 = 64;

// Число ступеней колонки в ячейке (координаты ячейки — в системе ветра). Крупный шум задаёт
// число ступеней (середина облака выше краёв), мелкий — неровность верха на ступень. Та же
// формула — `cloud_column` в block.wgsl.
fn column_levels(cell: vec2<f32>) -> f32 {
    let center = (cell + 0.5) * CELL;
    let point = vec3<f32>(center.x, CLOUD_BOTTOM, center.y);
    let shape = textureSampleLevel(noise, noise_sampler, point / SHAPE_SCALE, 0.0).r;
    let threshold = 1.0 - coverage();
    let fill = smoothstep(threshold, threshold + 0.3, shape);
    if fill <= 0.0 {
        return 0.0;
    }
    let detail = textureSampleLevel(noise, noise_sampler, point / DETAIL_SCALE, 0.0).r;
    return clamp(floor(fill * LEVELS + (detail - 0.5) * 2.0 + 0.5), 0.0, LEVELS);
}

// Таблица ступеней на период формы: пиксель — ячейка.
@fragment
fn fs_columns(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(column_levels(floor(pixel.xy)), 0.0, 0.0, 1.0);
}

// Колонка облака в ячейке: (низ, верх) по высоте, верх ≤ низа — пусто. Форма повторяется
// с периодом SHAPE_SCALE — ячейка берётся по модулю периода.
fn column(cell: vec2<f32>) -> vec2<f32> {
    let wrapped = vec2<i32>(cell) & vec2<i32>(PERIOD_CELLS - 1);
    let levels = textureLoad(column_table, wrapped, 0).r;
    if levels <= 0.0 {
        return vec2<f32>(0.0);
    }
    // Тонкие края облака приподняты над плоским дном.
    let bottom = CLOUD_BOTTOM + select(0.0, LAYER * 0.4, levels < 2.0);
    return vec2<f32>(bottom, CLOUD_BOTTOM + levels * LAYER);
}

fn wind_offset() -> vec2<f32> {
    return vec2<f32>(clouds.params.x, 0.0);
}

// Плотность в точке мира: внутри колонки — постоянная.
fn density(position: vec3<f32>) -> f32 {
    let cell = floor((position.xz + wind_offset()) / CELL);
    let range = column(cell);
    if position.y < range.x || position.y > range.y {
        return 0.0;
    }
    return DENSITY * (1.0 + clouds.params.y);
}

// Фазовая функция Хеньи — Гринстейна: свет сильнее рассеивается вперёд (серебристый край
// облака против солнца).
fn phase(cosine: f32, g: f32) -> f32 {
    let g2 = g * g;
    return (1.0 - g2) / (12.566371 * pow(1.0 + g2 - 2.0 * g * cosine, 1.5));
}

@fragment
fn fs_march(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let full = clouds.params.zw;
    let uv = pixel.xy * 2.0 / full;
    let texel = vec2<i32>(clamp(uv * full, vec2<f32>(0.0), full - 1.0));
    let depth = textureLoad(depth_texture, texel, 0);
    let eye = clouds.camera_position.xyz;
    let far_point = world_at(uv, max(depth, 1e-7));
    let direction = normalize(far_point - eye);
    // Луч не идёт дальше рельефа (небо — до предела).
    let scene_distance = select(distance(eye, far_point), MAX_DISTANCE, depth <= 0.0);

    // Пересечение со слоем облаков.
    var t0 = 0.0;
    var t1 = MAX_DISTANCE;
    if abs(direction.y) < 1e-4 {
        if eye.y < CLOUD_BOTTOM || eye.y > CLOUD_TOP {
            return vec4<f32>(0.0, 0.0, 0.0, 1.0);
        }
    } else {
        let a = (CLOUD_BOTTOM - eye.y) / direction.y;
        let b = (CLOUD_TOP - eye.y) / direction.y;
        t0 = max(min(a, b), 0.0);
        t1 = max(a, b);
    }
    t1 = min(min(t1, scene_distance), MAX_DISTANCE);
    if t1 <= t0 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }

    let toward_light = clouds.light_direction.xyz;
    let cosine = dot(direction, toward_light);
    let scatter = mix(phase(cosine, 0.55), phase(cosine, -0.2), 0.3) * 6.0 + 0.25;
    // Луна освещает облака слабее, чем землю: иначе ночью они светлее неба.
    let sun = clouds.light_color.rgb * clouds.light_direction.w * mix(0.3, 1.0, clouds.sky.a);
    let sky = clouds.sky.rgb;

    let inside = DENSITY * (1.0 + clouds.params.y);
    var transmittance = 1.0;
    var light = vec3<f32>(0.0);
    var first_hit = -1.0;
    // Обход ячеек сетки вдоль луча (DDA по xz): в каждой колонке длина отрезка луча внутри
    // неё точная — грани облаков чёткие, без шума шагов.
    let start = eye + direction * t0;
    let grid = (start.xz + wind_offset()) / CELL;
    var cell = floor(grid);
    let flat_direction = direction.xz;
    let cell_step = select(vec2<f32>(-1.0), vec2<f32>(1.0), flat_direction >= vec2<f32>(0.0));
    let safe = select(flat_direction, cell_step * 1e-6, abs(flat_direction) < vec2<f32>(1e-6));
    let t_delta = abs(CELL / safe);
    var t_next = t0 + (cell + max(cell_step, vec2<f32>(0.0)) - grid) * CELL / safe;
    var t = t0;
    for (var i = 0; i < MAX_CELLS; i += 1) {
        let t_exit = min(min(t_next.x, t_next.y), t1);
        let range = column(cell);
        if range.y > range.x {
            // Отрезок луча между низом и верхом колонки.
            var enter = t;
            var leave = t_exit;
            if abs(direction.y) < 1e-6 {
                if eye.y < range.x || eye.y > range.y {
                    leave = enter;
                }
            } else {
                let a = (range.x - eye.y) / direction.y;
                let b = (range.y - eye.y) / direction.y;
                enter = max(enter, min(a, b));
                leave = min(leave, max(a, b));
            }
            if leave > enter {
                if first_hit < 0.0 {
                    first_hit = enter;
                }
                let span = leave - enter;
                // Свет — в точке, до которой видно внутрь облака (а не в середине толщи).
                let position = eye + direction * (enter + min(span, 1.0 / inside) * 0.5);
                // Самозатенение: сколько облака между точкой и светилом.
                var optical = 0.0;
                for (var j = 1; j <= LIGHT_STEPS; j += 1) {
                    optical += density(position + toward_light * LIGHT_STEP * f32(j)) * LIGHT_STEP;
                }
                let sunlit = exp(-optical * 1.6);
                let height = (position.y - CLOUD_BOTTOM) / (CLOUD_TOP - CLOUD_BOTTOM);
                // Низ облака темнее: на него меньше света неба.
                let ambient = sky * (0.6 + 0.75 * height) + mix(vec3<f32>(0.004, 0.007, 0.014), vec3<f32>(0.08), smoothstep(0.25, 0.9, clouds.sky.a));
                let color = sun * sunlit * scatter + ambient * (1.0 - 0.45 * clouds.params.y);
                let absorbed = 1.0 - exp(-inside * span);
                light += transmittance * absorbed * color;
                transmittance *= 1.0 - absorbed;
                if transmittance < 0.02 {
                    break;
                }
            }
        }
        t = t_exit;
        if t >= t1 {
            break;
        }
        if t_next.x < t_next.y {
            cell.x += cell_step.x;
            t_next.x += t_delta.x;
        } else {
            cell.y += cell_step.y;
            t_next.y += t_delta.y;
        }
    }
    // К горизонту облака растворяются в небе.
    if first_hit >= 0.0 {
        // Дальние — сквозь толщу воздуха, как горы (`apply_haze`).
        let clear = exp(-first_hit * clouds.haze.x) * (1.0 - smoothstep(FADE_START, MAX_DISTANCE, first_hit));
        light = mix(sky_radiance(clouds.look, direction) * (1.0 - transmittance), light, clear);
    }
    return vec4<f32>(light, transmittance);
}
