//! A part of the grid that's simulated by one thread.

use std::array;

use super::rows::{BandRows, pixels};
use super::scene::Scene;
use super::waves::{Channel, LightSource, Waves};
use super::settings::Settings;

/// Some neighboring rows of the grid, with copies of the rows around them.
pub struct Band {
    width: usize,
    rows: BandRows,

    /// Brightness that's added to each pixel of the band itself, to make objects visible.
    pub tint: Box<[u8]>,

    pub channels: [Channel; 3],

    /// If it's in this band or its padding.
    light: Option<LightSource>,
}
impl Band {
    /// `first_row` is where the band starts in the grid.
    pub fn new(scene: &Scene, first_row: usize, rows: BandRows, settings: &Settings) -> Self {
        let width = scene.width;

        // the material of each pixel. Outside of the grid, it doesn't matter what this is
        let mut grid_pixels = vec![0; width * rows.total()];

        for (row, pixels) in grid_pixels.chunks_mut(width).enumerate() {
            let Some(grid_row) = (first_row + row).checked_sub(rows.padding) else {
                continue;
            };

            if grid_row < scene.height {
                pixels.copy_from_slice(&scene.pixels[grid_row * width..][..width]);
            }
        }

        let materials: Vec<_> = grid_pixels.iter().map(|&number| scene.materials[usize::from(number)]).collect();
        let tint = materials[pixels(rows.own(), width)].iter().map(|material| material.tint).collect();

        let channels = array::from_fn(|color| {
            let mass = materials.iter().map(|material| material.mass + settings.color_shifts[color]).collect();

            let has_absorption = materials.iter().any(|material| material.absorption[color] > 0.0);

            let remaining_speed = if has_absorption {
                Some(materials.iter().map(|material| 1.0 - material.absorption[color]).collect())
            } else {
                None
            };

            Channel::new(width, &rows, mass, remaining_speed)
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
            rows,
            tint,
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
