//! Тени от солнца (ночью — от луны): четыре каскада карт глубины вокруг игрока из положения
//! светила, каждый следующий втрое шире (тексель от ≈ 0.03 блока вблизи до блока вдали),
//! последний накрывает весь загруженный мир и ближний дальний рельеф — горы отбрасывают
//! тени на километр. Каскад выбирается по положению точки в картах (первый, в который она
//! попала), у края — плавный переход к следующему. Ближние каскады рисуются каждый кадр,
//! два дальних — по очереди через кадр: их матрицы хранятся, пока карта не перерисована.
//! Листва с альфа-вырезом даёт ажурные тени; мобы отбрасывают тень в ближние каскады.

use glam::{
    Mat4, Vec3,
    camera::rh::{proj::directx, view},
};

use super::{block_vertex_layout, chunk_instance_layout};

/// Число каскадов (`CASCADE_COUNT` в block.wgsl).
pub const CASCADE_COUNT: usize = 4;
/// Полуширина области каскада вокруг игрока, блоки.
pub const CASCADE_RADII: [f32; CASCADE_COUNT] = [32.0, 96.0, 288.0, 1024.0];
/// Сторона карты каждого каскада (`SHADOW_SIZE` в block.wgsl).
pub const SHADOW_SIZE: u32 = 2048;
/// Каскады, в которые рисуются модели мобов: дальше их тень меньше текселя.
pub const MODEL_CASCADES: usize = 2;
/// Первый каскад, в который рисуется дальний рельеф (ближе него — только чанки).
pub const FIRST_LOD_CASCADE: usize = 2;
/// Запас глубины вдоль луча света сверх ширины каскада: высота мира.
const DEPTH_MARGIN: f32 = 384.0;
/// Центр каскада сдвинут вперёд по взгляду на эту долю радиуса: позади камеры видно меньше.
const FORWARD_SHIFT: f32 = 0.4;
/// Поворот светила за кадр больше ≈ 0.5° — скачок, а не ход времени.
const LIGHT_JUMP_COS: f32 = 0.99996;
const SHADOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Глубина для проходов теней — общая у чанков, дальнего рельефа и моделей.
pub fn depth_state() -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: SHADOW_FORMAT,
        depth_write_enabled: Some(true),
        depth_compare: Some(wgpu::CompareFunction::LessEqual),
        stencil: Default::default(),
        // Смещение против «теневых прыщей» на освещённых гранях.
        bias: wgpu::DepthBiasState {
            constant: 2,
            slope_scale: 2.0,
            clamp: 0.0,
        },
    }
}

/// Геометрия проходов теней: без отсечения граней (у растений нет «задней» стороны; сплошные
/// грани рендерер выбирает сам — стороны к светилу) и, если GPU умеет, без отсечения по
/// глубине: затеняющее ближе к светилу, чем коробка каскада, прижимается к её ближней
/// плоскости и всё равно отбрасывает тень (у далёкой горы под низким солнцем ближняя к
/// солнцу сторона может выйти за коробку).
pub fn primitive(device: &wgpu::Device) -> wgpu::PrimitiveState {
    wgpu::PrimitiveState {
        unclipped_depth: device
            .features()
            .contains(wgpu::Features::DEPTH_CLIP_CONTROL),
        ..Default::default()
    }
}

pub struct ShadowMap {
    /// Слои карты — по каскаду (`CASCADE_RADII`).
    views: [wgpu::TextureView; CASCADE_COUNT],
    /// Грани с альфа-вырезом (листва, растения): просветы не отбрасывают тень.
    pipeline: wgpu::RenderPipeline,
    /// Сплошные грани: только глубина, без фрагментного шейдера — самый быстрый путь.
    solid_pipeline: wgpu::RenderPipeline,
    /// Группа 2 основного прохода: карты каскадов и сэмплер сравнения.
    pub bind_group_layout: wgpu::BindGroupLayout,
    pub bind_group: wgpu::BindGroup,
    /// Матрицы, с которыми каскады нарисованы в последний раз.
    matrices: [Mat4; CASCADE_COUNT],
    /// Номер кадра теней: от него зависит, какой дальний каскад обновляется.
    frame: u64,
    /// Карты нарисованы и соответствуют `matrices` (сбрасывается, когда светила нет).
    valid: bool,
    /// Направление на светило в прошлом кадре: при скачке (смена времени, солнце ↔ луна)
    /// перерисовываются все каскады.
    light: Vec3,
}

impl ShadowMap {
    /// `layout` — раскладка пайплайна теней (кадр + текстуры блоков для альфа-выреза).
    pub fn new(
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
        shader: &wgpu::ShaderModule,
    ) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shadow-map"),
            size: wgpu::Extent3d {
                width: SHADOW_SIZE,
                height: SHADOW_SIZE,
                depth_or_array_layers: CASCADE_COUNT as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SHADOW_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let views = std::array::from_fn(|layer| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("shadow-cascade"),
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: layer as u32,
                array_layer_count: Some(1),
                ..Default::default()
            })
        });
        let array_view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("shadow-cascades"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow-bind-group"),
            layout: &bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&array_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });

        let create_pipeline = |label, fragment: Option<wgpu::FragmentState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some("vs_shadow"),
                    compilation_options: Default::default(),
                    buffers: &[Some(block_vertex_layout()), Some(chunk_instance_layout())],
                },
                fragment,
                primitive: primitive(device),
                depth_stencil: Some(depth_state()),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let pipeline = create_pipeline(
            "shadow-pipeline",
            Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_shadow"),
                compilation_options: Default::default(),
                targets: &[],
            }),
        );
        let solid_pipeline = create_pipeline("shadow-solid-pipeline", None);

        Self {
            views,
            pipeline,
            solid_pipeline,
            bind_group_layout,
            bind_group,
            matrices: [Mat4::IDENTITY; CASCADE_COUNT],
            frame: 0,
            valid: false,
            light: Vec3::ZERO,
        }
    }

    pub fn pipeline(&self) -> &wgpu::RenderPipeline {
        &self.pipeline
    }

    pub fn solid_pipeline(&self) -> &wgpu::RenderPipeline {
        &self.solid_pipeline
    }

    /// Слой карты каскада `index`.
    pub fn view(&self, index: usize) -> &wgpu::TextureView {
        &self.views[index]
    }

    /// Какие каскады перерисовать в этом кадре: ближние — всегда, дальние — по очереди
    /// (после паузы в тенях — все сразу). Обновляет хранимые матрицы; `None` — светила нет,
    /// каскады не рисуются.
    pub fn plan(
        &mut self,
        camera: Vec3,
        forward: Vec3,
        toward_light: Vec3,
        casts_shadows: bool,
    ) -> Option<[bool; CASCADE_COUNT]> {
        if !casts_shadows {
            self.valid = false;
            return None;
        }
        let jumped = self.light.dot(toward_light) < LIGHT_JUMP_COS;
        let update = cascade_updates(self.frame, !self.valid || jumped);
        self.frame += 1;
        self.valid = true;
        self.light = toward_light;
        let ahead = forward.with_y(0.0).normalize_or_zero();
        for (index, radius) in CASCADE_RADII.into_iter().enumerate() {
            if update[index] {
                let center = camera + ahead * radius * FORWARD_SHIFT;
                self.matrices[index] = light_view_projection(center, toward_light, radius);
            }
        }
        Some(update)
    }

    /// Матрицы, с которыми нарисованы каскады.
    pub fn matrices(&self) -> &[Mat4; CASCADE_COUNT] {
        &self.matrices
    }
}

/// Расписание каскадов: ближние — каждый кадр, дальние — по очереди; `restart` — все.
fn cascade_updates(frame: u64, restart: bool) -> [bool; CASCADE_COUNT] {
    let odd = frame % 2 == 1;
    [true, true, restart || !odd, restart || odd]
}

/// Матрица вида-проекции света для каскада: ортогональная коробка вокруг `center`, смотрящая
/// против `toward_light`. Центр привязан к сетке текселей — при движении игрока тени не дрожат.
/// Вдоль луча коробка вмещает весь каскад и высоту мира: горы вдали тоже отбрасывают тень.
pub fn light_view_projection(center: Vec3, toward_light: Vec3, radius: f32) -> Mat4 {
    let up = if toward_light.y.abs() > 0.99 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    let rotation = view::look_to_mat4(Vec3::ZERO, -toward_light, up);
    let texel = 2.0 * radius / SHADOW_SIZE as f32;
    let mut snapped = rotation.transform_point3(center);
    snapped.x = (snapped.x / texel).round() * texel;
    snapped.y = (snapped.y / texel).round() * texel;
    let center = rotation.inverse().transform_point3(snapped);

    let depth = 2.0 * (radius + DEPTH_MARGIN);
    let eye = center + toward_light * depth * 0.5;
    let view = view::look_to_mat4(eye, -toward_light, up);
    let projection = directx::orthographic(-radius, radius, -radius, radius, 0.0, depth);
    projection * view
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn center_lands_in_the_middle_of_the_map() {
        let toward_light = Vec3::new(0.5, 0.8, 0.3).normalize();
        let center = Vec3::new(100.0, 64.0, -40.0);
        let clip =
            light_view_projection(center, toward_light, CASCADE_RADII[0]).project_point3(center);
        assert!(clip.x.abs() < 0.01 && clip.y.abs() < 0.01, "{clip}");
        assert!((clip.z - 0.5).abs() < 0.01, "{clip}");
        // Точка выше по лучу света — ближе к светилу, глубина меньше.
        let above = light_view_projection(center, toward_light, CASCADE_RADII[1])
            .project_point3(center + toward_light * 20.0);
        assert!(above.z < clip.z);
    }

    #[test]
    fn far_cascade_holds_mountains_toward_a_low_sun() {
        // Солнце у горизонта: гора в километре в его сторону всё ещё внутри коробки света.
        let toward_light = Vec3::new(1.0, 0.1, 0.35).normalize();
        let camera = Vec3::new(0.0, 70.0, 0.0);
        let radius = CASCADE_RADII[CASCADE_COUNT - 1];
        let matrix = light_view_projection(camera, toward_light, radius);
        let peak = matrix.project_point3(Vec3::new(900.0, 300.0, 0.0));
        assert!((0.0..=1.0).contains(&peak.z), "{peak}");
        assert!(peak.x.abs() < 1.0 && peak.y.abs() < 1.0, "{peak}");
    }

    #[test]
    fn far_cascades_alternate_and_restart_together() {
        assert_eq!(cascade_updates(0, true), [true; CASCADE_COUNT]);
        assert_eq!(cascade_updates(5, true), [true; CASCADE_COUNT]);
        let (even, odd) = (cascade_updates(2, false), cascade_updates(3, false));
        assert_eq!(even, [true, true, true, false]);
        assert_eq!(odd, [true, true, false, true]);
    }
}
