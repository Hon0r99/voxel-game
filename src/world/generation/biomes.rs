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
    TerrainGenerator, terrain::Climate,
};
use crate::world::{block::BlockId, noise::hash2};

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
    Jungle,
    Swamp,
    Taiga,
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
            Biome::Jungle => "джунгли",
            Biome::Swamp => "болото",
            Biome::Taiga => "тайга",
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
}

/// Из чего сложен верх столбца.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Surface {
    Grass,
    /// Выгоревшая трава саванны.
    DryGrass,
    /// Хвойная подстилка вперемешку с травой.
    Podzol,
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
            Surface::Grass | Surface::DryGrass | Surface::Podzol | Surface::Snowy
        )
    }
}

/// Толщина почвы над камнем.
const SOIL_DEPTH: i32 = 3;
/// В пустыне под песком — песчаник такой толщины.
const SANDSTONE_DEPTH: i32 = 4;
/// Ниже этой высоты (с разбросом в 8 блоков) камень — глубинный сланец.
const DEEPSLATE_LEVEL: i32 = 0;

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

        if height < water - 1 && water == SEA_LEVEL {
            return if river {
                Biome::River
            } else if temperature < -0.3 {
                Biome::FrozenOcean
            } else if height < SEA_LEVEL - 28 {
                Biome::DeepOcean
            } else {
                Biome::Ocean
            };
        }
        // Берег моря и озёр; у рек трава подходит к самой воде.
        if height <= water + 1 + (detail * 1.5).round() as i32 && !river {
            return if input.slope >= 1.0 || climate.erosion < -0.35 {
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
            return Biome::Taiga;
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
        match biome {
            Biome::Savanna => Surface::DryGrass,
            Biome::Taiga => Surface::Podzol,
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
            Surface::Basalt if depth <= 12 => BlockId::BASALT,
            Surface::PackedIce if depth <= 4 => BlockId::PACKED_ICE,
            Surface::Gravel if depth <= 2 => BlockId::GRAVEL,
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
            Surface::Snowy | Surface::SnowySand | Surface::Snow if depth == 0 => BlockId::SNOW,
            Surface::Grass | Surface::DryGrass | Surface::Podzol | Surface::Snowy => BlockId::DIRT,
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
