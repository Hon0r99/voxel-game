//! Апскейл кадра мира MetalFX (spatial scaler) — единственное место прямого Metal в
//! проекте (исключение из правила «только wgpu», согласовано 2026-11-10): в wgpu MetalFX
//! нет. Сырые `MTLTexture` и командный буфер берутся у wgpu через `as_hal`; всё остальное
//! (цели, привязки, порядок проходов) — обычный wgpu. Вход — HDR-кадр в размере
//! `scene_size`, выход — HDR в размере экрана; его читает финальный проход вместо
//! билинейного апскейла `hdr_at` (`post.wgsl`). На других ОС и GPU без MetalFX — `None`.

/// Формат входа и выхода — `HDR_FORMAT`.
const FORMAT: wgpu::TextureFormat = super::HDR_FORMAT;

pub(super) struct MetalFx {
    #[cfg(target_os = "macos")]
    scaler: objc2::rc::Retained<
        objc2::runtime::ProtocolObject<dyn objc2_metal_fx::MTLFXSpatialScaler>,
    >,
    output: wgpu::Texture,
    pub view: wgpu::TextureView,
    /// Выход ещё не записывался через wgpu: иначе wgpu, не видя записи MetalFX, обнулит его
    /// перед первым чтением.
    cleared: std::cell::Cell<bool>,
}

impl MetalFx {
    /// Есть ли MetalFX у устройства.
    pub fn supported(device: &wgpu::Device) -> bool {
        #[cfg(target_os = "macos")]
        {
            raw_device(device, |device| unsafe {
                objc2_metal_fx::MTLFXSpatialScalerDescriptor::supportsDevice(device)
            })
            .unwrap_or(false)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = device;
            false
        }
    }

    /// Апскейлер из `input` в `output` (ширина, высота); `None` — MetalFX недоступен.
    pub fn new(device: &wgpu::Device, input: (u32, u32), output: (u32, u32)) -> Option<Self> {
        #[cfg(target_os = "macos")]
        {
            use objc2_metal::MTLPixelFormat;
            use objc2_metal_fx::{
                MTLFXSpatialScalerColorProcessingMode, MTLFXSpatialScalerDescriptor,
            };
            if !Self::supported(device) {
                return None;
            }
            let scaler = raw_device(device, |raw| unsafe {
                let descriptor = MTLFXSpatialScalerDescriptor::new();
                descriptor.setColorTextureFormat(MTLPixelFormat::RGBA16Float);
                descriptor.setOutputTextureFormat(MTLPixelFormat::RGBA16Float);
                descriptor.setInputWidth(input.0 as usize);
                descriptor.setInputHeight(input.1 as usize);
                descriptor.setOutputWidth(output.0 as usize);
                descriptor.setOutputHeight(output.1 as usize);
                // Кадр мира — HDR (ярче 1): MetalFX сам сжимает и разворачивает диапазон.
                descriptor.setColorProcessingMode(MTLFXSpatialScalerColorProcessingMode::HDR);
                descriptor.newSpatialScalerWithDevice(raw)
            })??;
            let output = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("metalfx-output"),
                size: wgpu::Extent3d {
                    width: output.0,
                    height: output.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                // MetalFX пишет выход как цель отрисовки или из вычислений
                // (`outputTextureUsage`), финальный проход читает.
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = output.create_view(&Default::default());
            Some(Self {
                scaler,
                output,
                view,
                cleared: std::cell::Cell::new(false),
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (device, input, output);
            None
        }
    }

    /// Командные буферы апскейла `input` (HDR-кадр мира); отправляются между кадром мира и
    /// финальным проходом. Пусто — wgpu не на Metal.
    pub fn encode(&self, device: &wgpu::Device, input: &wgpu::Texture) -> Vec<wgpu::CommandBuffer> {
        let mut buffers = Vec::new();
        if !self.cleared.replace(true) {
            // Отдельным буфером до апскейла: запись wgpu отмечает выход заполненным.
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("metalfx-clear"),
            });
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("metalfx-clear-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            buffers.push(encoder.finish());
        }
        buffers.extend(self.encode_scaler(device, input));
        buffers
    }

    fn encode_scaler(&self, device: &wgpu::Device, input: &wgpu::Texture) -> Option<wgpu::CommandBuffer> {
        #[cfg(target_os = "macos")]
        {
            use objc2_metal_fx::{MTLFXSpatialScaler, MTLFXSpatialScalerBase};
            type Metal = wgpu::hal::api::Metal;
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("metalfx-encoder"),
            });
            // SAFETY: текстуры живут, пока жив `self` и цели кадра (буфер отправляется в
            // том же кадре); wgpu-кодировщик пуст и до конца замыкания не используется;
            // Metal отслеживает зависимости текстур wgpu между командными буферами одной
            // очереди сам (режим отслеживания по умолчанию).
            // Guard `as_hal` держит блокировку устройства wgpu, а два guard'а сразу — это
            // повторный захват: сырая текстура удерживается сама, guard сразу отпускается.
            let encoded = unsafe {
                use objc2::Message;
                let color = input.as_hal::<Metal>()?.raw_handle().retain();
                let output = self.output.as_hal::<Metal>()?.raw_handle().retain();
                encoder.as_hal_mut::<Metal, _, _>(|hal| {
                    let buffer = hal?.raw_command_buffer()?;
                    self.scaler.setColorTexture(Some(&color));
                    self.scaler.setOutputTexture(Some(&output));
                    self.scaler.encodeToCommandBuffer(buffer);
                    Some(())
                })
            };
            encoded.map(|()| encoder.finish())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (device, input);
            None
        }
    }
}

/// Сырой `MTLDevice` устройства wgpu; `None` — не Metal.
#[cfg(target_os = "macos")]
fn raw_device<R>(
    device: &wgpu::Device,
    f: impl FnOnce(&objc2::runtime::ProtocolObject<dyn objc2_metal::MTLDevice>) -> R,
) -> Option<R> {
    // SAFETY: устройство не уничтожается вручную, ссылка не переживает вызов.
    unsafe {
        device
            .as_hal::<wgpu::hal::api::Metal>()
            .map(|hal| f(hal.raw_device()))
    }
}
