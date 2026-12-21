//! Masses for CPUs with x86's SIMD instructions.

use std::arch::x86_64::{__m256, _mm_cvtsi64_si128, _mm256_add_ps, _mm256_cvtepu8_epi32, _mm256_mul_ps, _mm256_permutevar8x32_ps, _mm256_set1_ps, _mm256_sub_ps};

use fearless_simd::{Level, f32x8, prelude::*, x86::Avx2};

use super::{RowHeights, accelerated};

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum Avx2PaletteNewError {
    #[error("this CPU doesn't have AVX2")]
    NoAvx2,

    #[error("there are more than {} different masses", f32x8::<Avx2>::LEN)]
    TooManyMasses,
}

/// The few different masses in a row, and which one each pixel has, like the colors of an indexed image.
pub struct Avx2Palette {
    /// As many as AVX2 can look up with one instruction. Unused ones are 0. This also proves that the CPU has AVX2.
    masses: f32x8<Avx2>,

    /// For each pixel, the position of its mass in `masses`.
    indices: Box<[u8]>,
}
impl Avx2Palette {
    /// Fails if there are too many different masses, or if this CPU doesn't have AVX2.
    pub fn new(row: &[f32]) -> Result<Self, Avx2PaletteNewError> {
        let avx2 = Level::new().as_avx2().ok_or(Avx2PaletteNewError::NoAvx2)?;
        let mut masses = f32x8::splat(avx2, 0.0);
        let mut count = 0;
        let mut indices = Vec::with_capacity(row.len());

        for mass in row {
            let known = masses.iter()
                .take(count)
                .position(|known| known.to_bits() == mass.to_bits());

            let index = if let Some(index) = known {
                index
            } else {
                *masses.get_mut(count).ok_or(Avx2PaletteNewError::TooManyMasses)? = *mass;

                count += 1;
                count - 1
            };

            indices.push(u8::try_from(index).map_err(|_| Avx2PaletteNewError::TooManyMasses)?);
        }

        Ok(Self { masses, indices: indices.into() })
    }

    /// The mass of one pixel.
    pub fn get(&self, column: usize) -> f32 {
        self.masses[usize::from(self.indices[column])]
    }

    /// Accelerates every pixel of the row.
    pub fn accelerate(&self, velocity: &mut [f32], heights: &RowHeights) {
        accelerate_avx2(self.masses.simd, velocity, self, heights);
    }
}

fearless_simd::kernel!(
    /// Does the same as [`super::accelerate_pixels`], 8 pixels at a time.
    fn accelerate_avx2(simd: Avx2, velocity: &mut [f32], palette: &Avx2Palette, heights: &RowHeights<'_>) {
        let width = velocity.len();
        let indices = &palette.indices[..width];
        let left = &heights.left[..width];
        let right = &heights.right[..width];
        let upper = &heights.upper[..width];
        let lower = &heights.lower[..width];
        let center = &heights.center[..width];

        let masses: __m256 = palette.masses.into();
        let quarter = _mm256_set1_ps(0.25);

        let (velocity_blocks, last_velocities) = velocity.as_chunks_mut::<8>();
        let last_start = velocity_blocks.len() * 8;

        let blocks = velocity_blocks.iter_mut()
            .zip(indices.as_chunks::<8>().0)
            .zip(left.as_chunks::<8>().0)
            .zip(right.as_chunks::<8>().0)
            .zip(upper.as_chunks::<8>().0)
            .zip(lower.as_chunks::<8>().0)
            .zip(center.as_chunks::<8>().0);

        for ((((((velocity_block, indices), left), right), upper), lower), center) in blocks {
            let indices = _mm256_cvtepu8_epi32(_mm_cvtsi64_si128(i64::from_le_bytes(*indices)));
            let mass = _mm256_permutevar8x32_ps(masses, indices);

            let left: __m256 = f32x8::from_slice(simd, left).into();
            let right: __m256 = f32x8::from_slice(simd, right).into();
            let upper: __m256 = f32x8::from_slice(simd, upper).into();
            let lower: __m256 = f32x8::from_slice(simd, lower).into();
            let center: __m256 = f32x8::from_slice(simd, center).into();
            let velocity: __m256 = f32x8::from_slice(simd, velocity_block).into();

            let sum = _mm256_add_ps(_mm256_add_ps(_mm256_add_ps(left, right), upper), lower);
            let pull = _mm256_sub_ps(_mm256_mul_ps(sum, quarter), center);
            let velocity = _mm256_add_ps(velocity, _mm256_mul_ps(pull, mass));

            let velocity: f32x8<_> = velocity.simd_into(simd);
            velocity.store_slice(velocity_block);
        }

        // whatever doesn't fill a register
        for (i, velocity) in (last_start..width).zip(last_velocities) {
            *velocity = accelerated(*velocity, palette.get(i), center[i], [left[i], right[i], upper[i], lower[i]]);
        }
    }
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simulation::mass::{PixelsStorage, RowMass, Storage};

    /// A row with this many different masses, in an order that isn't regular.
    fn row(width: u16, different: u16) -> Vec<f32> {
        (0..width)
            .map(|i| 0.5 + f32::from(i * i % 31 % different) * 0.1)
            .collect()
    }

    #[test]
    fn palette_matches_pixels() {
        if Level::new().as_avx2().is_none() {
            return;
        }

        for width in [1, 2, 7, 8, 9, 16, 33, 100] {
            for different in [1, 2, 3, 8] {
                let masses = row(width, different);
                let palette = RowMass { storage: Storage::Avx2(Avx2Palette::new(&masses).unwrap()) };
                let pixels = RowMass { storage: Storage::Pixels(PixelsStorage::new(masses.clone().into_boxed_slice())) };

                let waves = |seed: u16| -> Vec<f32> {
                    (0..width)
                        .map(|i| f32::from(i * 7 + seed).sin() * 12.0)
                        .collect()
                };

                let [left, right, upper, lower, center] = [1, 2, 3, 4, 5].map(waves);

                let heights = RowHeights {
                    left: &left,
                    right: &right,
                    upper: &upper,
                    lower: &lower,
                    center: &center,
                };

                let mut actual = waves(6);
                let mut expected = waves(6);

                palette.accelerate_row(&mut actual, &heights);
                pixels.accelerate_row(&mut expected, &heights);

                for column in 0..usize::from(width) {
                    let (actual, expected) = (actual[column], expected[column]);

                    assert!((actual - expected).abs() < 1e-4, "{width} wide, {column}: {actual} {expected}");
                    assert_eq!(palette.get(column).to_bits(), masses[column].to_bits());
                    assert_eq!(pixels.get(column).to_bits(), masses[column].to_bits());
                }
            }
        }
    }

    #[test]
    fn more_masses_than_the_palette_holds() {
        if Level::new().as_avx2().is_none() {
            return;
        }

        let most = f32x8::<Avx2>::LEN;
        let masses: Vec<f32> = (1..=9_u8)
            .map(|i| f32::from(i) / 10.0)
            .collect();

        assert!(matches!(RowMass::new(&masses[..most]).storage, Storage::Avx2(_)));
        assert!(matches!(RowMass::new(&masses[..=most]).storage, Storage::Pixels(_)));
        assert_eq!(Avx2Palette::new(&masses[..=most]).err(), Some(Avx2PaletteNewError::TooManyMasses));
    }
}
