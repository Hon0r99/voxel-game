//! Запись кадра: тени, мир, вода, небо, постобработка и интерфейс.
//!
//! `encode_frame` — порядок проходов; данные кадра готовит `prepare_frame`, списки отрисовок
//! — `collect_draws`, каждый проход — свой метод `encode_*`. Новый проход — метод здесь и
//! строка в `encode_frame` на своём месте.

use std::ops::Range;

use glam::Mat4;

use super::{atmosphere::SkyLook, *};

/// Плотность воздуха для объёмного света на блок в ясный день (`volume.wgsl`).
const VOLUME_DENSITY: f32 = 0.003;

/// Общее для проходов кадра: матрицы камеры, цвет тумана, направление на светило, каскады.
struct FrameSetup {
    view_projection: Mat4,
    frustum: Frustum,
    /// Цвет тумана — им же очищается кадр мира.
    fog_color: [f32; 3],
    toward_light: Vec3,
    /// Пирамиды каскадов теней, перерисовываемых в этом кадре.
    cascade_frustums: [Option<Frustum>; CASCADE_COUNT],
}

/// Списки отрисовок кадра — диапазоны в общем буфере аргументов `ChunkPool`.
struct FrameDraws {
    /// Проход глубины (с SSAO): сплошные грани без фрагментного шейдера и остальное.
    depth_plain: ChunkDraws,
    depth_shaded: ChunkDraws,
    /// Основной проход: непрозрачное (по готовой глубине, если был проход глубины).
    opaque: ChunkDraws,
    /// Дальние чанки, не попавшие в проход глубины: сплошное без `discard`, остальное с ним,
    /// и вырезанное, чья глубина пишется в начале основного прохода.
    far_plain: ChunkDraws,
    far_shaded: ChunkDraws,
    far_cutout: ChunkDraws,
    /// Полупрозрачные — от дальних к ближним.
    translucent: Range<usize>,
    /// Каскады теней: сплошное и вырезанное; `None` — каскад не перерисовывается.
    shadows: [Option<(ChunkDraws, ChunkDraws)>; CASCADE_COUNT],
    /// Отсекать ли закрытое по глубине в этом кадре (только с проходом глубины).
    cull_wanted: bool,
}

/// Метки времени GPU прохода (`gpu_timer::Mark`); `None` — замера в этом кадре нет
/// или нет ни одной метки (wgpu запрещает пустые метки прохода).
fn marks(
    timer: Option<(usize, &GpuTimer)>,
    begin: Option<Mark>,
    end: Option<Mark>,
) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
    if begin.is_none() && end.is_none() {
        return None;
    }
    timer.map(|(slot, timer)| timer.timestamp_writes(slot, begin, end))
}

impl Renderer {
    /// Записывает и отправляет кадр в `view` с замером времени GPU; показ — у вызывающего.
    pub(super) fn submit_frame(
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
        let buffers = std::mem::take(&mut self.frame_buffers);
        let submission = self
            .queue
            .submit(buffers.into_iter().chain([encoder.finish()]));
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
    pub(super) fn encode_frame(
        &mut self,
        camera: &Camera,
        view: &wgpu::TextureView,
        timer_slot: Option<usize>,
        stats: &mut RenderStats,
    ) -> wgpu::CommandEncoder {
        let setup = self.prepare_frame(camera);
        let draws = self.collect_draws(camera, &setup, stats);
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame-encoder"),
            });
        // Начало кадра (`Mark::Start`) — на первом проходе.
        let mut frame_started = self.encode_shadows(&mut encoder, &draws, timer_slot);
        if self.depth_prepass() {
            self.encode_depth_prepass(&mut encoder, &setup, &draws, timer_slot, frame_started);
            frame_started = true;
        }
        // Участок «GI» таймера — проходы GI и теней от факелов, какие идут.
        let compute_marks = |begin, end| marks(timer_slot.zip(self.gpu_timer.as_ref()), begin, end)
            .map(|t| wgpu::ComputePassTimestampWrites { query_set: t.query_set, beginning_of_pass_write_index: t.beginning_of_pass_write_index, end_of_pass_write_index: t.end_of_pass_write_index });
        let (gi, lights) = (self.gi.ready(), self.local_light.ready());
        if gi {
            let end = (!lights).then_some(Mark::GiEnd);
            self.gi.encode(&mut encoder, (compute_marks(Some(Mark::GiStart), None), compute_marks(None, end)));
        }
        // BLAS и TLAS кадра — до теней от факелов и прохода воды.
        if self.rays_needed()
            && let Some(rt) = &self.ray_tracing
        {
            rt.encode(&mut encoder);
        }
        if lights {
            let start = (!gi).then_some(Mark::GiStart);
            let hardware = match &self.ray_tracing {
                Some(rt) if self.hardware_rays_active() => rt.trace_bind(),
                _ => None,
            };
            self.local_light.encode(&mut encoder, compute_marks(start, Some(Mark::GiEnd)), hardware);
        }
        self.encode_world(&mut encoder, &setup, &draws, timer_slot, frame_started);
        self.encode_clouds(&mut encoder, timer_slot);
        if self.reflection_rays.is_active()
            && let Some(trace) = self.ray_tracing.as_ref().and_then(|rt| rt.trace_bind())
        {
            let translucent = draws.translucent.clone();
            self.reflection_rays.encode(
                &mut encoder,
                &self.pipelines,
                [
                    &self.frame_bind_group,
                    &self.block_textures.bind_group,
                    &self.pipelines.shadows.bind_group,
                    &self.scene.bind_group,
                ],
                trace,
                |pass| self.chunk_pool.draw(pass, translucent),
            );
        }
        self.encode_translucent(&mut encoder, draws.translucent, timer_slot);
        self.encode_hand(&mut encoder);
        // MetalFX пишет в свой командный буфер: кадр мира отправляется до него
        // (`frame_buffers`), финальный проход — после.
        let upscale = self.post.encode_upscale(&self.device);
        if !upscale.is_empty() {
            let world = std::mem::replace(
                &mut encoder,
                self.device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("post-encoder"),
                    }),
            );
            self.frame_buffers.push(world.finish());
            self.frame_buffers.extend(upscale);
        }
        self.encode_post(&mut encoder, view, timer_slot);
        encoder
    }

    /// Данные кадра в буферы (общий, каскадов, руки) и подготовка частей рендерера: SSAO,
    /// облака, лучи, цветокоррекция, предметы, небо, погода, частицы, модели.
    fn prepare_frame(&mut self, camera: &Camera) -> FrameSetup {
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
        let sky = SkyLook::new(&atmosphere);
        let haze = atmosphere::haze(&atmosphere);
        let (toward_light, light_strength, light_color) = direct_light(atmosphere.sun_angle);
        // Тучи закрывают светило: тени и прямой свет почти пропадают.
        let light_strength = light_strength * (1.0 - 0.85 * atmosphere.overcast);
        // Лучи солнца сквозь кроны и просветы; под водой их нет.
        let shaft_strength = if atmosphere.underwater {
            0.0
        } else {
            light_strength
        };
        self.gi.prepare(
            &self.queue,
            view_projection.inverse(),
            camera.position,
            toward_light,
            light_color,
            (light_strength, atmosphere.daylight),
        );
        let models = std::mem::take(&mut self.model_list);
        self.local_light.prepare(
            &self.queue,
            &local_light::LightInput {
                inverse: view_projection.inverse(),
                camera: camera.position,
                forward: camera.forward(),
                origin: self.gi.origin(),
                held_level: atmosphere.held_light,
                held_falloff: atmosphere.held_falloff,
                models: &models,
            },
            self.gi.emitters(),
        );
        self.model_list = models;
        if self.rays_needed()
            && let Some(rt) = &mut self.ray_tracing
        {
            let chunks = self.chunk_meshes.iter().map(|chunk| ray_tracing::ChunkGeometry {
                pos: chunk.pos,
                quads: chunk.quads.map(|quads| (quads.start(), quads.count)),
                mesh: chunk.opaque.map(|mesh| mesh.first()),
                parts: chunk.opaque_parts,
            });
            rt.prepare(&self.device, &self.queue, &self.chunk_pool, chunks, camera.position);
        }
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
                look: sky,
                air: haze[0],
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
                enabled: self.quality.color_grading,
                output: [self.config.width as f32, self.config.height as f32],
            },
        );
        // Какие каскады теней перерисовать в этом кадре (дальние — через кадр).
        let cascade_updates = self.pipelines.shadows.plan(
            camera.position,
            camera.forward(),
            toward_light,
            light_strength > 0.0,
            self.quality.shadow_cascades,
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
            sky.ambient().to_array(),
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
            held_light: [atmosphere.held_light as f32, atmosphere.held_falloff, 0.0, 0.0],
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
                f32::from(u8::from(self.quality.ssao)),
                0.0,
            ],
            clouds: [
                CloudVolume::wind(atmosphere.time),
                atmosphere.overcast,
                f32::from(u8::from(self.quality.volumetric_clouds)),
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
            wind: [f32::from(u8::from(self.quality.wind)), 0.0, 0.0, 0.0],
            materials: [f32::from(u8::from(self.quality.materials)), 0.0, 0.0, 0.0],
            // Кэш GI гаснет к 24 блокам по наибольшей оси — по прямой это до 24·√3.
            gi: [f32::from(u8::from(self.gi.ready())), gi::REACH, 0.0, 0.0],
            volume: self.volume_uniform(light_strength, toward_light, &atmosphere),
            local_light: [f32::from(u8::from(self.local_light.ready())), 0.0, 0.0, 0.0],
            sky,
            haze,
            reflections: match (self.quality.reflections, self.gi.origin()) {
                // Лучам сетка нужна только для кэша GI (он есть вместе с ней).
                (3, origin) if self.reflection_rays.is_active() => {
                    let origin = origin.unwrap_or_default();
                    [3.0, origin.x as f32, origin.y as f32, origin.z as f32]
                }
                (2 | 3, Some(origin)) => [2.0, origin.x as f32, origin.y as f32, origin.z as f32],
                (2 | 3, None) => [1.0, 0.0, 0.0, 0.0],
                (mode, _) => [mode as f32, 0.0, 0.0, 0.0],
            },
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
                gi: [0.0; 4],
                local_light: [0.0; 4],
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
        FrameSetup {
            view_projection,
            frustum,
            fog_color,
            toward_light,
            cascade_frustums,
        }
    }

    /// Видимые чанки (пирамида, регионы, связность пещер) и все списки отрисовок кадра —
    /// подряд в одном буфере `ChunkPool`; плитки LOD готовит `LodRenderer::prepare`.
    fn collect_draws(
        &mut self,
        camera: &Camera,
        setup: &FrameSetup,
        stats: &mut RenderStats,
    ) -> FrameDraws {
        let FrameSetup {
            frustum,
            toward_light,
            cascade_frustums,
            ..
        } = setup;
        stats.total_chunks = self.chunk_meshes.len() as u32;
        let camera_chunk = ChunkPos::split(camera.position.floor().as_ivec3()).0;
        let traverse_started = Instant::now();
        if self.occlusion.update(camera_chunk, self.occlusion_enabled) {
            stats.occlusion_time = Some(traverse_started.elapsed());
        }
        // Регионы чанков — относительно пирамиды камеры и перерисовываемых каскадов.
        let [camera_regions, cascade_regions @ ..] = &mut self.region_cull;
        self.cull_regions.classify(frustum, camera_regions);
        for (regions, frustum) in cascade_regions.iter_mut().zip(cascade_frustums) {
            if let Some(frustum) = frustum {
                self.cull_regions.classify(frustum, regions);
            }
        }
        let in_frustum: Vec<&GpuChunkMesh> = self
            .chunk_meshes
            .iter()
            .filter(|chunk| chunk.is_visible_in(frustum, camera_regions))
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
        let cull_wanted = self.quality.ssao && self.hzb.wanted();
        let opaque = if self.depth_prepass() {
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
        stats.triangles = [&opaque, &far_plain, &far_shaded]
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
        let light_sides = sides_toward_light(*toward_light);
        let shadows: [_; CASCADE_COUNT] = std::array::from_fn(|cascade| {
            let frustum = cascade_frustums[cascade].as_ref()?;
            let regions = &self.region_cull[1 + cascade];
            // В кольцо — только то, чья тень может лечь за внутреннюю часть прошлого каскада,
            // и не дальше начала плиток под чанками: там тень дают они.
            let ring =
                (cascade == shadows::RING_CASCADE).then(|| self.pipelines.shadows.ring_cover());
            let lod_center = glam::Vec2::new(self.lod_clip[0], self.lod_clip[1]);
            let in_ring = |chunk: &GpuChunkMesh| {
                let Some(ring) = &ring else {
                    return true;
                };
                self.shadow_tiles
                    .is_none_or(|from| chunk.horizontal_nearest(lod_center) < from)
                    && !ring.covers(chunk.origin, chunk.origin + Vec3::splat(CHUNK_SIZE as f32))
            };
            let casters: Vec<&GpuChunkMesh> = self
                .chunk_meshes
                .iter()
                .filter(|chunk| chunk.casts_shadow && chunk.is_visible_in(frustum, regions))
                .filter(|chunk| in_ring(chunk))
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
            &LodFrame {
                frustum,
                eye: camera.position,
                lod_clip: self.lod_clip,
                cascades: cascade_frustums,
                light_sides,
                ring: self.pipelines.shadows.ring_cover(),
                shadow_tiles: self.shadow_tiles,
            },
        );
        stats.shadow_draws += self.lod.shadow_draw_count();
        self.chunk_pool
            .prepare_draws(&self.device, &self.queue, draws);
        FrameDraws {
            depth_plain,
            depth_shaded,
            opaque,
            far_plain,
            far_shaded,
            far_cutout,
            translucent: translucent_draws,
            shadows,
            cull_wanted,
        }
    }

    /// Каскады теней: глубина из положения светила. Каскад без перерисовки хранит карту
    /// прошлого кадра (его матрица — в `ShadowMap`). `true` — был хоть один проход.
    fn encode_shadows(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        draws: &FrameDraws,
        timer_slot: Option<usize>,
    ) -> bool {
        let timer = timer_slot.zip(self.gpu_timer.as_ref());
        let first_shadow = draws.shadows.iter().position(Option::is_some);
        let last_shadow = draws.shadows.iter().rposition(Option::is_some);
        for (cascade, cascade_draws) in draws.shadows.iter().enumerate() {
            let Some((solid, cutout)) = cascade_draws else {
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
                timestamp_writes: marks(timer, begin, end),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.cascade_bind_groups[cascade], &[]);
            pass.set_bind_group(1, &self.block_textures.bind_group, &[]);
            solid.draw(
                &self.chunk_pool,
                &mut pass,
                self.pipelines.shadows.solid_pipelines(),
            );
            pass.set_pipeline(self.pipelines.shadows.pipeline());
            self.chunk_pool.draw(&mut pass, cutout.vertices.clone());
            if cascade >= shadows::FIRST_LOD_CASCADE {
                self.lod.draw_shadow(&mut pass, cascade);
            }
            if cascade < shadows::MODEL_CASCADES {
                self.models.draw_shadow(&mut pass);
            }
        }
        first_shadow.is_some()
    }

    /// Проход глубины непрозрачных чанков, отсечение закрытого по ней и затенение (SSAO);
    /// основной проход берёт готовую глубину.
    fn encode_depth_prepass(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        setup: &FrameSetup,
        draws: &FrameDraws,
        timer_slot: Option<usize>,
        frame_started: bool,
    ) {
        let timer = timer_slot.zip(self.gpu_timer.as_ref());
        {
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
                    timer,
                    (!frame_started).then_some(Mark::Start),
                    Some(Mark::PrepassEnd),
                ),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            pass.set_bind_group(1, &self.block_textures.bind_group, &[]);
            pass.set_bind_group(2, &self.pipelines.shadows.bind_group, &[]);
            draws
                .depth_plain
                .draw(&self.chunk_pool, &mut pass, &self.pipelines.depth_plain);
            draws
                .depth_shaded
                .draw(&self.chunk_pool, &mut pass, &self.pipelines.depth_prepass);
        }
        // Закрытое по готовой глубине — чанки основного прохода (сплошные дальние, по
        // готовой глубине, полупрозрачные) и плитки LOD — не рисуется. До SSAO: вершины
        // основного прохода ждут итога отсечения и иначе не шли бы параллельно с SSAO.
        let chunk_range = draws.far_plain.vertices.start..draws.translucent.end;
        let chunks = self
            .chunk_pool
            .indirect_buffers()
            .map(|(indirect, culled)| CullTarget {
                draws: indirect,
                culled,
                bounds: self.chunk_pool.origins_buffer(),
                kind: Bounds::Chunks,
                range: chunk_range.clone(),
            });
        let targets: Vec<_> = chunks
            .into_iter()
            .chain(self.lod.cull_target())
            .filter(|target| draws.cull_wanted && target.range.len() <= hzb::MAX_DRAWS)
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
            encoder,
            setup.view_projection,
            &targets,
        );
        drop(targets);
        if cull_chunks {
            self.chunk_pool.use_culled(chunk_range);
        }
        if cull_lod {
            self.lod.use_culled();
        }
        let timer = timer_slot.zip(self.gpu_timer.as_ref());
        if self.quality.ssao {
            self.ssao
                .encode(encoder, marks(timer, Some(Mark::SsaoStart), Some(Mark::SsaoEnd)));
        }
    }

    /// Основной проход мира: небо, непрозрачные чанки, дальний рельеф, трещины, модели,
    /// предметы, твёрдые частицы, плоские облака.
    fn encode_world(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        setup: &FrameSetup,
        draws: &FrameDraws,
        timer_slot: Option<usize>,
        frame_started: bool,
    ) {
        let timer = timer_slot.zip(self.gpu_timer.as_ref());
        let [r, g, b] = setup.fog_color;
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
                    load: if self.depth_prepass() {
                        wgpu::LoadOp::Load
                    } else {
                        wgpu::LoadOp::Clear(0.0)
                    },
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: marks(
                timer,
                (!frame_started).then_some(Mark::Start),
                Some(Mark::WorldEnd),
            ),
            occlusion_query_set: None,
            multiview_mask: None,
        });

        // Небо первым и без глубины: всё остальное рисуется поверх.
        if !self.atmosphere.underwater {
            self.sky.draw(&mut pass);
        }

        pass.set_bind_group(0, &self.frame_bind_group, &[]);
        pass.set_bind_group(1, &self.block_textures.bind_group, &[]);
        pass.set_bind_group(2, &self.pipelines.shadows.bind_group, &[]);

        draws
            .far_cutout
            .draw(&self.chunk_pool, &mut pass, &self.pipelines.depth_in_world);
        draws.opaque.draw(
            &self.chunk_pool,
            &mut pass,
            if self.depth_prepass() {
                &self.pipelines.opaque_prepassed
            } else {
                &self.pipelines.opaque
            },
        );
        draws
            .far_plain
            .draw(&self.chunk_pool, &mut pass, &self.pipelines.opaque_plain);
        draws
            .far_shaded
            .draw(&self.chunk_pool, &mut pass, &self.pipelines.opaque);
        // Дальний рельеф после чанков: ближний мир уже закрыл часть пикселей.
        self.lod.draw(&mut pass);
        if self.wireframe
            && let Some(wireframe) = &self.pipelines.wireframe
        {
            for list in [&draws.opaque, &draws.far_plain, &draws.far_shaded] {
                list.draw(&self.chunk_pool, &mut pass, wireframe);
            }
        }

        self.cracks.draw(&mut pass);
        self.models.draw(&mut pass);
        self.items.draw_world(&mut pass);
        self.particles.draw_solid(&mut pass);

        // Облака — после непрозрачного мира (горы их закрывают), до воды.
        if !self.atmosphere.underwater && !self.quality.volumetric_clouds {
            self.clouds.draw(&mut pass, &self.frame_bind_group);
        }
    }

    /// Объёмные облака: луч по глубине кадра и наложение — до копии кадра, чтобы вода
    /// их отражала.
    fn encode_clouds(&self, encoder: &mut wgpu::CommandEncoder, timer_slot: Option<usize>) {
        if !self.quality.volumetric_clouds || self.atmosphere.underwater {
            return;
        }
        let timer = timer_slot.zip(self.gpu_timer.as_ref());
        self.cloud_volume.encode_march(encoder);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("cloud-composite-pass"),
            timestamp_writes: marks(timer, None, Some(Mark::CloudsEnd)),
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

    /// Второй проход мира: вода и стекло, осадки, мягкие частицы, контур, рамки. Глубина —
    /// только для чтения.
    fn encode_translucent(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        translucent: Range<usize>,
        timer_slot: Option<usize>,
    ) {
        let timer = timer_slot.zip(self.gpu_timer.as_ref());
        // Вода видит кадр под собой: копия цвета. Копия нужна, только если в кадре есть
        // полупрозрачные чанки.
        if !translucent.is_empty() {
            self.scene.copy(encoder, &self.post.hdr_view);
        }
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
            timestamp_writes: marks(timer, None, Some(Mark::TranslucentEnd)),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipelines.translucent);
        pass.set_bind_group(0, &self.frame_bind_group, &[]);
        pass.set_bind_group(1, &self.block_textures.bind_group, &[]);
        pass.set_bind_group(2, &self.pipelines.shadows.bind_group, &[]);
        pass.set_bind_group(3, &self.scene.bind_group, &[]);
        self.chunk_pool.draw(&mut pass, translucent);
        // Дождь и снег — поверх воды, за ними дым, искры и капли.
        self.weather.draw(&mut pass);
        self.particles.draw_soft(&mut pass);

        self.outline.draw(&mut pass, &self.frame_bind_group);
        self.chunk_borders.draw(&mut pass, &self.frame_bind_group);
        self.selection.draw(&mut pass, &self.frame_bind_group);
    }

    /// Рука от первого лица: своя матрица, глубина у ближней плоскости (не уходит в
    /// стены) пишется в кадр — лучи солнца видят руку. Свечение — по кадру с рукой.
    fn encode_hand(&self, encoder: &mut wgpu::CommandEncoder) {
        if !self.items.has_hand() {
            return;
        }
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

    /// Объёмный свет рисуется: включён и есть тени (без карт теней воздух светился бы
    /// весь); иначе — прежние экранные лучи.
    /// Проход глубины до мира: его читают SSAO, GI и тени от факелов.
    fn depth_prepass(&self) -> bool {
        self.quality.ssao || self.gi.ready() || self.local_light.ready()
    }

    pub(super) fn volume_active(&self) -> bool {
        self.quality.volumetric_light > 0 && self.quality.shadow_cascades > 0
    }

    /// Данные объёмного света на кадр (`FrameUniform::volume`): сила прямого света, плотность
    /// воздуха (гуще в дымке биома, на рассвете и закате, в непогоду), шаги и дальность
    /// ступени качества. Под водой — выключен.
    fn volume_uniform(&self, strength: f32, toward_light: Vec3, atmosphere: &Atmosphere) -> [f32; 4] {
        if !self.volume_active() || atmosphere.underwater {
            return [0.0; 4];
        }
        let (steps, reach) = match self.quality.volumetric_light {
            1 => (12.0, 64.0),
            2 => (20.0, 96.0),
            _ => (32.0, 128.0),
        };
        let haze = (1.0 / atmosphere.haze_density.max(0.05)).clamp(1.0, 3.0);
        let low_sun = 1.0 - smoothstep(0.1, 0.45, toward_light.y.abs());
        let density = VOLUME_DENSITY * haze * (1.0 + 2.0 * low_sun) * (1.0 + atmosphere.overcast);
        [strength, density, steps, reach]
    }

    /// Эффекты кадра (bloom, лучи), тональная кривая в цвета экрана, поверх — прицел, карта
    /// и интерфейс (они уже в sRGB).
    fn encode_post(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        timer_slot: Option<usize>,
    ) {
        let timer = timer_slot.zip(self.gpu_timer.as_ref());
        let volume = self.volume_active();
        self.post.encode_effects(
            encoder,
            marks(timer, None, Some(Mark::EffectsEnd)),
            !volume,
        );
        if volume {
            // Объёмный свет вместо экранных лучей — в тот же кадр лучей (`shafts`).
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("volume-pass"),
                timestamp_writes: marks(timer, None, Some(Mark::EffectsEnd)),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: self.post.shafts_target(),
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
            pass.set_pipeline(&self.pipelines.volume);
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            pass.set_bind_group(1, &self.block_textures.bind_group, &[]);
            pass.set_bind_group(2, &self.pipelines.shadows.bind_group, &[]);
            pass.set_bind_group(3, &self.scene.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.post.encode_tonemap(encoder);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("post-pass"),
            timestamp_writes: marks(timer, None, Some(Mark::End)),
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
}
