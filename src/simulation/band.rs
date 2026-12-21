//! A part of the grid that's simulated by one thread.

use std::array;
use std::range::Range;

use super::scene::Scene;
use super::schedule::{BandAssignment, Pass};
use super::state::SimulationState;
use super::settings::Edge;
use super::waves::{Channel, Waves};

/// Copies of a band's first and last rows, for the bands next to it.
pub struct Edges {
    first_rows: [Waves; 3],
    last_rows: [Waves; 3],
}

/// Width of the grid in pixels. Everything in a band that has a value for each pixel is stored one row after the other, with
/// this many values in each row: heights, velocities, accumulated light and more.
#[derive(Clone, Copy, Debug)]
pub struct GridWidth(usize);
impl GridWidth {
    pub fn new(pixels: usize) -> Self {
        Self(pixels)
    }

    /// The width in pixels.
    pub fn get(self) -> usize {
        self.0
    }

    /// Returns one range of indices that covers all of these rows, from the start of the first one to the end of the last.
    ///
    /// For example, with a width of 10, rows 2 and 3 are at indices 20 to 39, so this returns `20..40` for `2..4`.
    pub fn indices_of_rows(self, rows: Range<usize>) -> Range<usize> {
        Range { start: rows.start * self.0, end: rows.end * self.0 }
    }

    /// Returns the range of indices that one row covers.
    pub fn indices_of_row(self, row: usize) -> Range<usize> {
        self.indices_of_rows(Range { start: row, end: row + 1 })
    }
}

/// For each row of a band, the columns that light comes from.
pub struct LightColumns {
    /// The columns of every row, one row after the other.
    columns: Box<[Range<usize>]>,

    /// Where each row's columns start in `columns`, and one more for where the last row ends.
    row_starts: Box<[usize]>,
}
impl LightColumns {
    /// Takes the columns of each row, in order.
    fn new(rows: &[&[Range<usize>]]) -> Self {
        let mut columns = vec![];
        let mut row_starts = Vec::with_capacity(rows.len() + 1);

        row_starts.push(0);

        for row in rows {
            columns.extend_from_slice(row);
            row_starts.push(columns.len());
        }

        Self { columns: columns.into(), row_starts: row_starts.into() }
    }

    /// The columns that light comes from in one row.
    pub fn row(&self, row: usize) -> &[Range<usize>] {
        &self.columns[self.row_starts[row]..self.row_starts[row + 1]]
    }
}

/// Some neighboring rows of the grid, with copies of the rows around them.
pub struct Band {
    width: GridWidth,
    assignment: BandAssignment,

    /// Brightness that's added to each pixel of the band itself, to make objects visible.
    pub tint: Box<[u8]>,

    pub channels: [Channel; 3],

    /// For each row, also in the padding.
    lights: LightColumns,
}
impl Band {
    pub fn new(scene: &Scene, assignment: BandAssignment, color_shifts: [f32; 3]) -> Self {
        let width = scene.width();
        let grid_width = GridWidth::new(width);

        // the material of each pixel. Outside of the grid, it doesn't matter what this is
        let mut grid_pixels = vec![0; width * assignment.total()];
        let mut light_rows: Vec<&[Range<usize>]> = vec![&[]; assignment.total()];

        for (row, pixels) in grid_pixels.chunks_mut(width).enumerate() {
            let Some(grid_row) = (assignment.grid_rows().start + row).checked_sub(assignment.padding()) else {
                continue;
            };

            if grid_row < scene.height() {
                pixels.copy_from_slice(&scene.pixels[grid_row * width..][..width]);
                light_rows[row] = &scene.lights[grid_row];
            }
        }

        let lights = LightColumns::new(&light_rows);

        let materials: Vec<_> = grid_pixels.iter().map(|&number| scene.materials[usize::from(number)]).collect();

        let tint = materials[grid_width.indices_of_rows(assignment.assigned_rows())].iter().map(|material| material.tint).collect();

        let channels = array::from_fn(|color| {
            let mass: Vec<_> = materials.iter()
                .map(|material| material.mass + color_shifts[color])
                .collect();

            let has_absorption = materials.iter().any(|material| material.absorption[color] > 0.0);

            let remaining_speed = if has_absorption {
                Some(materials.iter().map(|material| 1.0 - material.absorption[color]).collect())
            } else {
                None
            };

            Channel::new(grid_width, &assignment, &mass, remaining_speed)
        });

        Self {
            width: grid_width,
            assignment,
            tint,
            channels,
            lights,
        }
    }

    /// Copies the band's assigned rows into the state, which is for the whole grid.
    pub fn save(&self, state: &mut SimulationState) {
        for (channel, channel_state) in self.channels.iter().zip(&mut state.channels) {
            channel.save(&self.assignment, channel_state);
        }
    }

    /// Copies the band's assigned rows from the state, which is for the whole grid.
    pub fn load(&mut self, state: &SimulationState) {
        for (channel, channel_state) in self.channels.iter_mut().zip(&state.channels) {
            channel.load(&self.assignment, channel_state);
        }
    }

    /// Runs a pass, with one of the `light_heights` for each step. The copies of other bands' rows have to be up to date.
    pub fn advance(&mut self, pass: Pass, light_heights: &[Option<f32>], exposure: f32, edge: Edge) {
        for channel in &mut self.channels {
            channel.advance(pass, &self.assignment, &self.lights, light_heights, exposure, edge);
        }
    }

    /// Edges for [`Band::share`] to fill in.
    pub fn new_edges(&self) -> Edges {
        let waves = || [(); 3].map(|()| Waves::new(self.width, self.assignment.padding()));

        Edges {
            first_rows: waves(),
            last_rows: waves(),
        }
    }

    /// Copies the rows that other bands need.
    pub fn share(&self, edges: &mut Edges) {
        let all = Range { start: 0, end: self.assignment.padding() };

        for (channel, to) in self.channels.iter().zip(&mut edges.first_rows) {
            to.copy_rows(all, &channel.waves, self.assignment.first_shared());
        }

        for (channel, to) in self.channels.iter().zip(&mut edges.last_rows) {
            to.copy_rows(all, &channel.waves, self.assignment.last_shared());
        }
    }

    /// Updates the copies of the rows above this band.
    pub fn update_above(&mut self, edges_above: &Edges) {
        for (channel, from) in self.channels.iter_mut().zip(&edges_above.last_rows) {
            channel.waves.copy_rows(self.assignment.padding_above(), from, Range { start: 0, end: self.assignment.padding() });
        }
    }

    /// Updates the copies of the rows below this band.
    pub fn update_below(&mut self, edges_below: &Edges) {
        for (channel, from) in self.channels.iter_mut().zip(&edges_below.first_rows) {
            channel.waves.copy_rows(self.assignment.padding_below(), from, Range { start: 0, end: self.assignment.padding() });
        }
    }
}
