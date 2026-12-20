//! How waves move.

use std::ops::Range;

use super::rows::{BandRows, pixels};
use super::schedule::{Action, PassScheduler};

/// How high the waves are at each pixel, and how fast that's changing.
pub struct Waves {
    width: usize,
    height: Box<[f32]>,
    velocity: Box<[f32]>,
}
impl Waves {
    pub fn new(width: usize, rows: usize) -> Self {
        Self {
            width,
            height: vec![0.0; width * rows].into(),
            velocity: vec![0.0; width * rows].into(),
        }
    }

    /// Copies some rows of other waves into `rows`.
    pub fn copy_rows(&mut self, rows: Range<usize>, from: &Self, from_rows: Range<usize>) {
        let to = pixels(rows, self.width);
        let from_pixels = pixels(from_rows, self.width);

        self.height[to.clone()].copy_from_slice(&from.height[from_pixels.clone()]);
        self.velocity[to].copy_from_slice(&from.velocity[from_pixels]);
    }
}

/// Where the light source is. The row is numbered like in [`BandRows`].
pub struct LightSource {
    pub row: usize,
    pub columns: Range<usize>,
}

/// One color of one band. Colors never affect each other.
pub struct Channel {
    pub waves: Waves,

    /// How strongly each pixel is pulled. Like the waves, this includes the padding.
    mass: Box<[f32]>,

    /// How much of its speed each pixel keeps in every step, if there's anything here that absorbs light.
    remaining_speed: Option<Box<[f32]>>,

    /// Only for the band itself.
    pub accumulated_light: Box<[f32]>,
}
impl Channel {
    pub fn new(width: usize, rows: &BandRows, mass: Box<[f32]>, remaining_speed: Option<Box<[f32]>>) -> Self {
        Self {
            waves: Waves::new(width, rows.total()),
            mass,
            remaining_speed,
            accumulated_light: vec![0.0; width * rows.count].into(),
        }
    }

    /// Runs one step for each of the `light_heights`, which are `None` once the light is off.
    pub fn advance(
        &mut self,
        rows: &BandRows,
        light: Option<&LightSource>,
        light_heights: &[Option<f32>],
        exposure: f32,
    ) {
        for action in PassScheduler::new(rows, light_heights.len()) {
            match action {
                Action::Move { row, step } => {
                    if let (Some(light), Some(light_height)) = (light, light_heights[step])
                        && light.row == row
                    {
                        self.row_height(row)[light.columns.clone()].fill(light_height);
                    }

                    self.move_row(row);

                    // the light in copied rows is collected by the band that they belong to
                    if rows.own().contains(&row) {
                        self.expose_row(row, rows.own().start, exposure);
                    }
                }

                Action::Accelerate { row } => {
                    self.accelerate_row(row);
                    self.absorb_row(row);
                }
            }
        }
    }

    fn row_height(&mut self, row: usize) -> &mut [f32] {
        &mut self.waves.height[pixels(row..row + 1, self.waves.width)]
    }

    fn move_row(&mut self, row: usize) {
        let row = pixels(row..row + 1, self.waves.width);

        for (height, velocity) in self.waves.height[row.clone()].iter_mut().zip(&self.waves.velocity[row]) {
            *height += velocity;
        }
    }

    /// Adds the waves to the picture, which starts at `first_row`.
    fn expose_row(&mut self, row: usize, first_row: usize, exposure: f32) {
        let width = self.waves.width;
        let picture_row = row - first_row;

        let light = &mut self.accumulated_light[pixels(picture_row..picture_row + 1, width)];
        let height = &self.waves.height[pixels(row..row + 1, width)];

        for (light, height) in light.iter_mut().zip(height) {
            *light += height.abs() * exposure;
        }
    }

    /// Pulls each pixel toward the average of its neighbors.
    fn accelerate_row(&mut self, row: usize) {
        let Waves { width, height, velocity } = &mut self.waves;
        let width = *width;

        let row = pixels(row..row + 1, width);
        let start = row.start;

        // equal lengths let the compiler drop the bounds checks and vectorize the loop
        let velocity = &mut velocity[row.clone()][..width];
        let mass = &self.mass[row][..width];
        let left = &height[start - 1..][..width];
        let right = &height[start + 1..][..width];
        let upper = &height[start - width..][..width];
        let lower = &height[start + width..][..width];
        let height = &height[start..][..width];

        for i in 0..width {
            let average = (left[i] + right[i] + upper[i] + lower[i]) / 4.0;
            velocity[i] += (average - height[i]) * mass[i];
        }
    }

    fn absorb_row(&mut self, row: usize) {
        let Some(remaining_speed) = &self.remaining_speed else {
            return;
        };

        let row = pixels(row..row + 1, self.waves.width);

        for (velocity, remaining) in self.waves.velocity[row.clone()].iter_mut().zip(&remaining_speed[row]) {
            *velocity *= remaining;
        }
    }
}
