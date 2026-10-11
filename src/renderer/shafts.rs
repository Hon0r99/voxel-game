//! Солнечные лучи (god rays): проход в четверть разрешения по глубине кадра
//! (`shafts.wgsl`). Открытое небо вокруг солнца «просвечивает» к каждому пикселю; горы, кроны
//! и стены его заслоняют — остаются лучи в просветах. Результат складывает `post.wgsl`.

use glam::{Mat4, Vec3};

/// Прямой свет светила: направление на него, сила (0 — его нет) и цвет.
pub type DirectLight = (Vec3, f32, Vec3);

use super::{
    camera::Camera,
    post::{HDR_FORMAT, create_target, fullscreen_pass, fullscreen_pipeline},
};

const SHADER: &str = include_str!("../../shaders/shafts.wgsl");

/// Во сколько раз уменьшен кадр лучей по каждой стороне (степень двойки).
const DOWNSCALE_SHIFT: u32 = 2;
/// Общая сила лучей при сложении с кадром.
const INTENSITY: f32 = 1.5;

pub struct LightShafts {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    target: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
}

impl LightShafts {
    pub fn new(
        device: &wgpu::Device,
        depth_view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shafts-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shafts-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(32),
                    },
                    count: None,
                },
            ],
        });
        let pipeline = fullscreen_pipeline(
            device, "shafts", &layout, &shader, "fs_main", HDR_FORMAT, None,
        );
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shafts-uniform"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let (target, bind_group) =
            Self::targets(device, &layout, &uniform, depth_view, width, height);
        Self {
            pipeline,
            layout,
            uniform,
            target,
            bind_group,
        }
    }

    fn targets(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniform: &wgpu::Buffer,
        depth_view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> (wgpu::TextureView, wgpu::BindGroup) {
        let target = create_target(
            device,
            "shafts-target",
            width >> DOWNSCALE_SHIFT,
            height >> DOWNSCALE_SHIFT,
        );
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shafts-bind-group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        (target, bind_group)
    }

    pub fn resize(
        &mut self,
        device: &wgpu::Device,
        depth_view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) {
        (self.target, self.bind_group) = Self::targets(
            device,
            &self.layout,
            &self.uniform,
            depth_view,
            width,
            height,
        );
    }

    /// Положение и сила лучей на этот кадр по камере и прямому свету светила.
    pub fn prepare(
        &self,
        queue: &wgpu::Queue,
        view_projection: Mat4,
        camera: &Camera,
        aspect: f32,
        (toward_light, strength, color): DirectLight,
    ) {
        let clip = view_projection * (camera.position + toward_light * 1000.0).extend(1.0);
        // Лучи видны, только когда смотришь в сторону светила; за спиной их нет.
        let facing = smoothstep(0.2, 0.7, camera.forward().dot(toward_light));
        let strength = if clip.w > 0.0 {
            strength * facing * INTENSITY
        } else {
            0.0
        };
        let ndc = clip.truncate() / clip.w.max(1e-4);
        let data = [
            ndc.x * 0.5 + 0.5,
            0.5 - ndc.y * 0.5,
            strength,
            aspect,
            color.x,
            color.y,
            color.z,
            0.0,
        ];
        queue.write_buffer(&self.uniform, 0, bytemuck::cast_slice(&data));
    }

    pub fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        fullscreen_pass(
            encoder,
            &self.target,
            true,
            &self.pipeline,
            &self.bind_group,
            timestamps,
        );
    }

    pub fn result(&self) -> &wgpu::TextureView {
        &self.target
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
