//! Замер кадра без окна: мир с настройками игры, несколько сцен, время GPU по участкам.
//!
//! В окне macOS кадры упираются в частоту монитора, а простаивающий GPU снижает частоту —
//! FPS и время GPU там не показывают запас. Здесь кадры идут подряд в текстуру нужного
//! размера (по умолчанию 5K, как у монитора), GPU загружен полностью.
//!
//! `cargo test --release bench_render -- --ignored --nocapture`. Переменные окружения:
//! `BENCH_SIZES` (`5120x2880,2560x1440`), `BENCH_VIEW` (32), `BENCH_LOD_KM` (8),
//! `BENCH_LOD_DETAIL` (3), `BENCH_LOD_BLEND` (4), `BENCH_FRAMES` (120), `BENCH_SHADOWS`
//! (каскадов теней, 4), `BENCH_VARIANTS`
//! (`максимум,3d-70,облака,без-ssao,без-lod`; `3d-N` — разрешение 3D N %, `тени` — дальние
//! каскады перерисовываются каждый кадр, как при ходьбе и подгрузке; `gi-N` — непрямой свет;
//! `отражения-небо`, `отражения-мир` и `отражения-rt` — режимы отражений воды; `объём-N` — объёмный свет; `факелы-N` — тени от факелов). Итог дописывается и в
//! `target/bench-render.txt`.

use std::{
    collections::VecDeque,
    fmt::Write as _,
    time::{Duration, Instant},
};

use glam::{IVec2, IVec3, Vec3};

use super::{
    Atmosphere, Camera, GPU_SECTIONS, GpuTimer, Renderer, SECTION_NAMES,
    chunk_pool::ChunkPool,
    tests::{load_preview_lod, load_preview_world},
};
use crate::{
    settings::Settings,
    world::{
        World,
        chunk::CHUNK_SIZE,
        generation::{SEA_LEVEL, TerrainGenerator},
    },
};

const SEED: u64 = 42;
const WARMUP_FRAMES: usize = 20;
/// Сколько кадров может быть в работе у GPU одновременно — как у поверхности окна.
const FRAMES_IN_FLIGHT: usize = 2;

fn env_or<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

/// Устройство как у игры: флаги wgpu, таймеры, multi-draw и лимиты адаптера (большие буферы
/// мешей).
fn bench_device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        flags: super::instance_flags(),
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))
    .ok()?;
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("bench-device"),
        required_features: adapter.features()
            & (GpuTimer::FEATURES
                | ChunkPool::FEATURES
                | super::WorldPipelines::FEATURES
                | super::ray_tracing::FEATURES),
        required_limits: adapter.limits(),
        experimental_features: super::experimental_features(),
        ..Default::default()
    }))
    .ok()
}

/// Точка обзора: откуда и куда смотрит камера.
struct Scene {
    name: &'static str,
    eye: Vec3,
    target: Vec3,
}

/// Сцены вокруг начала мира seed 42: вид у земли на горизонт, вид сверху, водная гладь и
/// пещера (если они нашлись в загруженном круге).
fn scenes(generator: &TerrainGenerator, world: &World, view: i32) -> Vec<Scene> {
    let ground = |x: i32, z: i32| generator.height(x, z).max(SEA_LEVEL) as f32;
    let mut scenes = vec![
        Scene {
            name: "горизонт",
            eye: Vec3::new(0.5, ground(0, 0) + 1.7, 0.5),
            target: Vec3::new(300.0, ground(0, 0) - 10.0, -400.0),
        },
        Scene {
            name: "сверху",
            eye: Vec3::new(0.5, ground(0, 0) + 90.0, 0.5),
            target: Vec3::new(120.0, ground(120, -160), -160.0),
        },
    ];
    // Вода: ближайший к центру глубокий столбец, взгляд вдоль поверхности к центру мира.
    let reach = (view - 4) * CHUNK_SIZE as i32;
    let water = (8..reach)
        .step_by(8)
        .flat_map(|r| {
            (0..16).map(move |step| {
                let angle = step as f32 / 16.0 * std::f32::consts::TAU;
                IVec2::new(
                    (angle.cos() * r as f32) as i32,
                    (angle.sin() * r as f32) as i32,
                )
            })
        })
        .find(|column| generator.height(column.x, column.y) < SEA_LEVEL - 6);
    if let Some(water) = water {
        let eye = Vec3::new(water.x as f32, SEA_LEVEL as f32 + 3.0, water.y as f32);
        let away = (-water.as_vec2()).normalize_or(glam::Vec2::X) * 200.0;
        scenes.push(Scene {
            name: "вода",
            eye,
            target: eye + Vec3::new(away.x, -25.0, away.y),
        });
    }
    // Пещера: воздух глубоко под поверхностью рядом с центром.
    let cave = (-48..48)
        .step_by(4)
        .flat_map(|z| (-48..48).step_by(4).map(move |x| IVec2::new(x, z)))
        .find_map(|column| {
            let top = generator.height(column.x, column.y);
            (crate::world::WORLD_MIN_Y + 8..top - 20)
                .rev()
                .find(|&y| {
                    let pos = IVec3::new(column.x, y, column.y);
                    !world.block(pos).is_opaque() && !world.block(pos + IVec3::Y).is_opaque()
                })
                .map(|y| Vec3::new(column.x as f32 + 0.5, y as f32 + 1.6, column.y as f32 + 0.5))
        });
    if let Some(eye) = cave {
        scenes.push(Scene {
            name: "пещера",
            eye,
            target: eye + Vec3::new(20.0, -3.0, 14.0),
        });
    }
    scenes
}

/// Средние за замер одной сцены.
#[derive(Default)]
struct Measured {
    /// Время на кадр при кадрах подряд (как без vsync): упирается в CPU или GPU.
    wall: Duration,
    cpu: Duration,
    gpu: Duration,
    sections: [Duration; GPU_SECTIONS],
    gpu_samples: u32,
    visible_chunks: u32,
    triangles: u32,
    /// Отрисовок в проходах теней за кадр в среднем.
    shadow_draws: u32,
}

/// `redraw_shadows` — каждый кадр помечать каскады теней устаревшими (как при ходьбе и
/// подгрузке чанков): дальние перерисовываются по очереди, а не стоят в кэше.
fn measure(
    renderer: &mut Renderer,
    camera: &Camera,
    view: &wgpu::TextureView,
    redraw_shadows: bool,
    world: &World,
) -> Measured {
    let frames: usize = env_or("BENCH_FRAMES", 120);
    let mut measured = Measured::default();
    let mut in_flight = VecDeque::new();
    let mut started = Instant::now();
    for frame in 0..WARMUP_FRAMES + frames {
        if frame == WARMUP_FRAMES {
            // Замер — с пустой очередью: прогрев не влияет на время.
            renderer
                .device
                .poll(wgpu::PollType::wait_indefinitely())
                .expect("GPU не завершил работу");
            in_flight.clear();
            measured = Measured::default();
            started = Instant::now();
        }
        if redraw_shadows {
            renderer
                .pipelines
                .shadows
                .invalidate(Vec3::splat(-1.0e9), Vec3::splat(1.0e9));
        }
        let mut stats = super::RenderStats::default();
        let cpu_started = Instant::now();
        renderer.update_gi_world(world, camera.position);
        let submission = renderer.submit_frame(camera, view, &mut stats);
        measured.cpu += cpu_started.elapsed();
        if let Some(gpu) = stats.gpu_time {
            measured.gpu += gpu.total;
            for (total, section) in measured.sections.iter_mut().zip(gpu.sections) {
                *total += section;
            }
            measured.gpu_samples += 1;
        }
        measured.visible_chunks = stats.visible_chunks;
        measured.shadow_draws += stats.shadow_draws;
        measured.triangles = stats.triangles;
        in_flight.push_back(submission);
        if in_flight.len() > FRAMES_IN_FLIGHT {
            let oldest = in_flight.pop_front().unwrap();
            renderer
                .device
                .poll(wgpu::PollType::Wait {
                    submission_index: Some(oldest),
                    timeout: None,
                })
                .expect("GPU не завершил работу");
        }
    }
    renderer
        .device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("GPU не завершил работу");
    measured.wall = started.elapsed() / frames as u32;
    measured.cpu /= frames as u32;
    measured.shadow_draws /= frames as u32;
    if measured.gpu_samples > 0 {
        measured.gpu /= measured.gpu_samples;
        for section in &mut measured.sections {
            *section /= measured.gpu_samples;
        }
    }
    measured
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

#[test]
#[ignore]
fn bench_render() {
    let Some((device, queue)) = bench_device() else {
        eprintln!("GPU недоступен — замер пропущен");
        return;
    };
    let sizes: Vec<(u32, u32)> = std::env::var("BENCH_SIZES")
        .unwrap_or_else(|_| "5120x2880,2560x1440".to_string())
        .split(',')
        .filter_map(|size| {
            let (w, h) = size.trim().split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        })
        .collect();
    let settings = Settings {
        view_distance: env_or("BENCH_VIEW", 32),
        fov: 80,
        lod_horizon: env_or("BENCH_LOD_KM", 8),
        lod_detail: env_or("BENCH_LOD_DETAIL", 3),
        lod_blend: env_or("BENCH_LOD_BLEND", 4),
        ssao: true,
        volumetric_clouds: false,
        ..Settings::default()
    };
    let variants: Vec<String> = std::env::var("BENCH_VARIANTS")
        .unwrap_or_else(|_| "максимум,3d-70,облака,без-ssao,без-lod".to_string())
        .split(',')
        .map(|variant| variant.trim().to_string())
        .collect();

    let (width, height) = sizes[0];
    let mut renderer = Renderer::headless(device, queue, width, height);
    // Каскадов теней (настройка «Тени»): от этого зависят и плитки под чанками.
    let shadow_cascades = env_or("BENCH_SHADOWS", super::CASCADE_COUNT);
    let quality = |variant: &str| super::RenderQuality {
        ssao: variant != "без-ssao",
        volumetric_clouds: variant == "облака",
        gi: variant.strip_prefix("gi-").and_then(|s| s.parse().ok()).unwrap_or(0),
        volumetric_light: variant
            .strip_prefix("объём-")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0),
        // «факелы-N» — по сетке, «факелы-N-rt» — аппаратными лучами.
        local_shadows: variant
            .strip_prefix("факелы-")
            .and_then(|s| s.trim_end_matches("-rt").parse().ok())
            .unwrap_or(0),
        hardware_rays: variant.ends_with("-rt"),
        reflections: match variant {
            "отражения-небо" => 0,
            "отражения-мир" => 2,
            "отражения-rt" => 3,
            _ => 1,
        },
        // «3d-N» — разрешение 3D N % с обычным апскейлом, «mfx-N» — с MetalFX.
        render_scale: Some(
            variant
                .strip_prefix("3d-")
                .or_else(|| variant.strip_prefix("mfx-"))
                .and_then(|percent| percent.parse::<f32>().ok())
                .map_or(1.0, |percent| percent / 100.0),
        ),
        metalfx: variant.starts_with("mfx-"),
        shadow_cascades,
        ..super::RenderQuality::default()
    };
    renderer.set_quality(quality(""));
    let generator = TerrainGenerator::new(SEED);
    let loading = Instant::now();
    let world = load_preview_world(
        &mut renderer,
        &generator,
        IVec2::ZERO,
        settings.view_distance,
        true,
        &[],
    );
    let chunks_loaded = loading.elapsed();

    // Граница чанков, LOD и туман — как `app::lod_blend` и `State::apply_lod`.
    let edge = (settings.view_distance as f32 - 1.75) * CHUNK_SIZE as f32;
    let blend = (settings.lod_blend as f32 * CHUNK_SIZE as f32)
        .min(edge - CHUNK_SIZE as f32)
        .max(0.0);
    let rings = settings.lod_rings().expect("замер — с дальним рельефом");
    let tiles = load_preview_lod(
        &mut renderer,
        &generator,
        IVec2::ZERO,
        rings,
        (edge, blend),
        crate::world::lod::MAX_LEVELS,
        &crate::world::lod::LodEdits::new(),
    );
    let lod_fog_end = (rings.horizon * CHUNK_SIZE as i32) as f32 * 0.95;
    let side =
        crate::world::generation::TINT_MAP_SIZE as i32 * crate::world::generation::TINT_TEXEL;
    let tint_origin = IVec2::splat(-side / 2);
    let pixels = generator.climate_tint_maps(
        tint_origin,
        crate::world::generation::TINT_MAP_SIZE,
        crate::world::generation::TINT_TEXEL,
        crate::world::generation::TINT_SCALE,
    );
    renderer.set_biome_tint(tint_origin, &pixels);
    renderer.set_view_distance(settings.view_distance);
    renderer.set_occlusion_enabled(true);
    // Утреннее солнце: тени всех каскадов.
    renderer.set_atmosphere(Atmosphere {
        sun_angle: 0.9,
        time: 1000.0,
        ..Atmosphere::default()
    });

    let scenes = scenes(&generator, &world, settings.view_distance);
    let mut report = String::new();
    writeln!(
        report,
        "bench_render: дальность {} столбцов, LOD {} км (детализация {}, полоса {}), {} чанков \
         загружены за {:.1} с, {} плиток ({:.0} МБ на GPU)",
        settings.view_distance,
        settings.lod_horizon,
        settings.lod_detail,
        settings.lod_blend,
        renderer.chunk_meshes.len(),
        chunks_loaded.as_secs_f64(),
        tiles.len(),
        renderer.lod.memory().used_bytes as f64 / (1024.0 * 1024.0),
    )
    .unwrap();
    println!("{report}");

    let mut lod_loaded = true;
    for variant in &variants {
        let lod = variant != "без-lod";
        if !lod && lod_loaded {
            for &tile in &tiles {
                renderer.remove_lod_tile(tile);
            }
            renderer.set_lod_clip(glam::Vec2::ZERO, f32::INFINITY, 0.0);
            lod_loaded = false;
        }
        assert!(lod == lod_loaded, "«без-lod» должен идти последним");
        // «3d-70» — разрешение 3D 70 %.
        renderer.set_quality(quality(variant));
        let (fog_start, fog_end) = if lod {
            (lod_fog_end * 0.25, lod_fog_end)
        } else {
            (edge * 0.6, edge + CHUNK_SIZE as f32 / 2.0)
        };
        renderer.set_fog_range(fog_start, fog_end);

        for &(width, height) in &sizes {
            renderer.resize(width, height);
            let target = renderer.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("bench-target"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: renderer.config.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let view = target.create_view(&Default::default());
            let memory = renderer.chunk_pool.memory();
            let mb = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
            let line = format!(
                "{width}x{height} {variant:<9} меши чанков на GPU {:.0}/{:.0} МБ, дыр {}, фрагментация {:.0}%",
                mb(memory.used_bytes),
                mb(memory.capacity_bytes),
                memory.holes,
                memory.fragmentation * 100.0
            );
            println!("{line}");
            writeln!(report, "{line}").unwrap();
            for scene in &scenes {
                let mut camera = Camera::looking_at(scene.eye, scene.target);
                camera.fov_y = (settings.fov as f32).to_radians();
                camera.z_far = fog_end * 1.5;
                let measured = measure(&mut renderer, &camera, &view, variant == "тени", &world);
                let sections = SECTION_NAMES
                    .iter()
                    .zip(measured.sections)
                    .filter(|(_, section)| !section.is_zero())
                    .map(|(name, section)| format!("{name} {:.2}", ms(section)))
                    .collect::<Vec<_>>()
                    .join(" ");
                let line = format!(
                    "{width}x{height} {variant:<9} {:<8} кадр {:6.2} мс ({:4.0} FPS) | GPU {:6.2} \
                     [{sections}] | CPU {:.2} | чанков {} треуг. {}k, теней {} отрис.",
                    scene.name,
                    ms(measured.wall),
                    1000.0 / ms(measured.wall),
                    ms(measured.gpu),
                    ms(measured.cpu),
                    measured.visible_chunks,
                    measured.triangles / 1000,
                    measured.shadow_draws,
                );
                println!("{line}");
                writeln!(report, "{line}").unwrap();
            }
        }
    }

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/bench-render.txt");
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .unwrap();
    std::io::Write::write_all(&mut file, format!("{report}\n").as_bytes()).unwrap();
    println!("итог: {}", path.display());
}
