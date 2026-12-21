//! How strongly each pixel is pulled, stored in as little memory as possible, because large grids are limited by its speed.

#[cfg(target_arch = "x86_64")]
mod x86;

/// The heights that are needed to accelerate a row. All have one for each pixel of the row.
pub struct RowHeights<'a> {
    pub left: &'a [f32],
    pub right: &'a [f32],
    pub upper: &'a [f32],
    pub lower: &'a [f32],
    pub center: &'a [f32],
}

/// The new velocity of a pixel, which is pulled toward the average of its neighbors.
#[inline]
fn accelerated(velocity: f32, mass: f32, height: f32, [left, right, upper, lower]: [f32; 4]) -> f32 {
    let average = (left + right + upper + lower) / 4.0;

    velocity + (average - height) * mass
}

struct PixelsStorage {
    masses: Box<[f32]>,
}
impl PixelsStorage {
    pub fn new(masses: Box<[f32]>) -> Self {
        Self { masses }
    }

    pub fn get(&self, column: usize) -> f32 {
        self.masses[column]
    }

    pub fn accelerate(&self, velocity: &mut [f32], heights: &RowHeights) {
        // equal lengths let the compiler drop the bounds checks and vectorize the loop
        let width = velocity.len();

        let masses = &self.masses[..width];

        let left = &heights.left[..width];
        let right = &heights.right[..width];
        let upper = &heights.upper[..width];
        let lower = &heights.lower[..width];
        let center = &heights.center[..width];

        for i in 0..width {
            velocity[i] = accelerated(velocity[i], masses[i], center[i], [left[i], right[i], upper[i], lower[i]]);
        }
    }
}

enum Storage {
    #[cfg(target_arch = "x86_64")]
    Avx2(x86::Avx2Palette),

    /// One mass for each pixel, for rows with too many different ones for a palette, and for CPUs that can't use one.
    Pixels(PixelsStorage),
}

/// The mass of each pixel in a row.
pub struct RowMass {
    storage: Storage,
}
impl RowMass {
    /// Chooses the fastest way to store these masses that this CPU can use.
    pub fn new(masses: &[f32]) -> Self {
        #[cfg(target_arch = "x86_64")]
        if let Ok(palette) = x86::Avx2Palette::new(masses) {
            return Self { storage: Storage::Avx2(palette) };
        }

        Self { storage: Storage::Pixels(PixelsStorage::new(masses.into())) }
    }

    /// The mass of one pixel.
    fn get(&self, column: usize) -> f32 {
        match &self.storage {
            #[cfg(target_arch = "x86_64")]
            Storage::Avx2(palette) => palette.get(column),
            Storage::Pixels(storage) => storage.get(column),
        }
    }

    /// The new velocity of one pixel.
    pub fn accelerate_pixel(&self, column: usize, velocity: f32, height: f32, neighbors: [f32; 4]) -> f32 {
        accelerated(velocity, self.get(column), height, neighbors)
    }

    /// Accelerates every pixel of the row.
    pub fn accelerate_row(&self, velocity: &mut [f32], heights: &RowHeights) {
        match &self.storage {
            #[cfg(target_arch = "x86_64")]
            Storage::Avx2(palette) => palette.accelerate(velocity, heights),
            Storage::Pixels(storage) => storage.accelerate(velocity, heights),
        }
    }
}
