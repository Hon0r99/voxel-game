//! Цвет травы, листвы и воды по климату: массив из `TINT_LAYERS` карт оттенков вокруг игрока
//! (`TINT_MAP_SIZE` текселей по `TINT_TEXEL` блоков), которыми шейдеры мира умножают цвет
//! «тонируемых» текстур (`TextureId::tint`; слой карты выбирает флаг слоя текстуры). Считает
//! её рабочий поток (`TerrainGenerator::climate_tints`), рендерер только загружает готовые
//! пиксели и сообщает шейдерам, где она лежит.

use glam::IVec2;

/// Сторона карты в текселях.
pub const TINT_MAP_SIZE: u32 = 256;
/// Блоков на тексель: карта покрывает 1024 × 1024 блока — весь загруженный мир.
pub const TINT_TEXEL: i32 = 4;
/// Множитель цвета хранится как `значение / 2` в RGBA8: оттенки до 2.0.
pub const TINT_SCALE: f32 = 2.0;
/// Слои карты: трава, листва, вода — по порядку `climate_tints`.
pub const TINT_LAYERS: u32 = 3;

pub struct BiomeTint {
    texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub sampler: wgpu::Sampler,
    /// Мировые координаты (x, z) угла карты; `None` — карты ещё нет, оттенок нейтральный.
    origin: Option<IVec2>,
}

impl BiomeTint {
    pub fn new(device: &wgpu::Device) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("biome-tint"),
            size: wgpu::Extent3d {
                width: TINT_MAP_SIZE,
                height: TINT_MAP_SIZE,
                depth_or_array_layers: TINT_LAYERS,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("biome-tint-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            texture,
            view,
            sampler,
            origin: None,
        }
    }

    /// Загружает карты с углом в `origin` (RGBA8, `TINT_LAYERS` слоёв по `TINT_MAP_SIZE²`).
    pub fn upload(&mut self, queue: &wgpu::Queue, origin: IVec2, pixels: &[u8]) {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(TINT_MAP_SIZE * 4),
                rows_per_image: Some(TINT_MAP_SIZE),
            },
            wgpu::Extent3d {
                width: TINT_MAP_SIZE,
                height: TINT_MAP_SIZE,
                depth_or_array_layers: TINT_LAYERS,
            },
        );
        self.origin = Some(origin);
    }

    /// Карты больше нет — оттенок нейтральный до следующей загрузки.
    pub fn clear(&mut self) {
        self.origin = None;
    }

    /// Для шейдера: угол карты (x, z), её сторона в блоках; сторона 0 — карты нет.
    pub fn rect(&self) -> [f32; 4] {
        match self.origin {
            Some(origin) => [
                origin.x as f32,
                origin.y as f32,
                (TINT_MAP_SIZE as i32 * TINT_TEXEL) as f32,
                0.0,
            ],
            None => [0.0; 4],
        }
    }
}
