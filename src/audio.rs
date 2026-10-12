//! Звук: записанные эффекты из `assets/sounds` (CC0, список и громкости — в
//! `sound_manifest.json`) и синтез на лету — для дождя, грома и пока файлы не загружены
//! (или их нет): шум с огибающей и фильтром, тембр зависит от материала.

use std::{
    collections::HashMap,
    fs::File,
    io::BufReader,
    num::NonZero,
    path::Path,
    sync::{Arc, mpsc},
    time::Duration,
};

use rodio::{
    ChannelCount, Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, SampleRate, Source,
    buffer::SamplesBuffer,
};

use crate::world::{block::BlockId, noise::SplitMix64};

const SAMPLE_RATE: u32 = 44_100;
/// Сколько вариантов каждого синтезированного звука: повторы одного семпла режут слух.
const VARIANTS: usize = 4;
/// Манифест звуков относительно рабочего каталога игры.
pub const SOUND_MANIFEST: &str = "assets/sounds/sound_manifest.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Material {
    Stone,
    Earth,
    /// Земля с травой сверху: шаги шуршат, а ломается как земля.
    Grass,
    Sand,
    Snow,
    Wood,
    Plant,
    /// Стекло и лёд.
    Glass,
    Wool,
}

impl Material {
    pub fn of(block: BlockId) -> Option<Self> {
        if let Some(full) = block.slab_full() {
            return Self::of(full);
        }
        if block.base() != block {
            return Self::of(block.base());
        }
        if block.wheat_stage().is_some() {
            return Some(Self::Plant);
        }
        if block.is_farmland() {
            return Some(Self::Earth);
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
            | BlockId::MOSSY_COBBLESTONE
            | BlockId::PEBBLES
            | BlockId::LANTERN
            | BlockId::LANTERN_HANGING
            | BlockId::CHAIN => Self::Stone,
            BlockId::DIRT | BlockId::GRAVEL | BlockId::CLAY | BlockId::MUD => Self::Earth,
            BlockId::GRASS | BlockId::PODZOL | BlockId::DRY_GRASS => Self::Grass,
            BlockId::SAND | BlockId::RED_SAND => Self::Sand,
            BlockId::SNOW => Self::Snow,
            _ if block.snow_layer_eighths().is_some() => Self::Snow,
            BlockId::GLASS | BlockId::ICE | BlockId::PACKED_ICE => Self::Glass,
            BlockId::WOOL => Self::Wool,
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
            | BlockId::FENCE
            | BlockId::LADDER
            | BlockId::DOOR
            | BlockId::ACACIA_LOG
            | BlockId::ACACIA_TRUNK
            | BlockId::ACACIA_BRANCH
            | BlockId::DARK_OAK_LOG
            | BlockId::DARK_OAK_TRUNK
            | BlockId::DARK_OAK_BRANCH
            | BlockId::JUNGLE_LOG
            | BlockId::JUNGLE_TRUNK
            | BlockId::JUNGLE_BRANCH
            | BlockId::TWIGS
            | BlockId::CAMPFIRE
            | BlockId::CAMPFIRE_OFF
            | BlockId::TRAPDOOR
            | BlockId::BOOKSHELF
            | BlockId::BARREL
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
            | BlockId::DEAD_BUSH
            | BlockId::SHORT_GRASS
            | BlockId::CLOVER
            | BlockId::BROWN_MUSHROOM
            | BlockId::RED_MUSHROOM => Self::Plant,
            _ => return None,
        })
    }

    /// Частота среза фильтра шума: камень звонкий, земля и песок глухие.
    fn cutoff(self) -> f32 {
        match self {
            Self::Stone => 3500.0,
            Self::Earth | Self::Grass => 900.0,
            Self::Sand | Self::Snow => 1600.0,
            Self::Wood => 1200.0,
            Self::Plant => 2500.0,
            Self::Glass => 5000.0,
            Self::Wool => 600.0,
        }
    }

    /// Тон «удара» для дерева, камня и стекла; у сыпучих материалов его нет.
    fn knock(self) -> Option<f32> {
        match self {
            Self::Wood => Some(320.0),
            Self::Stone => Some(180.0),
            Self::Glass => Some(1800.0),
            _ => None,
        }
    }

    /// Событие манифеста для шага (и удара при добыче — как в классике, это шаг тише).
    fn step_event(self) -> &'static str {
        match self {
            Self::Stone | Self::Glass => "player.step.stone",
            Self::Earth => "player.step.earth",
            Self::Grass | Self::Plant => "player.step.grass",
            Self::Sand | Self::Snow => "player.step.snow",
            Self::Wood => "player.step.wood",
            Self::Wool => "player.step.wool",
        }
    }

    fn break_event(self) -> &'static str {
        match self {
            Self::Stone => "block.stone.break",
            Self::Earth | Self::Grass => "block.earth.break",
            Self::Sand | Self::Snow => "block.sand.break",
            Self::Wood => "block.wood.break",
            Self::Plant => "block.plant.break",
            Self::Glass => "block.glass.break",
            Self::Wool => "player.step.wool",
        }
    }

    fn place_event(self) -> &'static str {
        match self {
            Self::Stone | Self::Glass => "block.stone.place",
            Self::Earth | Self::Grass => "block.earth.place",
            Self::Sand | Self::Snow => "block.sand.break",
            Self::Wood => "block.wood.place",
            Self::Plant => "block.plant.break",
            Self::Wool => "player.step.wool",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Sound {
    Step(Material),
    Break(Material),
    Place(Material),
    /// Удар по блоку во время добычи.
    Hit(Material),
    Splash,
    Pickup,
    /// Удар по мобу или по игроку.
    Hurt,
    /// Сильный удар: урон от падения.
    HurtHeavy,
    /// Прыжок и приземление звучат шагом по материалу под ногами, приземление — громче.
    Jump(Material),
    Land(Material),
    /// Предмет выброшен.
    Throw,
    Eat,
    /// Кнопка интерфейса.
    Click,
    InventoryOpen,
    InventoryClose,
    /// Выбор слота панели быстрого доступа.
    SlotSwitch,
    /// Инструмент сломался от износа.
    ToolBreak,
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
    /// Событие манифеста и громкость его файлов.
    fn event(self) -> (&'static str, f32) {
        match self {
            Sound::Step(material) => (material.step_event(), 0.3),
            Sound::Break(material) => (material.break_event(), 0.55),
            Sound::Place(material) => (material.place_event(), 0.5),
            Sound::Hit(Material::Wood) => ("block.wood.hit", 0.3),
            Sound::Hit(material) => (material.step_event(), 0.3),
            Sound::Splash => ("env.water.splash", 0.45),
            Sound::Pickup => ("item.pickup", 0.35),
            Sound::Hurt => ("player.hurt", 0.5),
            Sound::HurtHeavy => ("player.hurt_heavy", 0.6),
            Sound::Jump(material) => (material.step_event(), 0.3),
            Sound::Land(material) => (material.step_event(), 0.45),
            Sound::Throw => ("item.drop", 0.4),
            Sound::Eat => ("item.use", 0.5),
            Sound::Click => ("ui.button.click", 0.4),
            Sound::InventoryOpen => ("ui.inventory.open", 0.25),
            Sound::InventoryClose => ("ui.inventory.close", 0.25),
            Sound::SlotSwitch => ("ui.slot.switch", 0.3),
            // Своего звука нет — хрупкий треск стекла.
            Sound::ToolBreak => ("block.glass.break", 0.4),
        }
    }

    fn recipe(self) -> Recipe {
        let step = |material: Material, volume: f32| Recipe {
            duration: 0.07,
            volume,
            attack: 0.004,
            cutoff: material.cutoff() * 0.7,
            knock: None,
        };
        let blip = |frequency: f32, volume: f32| Recipe {
            duration: 0.06,
            volume,
            attack: 0.002,
            cutoff: 6000.0,
            knock: Some(frequency),
        };
        match self {
            Sound::Step(material) => step(material, 0.12),
            Sound::Hit(material) => step(material, 0.18),
            Sound::Jump(material) => step(material, 0.12),
            Sound::Land(material) => step(material, 0.18),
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
            Sound::Pickup | Sound::Throw | Sound::Eat => blip(1300.0, 0.15),
            Sound::ToolBreak => Recipe {
                duration: 0.2,
                volume: 0.3,
                attack: 0.002,
                cutoff: Material::Glass.cutoff(),
                knock: Material::Glass.knock(),
            },
            Sound::Click | Sound::SlotSwitch => blip(2000.0, 0.08),
            Sound::InventoryOpen | Sound::InventoryClose => blip(900.0, 0.1),
            Sound::Hurt | Sound::HurtHeavy => Recipe {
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

/// Звук из файла: семплы с уже применённой поправкой громкости `gain_db` из манифеста.
#[derive(Clone)]
struct Clip {
    channels: ChannelCount,
    sample_rate: SampleRate,
    samples: Arc<[f32]>,
}

impl Clip {
    fn buffer(&self) -> SamplesBuffer {
        SamplesBuffer::new(self.channels, self.sample_rate, self.samples.to_vec())
    }
}

/// Наибольший пик звука из файла после поправки громкости.
const MAX_CLIP_PEAK: f32 = 0.9;

/// Событие манифеста → варианты звука.
type Bank = HashMap<String, Vec<Clip>>;

fn decode(path: &Path, gain_db: f32) -> Result<Clip, String> {
    let error = |err: &dyn std::fmt::Display| format!("{}: {err}", path.display());
    let file = File::open(path).map_err(|err| error(&err))?;
    let decoder = Decoder::new(BufReader::new(file)).map_err(|err| error(&err))?;
    let (channels, sample_rate) = (decoder.channels(), decoder.sample_rate());
    let mut samples: Vec<f32> = decoder.collect();
    if samples.is_empty() {
        return Err(error(&"пустой файл"));
    }
    // Vorbis даёт выбросы за ±1, а `gain_db` считался по пику без них: пик не выше
    // `MAX_CLIP_PEAK`, чтобы в микшере не было перегрузки.
    let peak = samples.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
    let gain = 10f32.powf(gain_db / 20.0).min(MAX_CLIP_PEAK / peak);
    samples.iter_mut().for_each(|sample| *sample *= gain);
    let samples: Arc<[f32]> = samples.into();
    Ok(Clip {
        channels,
        sample_rate,
        samples,
    })
}

/// Читает манифест и декодирует его файлы (пути в нём — от каталога игры `root`).
/// Нечитаемый файл пропускается с предупреждением: событие играет остальные варианты.
fn load_bank(root: &Path, manifest: &Path) -> Result<Bank, String> {
    let text = std::fs::read_to_string(root.join(manifest))
        .map_err(|err| format!("{}: {err}", manifest.display()))?;
    let json: serde_json::Value =
        serde_json::from_str(&text).map_err(|err| format!("{}: {err}", manifest.display()))?;
    let gains: HashMap<&str, f32> = json["files"]
        .as_array()
        .ok_or("в манифесте нет списка files")?
        .iter()
        .filter_map(|file| {
            let gain = file["gain_db"].as_f64().unwrap_or(0.0) as f32;
            Some((file["path"].as_str()?, gain))
        })
        .collect();
    let events = json["events"]
        .as_object()
        .ok_or("в манифесте нет списка events")?;
    // Одни и те же файлы бывают у нескольких событий — декодируются один раз.
    let mut decoded: HashMap<&str, Clip> = HashMap::new();
    let mut bank = Bank::new();
    for (name, event) in events {
        let paths = event["files"].as_array().into_iter().flatten();
        let mut clips = Vec::new();
        for path in paths.filter_map(|path| path.as_str()) {
            if let Some(clip) = decoded.get(path) {
                clips.push(clip.clone());
                continue;
            }
            match decode(&root.join(path), gains.get(path).copied().unwrap_or(0.0)) {
                Ok(clip) => {
                    decoded.insert(path, clip.clone());
                    clips.push(clip);
                }
                Err(err) => tracing::warn!("Звук не загружен: {err}"),
            }
        }
        bank.insert(name.clone(), clips);
    }
    Ok(bank)
}

/// Петли дождя под открытым небом и под крышей; громкости меняются каждый кадр.
struct RainLoops {
    open: Player,
    muffled: Player,
}

/// Уровни фона (0…1). Их каждый кадр считает игра (`App::update_ambience`) — по пещере,
/// воде, биому и времени суток, — а звук плавно идёт к ним.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ambience {
    pub cave: f32,
    pub underwater: f32,
    pub wind: f32,
    /// Лес днём: птицы.
    pub forest: f32,
    /// Поляны днём: редкие птицы.
    pub meadow: f32,
    /// Ночь: сверчки.
    pub night: f32,
    /// Берег: прибой.
    pub shore: f32,
}

/// Слой фона: бесконечная петля, а у прибоя — отдельные накаты через случайные паузы.
#[derive(Clone, Copy)]
enum Ambient {
    Cave,
    Underwater,
    Wind,
    Forest,
    Meadow,
    Night,
    Shore,
}

impl Ambient {
    const ALL: [Ambient; 7] = [
        Ambient::Cave,
        Ambient::Underwater,
        Ambient::Wind,
        Ambient::Forest,
        Ambient::Meadow,
        Ambient::Night,
        Ambient::Shore,
    ];

    fn event(self) -> &'static str {
        match self {
            Ambient::Cave => "env.cave.loop",
            Ambient::Underwater => "env.underwater.loop",
            Ambient::Wind => "env.wind.loop",
            Ambient::Forest => "env.forest.day",
            Ambient::Meadow => "env.meadow.day",
            Ambient::Night => "env.night",
            Ambient::Shore => "env.shore.wave",
        }
    }

    /// Громкость при уровне 1.
    fn volume(self) -> f32 {
        match self {
            Ambient::Cave => 0.6,
            Ambient::Underwater => 0.5,
            Ambient::Wind => 0.35,
            Ambient::Forest => 0.45,
            Ambient::Meadow => 0.35,
            Ambient::Night => 0.3,
            Ambient::Shore => 0.45,
        }
    }

    fn level(self, ambience: &Ambience) -> f32 {
        match self {
            Ambient::Cave => ambience.cave,
            Ambient::Underwater => ambience.underwater,
            Ambient::Wind => ambience.wind,
            Ambient::Forest => ambience.forest,
            Ambient::Meadow => ambience.meadow,
            Ambient::Night => ambience.night,
            Ambient::Shore => ambience.shore,
        }
    }

    fn scattered(self) -> bool {
        matches!(self, Ambient::Shore)
    }
}

/// Слой фона с плавно меняющейся громкостью; петля создаётся при первом ненулевом уровне.
#[derive(Default)]
struct AmbientLayer {
    player: Option<Player>,
    level: f32,
    target: f32,
    /// Для разовых звуков (прибой): через сколько секунд следующий.
    next_in: f32,
}

/// Длина кроссфейда на стыке петли, секунды.
const LOOP_CROSSFADE: f32 = 0.5;
/// Пауза между накатами прибоя: от и до, секунды.
const SHORE_GAP: (f32, f32) = (1.5, 4.5);

/// Петля без щелчка на стыке: начало плавно перетекает из хвоста записи.
fn seamless_loop(clip: &Clip) -> SamplesBuffer {
    let channels = usize::from(clip.channels.get());
    let frames = clip.samples.len() / channels;
    let fade = ((clip.sample_rate.get() as f32 * LOOP_CROSSFADE) as usize).min(frames / 4);
    let length = frames - fade;
    let mut samples = clip.samples[..length * channels].to_vec();
    for frame in 0..fade {
        let t = frame as f32 / fade as f32;
        for channel in 0..channels {
            let i = frame * channels + channel;
            let tail = clip.samples[(length + frame) * channels + channel];
            samples[i] = samples[i] * t + tail * (1.0 - t);
        }
    }
    SamplesBuffer::new(clip.channels, clip.sample_rate, samples)
}

/// Скорость изменения уровня фоновой петли, долей в секунду: смена без щелчков.
const AMBIENT_FADE: f32 = 0.5;

pub struct Audio {
    /// `None`, если звукового устройства нет: игра работает без звука.
    sink: Option<MixerDeviceSink>,
    next_variant: u64,
    rng: SplitMix64,
    /// Создаются при первом дожде.
    rain: Option<RainLoops>,
    /// Файлы декодирует фоновый поток; пока его ответа нет, звуки синтезируются.
    loading: Option<mpsc::Receiver<Bank>>,
    bank: Bank,
    /// Последний сыгранный вариант события — подряд он не повторяется.
    last_clip: HashMap<&'static str, usize>,
    ambient: [AmbientLayer; 7],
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
        let loading = sink.is_some().then(|| {
            let (sender, receiver) = mpsc::channel();
            let spawned = std::thread::Builder::new()
                .name("sound-loader".into())
                .spawn(
                    move || match load_bank(Path::new("."), Path::new(SOUND_MANIFEST)) {
                        Ok(bank) => {
                            let _ = sender.send(bank);
                        }
                        Err(err) => tracing::warn!("Звуки не загружены, будет синтез: {err}"),
                    },
                );
            if let Err(err) = spawned {
                tracing::warn!("Поток загрузки звуков не запущен: {err}");
            }
            receiver
        });
        Self {
            sink,
            next_variant: 0,
            rng: SplitMix64(0x0073_6f75_6e64),
            rain: None,
            loading,
            bank: Bank::new(),
            last_clip: HashMap::new(),
            ambient: Default::default(),
        }
    }

    /// Каждый кадр: принять загруженные файлы и плавно довести фон до цели.
    pub fn update(&mut self, dt: f32) {
        self.receive_bank();
        if self.sink.is_none() {
            return;
        }
        for (index, ambient) in Ambient::ALL.into_iter().enumerate() {
            let step = AMBIENT_FADE * dt;
            let layer = &mut self.ambient[index];
            layer.level += (layer.target - layer.level).clamp(-step, step);
            if ambient.scattered() {
                self.update_scattered(ambient, index, dt);
            } else {
                self.update_loop(ambient, index);
            }
        }
    }

    fn update_loop(&mut self, ambient: Ambient, index: usize) {
        let Some(sink) = &self.sink else {
            return;
        };
        let layer = &mut self.ambient[index];
        if layer.player.is_none() && layer.level > 0.0 {
            let Some(clip) = self
                .bank
                .get(ambient.event())
                .and_then(|clips| clips.first())
            else {
                return;
            };
            let player = Player::connect_new(sink.mixer());
            player.set_volume(0.0);
            player.append(seamless_loop(clip).repeat_infinite());
            layer.player = Some(player);
        }
        if let Some(player) = &layer.player {
            player.set_volume((layer.level * ambient.volume()) as _);
        }
    }

    /// Разовые звуки фона через случайные паузы, громкость — по уровню в момент начала.
    fn update_scattered(&mut self, ambient: Ambient, index: usize, dt: f32) {
        let level = self.ambient[index].level;
        if level < 0.02 {
            return;
        }
        self.ambient[index].next_in -= dt;
        if self.ambient[index].next_in > 0.0 {
            return;
        }
        let random = (self.rng.next() % 1000) as f32 / 1000.0;
        self.ambient[index].next_in = SHORE_GAP.0 + (SHORE_GAP.1 - SHORE_GAP.0) * random;
        let Some(clip) = self.pick_clip(ambient.event()) else {
            return;
        };
        if let Some(sink) = &self.sink {
            let volume = level * ambient.volume() * (0.7 + 0.3 * random);
            sink.mixer().add(
                clip.buffer()
                    .amplify(volume as _)
                    .speed(0.95 + 0.1 * random),
            );
        }
    }

    /// Забрать файлы у потока загрузки, если он закончил.
    fn receive_bank(&mut self) {
        if let Some(receiver) = &self.loading {
            match receiver.try_recv() {
                Ok(bank) => {
                    self.bank = bank;
                    self.loading = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.loading = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    pub fn set_ambience(&mut self, ambience: Ambience) {
        for (layer, ambient) in self.ambient.iter_mut().zip(Ambient::ALL) {
            layer.target = ambient.level(&ambience).clamp(0.0, 1.0);
        }
    }

    /// Выход из мира: дождь и фон замолкают сразу.
    pub fn stop_world_loops(&mut self) {
        self.rain = None;
        self.ambient = Default::default();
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
        if self.sink.is_none() {
            return;
        }
        self.receive_bank();
        let (event, volume) = sound.event();
        let clip = self.pick_clip(event);
        let random = (self.rng.next() % 1000) as f32 / 1000.0;
        let Some(sink) = &self.sink else {
            return;
        };
        let Some(clip) = clip else {
            self.next_variant = (self.next_variant + 1) % VARIANTS as u64;
            let samples = synthesize(sound, self.next_variant);
            sink.mixer().add(mono_buffer(samples));
            return;
        };
        let source = clip.buffer().amplify(volume as _);
        // Небольшой разброс высоты у звуков мира; интерфейс звучит всегда одинаково.
        let interface = matches!(
            sound,
            Sound::Click | Sound::InventoryOpen | Sound::InventoryClose | Sound::SlotSwitch
        );
        if interface {
            sink.mixer().add(source);
        } else {
            sink.mixer().add(source.speed(0.94 + 0.12 * random));
        }
    }

    /// Случайный вариант события, не совпадающий с предыдущим.
    fn pick_clip(&mut self, event: &'static str) -> Option<Clip> {
        let clips = self.bank.get(event).filter(|clips| !clips.is_empty())?;
        let mut index = (self.rng.next() % clips.len() as u64) as usize;
        if clips.len() > 1 && self.last_clip.get(event) == Some(&index) {
            index = (index + 1) % clips.len();
        }
        self.last_clip.insert(event, index);
        Some(clips[index].clone())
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

    const MATERIALS: [Material; 9] = [
        Material::Stone,
        Material::Earth,
        Material::Grass,
        Material::Sand,
        Material::Snow,
        Material::Wood,
        Material::Plant,
        Material::Glass,
        Material::Wool,
    ];

    fn every_sound() -> Vec<Sound> {
        let mut sounds = vec![
            Sound::Splash,
            Sound::Pickup,
            Sound::Hurt,
            Sound::HurtHeavy,
            Sound::Throw,
            Sound::Eat,
            Sound::Click,
            Sound::InventoryOpen,
            Sound::InventoryClose,
            Sound::SlotSwitch,
            Sound::ToolBreak,
        ];
        for material in MATERIALS {
            sounds.extend([
                Sound::Step(material),
                Sound::Break(material),
                Sound::Place(material),
                Sound::Hit(material),
                Sound::Jump(material),
                Sound::Land(material),
            ]);
        }
        sounds
    }

    #[test]
    fn manifest_has_files_for_every_sound_and_ambience() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let bank = load_bank(root, Path::new(SOUND_MANIFEST)).expect("манифест читается");
        let events = every_sound()
            .into_iter()
            .map(|sound| sound.event().0)
            .chain(Ambient::ALL.map(Ambient::event));
        for event in events {
            let clips = bank
                .get(event)
                .unwrap_or_else(|| panic!("нет события {event}"));
            assert!(!clips.is_empty(), "у {event} нет файлов");
            for clip in clips {
                let peak = clip
                    .samples
                    .iter()
                    .fold(0.0f32, |peak, s| peak.max(s.abs()));
                assert!((0.01..=1.0).contains(&peak), "{event}: пик {peak}");
            }
        }
    }

    #[test]
    fn seamless_loop_continues_from_its_tail() {
        // Стерео-пила: без кроссфейда на стыке был бы скачок с 1 до 0.
        let frames = 4000;
        let samples: Vec<f32> = (0..frames)
            .flat_map(|i| {
                let value = i as f32 / frames as f32;
                [value, -value]
            })
            .collect();
        let clip = Clip {
            channels: NonZero::new(2).expect("2 канала"),
            sample_rate: NonZero::new(1000).expect("частота"),
            samples: samples.into(),
        };
        let looped: Vec<f32> = seamless_loop(&clip).collect();
        let fade = 500;
        assert_eq!(looped.len(), (frames - fade) * 2);
        let last = &looped[looped.len() - 2..];
        let next_original = (frames - fade) as f32 / frames as f32;
        assert!(
            (looped[0] - next_original).abs() < 0.01,
            "начало {}",
            looped[0]
        );
        assert!((last[0] - looped[0]).abs() < 0.01 && (last[1] - looped[1]).abs() < 0.01);
    }

    #[test]
    fn every_sound_has_a_synthesized_fallback() {
        for sound in every_sound() {
            let samples = synthesize(sound, 1);
            assert!(
                samples.iter().all(|s| (-1.0..=1.0).contains(s)),
                "{sound:?}"
            );
            let peak = samples.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
            assert!(peak > 0.005, "{sound:?} слишком тихий: {peak}");
        }
    }
}
