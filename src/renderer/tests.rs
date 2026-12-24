use super::*;
use crate::world::{
    generation::{TINT_MAP_SIZE, TINT_SCALE, TINT_TEXEL},
    lod,
};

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
            | 1 << DETAIL_PART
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
            ("LAYER_TINT_FOLIAGE", texture::LAYER_TINT_FOLIAGE),
            ("LAYER_TINT_WATER", texture::LAYER_TINT_WATER),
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
    assert!(SHADER.contains(&format!("const LAYER_RELIEF: u32 = {}u;", texture::LAYER_RELIEF)));
    assert!(SHADER.contains(&format!("const LAYER_METAL: u32 = {}u;", texture::LAYER_METAL)));
    let translucent = format!("const LAYER_TRANSLUCENT: u32 = {}u;", texture::LAYER_TRANSLUCENT);
    assert!(SHADER.contains(&translucent), "{translucent}");
    assert!(SHADER.contains(&format!(
        "const LAYER_POROSITY_SHIFT: u32 = {}u;",
        texture::LAYER_POROSITY_SHIFT
    )));
    assert!(SHADER.contains(&format!(
        "const LAYER_SMOOTHNESS_SHIFT: u32 = {}u;",
        texture::LAYER_SMOOTHNESS_SHIFT
    )));
    assert!(SHADER.contains(&format!(
        "const METAL_MIN_SMOOTHNESS: f32 = {:?};",
        super::material_maps::METAL_MIN_SMOOTHNESS
    )));
    assert_ne!(texture::layer_flags()[TextureId::IronOre.layer() as usize] & texture::LAYER_METAL, 0);
    let flags = texture::layer_flags();
    assert_ne!(flags[TextureId::Cobblestone.layer() as usize] & texture::LAYER_RELIEF, 0);
    assert_ne!(flags[TextureId::IronOre.layer() as usize] & texture::LAYER_RELIEF, 0);
    assert_eq!(flags[TextureId::Water.layer() as usize] & texture::LAYER_RELIEF, 0);
    assert_ne!(flags[TextureId::Clover.layer() as usize] & texture::LAYER_TINTED, 0);
    assert_ne!(flags[TextureId::GrassSide.layer() as usize] & texture::LAYER_TINT_MASK, 0);
    assert_ne!(flags[TextureId::Leaves.layer() as usize] & texture::LAYER_TINT_FOLIAGE, 0);
    assert_ne!(flags[TextureId::Water.layer() as usize] & texture::LAYER_TINT_WATER, 0);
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
    let blend = format!("smoothstep({:.2}, 1.0, point.w)", shadows::CASCADE_BLEND_START);
    assert!(SHADER.contains(&blend), "{blend}");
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
            & (ChunkPool::FEATURES | WorldPipelines::FEATURES | super::ray_tracing::FEATURES),
        // Структуры ускорения: лимиты по умолчанию их запрещают.
        required_limits: if adapter.features().contains(super::ray_tracing::FEATURES) {
            adapter.limits()
        } else {
            wgpu::Limits::default()
        },
        experimental_features: super::experimental_features(),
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
    let pipelines = WorldPipelines::new(&device, &block_textures, format, None);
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
        [&gi::Gi::new(&device).view, &local_light::LocalLight::new(&device, None).view],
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
    let gi = super::gi::Gi::new(&device);
    let rays = super::reflection_rays::ReflectionRays::new(&device);
    let scene = SceneCopy::new(
        &device,
        &pipelines.scene_layout,
        &scene_depth.view,
        gi.world_buffers(),
        rays.output_view(),
        64,
        64,
    );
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
        let buffers = std::mem::take(&mut self.frame_buffers);
        self.queue.submit(buffers.into_iter().chain([encoder.finish()]));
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
        &lod::LodEdits::new(),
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
        // Дальние каскады теней после переезда камеры перерисовываются по одному за кадр:
        // сравниваются кадры, когда они уже на месте.
        for _ in 0..3 {
            renderer.render_to_pixels(&camera);
        }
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
    edits: &lod::LodEdits,
) -> Vec<LodTile> {
    let middle = (center.as_vec2() + 0.5) * CHUNK_SIZE as f32;
    renderer.set_lod_clip(middle, edge, blend);
    // Как `State::apply_lod`: с дальним каскадом теней — и плитки под чанками.
    let shadow_tiles = renderer.quality.shadow_tiles();
    renderer.set_shadow_tiles(shadow_tiles);
    let reach = crate::streaming::LodReach::new(edge, blend, shadow_tiles);
    let tiles: Vec<LodTile> = crate::streaming::tiles_around(center, reach, rings)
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
                        .map(|&tile| (tile, lod::build_tile(generator, tile, edits)))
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

/// Правки у `spot` для превью дальнего рельефа: башня 8×8 высотой 50 из булыжника, карьер
/// 40×40 глубиной 25 восточнее, площадка 20×20 из досок на высоте 30 западнее.
fn preview_edits(
    generator: &crate::world::generation::TerrainGenerator,
    spot: glam::IVec2,
) -> lod::LodEdits {
    use crate::world::{block::BlockId, lod::set_block_in};
    use glam::IVec3;

    let first = (spot - 48).div_euclid(glam::IVec2::splat(CHUNK_SIZE as i32));
    let last = (spot + 48).div_euclid(glam::IVec2::splat(CHUNK_SIZE as i32));
    let mut edits = lod::LodEdits::new();
    for cz in first.y..=last.y {
        for cx in first.x..=last.x {
            let column = glam::IVec2::new(cx, cz);
            let mut chunks = generator.generate_column(cx, cz);
            let origin = column * CHUNK_SIZE as i32;
            for z in origin.y..origin.y + 16 {
                for x in origin.x..origin.x + 16 {
                    let (dx, dz) = (x - spot.x, z - spot.y);
                    let ground = generator.height(x, z);
                    let base = generator.height(spot.x, spot.y);
                    if (-4..4).contains(&dx) && (-4..4).contains(&dz) {
                        for y in ground + 1..=base + 50 {
                            set_block_in(&mut chunks, IVec3::new(x, y, z), BlockId::COBBLESTONE);
                        }
                    }
                    if (8..48).contains(&dx) && (-20..20).contains(&dz) {
                        for y in ground - 25..=ground + 40 {
                            set_block_in(&mut chunks, IVec3::new(x, y, z), BlockId::AIR);
                        }
                    }
                    if (-48..-28).contains(&dx) && (-10..10).contains(&dz) {
                        set_block_in(&mut chunks, IVec3::new(x, base + 30, z), BlockId::PLANKS);
                    }
                }
            }
            let edit = lod::EditedColumn::from_chunks(
                generator,
                column,
                chunks.iter().map(|(pos, chunk)| (*pos, chunk)),
            );
            edits.insert(column, std::sync::Arc::new(edit));
        }
    }
    edits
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
    let masks = renderer.pixel_masks();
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
                    // Как в игре: декор и пиксельные растения — только в радиусе декора.
                    let near = (column - center).length_squared()
                        <= crate::world::meshing::DECOR_RADIUS.pow(2);
                    let mut mesh = build_chunk_mesh(&neighborhood, near.then_some(&masks));
                    if near {
                        mesh.decor =
                            crate::world::meshing::build_decor(&neighborhood, pos.origin(), &masks);
                    }
                    mesh.visibility = visibility;
                    Some((pos, mesh, near))
                })
                .collect::<Vec<_>>()
        });
        for (pos, mesh, near) in meshes.into_iter().flatten() {
            renderer.upload_chunk_mesh(pos, &mesh, near);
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
    // `LANDSCAPE_EDIT=N` — правки дальнего рельефа в N блоках за целью (от камеры): башня,
    // карьер и висящая площадка — как изменённые игроком столбцы.
    let edits = std::env::var("LANDSCAPE_EDIT")
        .ok()
        .and_then(|value| value.parse::<f32>().ok())
        .map(|away| {
            let spot = target + (-glam::Vec2::new(200.0, 260.0).normalize() * away).as_ivec2();
            preview_edits(&generator, spot)
        })
        .unwrap_or_default();
    load_preview_lod(
        &mut renderer,
        &generator,
        center,
        PREVIEW_RINGS,
        preview_lod_edge(radius),
        lod::MAX_LEVELS,
        &edits,
    );
    // Туман как в игре: до края дальнего рельефа (app.rs, `apply_lod`).
    let fog_end = (PREVIEW_RINGS.horizon * CHUNK_SIZE as i32) as f32 * 0.95;
    renderer.set_fog_range(fog_end * 0.25, fog_end);
    let side = TINT_MAP_SIZE as i32 * TINT_TEXEL;
    let tint_origin = target - glam::IVec2::splat(side / 2);
    let pixels = generator.climate_tint_maps(tint_origin, TINT_MAP_SIZE, TINT_TEXEL, TINT_SCALE);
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

/// Одни и те же места в разное время суток — лист `target/atmosphere-preview.png` (строки —
/// места, столбцы — рассвет, утро, полдень, закат, сумерки, ночь) и кадры по одному
/// `target/atmosphere-{место}-{время}.png`. Небо — от настоящих часов мира, как в игре.
/// Свои места — `ATMOSPHERE_SPOTS="x,z,высота,dx,dy,dz;…"` (высота глаз над землёй или водой
/// и направление взгляда). Запуск: `cargo test --release atmosphere_preview -- --ignored`.
#[test]
#[ignore]
fn atmosphere_preview() {
    use crate::simulation::time::{DAY_LENGTH, WorldClock};
    use crate::world::generation::{SEA_LEVEL, TerrainGenerator};

    const TIMES: [(&str, f64); 6] = [
        ("dawn", 0.015),
        ("morning", 0.07),
        ("noon", 0.22),
        ("sunset", 0.482),
        ("dusk", 0.515),
        ("night", 0.68),
    ];
    let Some((device, queue)) = headless_device() else {
        eprintln!("GPU недоступен — превью не построено");
        return;
    };
    let (width, height) = (1280_u32, 720_u32);
    let mut renderer = Renderer::headless(device, queue, width, height);
    let generator = TerrainGenerator::new(42);
    let radius = 14;
    load_preview_world(&mut renderer, &generator, glam::IVec2::ZERO, radius, true, &[]);
    load_preview_lod(
        &mut renderer,
        &generator,
        glam::IVec2::ZERO,
        PREVIEW_RINGS,
        preview_lod_edge(radius),
        lod::MAX_LEVELS,
        &lod::LodEdits::new(),
    );
    let fog_end = (PREVIEW_RINGS.horizon * CHUNK_SIZE as i32) as f32 * 0.95;
    renderer.set_fog_range(fog_end * 0.25, fog_end);
    let side = TINT_MAP_SIZE as i32 * TINT_TEXEL;
    let origin = -glam::IVec2::splat(side / 2);
    let tint = generator.climate_tint_maps(origin, TINT_MAP_SIZE, TINT_TEXEL, TINT_SCALE);
    renderer.set_biome_tint(origin, &tint);

    let spots = std::env::var("ATMOSPHERE_SPOTS").unwrap_or(ATMOSPHERE_SPOTS.to_string());
    let spots: Vec<Vec<f32>> = spots
        .split(';')
        .map(|spot| spot.split(',').map(|n| n.trim().parse().unwrap()).collect())
        .collect();
    // Лист — кадры, уменьшенные вдвое (среднее по 2×2).
    let (tile_w, tile_h) = (width as usize / 2, height as usize / 2);
    let sheet_w = tile_w * TIMES.len();
    let mut sheet = vec![255_u8; sheet_w * tile_h * spots.len() * 4];
    let target = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
    for (row, spot) in spots.iter().enumerate() {
        let &[x, z, above, dx, dy, dz] = spot.as_slice() else {
            panic!("место — шесть чисел: x,z,высота,dx,dy,dz");
        };
        let ground = generator.height(x as i32, z as i32).max(SEA_LEVEL) as f32;
        let eye = Vec3::new(x, ground + 1.0 + above, z);
        let mut camera = Camera::looking_at(eye, eye + Vec3::new(dx, dy, dz));
        camera.z_far = fog_end * 1.5;
        for (column, (name, time)) in TIMES.into_iter().enumerate() {
            let clock = WorldClock {
                seconds: DAY_LENGTH * (1.0 + time),
            };
            renderer.set_atmosphere(Atmosphere {
                sky_color: clock.sky_color(),
                daylight: clock.daylight(),
                time: clock.seconds,
                sun_angle: clock.sun_angle(),
                ..Atmosphere::default()
            });
            // Дальние каскады теней обновляются через кадр: несколько кадров до снимка.
            for _ in 0..3 {
                renderer.render_to_pixels(&camera);
            }
            let pixels = renderer.render_to_pixels(&camera);
            let path = target.join(format!("atmosphere-{row}-{name}.png"));
            std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
            for y in 0..tile_h {
                for x in 0..tile_w {
                    let to = ((row * tile_h + y) * sheet_w + column * tile_w + x) * 4;
                    for channel in 0..3 {
                        let sum: u32 = [(0, 0), (1, 0), (0, 1), (1, 1)]
                            .into_iter()
                            .map(|(i, j)| {
                                let from = ((y * 2 + j) * width as usize + x * 2 + i) * 4;
                                u32::from(pixels[from + channel])
                            })
                            .sum();
                        sheet[to + channel] = (sum / 4) as u8;
                    }
                }
            }
        }
    }
    let path = target.join("atmosphere-preview.png");
    let sheet_h = (tile_h * spots.len()) as u32;
    std::fs::write(&path, png::encode_rgba(sheet_w as u32, sheet_h, &sheet)).unwrap();
    println!("атмосфера: {}", path.display());
}

/// Места `atmosphere_preview`: берег против заката, взгляд сверху, лес вблизи.
const ATMOSPHERE_SPOTS: &str = "10,12,6,-1,-0.05,0.2;60,40,30,-1,-0.15,-0.3;60,20,3,1,0.02,0.4;-30,-30,3,-1,0,0.35;-30,-30,3,0.3,0.45,-1";

/// Все породы деревьев в ряд на ровной траве → `target/trees-preview-1.png`, `-2.png`, `-3.png`.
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
        for x in -24..240 {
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
        for cx in -2..=15 {
            let column = glam::IVec2::new(cx, cz);
            let light = compute_column_light(&LightRegion::gather(&world, column));
            world.set_column_light(column, light);
        }
    }
    // Без дальнего рельефа: чанки видны до тумана.
    renderer.set_lod_clip(glam::Vec2::new(80.0, 0.0), 1000.0, 32.0);
    renderer.set_fog_range(300.0, 620.0);
    renderer.set_atmosphere(Atmosphere {
        sun_angle: 1.1,
        ..Atmosphere::default()
    });
    // Все чанки — как рядом с игроком (пятна листвы), `-flat` — как вдали.
    let masks = renderer.pixel_masks();
    for (suffix, detail) in [("", Some(&masks)), ("-flat", None)] {
        for cz in -1..=0 {
            for cx in -1..=14 {
                let column = glam::IVec2::new(cx, cz);
                let light = world.column_light(column).unwrap().clone();
                for cy in 3..8 {
                    let pos = ChunkPos(glam::IVec3::new(cx, cy, cz));
                    if world.chunk(pos).is_some() {
                        let snapshot = NeighborhoodSnapshot::gather(&world, pos, light.clone());
                        renderer.upload_chunk_mesh(
                            pos,
                            &build_chunk_mesh(&snapshot.build(), detail),
                            false,
                        );
                    }
                }
            }
        }
        // Четыре кадра по четыре породы; гиганты — в третьем, осенние — в четвёртом;
        // `close` — крона дуба вблизи.
        let shots = [
            ("1", Vec3::new(24.0, 84.0, 48.0), Vec3::new(24.0, 80.0, 0.0)),
            ("2", Vec3::new(88.0, 84.0, 48.0), Vec3::new(88.0, 80.0, 0.0)),
            ("3", Vec3::new(152.0, 84.0, 48.0), Vec3::new(152.0, 80.0, 0.0)),
            ("4", Vec3::new(216.0, 84.0, 48.0), Vec3::new(216.0, 80.0, 0.0)),
            ("close", Vec3::new(3.5, 70.5, 6.0), Vec3::new(1.0, 69.5, 0.0)),
            ("edge", Vec3::new(9.0, 71.5, 3.0), Vec3::new(-6.0, 71.0, 2.0)),
        ];
        for (name, eye, target) in shots {
            let pixels = renderer.render_to_pixels(&Camera::looking_at(eye, target));
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("target/trees-preview-{name}{suffix}.png"));
            std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
            println!("деревья: {}", path.display());
        }
    }
}

/// Стенка и пол из блоков с разными поверхностями (кладка, дерево, руды, камень) при
/// низком и высоком солнце, с картами материалов и без — `target/materials-scene-*.png`.
/// Запуск: `cargo test --release materials_scene_preview -- --ignored`.
#[test]
#[ignore]
fn materials_scene_preview() {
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
    let (width, height) = (1280, 720);
    let mut renderer = Renderer::headless(device, queue, width, height);
    let mut world = World::default();
    for z in -16..32 {
        for x in -16..48 {
            for y in 60..64 {
                world.set_block(glam::IVec3::new(x, y, z), BlockId::DIRT);
            }
            world.set_block(glam::IVec3::new(x, 64, z), BlockId::GRASS);
        }
    }
    // Полосы по 2 блока: стенка высотой 4 вдоль x (лицом к +z) и пол перед ней.
    let blocks = [
        BlockId::COBBLESTONE,
        BlockId::MOSSY_COBBLESTONE,
        BlockId::BRICKS,
        BlockId::PLANKS,
        BlockId::OAK_LOG,
        BlockId::IRON_ORE,
        BlockId::GOLD_ORE,
        BlockId::DIAMOND_ORE,
        BlockId::COAL_ORE,
        BlockId::STONE,
        BlockId::DIORITE,
        BlockId::SAND,
    ];
    for (i, block) in blocks.into_iter().enumerate() {
        for dx in 0..2 {
            let x = i as i32 * 2 + dx;
            for y in 65..69 {
                world.set_block(glam::IVec3::new(x, y, 0), block);
            }
            for z in 1..4 {
                world.set_block(glam::IVec3::new(x, 64, z), block);
            }
        }
    }
    for cz in -2..=2 {
        for cx in -2..=3 {
            let column = glam::IVec2::new(cx, cz);
            let light = compute_column_light(&LightRegion::gather(&world, column));
            world.set_column_light(column, light);
        }
    }
    for cz in -1..=1 {
        for cx in -1..=2 {
            let column = glam::IVec2::new(cx, cz);
            let light = world.column_light(column).unwrap().clone();
            for cy in 3..6 {
                let pos = ChunkPos(glam::IVec3::new(cx, cy, cz));
                if world.chunk(pos).is_some() {
                    let snapshot = NeighborhoodSnapshot::gather(&world, pos, light.clone());
                    renderer.upload_chunk_mesh(pos, &build_chunk_mesh(&snapshot.build(), None), false);
                }
            }
        }
    }
    renderer.set_lod_clip(glam::Vec2::new(16.0, 8.0), 1000.0, 32.0);
    renderer.set_fog_range(200.0, 400.0);
    let shots = [("low", 0.25, true), ("low-off", 0.25, false), ("high", 1.2, true)];
    for (name, sun_angle, materials) in shots {
        renderer.set_quality(RenderQuality {
            materials,
            ..RenderQuality::default()
        });
        renderer.set_atmosphere(Atmosphere {
            sun_angle,
            ..Atmosphere::default()
        });
        // Две половины ряда вблизи: левые шесть полос и правые шесть.
        for (half, center) in [(1, 6.0), (2, 18.0)] {
            let camera = Camera::looking_at(
                Vec3::new(center, 69.0, 8.5),
                Vec3::new(center, 66.0, 0.0),
            );
            let pixels = renderer.render_to_pixels(&camera);
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("target/materials-scene-{name}-{half}.png"));
            std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
            println!("материалы: {}", path.display());
        }
    }
    // Против низкого солнца вдоль пола: блики на кладке, рудах и дереве; после дождя
    // (`wet`) — мокрое и лужи.
    for (name, materials, wetness) in [
        ("glare", true, 0.0),
        ("glare-off", false, 0.0),
        ("wet", true, 1.0),
        ("wet-off", false, 1.0),
    ] {
        renderer.set_quality(RenderQuality {
            materials,
            ..RenderQuality::default()
        });
        renderer.set_atmosphere(Atmosphere {
            sun_angle: 0.3,
            wetness,
            ..Atmosphere::default()
        });
        let camera =
            Camera::looking_at(Vec3::new(5.0, 66.5, 4.0), Vec3::new(17.0, 64.5, 1.0));
        let pixels = renderer.render_to_pixels(&camera);
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("target/materials-scene-{name}.png"));
        std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
        println!("материалы: {}", path.display());
    }
}

/// Луг вблизи: высокая трава, папоротник, цветы, пучки низкой травы и поле пшеницы на
/// пашне. Снимки сбоку (`side`), под острым углом вдоль ряда (`grazing`) и сверху наискосок
/// (`above`) — с пиксельными растениями и с плоскими «крестиками», как вдали (`-flat`) —
/// `target/plants-preview-*.png`. Запуск: `cargo test --release plants_preview -- --ignored`.
#[test]
#[ignore]
fn plants_preview() {
    use crate::world::{
        World,
        block::BlockId,
        lighting::{LightRegion, compute_column_light},
        meshing::{NeighborhoodSnapshot, build_chunk_mesh, build_decor},
    };

    let Some((device, queue)) = headless_device() else {
        eprintln!("GPU недоступен — превью не построено");
        return;
    };
    let (width, height) = (1280, 720);
    let mut renderer = Renderer::headless(device, queue, width, height);
    let masks = renderer.pixel_masks();
    let mut world = World::default();
    for z in -16..32 {
        for x in -16..48 {
            for y in 60..64 {
                world.set_block(glam::IVec3::new(x, y, z), BlockId::DIRT);
            }
            world.set_block(glam::IVec3::new(x, 64, z), BlockId::GRASS);
        }
    }
    let mut rng = crate::world::noise::SplitMix64(7);
    for z in 0..12 {
        for x in 0..14 {
            let plant = match rng.next() % 12 {
                0..=3 => BlockId::SHORT_GRASS,
                4..=6 => BlockId::TALL_GRASS,
                7 => BlockId::FERN,
                8 => BlockId::YELLOW_FLOWER,
                9 => BlockId::RED_FLOWER,
                10 => BlockId::CORNFLOWER,
                _ => continue,
            };
            world.set_block(glam::IVec3::new(x, 65, z), plant);
        }
    }
    // Поле пшеницы всех стадий — по столбцу на стадию, по два ряда.
    for z in 0..12 {
        for x in 16..24 {
            world.set_block(glam::IVec3::new(x, 64, z), BlockId::FARMLAND);
            world.set_block(glam::IVec3::new(x, 65, z), BlockId::wheat((x - 16) as u8));
        }
    }
    for cz in -2..=2 {
        for cx in -2..=3 {
            let column = glam::IVec2::new(cx, cz);
            let light = compute_column_light(&LightRegion::gather(&world, column));
            world.set_column_light(column, light);
        }
    }
    renderer.set_lod_clip(glam::Vec2::new(16.0, 8.0), 1000.0, 32.0);
    renderer.set_fog_range(200.0, 400.0);
    renderer.set_atmosphere(Atmosphere {
        sun_angle: 0.6,
        ..Atmosphere::default()
    });
    let shots = [
        ("side", Vec3::new(7.0, 65.9, -2.5), Vec3::new(7.0, 65.4, 4.0)),
        // Вдоль ряда наискосок — «крестик» здесь виден с ребра.
        ("grazing", Vec3::new(-1.5, 65.5, -1.5), Vec3::new(8.0, 65.3, 8.0)),
        ("above", Vec3::new(4.0, 69.0, -4.0), Vec3::new(10.0, 65.0, 5.0)),
    ];
    for (suffix, detail) in [("", true), ("-flat", false)] {
        for cz in -1..=1 {
            for cx in -1..=2 {
                let column = glam::IVec2::new(cx, cz);
                let light = world.column_light(column).unwrap().clone();
                for cy in 3..6 {
                    let pos = ChunkPos(glam::IVec3::new(cx, cy, cz));
                    if world.chunk(pos).is_some() {
                        let snapshot = NeighborhoodSnapshot::gather(&world, pos, light.clone());
                        let neighborhood = snapshot.build();
                        let mut mesh = build_chunk_mesh(&neighborhood, detail.then_some(&masks));
                        mesh.decor = build_decor(&neighborhood, pos.origin(), &masks);
                        renderer.upload_chunk_mesh(pos, &mesh, true);
                    }
                }
            }
        }
        for (name, eye, target) in shots {
            let pixels = renderer.render_to_pixels(&Camera::looking_at(eye, target));
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("target/plants-preview-{name}{suffix}.png"));
            std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
            println!("растения: {}", path.display());
        }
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
    // Два ряда: первая половина видов — дальний ряд, вторая — ближний.
    let half = STRUCTURE_KINDS.len().div_ceil(2);
    let mut widest = 0;
    for (row, kinds) in [(0..half), (half..STRUCTURE_KINDS.len())].into_iter().enumerate() {
        let mut x = 0;
        let row_z = if row == 0 { -40 } else { 0 };
        for kind in kinds {
            let template = templates.structure_template(kind, Rotation(0));
            let size = template.size();
            // Подземелье — тоже на траве: превью показывает шаблон, а не место.
            let origin = glam::IVec3::new(x, 64 - template.ground, row_z - size.z / 2);
            let columns = (glam::IVec2::splat(-1000), glam::IVec2::splat(1000));
            let siting = Siting::Surface { max_drop: 0 };
            let foundation = STRUCTURE_KINDS[kind].foundation;
            build_structure(template, siting, foundation, origin, columns, &mut edits);
            x += size.x + 4;
        }
        widest = widest.max(x);
    }
    let edits: Vec<_> = edits.0.into_iter().collect();
    let center = widest / 2;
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
        Camera::looking_at(Vec3::new(center, 92.0, 48.0), Vec3::new(center, 62.0, -22.0));
    let pixels = renderer.render_to_pixels(&camera);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/structures-preview.png");
    std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
    println!("постройки: {}", path.display());
}

/// Лист кадров анимаций мобов в `target/animation-preview.png`: строки — виды (последняя —
/// детёныш свиньи), столбцы — `mob_models::SHEET_COLUMNS` (покой, шаг, бег, моргание, удар,
/// действие, прыжок). Смотреть глазами при изменении анимаций.
/// Запуск: `cargo test animation_preview -- --ignored`.
#[test]
#[ignore]
fn animation_preview() {
    use crate::simulation::mobs::MobKind;

    let Some((device, queue)) = headless_device() else {
        eprintln!("GPU недоступен — превью не построено");
        return;
    };
    let (width, height) = (1280, 1280);
    let mut renderer = Renderer::headless(device, queue, width, height);
    renderer.set_fog_range(500.0, 1000.0);
    let rows: Vec<(MobKind, bool)> = MobKind::ALL
        .into_iter()
        .map(|kind| (kind, false))
        .chain([(MobKind::Pig, true)])
        .collect();
    let spacing = 2.4;
    let mut boxes = Vec::new();
    for (row, &(kind, baby)) in rows.iter().enumerate() {
        for (column, (mut view, shape)) in crate::mob_models::sheet(kind, baby).into_iter().enumerate() {
            view.position = Vec3::new(column as f32 * spacing, -(row as f32) * spacing, 0.0);
            // Три четверти: лицом к камере и чуть вправо.
            view.yaw = std::f32::consts::PI - 0.9;
            crate::mob_models::mob_boxes(&view, shape, 1.0, &mut boxes);
        }
    }
    renderer.set_models(boxes);
    let columns = crate::mob_models::SHEET_COLUMNS.len() as f32;
    let center = Vec3::new(
        (columns - 1.0) * spacing * 0.5,
        -(rows.len() as f32 - 1.0) * spacing * 0.5 + 1.2,
        0.0,
    );
    let camera = Camera::looking_at(center + Vec3::new(0.0, 3.0, 15.0), center);
    let pixels = renderer.render_to_pixels(&camera);
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/animation-preview.png");
    std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
    println!("превью: {}", path.display());

    // Второй лист: другой игрок в ряд по `PLAYER_SHEET_COLUMNS`.
    let mut boxes = Vec::new();
    let mut items = Vec::new();
    for (column, (mut view, shape)) in crate::mob_models::player_sheet().into_iter().enumerate() {
        view.position += Vec3::new(column as f32 * 1.8, 0.0, 0.0);
        if view.sleeping {
            // Лежит головой к своему столбцу, ногами — к соседнему (`yaw` = π/2, к +X).
            view.position += Vec3::new(-0.8, 0.6, 0.0);
        } else {
            view.yaw = std::f32::consts::PI - 0.9;
            items.extend(crate::mob_models::player_item(&view, shape, 1.0));
        }
        crate::mob_models::player_boxes(&view, shape, 1.0, &mut boxes);
    }
    renderer.set_models(boxes);
    renderer.set_items(items, Vec::new());
    let columns = crate::mob_models::PLAYER_SHEET_COLUMNS.len() as f32;
    let center = Vec3::new((columns - 1.0) * 1.8 * 0.5, 1.0, 0.0);
    let camera = Camera::looking_at(center + Vec3::new(0.0, 2.0, 10.5), center);
    let pixels = renderer.render_to_pixels(&camera);
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/animation-preview-2.png");
    std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
    println!("превью: {}", path.display());

    // Третий кадр: морды крупно — виды в покое и игрок, почти анфас, головы на одной высоте.
    let mut boxes = Vec::new();
    let faces = MobKind::ALL.len() + 1;
    for (index, kind) in MobKind::ALL.into_iter().enumerate() {
        let (mut view, shape) = crate::mob_models::sheet(kind, false)[0];
        let head = kind.size().1;
        view.position = Vec3::new(index as f32 * 1.3, 1.8 - head, 0.0);
        view.yaw = std::f32::consts::PI - 0.25;
        crate::mob_models::mob_boxes(&view, shape, 1.0, &mut boxes);
    }
    let (mut player, shape) = crate::mob_models::player_sheet()[0];
    player.position = Vec3::new(MobKind::ALL.len() as f32 * 1.3, 0.0, 0.0);
    player.yaw = std::f32::consts::PI - 0.25;
    crate::mob_models::player_boxes(&player, shape, 1.0, &mut boxes);
    renderer.set_models(boxes);
    renderer.set_items(Vec::new(), Vec::new());
    let center = Vec3::new((faces as f32 - 1.0) * 1.3 * 0.5, 1.6, 0.0);
    let camera = Camera::looking_at(center + Vec3::new(0.0, 0.3, 8.5), center);
    let pixels = renderer.render_to_pixels(&camera);
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/animation-preview-3.png");
    std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
    println!("превью: {}", path.display());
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

    // Оттенки травы и листвы по климату — как в игре.
    let tint_origin = -glam::IVec2::splat(TINT_MAP_SIZE as i32 * TINT_TEXEL / 2);
    let tint = generator.climate_tint_maps(tint_origin, TINT_MAP_SIZE, TINT_TEXEL, TINT_SCALE);
    renderer.set_biome_tint(tint_origin, &tint);

    // Дальний рельеф — ближние уровни (до километра).
    load_preview_lod(
        &mut renderer,
        &generator,
        glam::IVec2::ZERO,
        PREVIEW_RINGS,
        preview_lod_edge(radius),
        3,
        &lod::LodEdits::new(),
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
    for (index, kind) in [
        MobKind::Pig,
        MobKind::Sheep,
        MobKind::Cow,
        MobKind::Zombie,
        MobKind::Deer,
        MobKind::Goat,
        MobKind::Duck,
    ]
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
        // Мобы пять секунд стоят: дышат, оглядываются, начинают действия на месте.
        let view = mob.view();
        let mut animator = crate::mob_models::MobAnimator::new(&view);
        for frame in 0..300 {
            let around = crate::mob_models::Around {
                time: 2.0 + frame as f32 / 60.0,
                distance: 7.0,
                ..Default::default()
            };
            animator.update(&view, &around, 1.0 / 60.0);
        }
        crate::mob_models::mob_boxes(&view, animator.shape(), 1.0, &mut boxes);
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
    // Замах: счётчик вырос, прошло 0.35 замаха.
    let mut animator = crate::mob_models::PlayerAnimator::new(&other);
    let other = crate::net::protocol::PlayerView { swings: 1, ..other };
    let around = crate::mob_models::Around {
        distance: 3.0,
        ..Default::default()
    };
    animator.update(&other, &around, 0.0);
    animator.update(&other, &around, 0.35 * crate::hand::SWING_TIME);
    let shape = animator.shape();
    let mut boxes = Vec::new();
    crate::mob_models::player_boxes(&other, shape, 1.0, &mut boxes);
    renderer.set_models(boxes);
    let mut held = crate::mob_models::player_item(&other, shape, 1.0)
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

    // Пятый кадр: открытый экран карты мира поверх игры; разведана полоса пути.
    let view = crate::world::map::MapView {
        center: glam::IVec2::new(8, 8),
        scale: 4,
        size: MAP_SIZE,
    };
    let mut fog = crate::world::map::Exploration::default();
    for step in 0..12 {
        fog.reveal(step as f32 * 60.0 - 300.0, step as f32 * 25.0 - 150.0, 150.0);
    }
    renderer.set_map_image(&crate::world::map::render(&generator, view, Some(&fog)));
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
    let pipelines = WorldPipelines::new(&device, &block_textures, format, None);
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
    let _gi = gi::Gi::new(&device);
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
    frame.icon_part(1.0, 10.0, 16.0, 3, [0.0, 0.0, 1.0, 1.0]);
    ui.upload(&device, &queue, &frame);
    let error = pollster::block_on(scope.pop());

    assert!(error.is_none(), "{error:?}");
}

/// Предметы в своей руке на фоне неба: сетка 4 × 2 кадров (кирка, меч, топор, лопата,
/// палка, факел, яблоко, земля) — `target/hand-preview.png`; `HAND_SWING=0.4` — кадр замаха.
/// Запуск: `cargo test hand_preview -- --ignored`.
#[test]
#[ignore]
fn hand_preview() {
    use crate::items::{ItemId, ToolKind, ToolTier};

    let Some((device, queue)) = headless_device() else {
        eprintln!("GPU недоступен — превью не построено");
        return;
    };
    let (width, height) = (640, 400);
    let mut renderer = Renderer::headless(device, queue, width, height);
    let swing: f32 = std::env::var("HAND_SWING")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0.0);
    let items = [
        ItemId::tool(ToolKind::Pickaxe, ToolTier::Iron),
        ItemId::tool(ToolKind::Sword, ToolTier::Diamond),
        ItemId::tool(ToolKind::Axe, ToolTier::Stone),
        ItemId::tool(ToolKind::Shovel, ToolTier::Wood),
        ItemId::STICK,
        ItemId::TORCH,
        ItemId::APPLE,
        ItemId::DIRT,
    ];
    let camera = Camera::looking_at(Vec3::new(0.0, 80.0, 0.0), Vec3::new(0.0, 79.0, -4.0));
    let (columns, rows) = (4, 2);
    let mut sheet = vec![0u8; (width * height * 4) as usize * columns * rows];
    let sheet_row = width as usize * columns * 4;
    for (index, item) in items.into_iter().enumerate() {
        let mut hand = crate::hand::Hand::default();
        hand.update(1.0, Some(item), 0.0, false);
        hand.update(1.0, Some(item), 0.0, false);
        if swing > 0.0 {
            hand.swing();
            hand.update(swing * crate::hand::SWING_TIME, Some(item), 0.0, false);
        }
        renderer.set_items(Vec::new(), hand.draws(camera.position, camera.forward(), 1.0));
        let pixels = renderer.render_to_pixels(&camera);
        let (cx, cy) = (index % columns, index / columns);
        for y in 0..height as usize {
            let src = &pixels[y * width as usize * 4..(y + 1) * width as usize * 4];
            let start = (cy * height as usize + y) * sheet_row + cx * width as usize * 4;
            sheet[start..start + src.len()].copy_from_slice(src);
        }
    }
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/hand-preview.png");
    let sheet_width = width * columns as u32;
    let sheet_height = height * rows as u32;
    std::fs::write(&path, png::encode_rgba(sheet_width, sheet_height, &sheet)).unwrap();
    println!("превью: {}", path.display());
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
    for variant in (0..8).filter(|&variant| variant != 5).chain(10..14) {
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

    // Интерфейс нарисован: заметная доля пикселей — не цвет очистки.
    let drawn = pixels
        .chunks(4)
        .filter(|p| p[0].abs_diff(160) > 12 || p[2].abs_diff(243) > 12)
        .count();
    assert!(drawn > 1000, "нарисованных пикселей {drawn}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("target/hud-preview-{variant}.png"));
    std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
    println!("превью: {}", path.display());
}

/// Минимальный кодировщик PNG для превью в тестах: RGBA 8 бит, deflate без сжатия.
/// Сетка ячеек по `columns` в ряд; в ячейке — плитки RGBA 16×16 рядом, ×8 на шахматном
/// фоне (видна прозрачность). Возвращает ширину, высоту и пиксели.
fn texture_grid(cells: &[Vec<&[u8]>], columns: u32) -> (u32, u32, Vec<u8>) {
    const SIZE: u32 = 16;
    const ZOOM: u32 = 8;
    let tiles = cells.iter().map(Vec::len).max().unwrap_or(1) as u32;
    let tile = SIZE * ZOOM;
    let (cell_width, cell_height) = (tiles * tile + 4, tile + 4);
    let rows = (cells.len() as u32).div_ceil(columns);
    let (width, height) = (columns * cell_width, rows * cell_height);
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let light = ((x / 8 + y / 8) % 2) as u8 * 60 + 120;
            let i = ((y * width + x) * 4) as usize;
            pixels[i..i + 4].copy_from_slice(&[light, light, light, 255]);
        }
    }
    for (index, cell) in cells.iter().enumerate() {
        let (cx, oy) = (
            (index as u32 % columns) * cell_width,
            (index as u32 / columns) * cell_height,
        );
        for (n, texels) in cell.iter().enumerate() {
            let ox = cx + n as u32 * tile;
            for y in 0..tile {
                for x in 0..tile {
                    let t = (((y / ZOOM) * SIZE + x / ZOOM) * 4) as usize;
                    if texels[t + 3] == 0 {
                        continue;
                    }
                    let i = (((oy + y) * width + ox + x) * 4) as usize;
                    pixels[i..i + 3].copy_from_slice(&texels[t..t + 3]);
                }
            }
        }
    }
    (width, height, pixels)
}

/// Все слои текстур, как в игре (с единой палитрой), — `target/textures-preview.png`;
/// без неё — `target/textures-preview-raw.png`; изменённые палитрой слои парами «до | после» —
/// `target/palette-preview.png`. Запуск: `cargo test textures_preview -- --ignored`.
#[test]
#[ignore]
fn textures_preview() {
    let dir = std::path::Path::new(texture_pack::TEXTURES_DIR);
    let (raw, _) = texture_pack::load_all(dir, 16, false);
    let (unified, _) = texture_pack::load_all(dir, 16, true);
    let target = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
    let save = |name: &str, cells: Vec<Vec<&[u8]>>, columns: u32| {
        let (width, height, pixels) = texture_grid(&cells, columns);
        let path = target.join(name);
        std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
        println!("{}", path.display());
    };
    save(
        "textures-preview.png",
        unified.iter().map(|l| vec![l.pixels.as_slice()]).collect(),
        7,
    );
    save(
        "textures-preview-raw.png",
        raw.iter().map(|l| vec![l.pixels.as_slice()]).collect(),
        7,
    );
    let changed: Vec<Vec<&[u8]>> = raw
        .iter()
        .zip(&unified)
        .filter(|(r, u)| r.pixels != u.pixels)
        .map(|(r, u)| vec![r.pixels.as_slice(), u.pixels.as_slice()])
        .collect();
    println!("изменено палитрой: {}", changed.len());
    save("palette-preview.png", changed, 5);
}

/// Карты материалов всех слоёв: у каждой текстуры три плитки ×8 — цвет, рельеф (освещён
/// слева сверху) и гладкость с высотой (красный — гладкость, зелёный — высота) —
/// `target/materials-preview.png`. Запуск: `cargo test materials_preview -- --ignored`.
#[test]
#[ignore]
fn materials_preview() {
    use crate::world::block::TextureId;

    const SIZE: u32 = 16;
    const ZOOM: u32 = 6;
    const COLUMNS: u32 = 4;
    let tile = SIZE * ZOOM;
    let cell_width = tile * 3 + 12;
    let cell_height = tile + 4;
    let rows = (TextureId::ALL.len() as u32).div_ceil(COLUMNS);
    let (width, height) = (COLUMNS * cell_width, rows * cell_height);
    let mut pixels = vec![40u8; (width * height * 4) as usize];
    let light = {
        let (x, y, z) = (-0.5f32, -0.5f32, 0.7f32);
        let length = (x * x + y * y + z * z).sqrt();
        [x / length, y / length, z / length]
    };
    let pack = std::path::Path::new(texture_pack::TEXTURES_DIR);
    for (index, texture) in TextureId::ALL.into_iter().enumerate() {
        let (color, overlay) = match texture_pack::load_layer(pack, texture, SIZE) {
            Some(layer) => (layer.pixels, layer.overlay),
            None => (placeholder_textures::generate(texture, SIZE), None),
        };
        let maps = super::material_maps::layer_levels(texture, &color, overlay.as_deref(), SIZE);
        let (ox, oy) = (
            (index as u32 % COLUMNS) * cell_width,
            (index as u32 / COLUMNS) * cell_height,
        );
        for y in 0..tile {
            for x in 0..tile {
                let t = (((y / ZOOM) * SIZE + x / ZOOM) * 4) as usize;
                let (nx, ny) = (maps[t] as f32 / 127.5 - 1.0, maps[t + 1] as f32 / 127.5 - 1.0);
                let nz = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
                let lit = (nx * light[0] + ny * light[1] + nz * light[2]).max(0.0);
                let shade = (lit * 230.0) as u8;
                let tiles = [
                    [color[t], color[t + 1], color[t + 2]],
                    [shade, shade, shade],
                    [maps[t + 2], maps[t + 3], 0],
                ];
                for (n, rgb) in tiles.into_iter().enumerate() {
                    let px = ox + n as u32 * (tile + 4) + x;
                    let i = (((oy + y) * width + px) * 4) as usize;
                    pixels[i..i + 3].copy_from_slice(&rgb);
                    pixels[i + 3] = 255;
                }
            }
        }
    }
    for alpha in pixels.chunks_mut(4) {
        alpha[3] = 255;
    }
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/materials-preview.png");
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

/// Снег рядом с игроком: поле слоёв разной высоты с бугром, снег у стены и на краю обрыва —
/// сугробами из пикселей и ровными слоями, как вдали (`-flat`) — `target/snow-preview-*.png`.
/// Запуск: `cargo test --release snow_preview -- --ignored`.
#[test]
#[ignore]
fn snow_preview() {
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
    let (width, height) = (1280, 720);
    let mut renderer = Renderer::headless(device, queue, width, height);
    let masks = renderer.pixel_masks();
    let mut world = World::default();
    // Плато до x = 20, дальше обрыв на 4 блока; бугор в блок высотой.
    let ground = |x: i32, z: i32| {
        if x >= 20 {
            60
        } else if (8..12).contains(&x) && (2..6).contains(&z) {
            65
        } else {
            64
        }
    };
    let mut rng = crate::world::noise::SplitMix64(11);
    for z in -16..32 {
        for x in -16..48 {
            let top = ground(x, z);
            for y in 56..top {
                world.set_block(glam::IVec3::new(x, y, z), BlockId::STONE);
            }
            world.set_block(glam::IVec3::new(x, top, z), BlockId::GRASS);
            if (-4..28).contains(&x) && (-4..16).contains(&z) {
                // У стены (z = 11) снега больше — намело.
                let eighths = if z == 11 { 6 } else { 2 + (rng.next() % 3) as u8 };
                world.set_block(glam::IVec3::new(x, top + 1, z), BlockId::snow_layer(eighths));
            }
        }
    }
    for x in 0..16 {
        for y in 65..69 {
            world.set_block(glam::IVec3::new(x, y, 12), BlockId::COBBLESTONE);
        }
    }
    for cz in -2..=2 {
        for cx in -2..=3 {
            let column = glam::IVec2::new(cx, cz);
            let light = compute_column_light(&LightRegion::gather(&world, column));
            world.set_column_light(column, light);
        }
    }
    renderer.set_lod_clip(glam::Vec2::new(16.0, 8.0), 1000.0, 32.0);
    renderer.set_fog_range(200.0, 400.0);
    renderer.set_atmosphere(Atmosphere {
        sun_angle: 0.6,
        ..Atmosphere::default()
    });
    let shots = [
        ("slope", Vec3::new(6.0, 67.5, -3.0), Vec3::new(10.0, 65.2, 5.0)),
        ("wall", Vec3::new(4.0, 66.8, 7.0), Vec3::new(8.0, 65.6, 11.5)),
        ("edge", Vec3::new(24.5, 64.0, 2.0), Vec3::new(19.5, 65.2, 5.0)),
    ];
    for (suffix, detail) in [("", true), ("-flat", false)] {
        for cz in -1..=1 {
            for cx in -1..=2 {
                let column = glam::IVec2::new(cx, cz);
                let light = world.column_light(column).unwrap().clone();
                for cy in 3..6 {
                    let pos = ChunkPos(glam::IVec3::new(cx, cy, cz));
                    if world.chunk(pos).is_some() {
                        let snapshot = NeighborhoodSnapshot::gather(&world, pos, light.clone());
                        let mesh =
                            build_chunk_mesh(&snapshot.build(), detail.then_some(&masks));
                        renderer.upload_chunk_mesh(pos, &mesh, false);
                    }
                }
            }
        }
        for (name, eye, target) in shots {
            let pixels = renderer.render_to_pixels(&Camera::looking_at(eye, target));
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("target/snow-preview-{name}{suffix}.png"));
            std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
            println!("снег: {}", path.display());
        }
    }
}

/// Рамы и пластины с просветами рядом с игроком: лестница на стене, двери (закрытая и
/// открытая), люки, стеклянная стена 3 × 2 и одиночное стекло — из пикселей и прежними
/// формами, как вдали (`-flat`) — `target/frames-preview-*.png`.
/// Запуск: `cargo test --release frames_preview -- --ignored`.
#[test]
#[ignore]
fn frames_preview() {
    use crate::world::{
        World,
        block::{BlockId, Facing},
        lighting::{LightRegion, compute_column_light},
        meshing::{NeighborhoodSnapshot, build_chunk_mesh},
    };

    let Some((device, queue)) = headless_device() else {
        eprintln!("GPU недоступен — превью не построено");
        return;
    };
    let (width, height) = (1280, 720);
    let mut renderer = Renderer::headless(device, queue, width, height);
    let masks = renderer.pixel_masks();
    let mut world = World::default();
    for z in -16..32 {
        for x in -16..48 {
            for y in 60..64 {
                world.set_block(glam::IVec3::new(x, y, z), BlockId::DIRT);
            }
            world.set_block(glam::IVec3::new(x, 64, z), BlockId::GRASS);
        }
    }
    // Стена из досок вдоль x на z = 8, лицом к −z.
    for x in 0..16 {
        for y in 65..69 {
            world.set_block(glam::IVec3::new(x, y, 8), BlockId::PLANKS);
        }
    }
    for y in 65..69 {
        world.set_block(glam::IVec3::new(2, y, 7), BlockId::ladder(Facing::North));
    }
    // Дверные проёмы: закрытая и открытая двери.
    for (x, open) in [(5, false), (7, true)] {
        world.set_block(glam::IVec3::new(x, 65, 8), BlockId::door(false, Facing::North, open));
        world.set_block(glam::IVec3::new(x, 66, 8), BlockId::door(true, Facing::North, open));
    }
    // Стеклянное окно 3 × 2 в стене и одиночное стекло перед ней.
    for x in 10..13 {
        for y in 66..68 {
            world.set_block(glam::IVec3::new(x, y, 8), BlockId::GLASS);
        }
    }
    world.set_block(glam::IVec3::new(12, 65, 5), BlockId::GLASS);
    // Люки: закрытый на земле, открытый у стены.
    world.set_block(glam::IVec3::new(8, 65, 5), BlockId::trapdoor(Facing::North, false));
    world.set_block(glam::IVec3::new(9, 65, 7), BlockId::trapdoor(Facing::North, true));
    for cz in -2..=2 {
        for cx in -2..=3 {
            let column = glam::IVec2::new(cx, cz);
            let light = compute_column_light(&LightRegion::gather(&world, column));
            world.set_column_light(column, light);
        }
    }
    renderer.set_lod_clip(glam::Vec2::new(16.0, 8.0), 1000.0, 32.0);
    renderer.set_fog_range(200.0, 400.0);
    renderer.set_atmosphere(Atmosphere {
        sun_angle: 0.8,
        ..Atmosphere::default()
    });
    let shots = [
        ("front", Vec3::new(7.0, 67.0, 1.0), Vec3::new(7.0, 66.5, 8.0)),
        ("ladder", Vec3::new(4.5, 67.0, 5.5), Vec3::new(2.5, 66.5, 7.8)),
        ("doors", Vec3::new(3.5, 66.8, 5.0), Vec3::new(7.0, 66.0, 8.0)),
        ("glass", Vec3::new(14.5, 67.0, 4.0), Vec3::new(11.0, 66.5, 7.0)),
    ];
    for (suffix, detail) in [("", true), ("-flat", false)] {
        for cz in -1..=1 {
            for cx in -1..=2 {
                let column = glam::IVec2::new(cx, cz);
                let light = world.column_light(column).unwrap().clone();
                for cy in 3..6 {
                    let pos = ChunkPos(glam::IVec3::new(cx, cy, cz));
                    if world.chunk(pos).is_some() {
                        let snapshot = NeighborhoodSnapshot::gather(&world, pos, light.clone());
                        let mesh =
                            build_chunk_mesh(&snapshot.build(), detail.then_some(&masks));
                        renderer.upload_chunk_mesh(pos, &mesh, false);
                    }
                }
            }
        }
        for (name, eye, target) in shots {
            let pixels = renderer.render_to_pixels(&Camera::looking_at(eye, target));
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("target/frames-preview-{name}{suffix}.png"));
            std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
            println!("рамы: {}", path.display());
        }
    }
}

/// Комната для сравнения GI: цветная стена, окно и лава за камерой.
fn gi_fixture(renderer: &mut Renderer, lava: bool) -> crate::world::World {
    use crate::world::{
        World,
        block::BlockId,
        lighting::{LightRegion, compute_column_light},
        meshing::{NeighborhoodSnapshot, build_chunk_mesh},
    };
    use glam::{IVec2, IVec3};
    let mut world = World::default();
    for z in 0..16 {
        for x in 0..16 {
            world.set_block(IVec3::new(x, 64, z), BlockId::STONE);
            world.set_block(IVec3::new(x, 73, z), BlockId::STONE);
            for y in 65..73 {
                if x == 0 || x == 15 || z == 0 || z == 15 {
                    let window = !lava && z == 0 && (5..10).contains(&x) && (67..72).contains(&y);
                    if !window {
                        world.set_block(
                            IVec3::new(x, y, z),
                            if x == 0 {
                                BlockId::RED_TERRACOTTA
                            } else {
                                BlockId::STONE
                            },
                        );
                    }
                }
            }
        }
    }
    if lava {
        for z in 12..15 {
            for x in 2..14 {
                world.set_block(IVec3::new(x, 65, z), BlockId::LAVA);
            }
        }
    }
    for cz in -2..=2 {
        for cx in -2..=2 {
            let column = IVec2::new(cx, cz);
            world.set_column_light(
                column,
                compute_column_light(&LightRegion::gather(&world, column)),
            );
        }
    }
    for cy in 3..5 {
        let pos = ChunkPos(IVec3::new(0, cy, 0));
        if world.chunk(pos).is_some() {
            let snapshot = NeighborhoodSnapshot::gather(
                &world,
                pos,
                world.column_light(pos.column()).unwrap().clone(),
            );
            renderer.upload_chunk_mesh(pos, &build_chunk_mesh(&snapshot.build(), None), false);
        }
    }
    renderer.set_crosshair_visible(false);
    renderer.set_lod_clip(glam::Vec2::splat(8.0), 1000.0, 0.0);
    renderer.set_fog_range(200.0, 400.0);
    renderer.set_atmosphere(Atmosphere {
        sun_angle: 0.9,
        time: 0.0,
        held_light: 0,
        ..Atmosphere::default()
    });
    world
}

#[test]
fn gi_changes_offscreen_lighting_and_switches_cleanly() {
    use crate::world::block::BlockId;
    use glam::{IVec3, Vec3};
    let Some((device, queue)) = headless_device() else {
        return;
    };
    let mut renderer = Renderer::headless(device, queue, 256, 192);
    let mut world = gi_fixture(&mut renderer, true);
    renderer.set_quality(RenderQuality {
        volumetric_clouds: false,
        ..RenderQuality::default()
    });
    let camera = Camera::looking_at(Vec3::new(8.0, 68.0, 10.0), Vec3::new(5.0, 66.0, 3.0));
    let base = renderer.render_to_pixels(&camera);
    // Кэш копит свет во времени: сравнение — после установления, с допуском на шум.
    let settle = |renderer: &mut Renderer, frames: usize| {
        for _ in 0..frames {
            renderer.render_to_pixels(&camera);
        }
        renderer.render_to_pixels(&camera)
    };
    let difference = |a: &[u8], b: &[u8]| {
        a.iter().zip(b).map(|(&x, &y)| f64::from(x.abs_diff(y))).sum::<f64>() / a.len() as f64
    };
    for level in 1..=3 {
        renderer.set_quality(RenderQuality {
            gi: level,
            volumetric_clouds: false,
            ssao: level != 2,
            ..RenderQuality::default()
        });
        for _ in 0..8 {
            renderer.update_gi_world(&world, camera.position);
        }
        let first = renderer.render_to_pixels(&camera);
        assert_ne!(first, base, "GI не изменило свет от источника за камерой");
        let on = settle(&mut renderer, 40);
        let next = renderer.render_to_pixels(&camera);
        let noise = difference(&on, &next);
        assert!(noise < 0.3, "неподвижный свет мерцает: {noise}");
    }
    // Меняется только мир трассировки: меш источника остаётся прежним и вне поля зрения.
    let lit = settle(&mut renderer, 40);
    // Устоявшийся свет медленно колеблется (длинная история): допуск — доли уровня яркости
    // в среднем по кадру; вклад GI — заметная часть кадра.
    let effect = difference(&base, &lit);
    assert!(effect > 0.8, "вклад GI слишком мал для сравнения: {effect}");
    // Стена вне кадра отсекает источник: проверяем пересечения, а не изменение его меша.
    for y in 65..73 {
        for x in 1..15 {
            world.set_block(IVec3::new(x, y, 11), BlockId::STONE);
        }
    }
    renderer.update_gi_world(&world, camera.position);
    assert_eq!(
        base,
        renderer.render_to_pixels(&camera),
        "GI проходит через сплошную стену"
    );
    for y in 65..73 {
        for x in 1..15 {
            world.set_block(IVec3::new(x, y, 11), BlockId::AIR);
        }
    }
    renderer.update_gi_world(&world, camera.position);
    let restored = settle(&mut renderer, 40);
    let error = difference(&lit, &restored);
    assert!(error < effect * 0.6, "после удаления стены свет не восстановился: {error}");
    // Перемещение через отрицательные координаты не сохраняет сетку прошлого места.
    renderer.update_gi_world(&world, Vec3::new(-40.0, 68.0, -40.0));
    for _ in 0..8 {
        renderer.update_gi_world(&world, camera.position);
    }
    let back = settle(&mut renderer, 40);
    let error = difference(&lit, &back);
    assert!(error < effect * 0.6, "после возвращения свет другой: {error}");
    for z in 12..15 {
        for x in 2..14 {
            world.set_block(IVec3::new(x, 65, z), BlockId::AIR);
        }
    }
    renderer.update_gi_world(&world, camera.position);
    // Источник убран: в закрытой комнате свет пропадает сразу, без хвоста истории.
    assert_eq!(
        base,
        renderer.render_to_pixels(&camera),
        "после правки остался прежний свет"
    );
    renderer.set_quality(RenderQuality {
        volumetric_clouds: false,
        ..RenderQuality::default()
    });
    assert!(!renderer.gi.ready());
    assert_eq!(
        base,
        renderer.render_to_pixels(&camera),
        "выключение GI меняет исходный кадр"
    );
    renderer.set_quality(RenderQuality {
        gi: 1,
        ..RenderQuality::default()
    });
    renderer.update_gi_world(&world, camera.position);
    renderer.resize(320, 240);
    renderer.update_gi_world(&world, camera.position);
    assert_eq!(renderer.render_to_pixels(&camera).len(), 320 * 240 * 4);
    renderer.clear_world();
    assert!(!renderer.gi.ready(), "сетка предыдущего мира не сброшена");
}

/// Бассейн у камеры; `ceiling` — красный потолок над дальней половиной, выше кадра:
/// экранные отражения его не видят.
fn reflection_fixture(renderer: &mut Renderer, ceiling: bool) -> crate::world::World {
    use crate::world::{
        World,
        block::BlockId,
        chunk::ChunkPos,
        lighting::{LightRegion, compute_column_light},
        meshing::{NeighborhoodSnapshot, build_chunk_mesh},
    };
    use glam::{IVec2, IVec3};
    let mut world = World::default();
    for z in -16..32 {
        for x in -16..32 {
            world.set_block(IVec3::new(x, 62, z), BlockId::STONE);
            let pool = (0..16).contains(&x) && (0..16).contains(&z);
            world.set_block(
                IVec3::new(x, 63, z),
                if pool { BlockId::WATER } else { BlockId::STONE },
            );
            if ceiling && (-4..20).contains(&x) && (8..24).contains(&z) {
                world.set_block(IVec3::new(x, 70, z), BlockId::RED_TERRACOTTA);
            }
        }
    }
    for cz in -2..=2 {
        for cx in -2..=2 {
            let column = IVec2::new(cx, cz);
            world.set_column_light(
                column,
                compute_column_light(&LightRegion::gather(&world, column)),
            );
        }
    }
    for cz in -1..=1 {
        for cx in -1..=1 {
            for cy in 3..5 {
                let pos = ChunkPos(IVec3::new(cx, cy, cz));
                if world.chunk(pos).is_some() {
                    let snapshot = NeighborhoodSnapshot::gather(
                        &world,
                        pos,
                        world.column_light(pos.column()).unwrap().clone(),
                    );
                    renderer.upload_chunk_mesh(pos, &build_chunk_mesh(&snapshot.build(), None), false);
                }
            }
        }
    }
    renderer.set_crosshair_visible(false);
    renderer.set_lod_clip(glam::Vec2::splat(8.0), 1000.0, 0.0);
    renderer.set_fog_range(200.0, 400.0);
    renderer.set_atmosphere(Atmosphere {
        sun_angle: 0.9,
        time: 0.0,
        held_light: 0,
        ..Atmosphere::default()
    });
    world
}

/// Кадр с отражениями `mode` после загрузки сетки блоков.
fn render_reflections(
    renderer: &mut Renderer,
    world: &crate::world::World,
    camera: &Camera,
    mode: u32,
) -> Vec<u8> {
    renderer.set_quality(RenderQuality {
        reflections: mode,
        volumetric_clouds: false,
        ..RenderQuality::default()
    });
    for _ in 0..8 {
        renderer.update_gi_world(world, camera.position);
    }
    renderer.render_to_pixels(camera)
}

#[test]
fn water_reflects_world_outside_frame() {
    use glam::Vec3;
    let Some((device, queue)) = headless_device() else {
        return;
    };
    let mut renderer = Renderer::headless(device, queue, 256, 192);
    let camera = Camera::looking_at(Vec3::new(8.0, 66.0, 1.0), Vec3::new(8.0, 64.0, 7.0));
    // Без потолка луч по сетке ничего не находит: «Мир» совпадает с экранными.
    let open = reflection_fixture(&mut renderer, false);
    let screen = render_reflections(&mut renderer, &open, &camera, 1);
    assert_eq!(
        screen,
        render_reflections(&mut renderer, &open, &camera, 2),
        "луч по сетке нашёл то, чего нет"
    );
    renderer.clear_world();
    let covered = reflection_fixture(&mut renderer, true);
    let screen = render_reflections(&mut renderer, &covered, &camera, 1);
    let world = render_reflections(&mut renderer, &covered, &camera, 2);
    // Потолка нет в кадре, но в воде он есть: отражение темнее неба и краснее.
    let (mut changed, mut redder) = (0, 0);
    for (a, b) in screen.chunks(4).zip(world.chunks(4)) {
        if a != b {
            changed += 1;
            if i32::from(b[0]) - i32::from(b[2]) > i32::from(a[0]) - i32::from(a[2]) {
                redder += 1;
            }
        }
    }
    assert!(changed > 256 * 192 / 20, "отражение потолка не появилось: {changed} пикселей");
    assert!(redder * 10 > changed * 9, "в отражении не красный потолок: {redder} из {changed}");
    // Выключение отражений «Мир» освобождает сетку, кадр — прежний экранный.
    assert_eq!(screen, render_reflections(&mut renderer, &covered, &camera, 1));
    assert!(renderer.gi.origin().is_none(), "сетка не освобождена");
}

/// Отражения «Лучи» (`reflection_rays.rs`): то же, что «Мир», но аппаратными лучами по TLAS, если
/// GPU их умеет. Цвет и свет — из вершин мешей, поэтому кадр не совпадает с сеткой до бита.
#[test]
fn water_reflects_world_with_hardware_rays() {
    use glam::Vec3;
    let Some((device, queue)) = headless_device() else {
        return;
    };
    let mut renderer = Renderer::headless(device, queue, 256, 192);
    if !renderer.supports_rays_reflections() {
        eprintln!("GPU без ray query — тест пропущен");
        return;
    }
    let camera = Camera::looking_at(Vec3::new(8.0, 66.0, 1.0), Vec3::new(8.0, 64.0, 7.0));
    let open = reflection_fixture(&mut renderer, false);
    let screen = render_reflections(&mut renderer, &open, &camera, 1);
    assert_eq!(
        screen,
        render_reflections(&mut renderer, &open, &camera, 3),
        "аппаратный луч нашёл то, чего нет"
    );
    renderer.clear_world();
    let covered = reflection_fixture(&mut renderer, true);
    let screen = render_reflections(&mut renderer, &covered, &camera, 1);
    let grid = render_reflections(&mut renderer, &covered, &camera, 2);
    let rays = render_reflections(&mut renderer, &covered, &camera, 3);
    let changed = |frame: &[u8]| -> (usize, usize) {
        let (mut changed, mut redder) = (0, 0);
        for (a, b) in screen.chunks(4).zip(frame.chunks(4)) {
            if a != b {
                changed += 1;
                if i32::from(b[0]) - i32::from(b[2]) > i32::from(a[0]) - i32::from(a[2]) {
                    redder += 1;
                }
            }
        }
        (changed, redder)
    };
    let (grid_changed, _) = changed(&grid);
    let (rays_changed, redder) = changed(&rays);
    // Потолок за кадром отражается и лучами; дальность лучей не меньше сетки.
    assert!(
        rays_changed * 10 >= grid_changed * 9,
        "отражение лучами меньше, чем по сетке: {rays_changed} против {grid_changed}"
    );
    assert!(redder * 10 > rays_changed * 9, "в отражении не красный потолок: {redder} из {rays_changed}");
    // Цвет близок к сетке там, где отражают обе.
    let mut total = 0u64;
    let mut both = 0u64;
    for ((a, g), r) in screen.chunks(4).zip(grid.chunks(4)).zip(rays.chunks(4)) {
        if a != g && a != r {
            both += 1;
            total += (0..3).map(|c| u64::from(g[c].abs_diff(r[c]))).sum::<u64>();
        }
    }
    let mean = total as f64 / (both.max(1) * 3) as f64;
    assert!(mean < 24.0, "отражение лучами далеко от сетки: в среднем {mean:.1} на канал");
    assert_eq!(screen, render_reflections(&mut renderer, &covered, &camera, 1));
}

#[test]
#[ignore]
fn water_reflection_preview() {
    use glam::Vec3;
    let Some((device, queue)) = headless_device() else {
        return;
    };
    let (width, height) = (1280, 720);
    let mut renderer = Renderer::headless(device, queue, width, height);
    let world = reflection_fixture(&mut renderer, true);
    for (name, eye, target) in [
        ("down", Vec3::new(8.0, 66.0, 1.0), Vec3::new(8.0, 64.0, 7.0)),
        ("low", Vec3::new(8.0, 64.6, -2.0), Vec3::new(8.0, 64.3, 8.0)),
    ] {
        let camera = Camera::looking_at(eye, target);
        for mode in 0..4 {
            let pixels = render_reflections(&mut renderer, &world, &camera, mode);
            let path = format!(
                "{}/target/reflection-{name}-{mode}.png",
                env!("CARGO_MANIFEST_DIR")
            );
            std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
            println!("превью: {path}");
        }
    }
}

/// Тёмная комната с окном на восток (к утреннему солнцу); `open` = false — окно заложено.
fn volume_fixture(renderer: &mut Renderer, open: bool) {
    use crate::world::{
        World,
        block::BlockId,
        chunk::ChunkPos,
        lighting::{LightRegion, compute_column_light},
        meshing::{NeighborhoodSnapshot, build_chunk_mesh},
    };
    use glam::{IVec2, IVec3};
    let mut world = World::default();
    for z in -8..24 {
        for x in -8..40 {
            world.set_block(IVec3::new(x, 64, z), BlockId::STONE);
        }
    }
    for z in 0..16 {
        for x in 0..16 {
            world.set_block(IVec3::new(x, 74, z), BlockId::STONE);
            for y in 65..74 {
                let wall = x == 0 || x == 15 || z == 0 || z == 15;
                let window = open && x == 15 && (68..72).contains(&y) && (5..11).contains(&z);
                if wall && !window {
                    world.set_block(IVec3::new(x, y, z), BlockId::STONE);
                }
            }
        }
    }
    for cz in -2..=2 {
        for cx in -2..=3 {
            let column = IVec2::new(cx, cz);
            world.set_column_light(
                column,
                compute_column_light(&LightRegion::gather(&world, column)),
            );
        }
    }
    for cz in -1..=1 {
        for cx in -1..=2 {
            for cy in 3..5 {
                let pos = ChunkPos(IVec3::new(cx, cy, cz));
                if world.chunk(pos).is_some() {
                    let snapshot = NeighborhoodSnapshot::gather(
                        &world,
                        pos,
                        world.column_light(pos.column()).unwrap().clone(),
                    );
                    renderer.upload_chunk_mesh(pos, &build_chunk_mesh(&snapshot.build(), None), false);
                }
            }
        }
    }
    renderer.set_crosshair_visible(false);
    renderer.set_lod_clip(glam::Vec2::splat(8.0), 1000.0, 0.0);
    renderer.set_fog_range(200.0, 400.0);
    renderer.set_atmosphere(Atmosphere {
        sun_angle: 0.5,
        time: 0.0,
        held_light: 0,
        ..Atmosphere::default()
    });
}

fn render_volume(renderer: &mut Renderer, camera: &Camera, level: u32) -> Vec<u8> {
    renderer.set_quality(RenderQuality {
        volumetric_light: level,
        volumetric_clouds: false,
        ..RenderQuality::default()
    });
    renderer.render_to_pixels(camera)
}

#[test]
fn volumetric_light_shows_beam_only_where_sun_reaches() {
    use glam::Vec3;
    let Some((device, queue)) = headless_device() else {
        return;
    };
    let mut renderer = Renderer::headless(device, queue, 256, 192);
    let camera = Camera::looking_at(Vec3::new(2.0, 69.0, 2.0), Vec3::new(10.0, 67.0, 9.0));
    volume_fixture(&mut renderer, true);
    let off = render_volume(&mut renderer, &camera, 0);
    for level in 1..=3 {
        let on = render_volume(&mut renderer, &camera, level);
        // Луч из окна светлее воздуха вокруг: кадр только светлеет.
        let brighter = on.iter().zip(&off).filter(|(a, b)| a > b).count();
        let darker = on.iter().zip(&off).filter(|(a, b)| a < b).count();
        assert!(brighter > on.len() / 50, "луча из окна нет: {brighter}");
        assert!(darker * 50 < brighter, "объёмный свет затемнил кадр: {darker}");
        assert_eq!(on, render_volume(&mut renderer, &camera, level), "кадр нестабилен");
    }
    // Окно заложено: солнце в комнату не попадает — свет в воздухе не появляется.
    renderer.clear_world();
    volume_fixture(&mut renderer, false);
    let closed = render_volume(&mut renderer, &camera, 0);
    assert_eq!(closed, render_volume(&mut renderer, &camera, 2), "свет прошёл сквозь стену");
    // Без теней объёмного света нет — прежние экранные лучи.
    renderer.set_quality(RenderQuality {
        volumetric_light: 3,
        shadow_cascades: 0,
        volumetric_clouds: false,
        ..RenderQuality::default()
    });
    assert!(!renderer.volume_active());
}

#[test]
#[ignore]
fn volume_preview() {
    use glam::Vec3;
    let Some((device, queue)) = headless_device() else {
        return;
    };
    let (width, height) = (1280, 720);
    let mut renderer = Renderer::headless(device, queue, width, height);
    volume_fixture(&mut renderer, true);
    for (name, eye, target) in [
        ("room", Vec3::new(2.0, 69.0, 2.0), Vec3::new(10.0, 67.0, 9.0)),
        ("side", Vec3::new(8.0, 68.0, 1.0), Vec3::new(8.0, 67.0, 14.0)),
        ("outside", Vec3::new(30.0, 67.0, -6.0), Vec3::new(10.0, 75.0, 8.0)),
    ] {
        let camera = Camera::looking_at(eye, target);
        for level in [0, 1, 3] {
            let pixels = render_volume(&mut renderer, &camera, level);
            let path = format!("{}/target/volume-{name}-{level}.png", env!("CARGO_MANIFEST_DIR"));
            std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
            println!("превью: {path}");
        }
    }
}

#[test]
#[ignore]
fn gi_preview() {
    use glam::Vec3;
    let Some((device, queue)) = headless_device() else {
        return;
    };
    let (width, height) = (1280, 720);
    let mut renderer = Renderer::headless(device, queue, width, height);
    for (name, lava) in [("lava", true), ("window", false)] {
        renderer.clear_world();
        let world = gi_fixture(&mut renderer, lava);
        let camera = Camera::looking_at(Vec3::new(8.0, 68.0, 10.0), Vec3::new(4.0, 67.0, 3.0));
        for quality in [0, 1, 2, 3] {
            renderer.set_quality(RenderQuality {
                gi: quality,
                volumetric_clouds: false,
                ..RenderQuality::default()
            });
            for _ in 0..8 {
                renderer.update_gi_world(&world, camera.position);
            }
            // Кэш копит свет во времени: снимок — после установления.
            for _ in 0..120 {
                renderer.render_to_pixels(&camera);
            }
            let pixels = renderer.render_to_pixels(&camera);
            let path = format!(
                "{}/target/gi-{name}-{quality}.png",
                env!("CARGO_MANIFEST_DIR")
            );
            std::fs::write(&path, png::encode_rgba(width, height, &pixels)).unwrap();
            println!("превью: {path}");
        }
        // Короткая последовательность для проверки движения камеры.
        for frame in 0..12 {
            let eye = Vec3::new(8.0 + frame as f32 * 0.2, 68.0, 10.0);
            let camera = Camera::looking_at(eye, Vec3::new(4.0, 67.0, 3.0));
            renderer.update_gi_world(&world, camera.position);
            let pixels = renderer.render_to_pixels(&camera);
            let path = format!(
                "{}/target/gi-{name}-move-{frame:02}.png",
                env!("CARGO_MANIFEST_DIR")
            );
            std::fs::write(path, png::encode_rgba(width, height, &pixels)).unwrap();
        }
    }
}

/// Закрытая комната 16×16 с факелом (3, 65, 8) и перегородкой x = 6 с проходом
/// (z 9..15): свет блоков обходит перегородку через проход.
fn torch_fixture(renderer: &mut Renderer) -> crate::world::World {
    torch_fixture_with(renderer, crate::world::block::BlockId::STONE)
}

/// Комната с факелом; перегородка — из блоков `partition`.
fn torch_fixture_with(
    renderer: &mut Renderer,
    partition_block: crate::world::block::BlockId,
) -> crate::world::World {
    use crate::world::{
        World,
        block::BlockId,
        lighting::{LightRegion, compute_column_light},
        meshing::{NeighborhoodSnapshot, build_chunk_mesh},
    };
    use glam::{IVec2, IVec3};
    let mut world = World::default();
    for z in 0..16 {
        for x in 0..16 {
            world.set_block(IVec3::new(x, 64, z), BlockId::STONE);
            world.set_block(IVec3::new(x, 73, z), BlockId::STONE);
            for y in 65..73 {
                let wall = x == 0 || x == 15 || z == 0 || z == 15;
                let partition = x == 6 && z < 9;
                if wall {
                    world.set_block(IVec3::new(x, y, z), BlockId::STONE);
                } else if partition {
                    world.set_block(IVec3::new(x, y, z), partition_block);
                }
            }
        }
    }
    world.set_block(IVec3::new(3, 65, 8), BlockId::TORCH);
    for cz in -2..=2 {
        for cx in -2..=2 {
            let column = IVec2::new(cx, cz);
            world.set_column_light(
                column,
                compute_column_light(&LightRegion::gather(&world, column)),
            );
        }
    }
    for cy in 3..5 {
        let pos = ChunkPos(IVec3::new(0, cy, 0));
        if world.chunk(pos).is_some() {
            let snapshot = NeighborhoodSnapshot::gather(
                &world,
                pos,
                world.column_light(pos.column()).unwrap().clone(),
            );
            renderer.upload_chunk_mesh(pos, &build_chunk_mesh(&snapshot.build(), None), false);
        }
    }
    renderer.set_crosshair_visible(false);
    renderer.set_lod_clip(glam::Vec2::splat(8.0), 1000.0, 0.0);
    renderer.set_fog_range(200.0, 400.0);
    renderer.set_atmosphere(Atmosphere {
        sun_angle: 0.5,
        time: 0.0,
        held_light: 0,
        ..Atmosphere::default()
    });
    world
}

fn render_torch(
    renderer: &mut Renderer,
    world: &crate::world::World,
    camera: &Camera,
    level: u32,
) -> Vec<u8> {
    let hardware = renderer.quality.hardware_rays;
    renderer.set_quality(RenderQuality {
        local_shadows: level,
        hardware_rays: hardware,
        volumetric_clouds: false,
        ..RenderQuality::default()
    });
    for _ in 0..8 {
        renderer.update_gi_world(world, camera.position);
    }
    renderer.render_to_pixels(camera)
}

/// Коробка модели 0.6 × 1.8 × 0.6 стоящая на полу в точке `(x, z)`.
fn mob_box(x: f32, z: f32) -> ModelBox {
    ModelBox {
        transform: glam::Mat4::from_translation(glam::Vec3::new(x, 65.9, z))
            * glam::Mat4::from_scale(glam::Vec3::new(0.6, 1.8, 0.6)),
        color: [90, 140, 80],
        brightness: 0.5,
        hurt: 0.0,
    }
}

#[test]
fn torch_light_stops_at_walls_and_mobs_cast_shadows() {
    check_torch_shadows(false);
}

/// То же с аппаратными лучами (`ray_tracing.rs`), если GPU их умеет; кадр близок к лучам
/// по сетке блоков.
#[test]
fn hardware_rays_cast_the_same_torch_shadows() {
    let Some((device, queue)) = headless_device() else {
        return;
    };
    let mut renderer = Renderer::headless(device, queue, 256, 192);
    if !renderer.supports_hardware_rays() {
        eprintln!("GPU без ray query — проверка аппаратных лучей пропущена");
        return;
    }
    let world = torch_fixture(&mut renderer);
    // За перегородкой и в проходе: там тени от блоков.
    let views = [
        Camera::looking_at(glam::Vec3::new(12.0, 68.5, 2.0), glam::Vec3::new(7.5, 65.5, 7.0)),
        Camera::looking_at(glam::Vec3::new(13.0, 70.0, 3.0), glam::Vec3::new(5.0, 66.0, 12.0)),
    ];
    for camera in &views {
        renderer.quality.hardware_rays = false;
        let grid = render_torch(&mut renderer, &world, camera, 3);
        renderer.quality.hardware_rays = true;
        // Первый кадр строит BLAS; потом кадр устойчив.
        let rt = render_torch(&mut renderer, &world, camera, 3);
        assert_eq!(rt, render_torch(&mut renderer, &world, camera, 3), "кадр нестабилен");
        assert!(renderer.ray_tracing.as_ref().unwrap().built_count() > 0);
        // Кубы обе трассировки пересекают точно: кадры почти совпадают.
        let differing = grid
            .chunks(4)
            .zip(rt.chunks(4))
            .filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 8))
            .count();
        let total = grid.len() / 4;
        assert!(differing * 1000 < total, "кадры сетки и RT расходятся: {differing} из {total}");
    }
    // Перегородка из листвы: свет проходит в просветы текстуры одинаково.
    let mut renderer = Renderer::headless(renderer.device.clone(), renderer.queue.clone(), 256, 192);
    let world = torch_fixture_with(&mut renderer, crate::world::block::BlockId::OAK_LEAVES);
    let camera = &views[0];
    let grid = render_torch(&mut renderer, &world, camera, 3);
    renderer.quality.hardware_rays = true;
    render_torch(&mut renderer, &world, camera, 3);
    let rt = render_torch(&mut renderer, &world, camera, 3);
    let differing = grid
        .chunks(4)
        .zip(rt.chunks(4))
        .filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 8))
        .count();
    // Скользящий свет вдоль пола проходит сквозь просветы листвы полосами; какие просветы
    // поймал луч, у коробок клеток и у меша чуть различается.
    assert!(differing * 20 < grid.len() / 4, "листва: кадры сетки и RT расходятся: {differing}");
    drop(renderer);
    check_torch_shadows(true);
}

fn check_torch_shadows(hardware: bool) {
    use glam::Vec3;
    let Some((device, queue)) = headless_device() else {
        return;
    };
    let mut renderer = Renderer::headless(device, queue, 256, 192);
    renderer.quality.hardware_rays = hardware;
    let world = torch_fixture(&mut renderer);
    // Средняя яркость (красный канал) квадрата 5×5 вокруг проекции точки мира.
    let spot = |pixels: &[u8], camera: &Camera, point: Vec3| {
        let clip = camera.view_projection(256.0 / 192.0) * point.extend(1.0);
        let x = ((clip.x / clip.w * 0.5 + 0.5) * 256.0) as i32;
        let y = ((0.5 - clip.y / clip.w * 0.5) * 192.0) as i32;
        let mut sum = 0.0;
        for dy in -2..=2 {
            for dx in -2..=2 {
                sum += f64::from(pixels[(((y + dy) * 256 + x + dx) * 4) as usize]);
            }
        }
        sum / 25.0
    };
    // За перегородкой: свет, обошедший её через проход, гаснет.
    let behind = Camera::looking_at(Vec3::new(12.0, 68.5, 2.0), Vec3::new(7.5, 65.5, 7.0));
    let off = render_torch(&mut renderer, &world, &behind, 0);
    for level in 1..=3 {
        let on = render_torch(&mut renderer, &world, &behind, level);
        // Пол сразу за перегородкой: прямого пути от факела нет.
        let (on_floor, off_floor) = (spot(&on, &behind, Vec3::new(7.5, 65.0, 6.5)), spot(&off, &behind, Vec3::new(7.5, 65.0, 6.5)));
        assert!(on_floor < off_floor * 0.8, "свет обходит стену: {on_floor} против {off_floor}");
        assert_eq!(on, render_torch(&mut renderer, &world, &behind, level), "кадр нестабилен");
    }
    assert_eq!(off, render_torch(&mut renderer, &world, &behind, 0), "выключение не вернуло кадр");
    // У факела: открытый пол не темнеет, моб между факелом и полом даёт тень.
    let near = Camera::looking_at(Vec3::new(2.0, 70.0, 2.0), Vec3::new(4.5, 65.0, 9.0));
    let open = render_torch(&mut renderer, &world, &near, 0);
    let lit = render_torch(&mut renderer, &world, &near, 3);
    let floor = Vec3::new(4.5, 65.0, 7.5);
    let (lit_floor, open_floor) = (spot(&lit, &near, floor), spot(&open, &near, floor));
    assert!((lit_floor - open_floor).abs() <= open_floor * 0.03, "открытый пол у факела изменился: {lit_floor} против {open_floor}");
    renderer.set_models(vec![mob_box(4.5, 9.5)]);
    let with_mob = render_torch(&mut renderer, &world, &near, 3);
    let without_shadow = render_torch(&mut renderer, &world, &near, 0);
    // Пол за мобом, если смотреть от факела.
    let behind_mob = Vec3::new(5.8, 65.0, 10.8);
    let (shadow, no_shadow) = (spot(&with_mob, &near, behind_mob), spot(&without_shadow, &near, behind_mob));
    assert!(shadow < no_shadow * 0.85, "моб не отбросил тень: {shadow} против {no_shadow}");
    renderer.set_models(Vec::new());
}

#[test]
#[ignore]
fn torch_shadow_preview() {
    use glam::Vec3;
    let Some((device, queue)) = headless_device() else {
        return;
    };
    let mut renderer = Renderer::headless(device, queue, 1280, 720);
    let world = torch_fixture(&mut renderer);
    let views = [
        ("behind", Camera::looking_at(Vec3::new(12.0, 68.5, 2.0), Vec3::new(7.5, 65.5, 7.0))),
        ("near", Camera::looking_at(Vec3::new(2.0, 70.0, 2.0), Vec3::new(4.5, 65.0, 9.0))),
        ("gap", Camera::looking_at(Vec3::new(13.0, 70.0, 3.0), Vec3::new(5.0, 66.0, 12.0))),
    ];
    // С аппаратными лучами — ещё `-rt.png`, если GPU их умеет.
    let modes = if renderer.supports_hardware_rays() { &[false, true][..] } else { &[false] };
    for &hardware in modes {
        renderer.quality.hardware_rays = hardware;
        for (name, camera) in &views {
            for level in [0, 1, 3] {
                renderer.set_models(vec![mob_box(4.5, 9.5)]);
                let pixels = render_torch(&mut renderer, &world, camera, level);
                let suffix = if hardware { "-rt" } else { "" };
                let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join(format!("target/torch-{name}-{level}{suffix}.png"));
                std::fs::write(&path, png::encode_rgba(1280, 720, &pixels)).unwrap();
            }
        }
    }
}

/// Апскейл MetalFX при разрешении 3D 70 %: кадр без ошибок валидации, устойчив, близок к
/// обычному апскейлу (`hdr_at`) и резче билинейного там, где есть детали. Выключение
/// возвращает прежний кадр. Превью — `target/metalfx-{plain,fx}.png`.
#[test]
fn metalfx_upscales_the_world_frame() {
    use crate::world::generation::TerrainGenerator;

    let Some((device, queue)) = headless_device() else {
        return;
    };
    if !super::metalfx::MetalFx::supported(&device) {
        eprintln!("нет MetalFX — проверка пропущена");
        return;
    }
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let (width, height) = (512, 288);
    let mut renderer = Renderer::headless(device.clone(), queue, width, height);
    let generator = TerrainGenerator::new(42);
    // Суша, чтобы в кадре были блоки, а не только вода.
    let sea = crate::world::generation::SEA_LEVEL;
    let land = (0..60)
        .map(|step| glam::IVec2::new(-120 + step * 4, -120 + step * 3))
        .find(|column| generator.height(column.x, column.y) > sea + 6)
        .expect("суша рядом");
    let radius = 5;
    let center = land.div_euclid(glam::IVec2::splat(CHUNK_SIZE as i32));
    load_preview_world(&mut renderer, &generator, center, radius, true, &[]);
    renderer.set_lod_clip(land.as_vec2(), 1000.0, 0.0);
    renderer.set_crosshair_visible(false);
    renderer.set_fog_range(200.0, 400.0);
    renderer.set_atmosphere(Atmosphere {
        sun_angle: 0.9,
        ..Atmosphere::default()
    });
    let ground = generator.height(land.x, land.y) as f32;
    let eye = Vec3::new(land.x as f32 + 0.5, ground + 8.0, land.y as f32 + 0.5);
    let camera = Camera::looking_at(eye, eye + Vec3::new(12.0, -7.0, -14.0));
    let quality = |metalfx| RenderQuality {
        metalfx,
        render_scale: Some(0.7),
        volumetric_clouds: false,
        ..RenderQuality::default()
    };
    renderer.set_quality(quality(false));
    // Каскады теней дорисовываются за несколько кадров.
    for _ in 0..3 {
        renderer.render_to_pixels(&camera);
    }
    let plain = renderer.render_to_pixels(&camera);
    renderer.set_quality(quality(true));
    assert!(renderer.post.metalfx_active());
    let fx = renderer.render_to_pixels(&camera);
    let again = renderer.render_to_pixels(&camera);
    for (name, pixels) in [("plain", &plain), ("fx", &fx), ("fx2", &again)] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("target/metalfx-{name}.png"));
        std::fs::write(&path, png::encode_rgba(width, height, pixels)).unwrap();
    }
    assert!(fx == again, "кадр MetalFX нестабилен");
    // Средняя яркость почти та же: MetalFX не теряет и не пересвечивает HDR.
    let mean = |pixels: &[u8]| pixels.iter().map(|&v| f64::from(v)).sum::<f64>() / pixels.len() as f64;
    let (a, b) = (mean(&plain), mean(&fx));
    assert!((a - b).abs() < a * 0.05, "яркость с MetalFX другая: {b} против {a}");
    assert_ne!(plain, fx, "MetalFX не изменил кадр");
    // При 100 % апскейла нет — кадр как без MetalFX.
    renderer.set_quality(RenderQuality {
        render_scale: Some(1.0),
        ..quality(true)
    });
    assert!(!renderer.post.metalfx_active());
    let full = renderer.render_to_pixels(&camera);
    renderer.set_quality(RenderQuality {
        render_scale: Some(1.0),
        ..quality(false)
    });
    assert_eq!(full, renderer.render_to_pixels(&camera));
    assert!(pollster::block_on(scope.pop()).is_none(), "ошибка валидации");
}

/// Тоннель 3×3 вдоль x с факелом на полу у стены позади камеры и вторым — за углом в
/// конце: стены, на которые первый светит вдоль (скользящий угол), не уходят в тень, а
/// спрятанный факел не гасит свет видимого — края кадра как без теней.
#[test]
fn torch_shadows_keep_light_along_tunnel() {
    use crate::world::{
        World,
        block::BlockId,
        lighting::{LightRegion, compute_column_light},
        meshing::{NeighborhoodSnapshot, build_chunk_mesh},
    };
    use glam::{IVec2, IVec3, Vec3};
    let Some((device, queue)) = headless_device() else {
        return;
    };
    let (width, height) = (320, 180);
    let mut renderer = Renderer::headless(device, queue, width, height);
    let mut world = World::default();
    for x in 0..40 {
        for z in 3..19 {
            for y in 63..71 {
                let tunnel = (2..33).contains(&x) && (6..9).contains(&z) && (65..68).contains(&y);
                let side = (30..33).contains(&x) && (9..16).contains(&z) && (65..68).contains(&y);
                if !tunnel && !side {
                    world.set_block(IVec3::new(x, y, z), BlockId::STONE);
                }
            }
        }
    }
    world.set_block(IVec3::new(31, 65, 12), BlockId::OBSIDIAN);
    world.set_block(IVec3::new(31, 66, 12), BlockId::TORCH);
    world.set_block(IVec3::new(12, 65, 6), BlockId::TORCH);
    for cz in -2..=2 {
        for cx in -2..=4 {
            let column = IVec2::new(cx, cz);
            world.set_column_light(column, compute_column_light(&LightRegion::gather(&world, column)));
        }
    }
    for cx in 0..3 {
        for cz in 0..2 {
            for cy in 3..5 {
                let pos = ChunkPos(IVec3::new(cx, cy, cz));
                if world.chunk(pos).is_some() {
                    let snapshot = NeighborhoodSnapshot::gather(
                        &world,
                        pos,
                        world.column_light(pos.column()).unwrap().clone(),
                    );
                    renderer.upload_chunk_mesh(pos, &build_chunk_mesh(&snapshot.build(), None), false);
                }
            }
        }
    }
    renderer.set_crosshair_visible(false);
    renderer.set_lod_clip(glam::Vec2::splat(8.0), 1000.0, 0.0);
    renderer.set_fog_range(200.0, 400.0);
    renderer.set_atmosphere(Atmosphere { sun_angle: 0.9, time: 0.0, held_light: 0, ..Atmosphere::default() });
    let camera = Camera::looking_at(Vec3::new(17.0, 66.6, 7.5), Vec3::new(32.0, 66.3, 7.5));
    let plain = render_torch(&mut renderer, &world, &camera, 0);
    let shadowed = render_torch(&mut renderer, &world, &camera, 3);
    // Средняя яркость полос у краёв кадра: стены, пол и потолок в 1–6 блоках от камеры.
    let strip = |pixels: &[u8], xs: std::ops::Range<u32>, ys: std::ops::Range<u32>| {
        let mut sum = 0.0;
        let mut count = 0.0;
        for y in ys.clone() {
            for x in xs.clone() {
                let k = ((y * width + x) * 4) as usize;
                sum += f32::from(pixels[k]) + f32::from(pixels[k + 1]) + f32::from(pixels[k + 2]);
                count += 1.0;
            }
        }
        sum / count
    };
    for (xs, ys) in [(0..50, 20..160), (270..320, 20..160), (60..260, 0..12), (60..260, 168..180)] {
        let a = strip(&plain, xs.clone(), ys.clone());
        let b = strip(&shadowed, xs.clone(), ys.clone());
        assert!(b > a * 0.95, "полоса {xs:?}×{ys:?}: без теней {a}, с тенями {b}");
    }
}

/// Пол за перегородкой в паре блоков от камеры в 1440p: тень есть и вблизи. Нормаль по
/// соседним пикселям там короткая — порог вырожденной нормали должен быть относительным.
#[test]
fn torch_shadows_reach_near_camera() {
    let Some((device, queue)) = headless_device() else {
        return;
    };
    let (width, height) = (2560, 1440);
    let mut renderer = Renderer::headless(device, queue, width, height);
    let world = torch_fixture(&mut renderer);
    let camera = Camera::looking_at(glam::Vec3::new(9.0, 66.6, 6.0), glam::Vec3::new(7.5, 65.0, 7.5));
    let plain = render_torch(&mut renderer, &world, &camera, 0);
    let shadowed = render_torch(&mut renderer, &world, &camera, 3);
    let patch = |pixels: &[u8]| {
        let mut sum = 0.0;
        for y in height / 2 - 100..height / 2 + 100 {
            for x in width / 2 - 100..width / 2 + 100 {
                let k = ((y * width + x) * 4) as usize;
                sum += f32::from(pixels[k]) + f32::from(pixels[k + 1]) + f32::from(pixels[k + 2]);
            }
        }
        sum
    };
    let (a, b) = (patch(&plain), patch(&shadowed));
    assert!(b < a * 0.8, "пол в тени вблизи камеры не темнее: без теней {a}, с тенями {b}");
}

