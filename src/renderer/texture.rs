use wgpu::util::DeviceExt;

use super::{placeholder_textures, texture_pack};
use crate::world::block::TextureId;

pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

const BLOCK_TEXTURE_SIZE: u32 = 16;

pub struct DepthTexture {
    _texture: wgpu::Texture,
    pub view: wgpu::TextureView,
}

impl DepthTexture {
    pub fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("depth-texture"),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });

        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

        Self {
            _texture: texture,
            view,
        }
    }
}

/// Все текстуры блоков в одном `texture_2d_array`: номер слоя — `TextureId::layer()`.
/// В отличие от атласа, `Repeat`-адресация работает внутри слоя и соседние текстуры не просвечивают.
pub struct BlockTextures {
    _texture: wgpu::Texture,
    /// Весь массив слоёв — для иконок предметов в интерфейсе.
    pub view: wgpu::TextureView,
    pub bind_group_layout: wgpu::BindGroupLayout,
    pub bind_group: wgpu::BindGroup,
}

impl BlockTextures {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let mip_level_count = BLOCK_TEXTURE_SIZE.ilog2() + 1;

        // Порядок LayerMajor: для каждого слоя подряд все его мип-уровни.
        let mut data = Vec::new();
        let pack = std::path::Path::new(texture_pack::TEXTURES_DIR);
        let mut loaded = 0;
        for texture in TextureId::ALL {
            let mut level = match texture_pack::load(pack, texture, BLOCK_TEXTURE_SIZE) {
                Some(pixels) => {
                    loaded += 1;
                    pixels
                }
                None => placeholder_textures::generate(texture, BLOCK_TEXTURE_SIZE),
            };
            let mut size = BLOCK_TEXTURE_SIZE;
            loop {
                data.extend_from_slice(&level);
                if size == 1 {
                    break;
                }
                level = downsample(&level, size);
                size /= 2;
            }
        }

        tracing::info!(
            loaded,
            total = TextureId::ALL.len(),
            "Текстуры из {}",
            pack.display()
        );

        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("block-textures"),
                size: wgpu::Extent3d {
                    width: BLOCK_TEXTURE_SIZE,
                    height: BLOCK_TEXTURE_SIZE,
                    depth_or_array_layers: TextureId::ALL.len() as u32,
                },
                mip_level_count,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::wgt::TextureDataOrder::LayerMajor,
            &data,
        );

        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("block-textures-view"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });

        // Nearest вблизи сохраняет пиксельный стиль; мип-уровни убирают мерцание вдали.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("block-sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("block-textures-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("block-textures-bind-group"),
            layout: &bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });

        Self {
            _texture: texture,
            view,
            bind_group_layout,
            bind_group,
        }
    }
}

/// Уменьшает RGBA8 sRGB-изображение `size × size` вдвое, усредняя цвет в линейном пространстве.
/// Цвет берётся только по непрозрачным пикселям, а альфа — максимальная: иначе дырки
/// в листве и стебли травы вдали расползались бы и темнели по краям.
fn downsample(src: &[u8], size: u32) -> Vec<u8> {
    let half = size / 2;
    let mut dst = Vec::with_capacity((half * half * 4) as usize);

    for y in 0..half {
        for x in 0..half {
            let texels = [(0, 0), (1, 0), (0, 1), (1, 1)]
                .map(|(dx, dy)| (((y * 2 + dy) * size + x * 2 + dx) * 4) as usize);
            let visible: Vec<usize> = texels.into_iter().filter(|&i| src[i + 3] > 0).collect();
            let samples: &[usize] = if visible.is_empty() {
                &texels
            } else {
                &visible
            };

            for channel in 0..3 {
                let sum: f32 = samples
                    .iter()
                    .map(|&i| srgb_to_linear(src[i + channel]))
                    .sum();
                dst.push(linear_to_srgb(sum / samples.len() as f32));
            }
            dst.push(texels.iter().map(|&i| src[i + 3]).max().unwrap_or(0));
        }
    }

    dst
}

fn srgb_to_linear(value: u8) -> f32 {
    let c = value as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(value: f32) -> u8 {
    let c = if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    };
    (c * 255.0).round().clamp(0.0, 255.0) as u8
}
