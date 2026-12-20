//! A part of the grid that's simulated by one thread.

use super::rows::{BandRows, pixels};
use super::scene::Scene;
use super::waves::{Channel, LightSource, Waves};
use super::settings::{CLEAR_MASS, Settings};

/// Some neighboring rows of the grid, with copies of the rows around them.
pub struct Band {
    width: usize,
    rows: BandRows,

    /// Only for the band itself.
    pub glass: Box<[bool]>,

    pub channels: [Channel; 3],

    /// If it's in this band or its padding.
    light: Option<LightSource>,
}
impl Band {
    /// `first_row` is where the band starts in the grid.
    pub fn new(scene: &Scene, first_row: usize, rows: BandRows, settings: &Settings) -> Self {
        let width = scene.width;

        // outside of the grid, it doesn't matter what this is
        let mut glass = vec![false; width * rows.total()];

        for (row, pixels) in glass.chunks_mut(width).enumerate() {
            let Some(grid_row) = (first_row + row).checked_sub(rows.padding) else {
                continue;
            };

            if grid_row < scene.height {
                for (column, is_glass) in pixels.iter_mut().enumerate() {
                    *is_glass = scene.is_glass(grid_row, column);
                }
            }
        }

        let channels = settings.color_shifts.map(|color_shift| {
            let mass = glass
                .iter()
                .map(|&is_glass| if is_glass { settings.glass_mass } else { CLEAR_MASS } + color_shift)
                .collect();

            Channel::new(width, &rows, mass)
        });

        let light = match (scene.light_row + rows.padding).checked_sub(first_row) {
            Some(row) if row < rows.total() => Some(LightSource {
                row,
                columns: scene.light_columns.clone(),
            }),

            _ => None,
        };

        Self {
            width,
            glass: glass[pixels(rows.own(), width)].into(),
            rows,
            channels,
            light,
        }
    }

    /// Runs one step for each of the `light_heights`. The copies of other bands' rows have to be up to date, and there can't
    /// be more steps than rows of padding.
    pub fn advance(&mut self, light_heights: &[Option<f32>], exposure: f32) {
        for channel in &mut self.channels {
            channel.advance(&self.rows, self.light.as_ref(), light_heights, exposure);
        }
    }

    /// Edges for [`Band::share`] to fill in.
    pub fn new_edges(&self) -> Edges {
        let waves = || [(); 3].map(|()| Waves::new(self.width, self.rows.padding));

        Edges {
            first_rows: waves(),
            last_rows: waves(),
        }
    }

    /// Copies the rows that other bands need.
    pub fn share(&self, edges: &mut Edges) {
        let all = 0..self.rows.padding;

        for (channel, to) in self.channels.iter().zip(&mut edges.first_rows) {
            to.copy_rows(all.clone(), &channel.waves, self.rows.first_shared());
        }

        for (channel, to) in self.channels.iter().zip(&mut edges.last_rows) {
            to.copy_rows(all.clone(), &channel.waves, self.rows.last_shared());
        }
    }

    /// Updates the copies of the rows above this band.
    pub fn update_above(&mut self, edges_above: &Edges) {
        for (channel, from) in self.channels.iter_mut().zip(&edges_above.last_rows) {
            channel.waves.copy_rows(self.rows.above(), from, 0..self.rows.padding);
        }
    }

    /// Updates the copies of the rows below this band.
    pub fn update_below(&mut self, edges_below: &Edges) {
        for (channel, from) in self.channels.iter_mut().zip(&edges_below.first_rows) {
            channel.waves.copy_rows(self.rows.below(), from, 0..self.rows.padding);
        }
    }
}

/// Copies of a band's first and last rows, for the bands next to it.
pub struct Edges {
    first_rows: [Waves; 3],
    last_rows: [Waves; 3],
}
