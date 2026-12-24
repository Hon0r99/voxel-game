//! Цвет неба и дымка на кадр: из состояния `Atmosphere` — палитра модели неба (`SkyLook`,
//! формула — `sky_radiance` в atmosphere.wgsl) и плотности воздуха для `apply_haze`
//! (frame.wgsl). Одну палитру получают небо, мир, вода и облака.

use glam::Vec3;

use super::{Atmosphere, smoothstep, sun_direction};
use crate::world::generation::SEA_LEVEL;

/// Плотность воздуха на блок в ясный день: на тысяче блоков закрыто около четверти цвета.
const AIR_DENSITY: f32 = 0.0003;
/// Плотность утреннего тумана на блок у основания.
const MIST_DENSITY: f32 = 0.0075;
/// Высота, на которой туман низин редеет в e раз.
const MIST_HEIGHT: f32 = 9.0;

/// Раскладка совпадает со структурой `SkyLook` в atmosphere.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct SkyLook {
    horizon: [f32; 4],
    zenith: [f32; 4],
    sun: [f32; 4],
    glow: [f32; 4],
    dusk: [f32; 4],
}

impl SkyLook {
    pub fn new(atmosphere: &Atmosphere) -> Self {
        // То же направление, что у прямого света и теней.
        let sun = sun_direction(atmosphere.sun_angle);
        // Тучи закрывают зарево, зарю и ореол луны, небо под ними ровное.
        let overcast = atmosphere.overcast;
        let clear = 1.0 - overcast;
        let horizon = Vec3::from(atmosphere.sky_color);
        let day = smoothstep(-0.1, 0.35, sun.y);
        let twilight = (-((sun.y - 0.02) / 0.17).powi(2)).exp();
        // Зенит — доля цвета горизонта (так в нём остаётся дымка биома): днём глубокий
        // синий, в сумерках синий с лиловым.
        let ratio = Vec3::new(0.55, 0.6, 0.62)
            .lerp(Vec3::new(0.22, 0.42, 0.80), day)
            .lerp(Vec3::new(0.34, 0.62, 1.25), twilight * 0.9)
            .lerp(Vec3::new(0.78, 0.82, 0.88), overcast);
        // Заря держится и после захода солнца, краснея.
        let dusk = (-((sun.y + 0.02) / 0.19).powi(2)).exp();
        let dusk_color = Vec3::new(1.05, 0.26, 0.13).lerp(
            Vec3::new(1.5, 0.66, 0.24),
            smoothstep(-0.12, 0.12, sun.y),
        );
        let glow = Vec3::new(1.0, 0.46, 0.15) * (-(sun.y / 0.25).powi(2)).exp() * 0.65
            + Vec3::new(1.0, 0.95, 0.85) * sun.y.clamp(0.0, 1.0) * 0.3;
        let moon = smoothstep(0.05, 0.3, -sun.y);
        Self {
            horizon: horizon.extend(twilight * 0.55 * clear).to_array(),
            zenith: (horizon * ratio).extend(moon * clear).to_array(),
            sun: sun.extend(0.0).to_array(),
            glow: (glow * clear).extend(0.0).to_array(),
            dusk: dusk_color.extend(dusk * 0.9 * clear).to_array(),
        }
    }

    /// Средний цвет неба над головой — оттенок рассеянного света и облаков.
    pub fn ambient(&self) -> Vec3 {
        let rgb = |c: [f32; 4]| Vec3::new(c[0], c[1], c[2]);
        rgb(self.horizon) * 0.45 + rgb(self.zenith) * 0.55
    }
}

/// `FrameUniform::haze`: плотность воздуха (гуще в дымке биома, у низкого солнца и в
/// непогоду), плотность тумана в низинах, его основание и 1 / высота спада. Под водой — нули.
pub fn haze(atmosphere: &Atmosphere) -> [f32; 4] {
    if atmosphere.underwater {
        return [0.0; 4];
    }
    let sun = sun_direction(atmosphere.sun_angle);
    let thick = (1.0 / atmosphere.haze_density.max(0.05)).clamp(1.0, 3.0);
    let low_sun = (-(sun.y / 0.3).powi(2)).exp();
    let air = AIR_DENSITY * thick * (1.0 + low_sun) * (1.0 + 1.5 * atmosphere.overcast);
    [
        air,
        MIST_DENSITY * (ground_mist(sun) * thick.min(2.0) + 3.0 * atmosphere.mist),
        SEA_LEVEL as f32,
        1.0 / MIST_HEIGHT,
    ]
}

/// Туман в низинах по времени суток (0..1): копится к рассвету, тает утром; вечером и ночью —
/// лёгкий.
fn ground_mist(sun: Vec3) -> f32 {
    // Солнце на востоке (+X) — утренняя половина суток.
    let morning = smoothstep(-0.3, 0.3, sun.x);
    let low = smoothstep(0.55, 0.1, sun.y);
    low * (0.12 + 0.88 * morning * smoothstep(-0.45, 0.0, sun.y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(sun_angle: f32) -> Atmosphere {
        Atmosphere {
            sun_angle,
            ..Atmosphere::default()
        }
    }

    #[test]
    fn mist_lies_at_dawn_and_clears_by_noon() {
        let mist = |angle: f32| haze(&at(angle))[1];
        let (dawn, noon, sunset) = (mist(0.1), mist(1.57), mist(3.0));
        assert!(noon == 0.0, "днём низины чистые: {noon}");
        assert!(dawn > sunset * 2.0 && sunset > 0.0, "{dawn} {sunset}");
        // Под водой — свой туман.
        let underwater = Atmosphere {
            underwater: true,
            ..at(0.1)
        };
        assert_eq!(haze(&underwater), [0.0; 4]);
    }

    #[test]
    fn dusk_burns_at_sunset_and_clouds_hide_it() {
        assert!(SkyLook::new(&at(3.1)).dusk[3] > 0.8);
        assert!(SkyLook::new(&at(1.57)).dusk[3] < 0.001);
        let storm = SkyLook::new(&Atmosphere {
            overcast: 1.0,
            ..at(3.1)
        });
        assert!(storm.dusk[3] == 0.0 && storm.glow[0] == 0.0 && storm.zenith[3] == 0.0);
    }
}
