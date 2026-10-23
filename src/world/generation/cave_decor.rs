//! Убранство пещер: пол и свод по зоне пещеры (капельники, лёд, грибы, базальт глубин)
//! и мелочь на полу. Работает по одной вертикали сразу после её заполнения: вырезанные
//! высоты складываются в пролёты «пол — свод», и ничего, кроме этой вертикали, не нужно —
//! результат не зависит от соседних столбцов.

use glam::IVec3;

use super::{ColumnBuilder, ColumnInfo, TerrainGenerator, features::LAVA_LEVEL};
use crate::world::{
    block::BlockId,
    noise::{derive_seed, hash2},
};

/// Зона пещер вертикали.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CaveZone {
    /// Голый камень: гравий пятнами, камешки, редкие грибы и сталактиты.
    Plain,
    /// Капельниковый камень на полу и своде, сталактиты и сталагмиты.
    Dripstone,
    /// Под морозными биомами: плотный лёд, сосульки, снег на полу, лёд на озёрах.
    Frozen,
    /// Сырые пещеры: ил и глина на полу, светящиеся и обычные грибы.
    Fungal,
}

/// Ледяная зона — только в верхних пещерах: мороз с поверхности глубже не доходит.
const FROZEN_MIN_Y: i32 = -8;
/// Ниже этого пол и свод пещер — базальт (кроме льда), у лавы — обсидиан.
const DEEP_LEVEL: i32 = -36;
/// Самый длинный сталактит или сталагмит.
const MAX_DRIPSTONE: i32 = 3;

/// Шумы зон пещер в углах столбца чанков: шумы плавные (масштаб 140–180 блоков), внутри
/// столбца — билинейно, а не два шума на каждую вертикаль.
pub(super) struct CaveZoneNoise {
    origin: (i32, i32),
    /// `[patches, damp]` в углах (x0z0, x1z0, x0z1, x1z1).
    corners: [[f32; 2]; 4],
}

impl CaveZoneNoise {
    fn at(&self, x: i32, z: i32) -> [f32; 2] {
        let (tx, tz) = (
            (x - self.origin.0) as f32 / 16.0,
            (z - self.origin.1) as f32 / 16.0,
        );
        let [a, b, c, d] = self.corners;
        std::array::from_fn(|k| {
            let near = a[k] + (b[k] - a[k]) * tx;
            let far = c[k] + (d[k] - c[k]) * tx;
            near + (far - near) * tz
        })
    }
}

impl TerrainGenerator {
    /// Шумы зон пещер для столбца чанков с углом `(x, z)`.
    pub(super) fn cave_zone_noise(&self, x: i32, z: i32) -> CaveZoneNoise {
        let corner = |x: i32, z: i32| {
            let (fx, fz) = (x as f32, z as f32);
            [
                self.cave_zones.noise2(fx / 180.0, fz / 180.0),
                self.cave_zones.noise2(fx / 140.0 + 71.0, fz / 140.0 - 33.0),
            ]
        };
        CaveZoneNoise {
            origin: (x, z),
            corners: [
                corner(x, z),
                corner(x + 16, z),
                corner(x, z + 16),
                corner(x + 16, z + 16),
            ],
        }
    }

    /// Зона пещер под столбцом: морозная — под холодом, грибная — чаще под сырым теплом,
    /// капельниковая и голая — пятнами по шуму.
    pub(super) fn cave_zone(&self, noise: [f32; 2], info: &ColumnInfo) -> CaveZone {
        let [patches, damp] = noise;
        if (info.biome.freezes() || info.temperature < -0.3) && patches > -0.35 {
            CaveZone::Frozen
        } else if (info.humidity > 0.12 && info.temperature > -0.05 && damp > 0.1) || damp < -0.5 {
            CaveZone::Fungal
        } else if patches > 0.28 {
            CaveZone::Dripstone
        } else {
            CaveZone::Plain
        }
    }

    /// Украшает пещеры вертикали `(x, z)`; `carved` — вырезанные высоты сверху вниз.
    pub(super) fn decorate_caves(
        &self,
        column: &mut ColumnBuilder,
        (x, z): (i32, i32),
        info: ColumnInfo,
        carved: &[i32],
        zones: &CaveZoneNoise,
    ) {
        let Some(&first) = carved.first() else {
            return;
        };
        let zone = self.cave_zone(zones.at(x, z), &info);
        let (mut top, mut bottom) = (first, first);
        for &y in &carved[1..] {
            if y == bottom - 1 {
                bottom = y;
            } else {
                self.decorate_span(column, x, z, &info, zone, bottom, top);
                (top, bottom) = (y, y);
            }
        }
        self.decorate_span(column, x, z, &info, zone, bottom, top);
    }

    /// Один пролёт пещеры: вырезано от `bottom` до `top` включительно; ниже воздуха может
    /// стоять вода подземного озера или лава.
    #[allow(clippy::too_many_arguments)]
    fn decorate_span(
        &self,
        column: &mut ColumnBuilder,
        x: i32,
        z: i32,
        info: &ColumnInfo,
        zone: CaveZone,
        bottom: i32,
        top: i32,
    ) {
        let at = |y: i32| IVec3::new(x, y, z);
        let air = |column: &ColumnBuilder, y: i32| column.get(at(y)) == Some(BlockId::AIR);
        let rock = |column: &ColumnBuilder, y: i32| {
            matches!(column.get(at(y)), Some(BlockId::STONE | BlockId::DEEPSLATE))
        };
        if !air(column, top) {
            return;
        }
        // Нижний воздух пролёта: под ним — порода или жидкость.
        let mut air_bottom = top;
        while air_bottom > bottom && air(column, air_bottom - 1) {
            air_bottom -= 1;
        }
        let height = top - air_bottom + 1;
        let (floor, ceiling) = (air_bottom - 1, top + 1);
        let zone = match zone {
            CaveZone::Frozen if floor < FROZEN_MIN_Y => CaveZone::Plain,
            zone => zone,
        };
        let deep = floor < DEEP_LEVEL && zone != CaveZone::Frozen;
        let salt = derive_seed(self.seed, 600);
        let roll = |y: i32, k: u64| {
            let hash = hash2(
                salt ^ k.wrapping_mul(0x9e37_79b9),
                x,
                z ^ y.wrapping_mul(7919),
            );
            (hash & 0xffff) as f32 / 65535.0
        };
        let length = |y: i32| 1 + (hash2(salt ^ 77, x, z ^ y) % MAX_DRIPSTONE as u64) as i32;

        // Свод.
        let mut hanging = 0;
        if rock(column, ceiling) {
            let coat = match zone {
                _ if deep => Some((BlockId::BASALT, 0.85)),
                CaveZone::Dripstone => Some((BlockId::DRIPSTONE_BLOCK, 0.9)),
                CaveZone::Frozen => Some((BlockId::PACKED_ICE, 0.6)),
                _ => None,
            };
            if let Some((block, share)) = coat
                && roll(ceiling, 1) < share
            {
                column.set(at(ceiling), block);
            }
            let chance = roll(top, 2);
            match zone {
                CaveZone::Dripstone if !deep && chance < 0.18 => {
                    hanging = length(top).min((height + 1) / 2);
                    for i in 0..hanging {
                        let block = if i == hanging - 1 {
                            BlockId::STALACTITE
                        } else {
                            BlockId::DRIPSTONE_COLUMN_HANGING
                        };
                        column.set(at(top - i), block);
                    }
                }
                CaveZone::Plain if !deep && chance < 0.012 => {
                    hanging = 1;
                    column.set(at(top), BlockId::STALACTITE);
                }
                CaveZone::Frozen if chance < 0.15 => {
                    hanging = 1;
                    column.set(at(top), BlockId::ICICLE);
                }
                _ => {}
            }
        }

        // Лёд на подземном озере ледяной пещеры.
        if air_bottom > bottom {
            if zone == CaveZone::Frozen
                && column.get(at(floor)).is_some_and(|block| block.is_water())
            {
                column.set(at(floor), BlockId::ICE);
            }
            return;
        }

        // Пол.
        if !rock(column, floor) {
            return;
        }
        let coat = match zone {
            _ if deep && floor <= LAVA_LEVEL + 3 && roll(floor, 3) < 0.3 => Some(BlockId::OBSIDIAN),
            _ if deep => (roll(floor, 4) < 0.85).then_some(BlockId::BASALT),
            CaveZone::Dripstone => (roll(floor, 4) < 0.9).then_some(BlockId::DRIPSTONE_BLOCK),
            CaveZone::Frozen => (roll(floor, 4) < 0.55).then_some(BlockId::PACKED_ICE),
            CaveZone::Fungal => {
                let r = roll(floor, 4);
                if r < 0.55 {
                    Some(BlockId::MUD)
                } else if r < 0.7 {
                    Some(BlockId::CLAY)
                } else {
                    None
                }
            }
            CaveZone::Plain => {
                let (fx, fz) = (x as f32, z as f32);
                let spots = self
                    .details
                    .noise2(fx / 7.0 + floor as f32 * 0.37, fz / 7.0);
                (spots > 0.42).then_some(BlockId::GRAVEL)
            }
        };
        if let Some(block) = coat {
            column.set(at(floor), block);
        }
        // Мелочь на полу; место над ней — до висящего с потолка.
        let room = height - hanging;
        if room < 1 {
            return;
        }
        let chance = roll(air_bottom, 5);
        let underground = info.height - air_bottom > 20;
        let decor = match zone {
            _ if deep => (chance < 0.02).then_some(BlockId::PEBBLES),
            CaveZone::Dripstone if chance < 0.12 => {
                let standing = length(air_bottom).min((room + 1) / 2);
                for i in 0..standing {
                    let block = if i == standing - 1 {
                        BlockId::STALAGMITE
                    } else {
                        BlockId::DRIPSTONE_COLUMN
                    };
                    column.set(at(air_bottom + i), block);
                }
                None
            }
            CaveZone::Frozen if chance < 0.3 => {
                Some(BlockId::snow_layer(1 + (chance * 10.0) as u8 % 2))
            }
            CaveZone::Fungal if chance < 0.1 => Some(BlockId::GLOW_MUSHROOM),
            CaveZone::Fungal if chance < 0.13 => Some(BlockId::BROWN_MUSHROOM),
            CaveZone::Fungal if chance < 0.15 => Some(BlockId::RED_MUSHROOM),
            CaveZone::Plain if chance < 0.025 => Some(BlockId::PEBBLES),
            CaveZone::Plain if chance < 0.031 && underground => Some(BlockId::BROWN_MUSHROOM),
            _ => None,
        };
        if let Some(block) = decor {
            column.set(at(air_bottom), block);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use glam::IVec3;

    use super::super::TerrainGenerator;
    use crate::world::{
        block::BlockId,
        chunk::{Chunk, ChunkPos},
    };

    /// В пещерах разных краёв мира встречается убранство всех зон; висящее держится за
    /// свод или звено над ним, стоящее — за пол или звено под ним.
    #[test]
    fn caves_get_zone_decor_attached_to_rock() {
        let generator = TerrainGenerator::new(42);
        let mut counts: HashMap<BlockId, usize> = HashMap::new();
        for j in 0..8 {
            for i in 0..8 {
                let (cx, cz) = (i * 29 - 116, j * 29 - 116);
                let chunks: HashMap<ChunkPos, Chunk> =
                    generator.generate_column(cx, cz).into_iter().collect();
                let block_at = |pos: IVec3| {
                    let (chunk, local) = ChunkPos::split(pos);
                    chunks
                        .get(&chunk)
                        .map_or(BlockId::AIR, |chunk| chunk.get_local(local))
                };
                for (&pos, chunk) in &chunks {
                    for (index, block) in chunk.iter().enumerate() {
                        let decor = [
                            BlockId::DRIPSTONE_BLOCK,
                            BlockId::STALAGMITE,
                            BlockId::STALACTITE,
                            BlockId::DRIPSTONE_COLUMN,
                            BlockId::DRIPSTONE_COLUMN_HANGING,
                            BlockId::ICICLE,
                            BlockId::GLOW_MUSHROOM,
                        ];
                        if !decor.contains(&block) {
                            continue;
                        }
                        *counts.entry(block).or_default() += 1;
                        let local = IVec3::new(
                            (index % 16) as i32,
                            (index / 256) as i32,
                            (index / 16 % 16) as i32,
                        );
                        let at = pos.origin() + local;
                        let (above, below) = (block_at(at + IVec3::Y), block_at(at - IVec3::Y));
                        match block {
                            BlockId::STALACTITE
                            | BlockId::ICICLE
                            | BlockId::DRIPSTONE_COLUMN_HANGING => assert!(
                                above.is_opaque() || above == BlockId::DRIPSTONE_COLUMN_HANGING,
                                "{block:?} под {above:?} в {at}"
                            ),
                            BlockId::STALAGMITE
                            | BlockId::DRIPSTONE_COLUMN
                            | BlockId::GLOW_MUSHROOM => assert!(
                                below.is_opaque() || below == BlockId::DRIPSTONE_COLUMN,
                                "{block:?} на {below:?} в {at}"
                            ),
                            _ => {}
                        }
                        if block == BlockId::DRIPSTONE_COLUMN_HANGING {
                            assert!(matches!(
                                below,
                                BlockId::STALACTITE | BlockId::DRIPSTONE_COLUMN_HANGING
                            ));
                        }
                    }
                }
            }
        }
        for block in [
            BlockId::DRIPSTONE_BLOCK,
            BlockId::STALAGMITE,
            BlockId::STALACTITE,
            BlockId::ICICLE,
            BlockId::GLOW_MUSHROOM,
        ] {
            assert!(
                counts.get(&block).copied().unwrap_or(0) > 5,
                "{block:?}: {counts:?}"
            );
        }
    }
}
