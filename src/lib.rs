#![warn(clippy::pedantic)]

use std::num::NonZeroUsize;

use rayon::prelude::*;

/// Grid width in pixels for each unit of scale.
const PIXELS_PER_SCALE: usize = 100;

/// Rows given to a thread at a time.
const ROWS_PER_BAND: usize = 16;

/// The light source is driven for this many steps, then switched off.
const LIGHT_STEPS: u32 = 300;
const LIGHT_RADIANS_PER_STEP: f64 = 0.8;
const LIGHT_AMPLITUDE: f32 = 12.0;

/// How much each step's wave height adds to the exposed image.
const EXPOSURE: f32 = 0.0005;

const CLEAR_MASS: f32 = 1.0;
const GLASS_MASS: f32 = 0.75;

/// Added to the mass for red, green and blue, so that glass bends each color differently.
const COLOR_SHIFTS: [f32; 3] = [0.06, 0.0, -0.06];

/// Added to every color inside the glass to make it visible.
const GLASS_TINT: f32 = 25.0;

fn move_waves(height: &mut [f32], accumulated_light: &mut [f32], velocity: &[f32]) {
    for ((height, light), velocity) in height.iter_mut().zip(accumulated_light).zip(velocity) {
        *height += velocity;
        *light += height.abs() * EXPOSURE;
    }
}

/// Pulls each pixel toward the average of its neighbors. `start` is where the band begins in `padded_height`.
fn accelerate_waves(
    velocity: &mut [f32],
    mass: &[f32],
    padded_height: &[f32],
    start: usize,
    width: usize,
) {
    let len = velocity.len();

    // equal lengths let the compiler drop the bounds checks and vectorize the loop
    let mass = &mass[..len];
    let height = &padded_height[start..][..len];
    let left = &padded_height[start - 1..][..len];
    let right = &padded_height[start + 1..][..len];
    let upper = &padded_height[start - width..][..len];
    let lower = &padded_height[start + width..][..len];

    for i in 0..len {
        let average = (left[i] + right[i] + upper[i] + lower[i]) / 4.0;
        velocity[i] += (average - height[i]) * mass[i];
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn color_value(accumulated_light: f32, is_glass: bool) -> u8 {
    let value = accumulated_light.min(1.0).powi(2) * 255.0;

    let value = if is_glass {
        (value + GLASS_TINT).min(255.0)
    } else {
        value
    };

    value.round() as u8
}

/// Represents a color channel (red, green, blue).
struct Channel {
    /// Has an extra row of zeros before and after the grid so every pixel has four neighbors.
    padded_height: Vec<f32>,
    velocity: Vec<f32>,
    accumulated_light: Vec<f32>,
    mass: Vec<f32>,
}
impl Channel {
    fn new(width: usize, glass: &[bool], color_shift: f32) -> Self {
        let pixel_count = glass.len();
        Self {
            padded_height: vec![0.0; pixel_count + 2 * width],
            velocity: vec![0.0; pixel_count],
            accumulated_light: vec![0.0; pixel_count],
            mass: glass
                .iter()
                .map(|&is_glass| if is_glass { GLASS_MASS } else { CLEAR_MASS } + color_shift)
                .collect(),
        }
    }

    fn step(&mut self, width: usize) {
        let band_len = width * ROWS_PER_BAND;

        let pixel_count = self.velocity.len();

        self.padded_height[width..width + pixel_count]
            .par_chunks_mut(band_len)
            .zip(self.accumulated_light.par_chunks_mut(band_len))
            .zip(self.velocity.par_chunks(band_len))
            .for_each(|((height, accumulated_light), velocity)| {
                move_waves(height, accumulated_light, velocity);
            });

        let padded_height = &self.padded_height;

        self.velocity
            .par_chunks_mut(band_len)
            .zip(self.mass.par_chunks(band_len))
            .enumerate()
            .for_each(|(band, (velocity, mass))| {
                let start = width + band * band_len;
                accelerate_waves(velocity, mass, padded_height, start, width);
            });
    }
}

pub struct Simulation {
    width: usize,

    /// First pixel and length of the light source, which lies along a single row.
    light_start: usize,
    light_len: usize,

    glass: Vec<bool>,

    channels: [Channel; 3],

    steps: u32,
}
impl Simulation {
    /// Creates a simulation on a square grid, 100 pixels wide for each unit of `scale`.
    #[must_use]
    pub fn new(scale: NonZeroUsize) -> Self {
        let width = scale.get() * PIXELS_PER_SCALE;
        let radius = width / 4;

        let glass: Vec<bool> = (0..width * width)
            .map(|pixel| {
                let row_distance = (pixel / width).abs_diff(width / 2);

                // the disc sits one pixel right of center
                let column_distance = (pixel % width).abs_diff(width / 2 + 1);

                row_distance.pow(2) + column_distance.pow(2) < radius.pow(2)
            })
            .collect();

        Self {
            width,
            light_start: width / 5 * width + width / 5,

            // a sixth of the width, rounded to nearest, plus one
            light_len: (width + 3) / 6 + 1,
            channels: COLOR_SHIFTS.map(|shift| Channel::new(width, &glass, shift)),
            glass,
            steps: 0,
        }
    }

    /// Width of the grid in pixels, which is also its height.
    #[must_use]
    pub fn width(&self) -> usize {
        self.width
    }

    /// Number of steps simulated so far.
    #[must_use]
    pub fn steps(&self) -> u32 {
        self.steps
    }

    /// Advances the simulation by one step.
    pub fn step(&mut self) {
        let width = self.width;

        if self.steps < LIGHT_STEPS {
            #[allow(clippy::cast_possible_truncation)]
            let light_height = (f64::from(self.steps) * LIGHT_RADIANS_PER_STEP).sin() as f32 * LIGHT_AMPLITUDE;

            let start = width + self.light_start;

            for channel in &mut self.channels {
                channel.padded_height[start..start + self.light_len].fill(light_height);
            }
        }

        self.channels
            .par_iter_mut()
            .for_each(|channel| channel.step(width));

        self.steps += 1;
    }

    /// Draws the light accumulated so far as `0x00RRGGBB` pixels, row by row from the top.
    ///
    /// # Panics
    ///
    /// Panics if `pixels` doesn't hold exactly `width * width` pixels.
    pub fn render(&self, pixels: &mut [u32]) {
        assert_eq!(pixels.len(), self.glass.len(), "wrong number of pixels");
        let [red, green, blue] = self
            .channels
            .each_ref()
            .map(|channel| &channel.accumulated_light);

        pixels
            .par_iter_mut()
            .zip(&self.glass)
            .zip(red)
            .zip(green)
            .zip(blue)
            .with_min_len(self.width * ROWS_PER_BAND)
            .for_each(|((((pixel, &is_glass), &red), &green), &blue)| {
                let [red, green, blue] =
                    [red, green, blue].map(|light| color_value(light, is_glass));
                *pixel = u32::from_be_bytes([0, red, green, blue]);
            });
    }
}
