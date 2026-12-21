//! How waves move.

use std::range::Range;

use super::band::{GridWidth, LightColumns};
use super::mass::{RowHeights, RowMass};
use super::schedule::{Action, BandAssignment, Pass};
use super::state::ChannelState;
use super::settings::Edge;

/// How high the waves are at each pixel, and how fast that's changing.
pub struct Waves {
    width: GridWidth,
    height: Box<[f32]>,
    velocity: Box<[f32]>,
}
impl Waves {
    pub fn new(width: GridWidth, rows: usize) -> Self {
        Self {
            width,
            height: vec![0.0; width.get() * rows].into(),
            velocity: vec![0.0; width.get() * rows].into(),
        }
    }

    /// Copies some rows of other waves into `rows`.
    pub fn copy_rows(&mut self, rows: Range<usize>, from: &Self, from_rows: Range<usize>) {
        let to = self.width.indices_of_rows(rows);
        let from_pixels = self.width.indices_of_rows(from_rows);

        self.height[to].copy_from_slice(&from.height[from_pixels]);
        self.velocity[to].copy_from_slice(&from.velocity[from_pixels]);
    }
}

/// One color of one band. Colors never affect each other.
pub struct Channel {
    pub waves: Waves,

    /// How strongly each pixel is pulled, for each row. Like the waves, this includes the padding.
    mass: Box<[RowMass]>,

    /// How much of its speed each pixel keeps in every step, if there's anything here that absorbs light.
    remaining_speed: Option<Box<[f32]>>,

    /// Only for the band itself.
    pub accumulated_light: Box<[f32]>,
}
impl Channel {
    pub fn new(width: GridWidth, assignment: &BandAssignment, mass: &[f32], remaining_speed: Option<Box<[f32]>>) -> Self {
        Self {
            waves: Waves::new(width, assignment.total()),
            mass: mass.chunks(width.get())
                .map(RowMass::new)
                .collect(),
            remaining_speed,
            accumulated_light: vec![0.0; width.get() * assignment.grid_rows().iter().len()].into(),
        }
    }

    /// Copies the band's assigned rows into the state, which is for the whole grid.
    pub fn save(&self, assignment: &BandAssignment, state: &mut ChannelState) {
        let width = self.waves.width;
        let band = width.indices_of_rows(assignment.assigned_rows());
        let grid = width.indices_of_rows(assignment.grid_rows());

        // `band` is where the band's assigned rows are in its arrays, which start with the padding above, and `grid` is where
        // the same rows are in the state's arrays, which cover the whole grid. The accumulated light has no padding, so all of
        // it is copied.
        state.heights[grid].copy_from_slice(&self.waves.height[band]);
        state.velocities[grid].copy_from_slice(&self.waves.velocity[band]);
        state.light[grid].copy_from_slice(&self.accumulated_light);
    }

    /// Copies the band's assigned rows from the state, which is for the whole grid. The padding is updated before the next pass
    /// anyway.
    pub fn load(&mut self, assignment: &BandAssignment, state: &ChannelState) {
        let width = self.waves.width;
        let band = width.indices_of_rows(assignment.assigned_rows());
        let grid = width.indices_of_rows(assignment.grid_rows());

        self.waves.height[band].copy_from_slice(&state.heights[grid]);
        self.waves.velocity[band].copy_from_slice(&state.velocities[grid]);
        self.accumulated_light.copy_from_slice(&state.light[grid]);
    }

    /// Runs a pass. `light_heights` has one for each step, which is `None` once the light is off. `lights` has the columns that
    /// light comes from, for each row.
    pub fn advance(
        &mut self,
        pass: Pass,
        assignment: &BandAssignment,
        lights: &LightColumns,
        light_heights: &[Option<f32>],
        exposure: f32,
        edge: Edge,
    ) {
        pass.for_each_action(assignment, |action| {
            match action {
                Action::Move { row, step } => {
                    if let Some(light_height) = light_heights[step] {
                        for columns in lights.row(row) {
                            self.row_height(row)[*columns].fill(light_height);
                        }
                    }

                    self.move_row(row);

                    // the light in copied rows is collected by the band that they belong to
                    if assignment.assigned_rows().contains(&row) {
                        self.expose_row(row, assignment.assigned_rows().start, exposure);
                    }
                }

                Action::Accelerate { row, .. } => {
                    self.accelerate_row(row, edge);
                    self.absorb_row(row);
                }
            }
        });
    }

    fn row_height(&mut self, row: usize) -> &mut [f32] {
        let row = self.waves.width.indices_of_row(row);

        &mut self.waves.height[row]
    }

    fn move_row(&mut self, row: usize) {
        let row = self.waves.width.indices_of_row(row);

        for (height, velocity) in self.waves.height[row].iter_mut().zip(&self.waves.velocity[row]) {
            *height += velocity;
        }
    }

    /// Adds the waves to the picture, which starts at `first_row`.
    fn expose_row(&mut self, row: usize, first_row: usize, exposure: f32) {
        let width = self.waves.width;
        let picture_row = row - first_row;

        let light = &mut self.accumulated_light[width.indices_of_row(picture_row)];
        let height = &self.waves.height[width.indices_of_row(row)];

        for (light, height) in light.iter_mut().zip(height) {
            *light += height.abs() * exposure;
        }
    }

    /// Pulls each pixel toward the average of its neighbors. Neighbors outside of the grid are 0, except at the sides with
    /// [`Edge::Classic`].
    fn accelerate_row(&mut self, row: usize, edge: Edge) {
        let Waves { width: grid_width, height, velocity } = &mut self.waves;
        let grid_width = *grid_width;
        let width = grid_width.get();

        let mass = &self.mass[row];
        let row = grid_width.indices_of_row(row);
        let start = row.start;

        let velocity = &mut velocity[row];

        let heights = RowHeights {
            left: &height[start - 1..][..width],
            right: &height[start + 1..][..width],
            upper: &height[start - width..][..width],
            lower: &height[start + width..][..width],
            center: &height[start..][..width],
        };

        let last = width - 1;
        let (first_velocity, last_velocity) = (velocity[0], velocity[last]);

        mass.accelerate_row(velocity, &heights);

        // In memory, the last pixel of the row above is left of the first one, and the first pixel of the row below is right of
        // the last one, so this does what `Edge::Classic` needs. Doing these two again keeps the loops simple and vectorized.
        if edge != Edge::Classic {
            let accelerated = |velocity: f32, i: usize, left: f32, right: f32| {
                let neighbors = [left, right, heights.upper[i], heights.lower[i]];
                mass.accelerate_pixel(i, velocity, heights.center[i], neighbors)
            };

            let (right_of_first, left_of_last) = if last == 0 { (0.0, 0.0) } else { (heights.right[0], heights.left[last]) };

            velocity[0] = accelerated(first_velocity, 0, 0.0, right_of_first);
            velocity[last] = accelerated(last_velocity, last, left_of_last, 0.0);
        }
    }

    fn absorb_row(&mut self, row: usize) {
        let Some(remaining_speed) = &self.remaining_speed else {
            return;
        };

        let row = self.waves.width.indices_of_row(row);

        for (velocity, remaining) in self.waves.velocity[row].iter_mut().zip(&remaining_speed[row]) {
            *velocity *= remaining;
        }
    }
}
