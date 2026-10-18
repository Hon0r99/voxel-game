//! Запись кадра: тени, мир, вода, небо, постобработка и интерфейс.

use super::*;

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
    pub(super) fn encode_frame(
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
