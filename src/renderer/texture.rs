use wgpu::util::DeviceExt;

use super::{material_maps, texture_pack};
use crate::world::block::{TextureId, Tint};

pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Сколько слоёв помещается в массив текстур: номер слоя в `BlockVertex` — 8 бит.
pub const MAX_LAYERS: usize = 256;

/// Флаги слоя в `layer_flags` (группа 1, binding 2 — рядом с массивом текстур): окраска по
/// климату, свечение. Как `LAYER_*` в block.wgsl, lod.wgsl, particles.wgsl и items.wgsl.
pub const LAYER_TINTED: u32 = 1;
pub const LAYER_EMISSIVE: u32 = 2;
/// Текстура медленно течёт (лава): сдвиг UV по времени.
pub const LAYER_FLOWING: u32 = 4;
/// Окраска по климату только там, где маска в альфе (`Tint::Masked`): альфа — не прозрачность.
pub const LAYER_TINT_MASK: u32 = 8;
/// Окраска по слою листвы карты оттенков (`Tint::Foliage`).
pub const LAYER_TINT_FOLIAGE: u32 = 16;
/// Окраска по слою воды карты оттенков (`Tint::Water`).
pub const LAYER_TINT_WATER: u32 = 32;
/// У слоя есть рельеф (`material_maps::has_relief`): шейдер читает карту материала только
/// у таких слоёв.
pub const LAYER_RELIEF: u32 = 64;
/// В слое есть металл (крупинки железа и золота, цепь): блик окрашен цветом пикселя.
pub const LAYER_METAL: u32 = 128;
/// Биты 8–15 слова слоя — пористость поверхности × 255 (`material_maps::porosity`).
pub const LAYER_POROSITY_SHIFT: u32 = 8;
/// Биты 16–23 — гладкость слоя × 255 (`material_maps::smoothness`): блик у слоёв без
/// рельефа, которые карту не читают.
pub const LAYER_SMOOTHNESS_SHIFT: u32 = 16;
/// Листва просвечивает: против солнца крона светится изнутри (`foliage_glow` в surface.wgsl).
pub const LAYER_TRANSLUCENT: u32 = 1 << 24;

/// Листва крон — просвечивает на солнце (`LAYER_TRANSLUCENT`).
const LEAF_TEXTURES: [TextureId; 11] = [
    TextureId::Leaves,
    TextureId::BirchLeaves,
    TextureId::SpruceLeaves,
    TextureId::AcaciaLeaves,
    TextureId::DarkOakLeaves,
    TextureId::JungleLeaves,
    TextureId::PalmLeaves,
    TextureId::RedLeaves,
    TextureId::OrangeLeaves,
    TextureId::YellowLeaves,
    TextureId::Vine,
];

/// Флаги всех слоёв: окраска (`TextureId::tint`), `EMISSIVE_TEXTURES`, лава течёт.
pub fn layer_flags() -> [u32; MAX_LAYERS] {
    let mut flags = [0u32; MAX_LAYERS];
    for texture in TextureId::ALL {
        flags[texture.layer() as usize] |= match texture.tint() {
            Tint::None => 0,
            Tint::Whole => LAYER_TINTED,
            Tint::Masked => LAYER_TINT_MASK,
            Tint::Foliage => LAYER_TINT_FOLIAGE,
            Tint::Water => LAYER_TINT_WATER,
        };
        let porosity = (material_maps::porosity(texture) * 255.0).round() as u32;
        flags[texture.layer() as usize] |= porosity << LAYER_POROSITY_SHIFT;
        let smoothness = (material_maps::smoothness(texture) * 255.0).round() as u32;
        flags[texture.layer() as usize] |= smoothness << LAYER_SMOOTHNESS_SHIFT;
        if material_maps::has_relief(texture) {
            flags[texture.layer() as usize] |= LAYER_RELIEF;
        }
        if material_maps::has_metal(texture) {
            flags[texture.layer() as usize] |= LAYER_METAL;
        }
    }
    let lists: [(&[TextureId], u32); 3] = [
        (&super::EMISSIVE_TEXTURES, LAYER_EMISSIVE),
        (&[TextureId::Lava], LAYER_FLOWING),
        (&LEAF_TEXTURES, LAYER_TRANSLUCENT),
    ];
    for (textures, flag) in lists {
        for texture in textures {
            flags[texture.layer() as usize] |= flag;
        }
    }
    flags
}

pub const BLOCK_TEXTURE_SIZE: u32 = 16;

/// Биты непрозрачных пикселей RGBA-текстуры `BLOCK_TEXTURE_SIZE`².
fn opaque_mask(pixels: &[u8]) -> [u16; BLOCK_TEXTURE_SIZE as usize] {
    let size = BLOCK_TEXTURE_SIZE as usize;
    std::array::from_fn(|y| {
        (0..size).fold(0u16, |row, x| {
            if pixels[(y * size + x) * 4 + 3] >= 128 {
                row | 1 << x
            } else {
                row
            }
        })
    })
}

/// Маски пикселей всех слоёв, как у `BlockTextures` (у маски окраски — сплошная), без GPU.
#[cfg(test)]
pub fn pixel_masks_from_pack() -> crate::world::pixel_plate::PixelMasks {
    let pack = std::path::Path::new(texture_pack::TEXTURES_DIR);
    let (layers, _) = texture_pack::load_all(pack, BLOCK_TEXTURE_SIZE, true);
    crate::world::pixel_plate::PixelMasks(
        TextureId::ALL
            .into_iter()
            .zip(layers)
            .map(|(texture, layer)| {
                if texture.tint() == Tint::Masked {
                    [u16::MAX; BLOCK_TEXTURE_SIZE as usize]
                } else {
                    opaque_mask(&layer.pixels)
                }
            })
            .collect(),
    )
}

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
            // Глубину читают солнечные лучи (shafts.wgsl).
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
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
    _materials: wgpu::Texture,
    /// Весь массив слоёв — для иконок предметов в интерфейсе.
    pub view: wgpu::TextureView,
    pub bind_group_layout: wgpu::BindGroupLayout,
    pub bind_group: wgpu::BindGroup,
    /// Непрозрачные пиксели каждого слоя (бит `x` в строке `y`, альфа ≥ 128) — для
    /// объёмных моделей предметов из иконок.
    pub opaque_masks: Vec<[u16; BLOCK_TEXTURE_SIZE as usize]>,
}

impl BlockTextures {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let mip_level_count = BLOCK_TEXTURE_SIZE.ilog2() + 1;

        // Порядок LayerMajor: для каждого слоя подряд все его мип-уровни.
        let mut data = Vec::new();
        let mut material_data = Vec::new();
        let pack = std::path::Path::new(texture_pack::TEXTURES_DIR);
        let mut opaque_masks = Vec::with_capacity(TextureId::ALL.len());
        let (layers, loaded) = texture_pack::load_all(pack, BLOCK_TEXTURE_SIZE, true);
        for (texture, layer) in TextureId::ALL.into_iter().zip(layers) {
            let (mut level, overlay) = (layer.pixels, layer.overlay);
            material_data.extend(material_maps::layer_levels(
                texture,
                &level,
                overlay.as_deref(),
                BLOCK_TEXTURE_SIZE,
            ));
            // Альфа маски окраски — не прозрачность: текстура сплошная, цвет не растекается
            // и усредняется весь.
            let masked = texture.tint() == Tint::Masked;
            opaque_masks.push(if masked {
                [u16::MAX; BLOCK_TEXTURE_SIZE as usize]
            } else {
                opaque_mask(&level)
            });
            if !masked {
                bleed_colors(&mut level, BLOCK_TEXTURE_SIZE);
            }
            let mut size = BLOCK_TEXTURE_SIZE;
            loop {
                data.extend_from_slice(&level);
                if size == 1 {
                    break;
                }
                level = if masked {
                    downsample_average(&level, size)
                } else {
                    downsample(&level, size)
                };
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

        // Карты материалов — те же слои и мипы, линейный формат (не цвет).
        let materials = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("material-maps"),
                size: texture.size(),
                mip_level_count,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::wgt::TextureDataOrder::LayerMajor,
            &material_data,
        );
        let materials_view = materials.create_view(&wgpu::TextureViewDescriptor {
            label: Some("material-maps-view"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });

        // Линейная фильтрация с анизотропией убирает рябь вдали и под острым углом;
        // пиксельность вблизи сохраняют шейдеры (`sample_crisp`).
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("block-sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 16,
            ..Default::default()
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("block-textures-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT.union(wgpu::ShaderStages::COMPUTE),
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT.union(wgpu::ShaderStages::COMPUTE),
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT.union(wgpu::ShaderStages::COMPUTE),
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(
                            std::mem::size_of::<[u32; MAX_LAYERS]>() as u64,
                        ),
                    },
                    count: None,
                },
                // Карты материалов (`material_maps`): рельеф, гладкость, высота.
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT.union(wgpu::ShaderStages::COMPUTE),
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let flags = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("layer-flags"),
            contents: bytemuck::cast_slice(&layer_flags()),
            usage: wgpu::BufferUsages::UNIFORM,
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
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: flags.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&materials_view),
                },
            ],
        });

        Self {
            _texture: texture,
            _materials: materials,
            view,
            bind_group_layout,
            bind_group,
            opaque_masks,
        }
    }
}

/// Красит прозрачные тексели в цвет соседних непрозрачных. Линейная фильтрация смешивает
/// соседей, и цвет «дырок» (в PNG обычно белый или чёрный) иначе ложился бы каймой на
/// края листвы, травы и цветов. Альфа не меняется.
fn bleed_colors(pixels: &mut [u8], size: u32) {
    let size = size as i32;
    let mut known: Vec<bool> = pixels.chunks(4).map(|pixel| pixel[3] > 0).collect();
    if known.iter().all(|&k| k) || !known.iter().any(|&k| k) {
        return;
    }
    // Волна за волной: каждый проход красит тексели на границе уже окрашенных.
    loop {
        let mut filled = Vec::new();
        for y in 0..size {
            for x in 0..size {
                let index = (y * size + x) as usize;
                if known[index] {
                    continue;
                }
                let mut sum = [0u32; 3];
                let mut count = 0;
                for (dx, dy) in [
                    (-1, 0),
                    (1, 0),
                    (0, -1),
                    (0, 1),
                    (-1, -1),
                    (1, 1),
                    (-1, 1),
                    (1, -1),
                ] {
                    // Текстура повторяется, поэтому соседи — по модулю.
                    let (nx, ny) = ((x + dx).rem_euclid(size), (y + dy).rem_euclid(size));
                    let neighbor = (ny * size + nx) as usize;
                    if known[neighbor] {
                        for (channel, total) in sum.iter_mut().enumerate() {
                            *total += pixels[neighbor * 4 + channel] as u32;
                        }
                        count += 1;
                    }
                }
                if count > 0 {
                    filled.push((index, sum.map(|total| (total / count) as u8)));
                }
            }
        }
        if filled.is_empty() {
            break;
        }
        for (index, color) in filled {
            pixels[index * 4..index * 4 + 3].copy_from_slice(&color);
            known[index] = true;
        }
    }
}

/// Уменьшает RGBA8 sRGB-изображение `size × size` вдвое, усредняя цвет в линейном пространстве.
/// Цвет берётся только по непрозрачным пикселям, а альфа — максимальная: иначе дырки
/// в листве и стебли травы вдали расползались бы и темнели по краям.
/// Уменьшение вдвое средним всех четырёх текселей, включая альфу (маска окраски).
fn downsample_average(src: &[u8], size: u32) -> Vec<u8> {
    let half = size / 2;
    let mut dst = Vec::with_capacity((half * half * 4) as usize);
    for y in 0..half {
        for x in 0..half {
            let texels = [(0, 0), (1, 0), (0, 1), (1, 1)]
                .map(|(dx, dy)| (((y * 2 + dy) * size + x * 2 + dx) * 4) as usize);
            for channel in 0..3 {
                let sum: f32 = texels.iter().map(|&i| srgb_to_linear(src[i + channel])).sum();
                dst.push(linear_to_srgb(sum / 4.0));
            }
            let alpha: u32 = texels.iter().map(|&i| u32::from(src[i + 3])).sum();
            dst.push((alpha / 4) as u8);
        }
    }
    dst
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::block::BlockId;

    /// Пиксели текстуры, как они попадут в массив слоёв.
    fn pixels(texture: TextureId) -> Vec<u8> {
        static LAYERS: std::sync::OnceLock<Vec<texture_pack::Layer>> = std::sync::OnceLock::new();
        let layers = LAYERS.get_or_init(|| {
            let pack = std::path::Path::new(texture_pack::TEXTURES_DIR);
            texture_pack::load_all(pack, BLOCK_TEXTURE_SIZE, true).0
        });
        let index = TextureId::ALL.iter().position(|t| *t == texture).unwrap();
        layers[index].pixels.clone()
    }

    /// Грани текстур без `has_holes` рисуются в тени и проход глубины без фрагментного
    /// шейдера: прозрачный пиксель у такой текстуры стал бы сплошным.
    #[test]
    fn block_textures_marked_solid_have_no_holes() {
        let block_textures = (0..)
            .map_while(BlockId::from_raw)
            .filter_map(|block| block.def().textures)
            .flatten();
        // У маски окраски альфа — не прозрачность.
        for texture in block_textures.filter(|texture| texture.tint() != Tint::Masked) {
            let holes = pixels(texture)
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[3] < 128);
            assert_eq!(holes, texture.has_holes(), "{texture:?}");
        }
    }
}
