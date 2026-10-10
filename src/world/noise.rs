//! Детерминированный градиентный шум Перлина и fBm поверх него.

/// 2D-шум Перлина с перестановкой, зависящей от seed. Значения примерно в `[-1, 1]`.
pub struct Perlin {
    perm: [u8; 512],
}

impl Perlin {
    pub fn new(seed: u64) -> Self {
        let mut table: [u8; 256] = std::array::from_fn(|i| i as u8);
        let mut rng = SplitMix64(seed);
        // Перемешивание Фишера–Йетса.
        for i in (1..table.len()).rev() {
            let j = (rng.next() % (i as u64 + 1)) as usize;
            table.swap(i, j);
        }

        Self {
            perm: std::array::from_fn(|i| table[i & 255]),
        }
    }

    pub fn noise2(&self, x: f32, y: f32) -> f32 {
        let (x0, y0) = (x.floor(), y.floor());
        let (xf, yf) = (x - x0, y - y0);
        let xi = (x0 as i32 & 255) as usize;
        let yi = (y0 as i32 & 255) as usize;

        let p = &self.perm;
        let aa = p[p[xi] as usize + yi];
        let ab = p[p[xi] as usize + yi + 1];
        let ba = p[p[xi + 1] as usize + yi];
        let bb = p[p[xi + 1] as usize + yi + 1];

        let (u, v) = (fade(xf), fade(yf));
        lerp(
            v,
            lerp(u, grad2(aa, xf, yf), grad2(ba, xf - 1.0, yf)),
            lerp(u, grad2(ab, xf, yf - 1.0), grad2(bb, xf - 1.0, yf - 1.0)),
        )
    }

    /// Сумма октав: каждая следующая вдвое мельче и вдвое слабее. Результат нормирован к `[-1, 1]`.
    pub fn fbm2(&self, x: f32, y: f32, octaves: u32) -> f32 {
        let (mut sum, mut norm) = (0.0, 0.0);
        let (mut amplitude, mut frequency) = (1.0, 1.0);

        for octave in 0..octaves {
            // Сдвиг октав, чтобы их нули на узлах решётки не совпадали.
            let offset = octave as f32 * 17.31;
            sum += amplitude * self.noise2(x * frequency + offset, y * frequency + offset);
            norm += amplitude;
            amplitude *= 0.5;
            frequency *= 2.0;
        }

        sum / norm
    }
}

fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn lerp(t: f32, a: f32, b: f32) -> f32 {
    a + t * (b - a)
}

fn grad2(hash: u8, x: f32, y: f32) -> f32 {
    match hash & 7 {
        0 => x + y,
        1 => -x + y,
        2 => x - y,
        3 => -x - y,
        4 => x,
        5 => -x,
        6 => y,
        _ => -y,
    }
}

/// Простой и быстрый генератор псевдослучайных чисел для инициализации из seed.
struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

/// Хэш целочисленных координат с seed — для детерминированных решений «здесь ли дерево».
pub fn hash2(seed: u64, x: i32, z: i32) -> u64 {
    let mut rng = SplitMix64(
        seed ^ (x as u32 as u64).wrapping_mul(0x8da6_b343_d816_3841)
            ^ (z as u32 as u64).wrapping_mul(0xcb1a_b31f_5bd1_e995),
    );
    rng.next()
}

/// Независимый seed для отдельного слоя шума.
pub fn derive_seed(seed: u64, salt: u64) -> u64 {
    SplitMix64(seed ^ salt.wrapping_mul(0x9e37_79b9_7f4a_7c15)).next()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples(noise: &Perlin) -> Vec<f32> {
        (0..500)
            .map(|i| noise.fbm2(i as f32 * 0.137 - 30.0, i as f32 * 0.071 + 5.0, 4))
            .collect()
    }

    #[test]
    fn same_seed_gives_same_values() {
        assert_eq!(samples(&Perlin::new(7)), samples(&Perlin::new(7)));
    }

    #[test]
    fn different_seeds_give_different_values() {
        assert_ne!(samples(&Perlin::new(7)), samples(&Perlin::new(8)));
    }

    #[test]
    fn values_stay_in_range_including_negative_coordinates() {
        let noise = Perlin::new(1);
        for i in -200..200 {
            for j in -20..20 {
                let value = noise.noise2(i as f32 * 0.37, j as f32 * 0.53);
                assert!((-1.01..=1.01).contains(&value), "{value}");
            }
        }
    }

    #[test]
    fn noise_is_continuous() {
        let noise = Perlin::new(3);
        let a = noise.noise2(10.4999, 3.2);
        let b = noise.noise2(10.5001, 3.2);
        assert!((a - b).abs() < 0.01);
    }
}
