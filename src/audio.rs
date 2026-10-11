//! Звуки, синтезированные на лету: шаги, ломание и установка блоков, всплеск, дождь и гром.
//! Без звуковых файлов — шум с огибающей и фильтром, тембр зависит от материала.

use std::{num::NonZero, time::Duration};

use rodio::{DeviceSinkBuilder, MixerDeviceSink, Player, Source, buffer::SamplesBuffer};

use crate::world::{block::BlockId, noise::SplitMix64};

const SAMPLE_RATE: u32 = 44_100;
/// Сколько вариантов каждого звука: повторы одного и того же семпла режут слух.
const VARIANTS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    Stone,
    Earth,
    Sand,
    Wood,
    Plant,
}

impl Material {
    pub fn of(block: BlockId) -> Option<Self> {
        if let Some(full) = block.slab_full() {
            return Self::of(full);
        }
        Some(match block {
            BlockId::STONE
            | BlockId::COBBLESTONE
            | BlockId::BEDROCK
            | BlockId::SANDSTONE
            | BlockId::COAL_ORE
            | BlockId::IRON_ORE
            | BlockId::GOLD_ORE
            | BlockId::DIAMOND_ORE
            | BlockId::FURNACE
            | BlockId::FURNACE_LIT
            | BlockId::GLASS
            | BlockId::GRANITE
            | BlockId::DIORITE
            | BlockId::ANDESITE
            | BlockId::DEEPSLATE
            | BlockId::TERRACOTTA
            | BlockId::WHITE_TERRACOTTA
            | BlockId::ORANGE_TERRACOTTA
            | BlockId::YELLOW_TERRACOTTA
            | BlockId::RED_TERRACOTTA
            | BlockId::BROWN_TERRACOTTA
            | BlockId::BASALT
            | BlockId::ICE
            | BlockId::PACKED_ICE
            | BlockId::MOSSY_COBBLESTONE => Self::Stone,
            BlockId::DIRT
            | BlockId::GRASS
            | BlockId::GRAVEL
            | BlockId::SNOW
            | BlockId::WOOL
            | BlockId::CLAY
            | BlockId::MUD
            | BlockId::PODZOL
            | BlockId::DRY_GRASS => Self::Earth,
            BlockId::SAND | BlockId::RED_SAND => Self::Sand,
            BlockId::OAK_LOG
            | BlockId::BIRCH_LOG
            | BlockId::SPRUCE_LOG
            | BlockId::PLANKS
            | BlockId::CRAFTING_TABLE
            | BlockId::CHEST
            | BlockId::OAK_TRUNK
            | BlockId::BIRCH_TRUNK
            | BlockId::SPRUCE_TRUNK
            | BlockId::OAK_BRANCH
            | BlockId::BIRCH_BRANCH
            | BlockId::SPRUCE_BRANCH
            | BlockId::BED
            | BlockId::ACACIA_LOG
            | BlockId::ACACIA_TRUNK
            | BlockId::ACACIA_BRANCH
            | BlockId::DARK_OAK_LOG
            | BlockId::DARK_OAK_TRUNK
            | BlockId::DARK_OAK_BRANCH
            | BlockId::JUNGLE_LOG
            | BlockId::JUNGLE_TRUNK
            | BlockId::JUNGLE_BRANCH
            | BlockId::TORCH => Self::Wood,
            BlockId::OAK_LEAVES
            | BlockId::BIRCH_LEAVES
            | BlockId::SPRUCE_LEAVES
            | BlockId::CACTUS
            | BlockId::TALL_GRASS
            | BlockId::YELLOW_FLOWER
            | BlockId::RED_FLOWER
            | BlockId::ACACIA_LEAVES
            | BlockId::DARK_OAK_LEAVES
            | BlockId::JUNGLE_LEAVES
            | BlockId::PALM_LEAVES
            | BlockId::FERN
            | BlockId::DEAD_BUSH => Self::Plant,
            _ => return None,
        })
    }

    /// Частота среза фильтра шума: камень звонкий, земля и песок глухие.
    fn cutoff(self) -> f32 {
        match self {
            Self::Stone => 3500.0,
            Self::Earth => 900.0,
            Self::Sand => 1600.0,
            Self::Wood => 1200.0,
            Self::Plant => 2500.0,
        }
    }

    /// Тон «удара» для дерева и камня; у сыпучих материалов его нет.
    fn knock(self) -> Option<f32> {
        match self {
            Self::Wood => Some(320.0),
            Self::Stone => Some(180.0),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    Step(Material),
    Break(Material),
    Place(Material),
    Splash,
    Pickup,
    /// Удар по мобу или по игроку.
    Hurt,
}

/// Параметры синтеза одного звука.
struct Recipe {
    duration: f32,
    volume: f32,
    attack: f32,
    cutoff: f32,
    knock: Option<f32>,
}

impl Sound {
    fn recipe(self) -> Recipe {
        match self {
            Sound::Step(material) => Recipe {
                duration: 0.07,
                volume: 0.12,
                attack: 0.004,
                cutoff: material.cutoff() * 0.7,
                knock: None,
            },
            Sound::Break(material) => Recipe {
                duration: 0.18,
                volume: 0.35,
                attack: 0.002,
                cutoff: material.cutoff(),
                knock: material.knock(),
            },
            Sound::Place(material) => Recipe {
                duration: 0.09,
                volume: 0.3,
                attack: 0.002,
                cutoff: material.cutoff() * 0.6,
                knock: material.knock().map(|tone| tone * 0.7),
            },
            Sound::Pickup => Recipe {
                duration: 0.06,
                volume: 0.15,
                attack: 0.002,
                cutoff: 6000.0,
                knock: Some(1300.0),
            },
            Sound::Hurt => Recipe {
                duration: 0.15,
                volume: 0.35,
                attack: 0.003,
                cutoff: 700.0,
                knock: Some(110.0),
            },
            Sound::Splash => Recipe {
                duration: 0.45,
                volume: 0.25,
                attack: 0.04,
                cutoff: 2000.0,
                knock: None,
            },
        }
    }
}

/// Моно-семплы звука: фильтрованный шум и, для твёрдых материалов, затухающий тон.
fn synthesize(sound: Sound, variant: u64) -> Vec<f32> {
    let recipe = sound.recipe();
    let mut rng = SplitMix64(0x50_0d ^ variant.wrapping_mul(0x9e37_79b9));
    // Небольшой разброс высоты между вариантами.
    let pitch = 0.85 + 0.3 * (rng.next() % 1000) as f32 / 1000.0;
    let length = (recipe.duration * SAMPLE_RATE as f32) as usize;

    let dt = 1.0 / SAMPLE_RATE as f32;
    let rc = 1.0 / (std::f32::consts::TAU * recipe.cutoff * pitch);
    let alpha = dt / (rc + dt);
    let mut filtered = 0.0f32;

    (0..length)
        .map(|i| {
            let t = i as f32 * dt;
            let envelope = (t / recipe.attack).min(1.0) * (-t * 5.0 / recipe.duration).exp();
            let white = (rng.next() >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0;
            filtered += alpha * (white - filtered);
            let tone = recipe.knock.map_or(0.0, |frequency| {
                (std::f32::consts::TAU * frequency * pitch * t).sin() * (-t * 30.0).exp()
            });
            ((filtered * 1.8 + tone * 0.6) * envelope * recipe.volume).clamp(-1.0, 1.0)
        })
        .collect()
}

/// Длина петли шума дождя, секунды.
const RAIN_LOOP_SECONDS: f32 = 4.0;
/// Скорость звука, блоков в секунду: гром отстаёт от вспышки.
const SPEED_OF_SOUND: f32 = 343.0;

/// Петля шума дождя: шелест (высокие частоты) и стук отдельных капель. Конец плавно
/// перетекает в начало, поэтому повтор не слышен. `muffled` — дождь по крыше над головой:
/// глуше и без шелеста.
fn synthesize_rain(muffled: bool) -> Vec<f32> {
    let length = (RAIN_LOOP_SECONDS * SAMPLE_RATE as f32) as usize;
    let fade = SAMPLE_RATE as usize / 4;
    let mut rng = SplitMix64(0x7261_696e ^ u64::from(muffled));
    let dt = 1.0 / SAMPLE_RATE as f32;
    let lowpass = |cutoff: f32| {
        let rc = 1.0 / (std::f32::consts::TAU * cutoff);
        dt / (rc + dt)
    };
    let (alpha_high, alpha_low) = if muffled {
        (lowpass(700.0), lowpass(120.0))
    } else {
        (lowpass(6000.0), lowpass(500.0))
    };
    let (mut high, mut low) = (0.0f32, 0.0f32);
    let mut drop_envelope = 0.0f32;
    let mut samples: Vec<f32> = (0..length + fade)
        .map(|_| {
            let white = (rng.next() >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0;
            // Полоса между срезами: без гула и без резкого свиста.
            high += alpha_high * (white - high);
            low += alpha_low * (high - low);
            let hiss = high - low;
            // Капли — короткие щелчки случайной громкости.
            if rng.next().is_multiple_of(2000) {
                drop_envelope = 0.4 + 0.6 * (rng.next() % 1000) as f32 / 1000.0;
            }
            drop_envelope *= 0.995;
            let drop = white * drop_envelope * 0.25;
            (hiss * 0.9 + drop) * if muffled { 1.6 } else { 0.6 }
        })
        .collect();
    for i in 0..fade {
        let t = i as f32 / fade as f32;
        samples[i] = samples[i] * t + samples[length + i] * (1.0 - t);
    }
    samples.truncate(length);
    samples.iter_mut().for_each(|s| *s = s.clamp(-1.0, 1.0));
    samples
}

/// Гром: близкий — с резким треском в начале, дальний — только глухие раскаты.
fn synthesize_thunder(distance: f32, variant: u64) -> Vec<f32> {
    let near = 1.0 - (distance / 160.0).clamp(0.0, 1.0);
    let duration = 3.0 + 2.0 * (1.0 - near);
    let length = (duration * SAMPLE_RATE as f32) as usize;
    let mut rng = SplitMix64(0x7468_756e ^ variant.wrapping_mul(0x9e37_79b9));
    let dt = 1.0 / SAMPLE_RATE as f32;
    let alpha = |cutoff: f32| {
        let rc = 1.0 / (std::f32::consts::TAU * cutoff);
        dt / (rc + dt)
    };
    let (crack_alpha, rumble_alpha) = (alpha(2500.0), alpha(90.0 + 120.0 * near));
    let (mut crack, mut rumble) = (0.0f32, 0.0f32);
    // Раскаты — несколько волн громкости.
    let rolls: Vec<(f32, f32)> = (0..4)
        .map(|i| {
            let start = i as f32 * duration * 0.18 + (rng.next() % 1000) as f32 / 1000.0 * 0.3;
            (start, 0.5 + 0.5 * (rng.next() % 1000) as f32 / 1000.0)
        })
        .collect();
    (0..length)
        .map(|i| {
            let t = i as f32 * dt;
            let white = (rng.next() >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0;
            crack += crack_alpha * (white - crack);
            rumble += rumble_alpha * (white - rumble);
            let swell: f32 = rolls
                .iter()
                .map(|&(start, strength)| {
                    let x = t - start;
                    if x < 0.0 {
                        0.0
                    } else {
                        strength * (x * 12.0).min(1.0) * (-x * 1.6).exp()
                    }
                })
                .sum();
            let crack_part = crack * near * (-t * 9.0).exp() * 1.5;
            let fade_out = 1.0 - (t / duration).powi(3);
            ((rumble * 9.0 * swell + crack_part) * fade_out * (0.35 + 0.45 * near)).clamp(-1.0, 1.0)
        })
        .collect()
}

fn mono_buffer(samples: Vec<f32>) -> SamplesBuffer {
    SamplesBuffer::new(
        NonZero::new(1).expect("1 канал"),
        NonZero::new(SAMPLE_RATE).expect("ненулевая частота"),
        samples,
    )
}

/// Петли дождя под открытым небом и под крышей; громкости меняются каждый кадр.
struct RainLoops {
    open: Player,
    muffled: Player,
}

pub struct Audio {
    /// `None`, если звукового устройства нет: игра работает без звука.
    sink: Option<MixerDeviceSink>,
    next_variant: u64,
    /// Создаются при первом дожде.
    rain: Option<RainLoops>,
}

impl Audio {
    pub fn new() -> Self {
        let sink = match DeviceSinkBuilder::open_default_sink() {
            Ok(mut sink) => {
                sink.log_on_drop(false);
                Some(sink)
            }
            Err(err) => {
                tracing::warn!("Звук недоступен: {err}");
                None
            }
        };
        Self {
            sink,
            next_variant: 0,
            rain: None,
        }
    }

    /// Громкость шума дождя под открытым небом и под крышей (0 — тишина).
    pub fn set_rain(&mut self, open: f32, muffled: f32) {
        let Some(sink) = &self.sink else {
            return;
        };
        if self.rain.is_none() {
            if open <= 0.0 && muffled <= 0.0 {
                return;
            }
            let start = |samples: Vec<f32>| {
                let player = Player::connect_new(sink.mixer());
                player.set_volume(0.0);
                player.append(mono_buffer(samples).repeat_infinite());
                player
            };
            self.rain = Some(RainLoops {
                open: start(synthesize_rain(false)),
                muffled: start(synthesize_rain(true)),
            });
        }
        let rain = self.rain.as_ref().expect("петли созданы выше");
        rain.open.set_volume(open.clamp(0.0, 1.0) as _);
        rain.muffled.set_volume(muffled.clamp(0.0, 1.0) as _);
    }

    /// Гром удара молнии в `distance` блоках: доходит с задержкой, дальний тише и глуше.
    pub fn play_thunder(&mut self, distance: f32) {
        let Some(sink) = &self.sink else {
            return;
        };
        self.next_variant = (self.next_variant + 1) % VARIANTS as u64;
        let samples = synthesize_thunder(distance, self.next_variant);
        let delay = Duration::from_secs_f32(distance / SPEED_OF_SOUND);
        sink.mixer().add(mono_buffer(samples).delay(delay));
    }

    pub fn play(&mut self, sound: Sound) {
        let Some(sink) = &self.sink else {
            return;
        };
        self.next_variant = (self.next_variant + 1) % VARIANTS as u64;
        let samples = synthesize(sound, self.next_variant);
        sink.mixer().add(mono_buffer(samples));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthesized_sounds_are_audible_and_bounded() {
        for sound in [
            Sound::Step(Material::Earth),
            Sound::Break(Material::Stone),
            Sound::Place(Material::Wood),
            Sound::Splash,
        ] {
            let samples = synthesize(sound, 1);
            assert!(!samples.is_empty());
            assert!(samples.iter().all(|s| (-1.0..=1.0).contains(s)));
            let peak = samples.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
            assert!(peak > 0.01, "{sound:?} слишком тихий: {peak}");
        }
    }

    #[test]
    fn rain_and_thunder_are_audible_and_bounded() {
        for samples in [
            synthesize_rain(false),
            synthesize_rain(true),
            synthesize_thunder(30.0, 1),
            synthesize_thunder(150.0, 2),
        ] {
            assert!(samples.iter().all(|s| (-1.0..=1.0).contains(s)));
            let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
            assert!(rms > 0.005, "слишком тихо: {rms}");
        }
        // Петля дождя без щелчка на стыке.
        let rain = synthesize_rain(false);
        let seam = (rain[rain.len() - 1] - rain[0]).abs();
        assert!(seam < 0.3, "скачок на стыке петли {seam}");
    }
}
