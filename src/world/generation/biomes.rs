//! Биомы и правила поверхности.
//!
//! Биом выбирается по климату и рельефу: вода (океаны, реки), полоса берега, особые зоны
//! рельефа (месы, навесы, вулканы), высокогорье по высоте и уклону, а на равнинах — по
//! температуре и влажности. Климат для выбора слегка дрожит мелким шумом: на границе
//! соседние биомы перемежаются полосой в несколько блоков.
//!
//! Поверхность (`Surface`) — то, из чего сложен верх столбца: биом и уклон решают,
//! трава это, снег, голая скала или полосы терракоты; `ground_block` превращает её в блок
//! по глубине от воздуха над ним.

use glam::IVec3;

use super::{
    ALPINE_CLIFF_GRADIENT, CLIFF_GRADIENT, MOUNTAIN_LEVEL, SEA_LEVEL, SNOW_LEVEL, STONE_LEVEL,
    TerrainGenerator, smoothstep, terrain::Climate,
};
use crate::world::{block::BlockId, noise::hash2};

/// Карты оттенков (`TerrainGenerator::climate_tint_maps`): сторона в текселях.
pub const TINT_MAP_SIZE: u32 = 256;
/// Блоков на тексель: карта покрывает 1024 × 1024 блока — весь загруженный мир.
pub const TINT_TEXEL: i32 = 4;
/// Множитель цвета хранится как `значение / 2` в RGBA8: оттенки до 2.0.
pub const TINT_SCALE: f32 = 2.0;
/// Множители цвета травы и листвы в умеренном климате: текстуры пака тёмные и холодные,
/// без них поляна на солнце — почти чёрный изумруд.
const GRASS_TINT: [f32; 3] = [1.50, 1.26, 0.72];
const FOLIAGE_TINT: [f32; 3] = [1.34, 1.14, 0.70];
/// Слои карты: трава, листва, вода — по порядку `climate_tint_maps`.
pub const TINT_LAYERS: u32 = 3;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Biome {
    Ocean,
    DeepOcean,
    FrozenOcean,
    River,
    Beach,
    SnowyBeach,
    StonyShore,
    Plains,
    FlowerMeadow,
    Forest,
    BirchForest,
    DarkForest,
    /// Осенний лес: красные и оранжевые дубы, жёлтые берёзы, редкие ели.
    AutumnForest,
    Jungle,
    Swamp,
    Taiga,
    /// Старая тайга: гигантские ели, подзол и мох.
    OldGrowthTaiga,
    SnowyTaiga,
    SnowyPlains,
    Savanna,
    Desert,
    Badlands,
    /// Скалистое нагорье: навесы, арки, голые уступы.
    Crags,
    /// Вулканическое нагорье: базальт.
    Volcanic,
    AlpineMeadow,
    StonyPeaks,
    SnowySlopes,
    FrozenPeaks,
}

impl Biome {
    /// Название для отладочной панели.
    pub fn name(self) -> &'static str {
        match self {
            Biome::Ocean => "океан",
            Biome::DeepOcean => "глубокий океан",
            Biome::FrozenOcean => "замёрзший океан",
            Biome::River => "река",
            Biome::Beach => "пляж",
            Biome::SnowyBeach => "снежный берег",
            Biome::StonyShore => "каменистый берег",
            Biome::Plains => "равнина",
            Biome::FlowerMeadow => "цветочный луг",
            Biome::Forest => "лес",
            Biome::BirchForest => "березняк",
            Biome::DarkForest => "тёмный лес",
            Biome::AutumnForest => "осенний лес",
            Biome::Jungle => "джунгли",
            Biome::Swamp => "болото",
            Biome::Taiga => "тайга",
            Biome::OldGrowthTaiga => "старая тайга",
            Biome::SnowyTaiga => "снежная тайга",
            Biome::SnowyPlains => "снежная равнина",
            Biome::Savanna => "саванна",
            Biome::Desert => "пустыня",
            Biome::Badlands => "бесплодные земли",
            Biome::Crags => "скалистое нагорье",
            Biome::Volcanic => "вулканическое нагорье",
            Biome::AlpineMeadow => "горный луг",
            Biome::StonyPeaks => "каменные пики",
            Biome::SnowySlopes => "снежные склоны",
            Biome::FrozenPeaks => "ледяные пики",
        }
    }

    /// Северное сияние ночью: в снежных и ледяных биомах.
    pub fn aurora(self) -> f32 {
        match self {
            Biome::SnowyPlains
            | Biome::SnowyTaiga
            | Biome::SnowySlopes
            | Biome::FrozenPeaks
            | Biome::FrozenOcean
            | Biome::SnowyBeach => 1.0,
            _ => 0.0,
        }
    }

    /// Сколько светлячков в ночь светлячков (0..1): гуще всего у болот и рек.
    pub fn fireflies(self) -> f32 {
        match self {
            Biome::Swamp | Biome::River => 1.0,
            Biome::Jungle => 0.8,
            Biome::Forest
            | Biome::BirchForest
            | Biome::DarkForest
            | Biome::Plains
            | Biome::FlowerMeadow => 0.5,
            _ => 0.15,
        }
    }

    /// Дымка биома: множитель цвета тумана и неба у горизонта и плотность тумана
    /// (1 — обычная, меньше — туман ближе): болото — сырая зелёная мгла, пустыня — тёплое
    /// марево, снега — холодная белёсая дымка.
    pub fn haze(self) -> ([f32; 3], f32) {
        match self {
            Biome::Swamp => ([0.78, 0.86, 0.72], 0.4),
            Biome::Jungle => ([0.86, 1.0, 0.86], 0.6),
            Biome::DarkForest => ([0.82, 0.9, 0.82], 0.55),
            Biome::OldGrowthTaiga => ([0.86, 0.94, 0.92], 0.6),
            Biome::AutumnForest => ([1.06, 1.0, 0.9], 0.85),
            Biome::Desert | Biome::Badlands => ([1.12, 1.02, 0.85], 0.8),
            Biome::Savanna => ([1.08, 1.02, 0.9], 0.9),
            Biome::Volcanic => ([0.9, 0.86, 0.84], 0.55),
            Biome::SnowyPlains
            | Biome::SnowyTaiga
            | Biome::SnowySlopes
            | Biome::FrozenPeaks
            | Biome::FrozenOcean
            | Biome::SnowyBeach => ([0.95, 1.0, 1.08], 0.75),
            _ => ([1.0; 3], 1.0),
        }
    }

    /// Какой фон звучит в биоме под открытым небом.
    pub fn soundscape(self) -> Soundscape {
        match self {
            Biome::Ocean
            | Biome::DeepOcean
            | Biome::FrozenOcean
            | Biome::River
            | Biome::Beach
            | Biome::SnowyBeach
            | Biome::StonyShore => Soundscape::Shore,
            Biome::Forest
            | Biome::BirchForest
            | Biome::DarkForest
            | Biome::AutumnForest
            | Biome::Jungle
            | Biome::Swamp
            | Biome::Taiga
            | Biome::OldGrowthTaiga => Soundscape::Forest,
            Biome::Plains | Biome::FlowerMeadow | Biome::Savanna | Biome::AlpineMeadow => {
                Soundscape::Meadow
            }
            Biome::Desert | Biome::Badlands | Biome::Volcanic => Soundscape::Dry,
            Biome::SnowyTaiga
            | Biome::SnowyPlains
            | Biome::Crags
            | Biome::StonyPeaks
            | Biome::SnowySlopes
            | Biome::FrozenPeaks => Soundscape::Cold,
        }
    }

    /// Холодно настолько, что вода сверху замерзает.
    pub fn freezes(self) -> bool {
        matches!(
            self,
            Biome::FrozenOcean
                | Biome::SnowyBeach
                | Biome::SnowyTaiga
                | Biome::SnowyPlains
                | Biome::SnowySlopes
                | Biome::FrozenPeaks
        )
    }

    /// Что выпадает здесь в непогоду: в пустынях и саваннах только тучи, в холодных
    /// биомах — снег.
    pub fn precipitation(self) -> Precipitation {
        match self {
            Biome::Desert | Biome::Badlands | Biome::Savanna | Biome::Volcanic => {
                Precipitation::None
            }
            _ if self.freezes() => Precipitation::Snow,
            _ => Precipitation::Rain,
        }
    }
}

/// Звуковой фон биома: лес и поляны — птицы днём и сверчки ночью, берег — прибой,
/// сухие и холодные — ветер.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Soundscape {
    Forest,
    Meadow,
    Shore,
    Dry,
    Cold,
}

/// Осадки в биоме.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Precipitation {
    None,
    Rain,
    Snow,
}

/// Из чего сложен верх столбца.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Surface {
    Grass,
    /// Выгоревшая трава саванны.
    DryGrass,
    /// Хвойная подстилка вперемешку с травой.
    Podzol,
    /// Подстилка старой тайги: подзол, мох и трава пятнами.
    ForestFloor,
    /// Снег поверх земли.
    Snowy,
    /// Снег поверх песка.
    SnowySand,
    Sand,
    Desert,
    /// Крутой склон в пустыне: песчаник до самого верха.
    DesertRock,
    /// Плоский верх бесплодных земель: красный песок над полосами терракоты.
    RedSand,
    /// Склон бесплодных земель: полосы терракоты до самого верха.
    Terracotta,
    Seabed,
    /// Дно рек и озёр: песок, глина, гравий пятнами.
    Riverbed,
    /// Дно болота: ил.
    Mud,
    /// Каменистый берег: гравий на камне.
    Gravel,
    Rock,
    Snow,
    PackedIce,
    Basalt,
}

impl Surface {
    /// На чём растут деревья и трава.
    pub(super) fn is_soil(self) -> bool {
        matches!(
            self,
            Surface::Grass
                | Surface::DryGrass
                | Surface::Podzol
                | Surface::ForestFloor
                | Surface::Snowy
        )
    }
}

/// Толщина почвы над камнем.
pub(crate) const SOIL_DEPTH: i32 = 3;
/// В пустыне под песком — песчаник такой толщины.
const SANDSTONE_DEPTH: i32 = 4;
/// Ниже этой высоты (с разбросом в 8 блоков) камень — глубинный сланец.
const DEEPSLATE_LEVEL: i32 = 0;
/// Толщина слоя пород на голой скале.
const STRATUM: f32 = 4.0;
/// Сколько блоков от воздуха голая скала сложена слоями пород.
const STRATA_DEPTH: i32 = 3;

/// Осенний лес — на равнинах прохладнее этого (но теплее тайги) и влажнее `AUTUMN_MIN_HUMIDITY`.
const AUTUMN_MAX_TEMPERATURE: f32 = -0.06;
const AUTUMN_MIN_HUMIDITY: f32 = 0.02;

/// Полосы терракоты бесплодных земель снизу вверх; повторяются по высоте.
const BANDS: [BlockId; 18] = [
    BlockId::TERRACOTTA,
    BlockId::TERRACOTTA,
    BlockId::ORANGE_TERRACOTTA,
    BlockId::ORANGE_TERRACOTTA,
    BlockId::TERRACOTTA,
    BlockId::YELLOW_TERRACOTTA,
    BlockId::WHITE_TERRACOTTA,
    BlockId::TERRACOTTA,
    BlockId::RED_TERRACOTTA,
    BlockId::RED_TERRACOTTA,
    BlockId::TERRACOTTA,
    BlockId::BROWN_TERRACOTTA,
    BlockId::ORANGE_TERRACOTTA,
    BlockId::TERRACOTTA,
    BlockId::WHITE_TERRACOTTA,
    BlockId::YELLOW_TERRACOTTA,
    BlockId::TERRACOTTA,
    BlockId::RED_TERRACOTTA,
];

/// Что известно о столбце для выбора биома.
pub(super) struct BiomeInput {
    pub height: i32,
    pub water: i32,
    pub slope: f32,
    pub overhang: f32,
    /// Озеро залито лавой.
    pub lava: bool,
    pub climate: Climate,
}

impl TerrainGenerator {
    /// Климат с мелкой дрожью — для выбора биома (размытые границы).
    fn jittered(&self, x: i32, z: i32, climate: &Climate) -> Climate {
        let (fx, fz) = (x as f32, z as f32);
        Climate {
            temperature: climate.temperature + 0.04 * self.details.noise2(fx / 6.0, fz / 6.0),
            humidity: climate.humidity
                + 0.04 * self.details.noise2(fx / 6.0 + 57.0, fz / 6.0 - 31.0),
            ..*climate
        }
    }

    pub(super) fn biome(&self, x: i32, z: i32, input: &BiomeInput) -> Biome {
        let (fx, fz) = (x as f32, z as f32);
        let detail = self.details.noise2(fx / 24.0, fz / 24.0);
        let climate = self.jittered(x, z, &input.climate);
        let (temperature, humidity) = (climate.temperature, climate.humidity);
        let (height, water) = (input.height, input.water);
        let river = climate.river.abs() < 0.03 && climate.continentalness > -0.1;
        // Болото: и мелкие заводи, и их берега — болото, а не море и пляж.
        let swamp = climate.swampiness() > 0.5 && !river && water == SEA_LEVEL;

        if height < water - 1 && water == SEA_LEVEL {
            return if river {
                Biome::River
            } else if swamp && height >= SEA_LEVEL - 4 {
                Biome::Swamp
            } else if temperature < -0.3 {
                Biome::FrozenOcean
            } else if height < SEA_LEVEL - 28 {
                Biome::DeepOcean
            } else {
                Biome::Ocean
            };
        }
        // Лавовое озеро и его берег — вулканическое нагорье.
        if input.lava && height <= water + 2 {
            return Biome::Volcanic;
        }
        // Берег моря и озёр; у рек трава подходит к самой воде.
        if height <= water + 1 + (detail * 1.5).round() as i32 && !river {
            return if swamp {
                Biome::Swamp
            } else if input.slope >= 1.0 || climate.erosion < -0.35 {
                Biome::StonyShore
            } else if temperature < -0.3 {
                Biome::SnowyBeach
            } else {
                Biome::Beach
            };
        }

        if self.mesa_zone(x, z, &climate) > 0.5 {
            return Biome::Badlands;
        }
        if climate.aridity() > 0.5 {
            return Biome::Desert;
        }
        if input.overhang > 0.5 {
            return Biome::Crags;
        }
        if self.volcanic_zone(x, z, &climate) > 0.5 {
            return Biome::Volcanic;
        }

        // Высокогорье.
        let jitter = (detail * 6.0).round() as i32;
        if height >= MOUNTAIN_LEVEL + jitter {
            return if temperature < -0.1 || height >= SNOW_LEVEL + 20 + jitter {
                if height >= SNOW_LEVEL + 20 + jitter && temperature < 0.0 {
                    Biome::FrozenPeaks
                } else {
                    Biome::SnowySlopes
                }
            } else if height >= SNOW_LEVEL + jitter {
                if temperature > 0.2 {
                    Biome::StonyPeaks
                } else {
                    Biome::SnowySlopes
                }
            } else if input.slope >= ALPINE_CLIFF_GRADIENT {
                Biome::StonyPeaks
            } else if humidity > 0.05 {
                // Горный лес: в тёплом климате лиственный, в прохладном — ельник.
                if temperature > 0.1 {
                    Biome::Forest
                } else {
                    Biome::Taiga
                }
            } else {
                Biome::AlpineMeadow
            };
        }

        // Равнины по температуре и влажности.
        let patches = self.forests.fbm2(fx / 400.0 + 91.0, fz / 400.0 - 17.0, 2);
        if temperature < -0.3 {
            return if humidity > 0.05 {
                Biome::SnowyTaiga
            } else {
                Biome::SnowyPlains
            };
        }
        if temperature < -0.18 {
            // Старая тайга — массивами среди обычной, где посырее.
            let old_growth = self.forests.fbm2(fx / 500.0 - 40.0, fz / 500.0 + 73.0, 2);
            return if old_growth > 0.05 && humidity > -0.1 {
                Biome::OldGrowthTaiga
            } else {
                Biome::Taiga
            };
        }
        // Прохладная полоса между тайгой и лиственным лесом.
        if temperature < AUTUMN_MAX_TEMPERATURE && humidity > AUTUMN_MIN_HUMIDITY {
            return Biome::AutumnForest;
        }
        if temperature > 0.22 && humidity < 0.15 {
            return Biome::Savanna;
        }
        if temperature > 0.15 && humidity > 0.2 {
            return Biome::Jungle;
        }
        if humidity > 0.2 && temperature > -0.05 && height < SEA_LEVEL + 10 {
            return Biome::Swamp;
        }
        if humidity > 0.22 && temperature > 0.0 {
            return Biome::DarkForest;
        }
        if humidity > 0.08 {
            return if patches > 0.2 {
                Biome::BirchForest
            } else {
                Biome::Forest
            };
        }
        if patches < -0.25 && humidity > -0.15 {
            return Biome::FlowerMeadow;
        }
        Biome::Plains
    }

    /// Поверхность столбца по биому, высоте, воде и уклону.
    pub(super) fn surface(&self, x: i32, z: i32, biome: Biome, input: &BiomeInput) -> Surface {
        let (height, water, slope) = (input.height, input.water, input.slope);
        if height < water {
            return match biome {
                Biome::Swamp => Surface::Mud,
                Biome::Volcanic => Surface::Basalt,
                Biome::Ocean | Biome::DeepOcean | Biome::FrozenOcean => Surface::Seabed,
                _ => Surface::Riverbed,
            };
        }
        // Порог уклона слегка плавает, чтобы граница скалы не шла по изолинии.
        let wobble = 0.25 * self.details.noise2(x as f32 / 11.0, z as f32 / 11.0);
        match biome {
            Biome::Ocean | Biome::DeepOcean | Biome::FrozenOcean => return Surface::Seabed,
            Biome::River => return Surface::Riverbed,
            Biome::Beach => return Surface::Sand,
            Biome::SnowyBeach => return Surface::SnowySand,
            Biome::StonyShore if slope >= 1.0 + wobble => return Surface::Rock,
            Biome::StonyShore => return Surface::Gravel,
            Biome::Desert if slope >= CLIFF_GRADIENT + wobble => return Surface::DesertRock,
            Biome::Desert => return Surface::Desert,
            Biome::Badlands if slope >= 0.8 + wobble => return Surface::Terracotta,
            Biome::Badlands => return Surface::RedSand,
            Biome::Volcanic => return Surface::Basalt,
            Biome::FrozenPeaks if slope >= 1.0 + wobble => return Surface::PackedIce,
            Biome::FrozenPeaks => return Surface::Snow,
            Biome::SnowySlopes if slope >= ALPINE_CLIFF_GRADIENT + wobble => {
                return Surface::Rock;
            }
            Biome::SnowySlopes => return Surface::Snow,
            Biome::StonyPeaks => return Surface::Rock,
            Biome::Crags if slope >= 1.0 + wobble => return Surface::Rock,
            _ => {}
        }

        // Остальные биомы: снег и скалы по высоте и уклону, ниже — почва биома.
        let jitter = (self.details.noise2(x as f32 / 24.0, z as f32 / 24.0) * 4.0
            + self.details.noise2(x as f32 / 90.0, z as f32 / 90.0) * 10.0)
            .round() as i32;
        if slope >= ALPINE_CLIFF_GRADIENT + wobble && height >= STONE_LEVEL - 20 + jitter {
            return Surface::Rock;
        }
        if height >= SNOW_LEVEL + jitter {
            return Surface::Snow;
        }
        if slope >= CLIFF_GRADIENT + wobble || height >= STONE_LEVEL + jitter {
            return Surface::Rock;
        }
        // Осыпи: на крутых горных склонах под скалами — гравий пятнами.
        if height >= MOUNTAIN_LEVEL - 25 + jitter
            && slope >= CLIFF_GRADIENT - 0.45 + wobble
            && self.details.noise2(x as f32 / 17.0 + 40.0, z as f32 / 17.0) > 0.1
        {
            return Surface::Gravel;
        }
        match biome {
            Biome::Savanna => Surface::DryGrass,
            // Ил пятнами среди болотной травы.
            Biome::Swamp if self.details.noise2(x as f32 / 9.0 - 70.0, z as f32 / 9.0) > 0.35 => {
                Surface::Mud
            }
            Biome::Taiga | Biome::AutumnForest => Surface::Podzol,
            Biome::OldGrowthTaiga => Surface::ForestFloor,
            Biome::SnowyTaiga | Biome::SnowyPlains => Surface::Snowy,
            _ => Surface::Grass,
        }
    }

    /// Материал твёрдого блока на глубине `depth` от ближайшего воздуха или воды над ним
    /// (0 — верхний блок): почва поверх камня по типу поверхности. В пустыне выше уровня
    /// моря вся толща — песчаник, в бесплодных землях — полосы терракоты: обрывы не
    /// вскрывают серый камень.
    pub(super) fn ground_block(&self, pos: IVec3, depth: i32, surface: Surface) -> BlockId {
        let (x, z) = (pos.x, pos.z);
        let spots = || self.details.noise2(x as f32 / 9.0, z as f32 / 9.0);
        match surface {
            Surface::Desert if depth <= SOIL_DEPTH => BlockId::SAND,
            Surface::Desert | Surface::DesertRock
                if depth <= SOIL_DEPTH + SANDSTONE_DEPTH || pos.y > SEA_LEVEL =>
            {
                BlockId::SANDSTONE
            }
            Surface::RedSand if depth <= 1 => BlockId::RED_SAND,
            Surface::RedSand | Surface::Terracotta if pos.y > SEA_LEVEL - 10 => self.band(pos),
            // Пепел (гравий) и застывшие потоки (обсидиан) пятнами по базальту.
            Surface::Basalt if depth == 0 => {
                let ash = self
                    .details
                    .noise2(x as f32 / 13.0 + 300.0, z as f32 / 13.0);
                if ash > 0.4 {
                    BlockId::GRAVEL
                } else if ash < -0.55 {
                    BlockId::OBSIDIAN
                } else {
                    BlockId::BASALT
                }
            }
            Surface::Basalt if depth <= 12 => BlockId::BASALT,
            Surface::PackedIce if depth <= 4 => BlockId::PACKED_ICE,
            Surface::Gravel if depth <= 2 => BlockId::GRAVEL,
            Surface::Rock if depth <= STRATA_DEPTH => self.stratum(pos),
            Surface::Mud if depth <= 2 => BlockId::MUD,
            Surface::Mud if depth <= SOIL_DEPTH + 1 => BlockId::DIRT,
            _ if depth > SOIL_DEPTH => self.stone(pos),
            Surface::Grass if depth == 0 => BlockId::GRASS,
            Surface::DryGrass if depth == 0 => BlockId::DRY_GRASS,
            // Подзол пятнами среди травы.
            Surface::Podzol if depth == 0 => {
                if spots() > 0.2 {
                    BlockId::PODZOL
                } else {
                    BlockId::GRASS
                }
            }
            Surface::ForestFloor if depth == 0 => {
                let spots = spots();
                if spots > 0.3 {
                    BlockId::MOSS_BLOCK
                } else if spots > -0.25 {
                    BlockId::PODZOL
                } else {
                    BlockId::GRASS
                }
            }
            Surface::Snowy | Surface::SnowySand | Surface::Snow if depth == 0 => BlockId::SNOW,
            Surface::Grass
            | Surface::DryGrass
            | Surface::Podzol
            | Surface::ForestFloor
            | Surface::Snowy => BlockId::DIRT,
            Surface::Sand | Surface::Desert | Surface::SnowySand => BlockId::SAND,
            Surface::Seabed | Surface::Riverbed => {
                let spots = spots();
                if spots > 0.45 {
                    BlockId::CLAY
                } else if spots > 0.15 || (surface == Surface::Riverbed && spots < -0.4) {
                    BlockId::GRAVEL
                } else {
                    BlockId::SAND
                }
            }
            _ => self.stone(pos),
        }
    }

    /// Множители цвета травы, листвы и воды по климату (как цветовые карты Minecraft):
    /// сухо и жарко — трава желтее, влажно и тепло — сочнее, влажно и прохладно — болотный
    /// цвет и мутная зелёная вода, в полосе осеннего леса — пожелтевшая трава, холодно —
    /// сизый и вода синее. Листва темнее и спокойнее
    /// травы. Плавно, без границ биомов. Порядок — как слои карты (`TINT_LAYERS`).
    pub fn climate_tints(&self, x: i32, z: i32) -> [[f32; 3]; 3] {
        let (fx, fz) = (x as f32, z as f32);
        let temperature = self.temperature.fbm2(fx / 800.0, fz / 800.0, 3);
        let humidity = self.humidity.fbm2(fx / 600.0, fz / 600.0, 3);
        // Пороги — как у биомов (`biome`): саванна, джунгли, болото, холодные земли.
        let savanna = smoothstep(0.15, 0.25, temperature) * smoothstep(0.2, 0.05, humidity);
        let jungle = smoothstep(0.1, 0.2, temperature) * smoothstep(0.15, 0.25, humidity);
        let swamp = smoothstep(0.15, 0.3, humidity) * (1.0 - smoothstep(0.1, 0.2, temperature));
        let cold = smoothstep(-0.1, -0.3, temperature);
        let (warmest, driest) = (AUTUMN_MAX_TEMPERATURE, AUTUMN_MIN_HUMIDITY);
        let autumn = smoothstep(-0.2, -0.16, temperature)
            * smoothstep(warmest + 0.03, warmest - 0.01, temperature)
            * smoothstep(driest - 0.02, driest + 0.03, humidity);
        // Оттенок — произведение множителей климатов, каждый со своим весом.
        let mix = |base: [f32; 3], colors: [[f32; 3]; 5]| -> [f32; 3] {
            let mut tint = base;
            let weights = [savanna, jungle, swamp, cold, autumn];
            for (weight, color) in weights.into_iter().zip(colors) {
                for (channel, target) in tint.iter_mut().zip(color) {
                    *channel *= 1.0 + (target - 1.0) * weight;
                }
            }
            tint
        };
        [
            mix(GRASS_TINT, [
                [1.35, 1.05, 0.5],
                [0.82, 1.15, 0.75],
                [0.75, 0.85, 0.6],
                [0.82, 0.95, 0.98],
                [1.3, 1.0, 0.55],
            ]),
            mix(FOLIAGE_TINT, [
                [1.2, 1.0, 0.55],
                [0.75, 1.1, 0.65],
                [0.68, 0.78, 0.55],
                [0.78, 0.92, 0.95],
                [1.25, 0.95, 0.55],
            ]),
            mix([1.0; 3], [
                [1.0, 1.05, 0.95],
                [0.85, 1.08, 0.95],
                [0.85, 0.95, 0.5],
                [0.85, 0.95, 1.1],
                [1.0, 1.0, 1.0],
            ]),
        ]
    }

    /// Карты оттенков `size × size` текселей по `texel` блоков с углом в `origin` — три слоя
    /// RGBA8 подряд (трава, листва, вода), множитель хранится делённым на `scale`.
    pub fn climate_tint_maps(
        &self,
        origin: glam::IVec2,
        size: u32,
        texel: i32,
        scale: f32,
    ) -> Vec<u8> {
        let texels = (size * size) as usize;
        let mut layers = [(); 3].map(|_| Vec::with_capacity(texels * 4));
        for row in 0..size as i32 {
            for column in 0..size as i32 {
                let x = origin.x + column * texel + texel / 2;
                let z = origin.y + row * texel + texel / 2;
                for (pixels, tint) in layers.iter_mut().zip(self.climate_tints(x, z)) {
                    pixels.extend(tint.map(|c| (c / scale * 255.0).round().clamp(0.0, 255.0) as u8));
                    pixels.push(255);
                }
            }
        }
        layers.concat()
    }

    /// Порода в толще: ниже нуля (с разбросом) — глубинный сланец.
    pub(super) fn stone(&self, pos: IVec3) -> BlockId {
        // Хэш нужен только в полосе перехода.
        if pos.y >= DEEPSLATE_LEVEL {
            return BlockId::STONE;
        }
        if pos.y < DEEPSLATE_LEVEL - 8 {
            return BlockId::DEEPSLATE;
        }
        let spread =
            (hash2(self.seed ^ 0x5e1a, pos.x, pos.z ^ pos.y.wrapping_mul(7919)) % 8) as i32;
        if pos.y < DEEPSLATE_LEVEL - spread {
            BlockId::DEEPSLATE
        } else {
            BlockId::STONE
        }
    }

    /// Порода слоя голой скалы на высоте `y`: слои по `STRATUM` блоков, одни и те же по
    /// всему миру, слегка волнистые, — на обрывах видны полосы андезита, гранита, диорита.
    fn stratum(&self, pos: IVec3) -> BlockId {
        let wave = 3.0
            * self
                .details
                .noise2(pos.x as f32 / 60.0 + 17.0, pos.z as f32 / 60.0);
        let layer = ((pos.y as f32 + wave) / STRATUM).floor() as i32;
        match hash2(self.seed ^ 0x57a7, layer, 0) % 10 {
            0..=4 => self.stone(pos),
            5..=7 => BlockId::ANDESITE,
            8 => BlockId::GRANITE,
            _ => BlockId::DIORITE,
        }
    }

    /// Полоса терракоты на высоте `y`; полосы чуть волнистые.
    fn band(&self, pos: IVec3) -> BlockId {
        let wave = 2.5
            * self
                .details
                .noise2(pos.x as f32 / 40.0, pos.z as f32 / 40.0);
        let index = (pos.y + wave.round() as i32).rem_euclid(BANDS.len() as i32);
        BANDS[index as usize]
    }
}
