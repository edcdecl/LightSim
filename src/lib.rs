#![warn(clippy::pedantic)]

use std::array;
use std::f64::consts::TAU;
use std::num::{NonZeroU32, NonZeroUsize};
use std::ops::Range;

use rayon::{ThreadPool, ThreadPoolBuilder, prelude::*};
use spin::{Barrier, Mutex, RwLock};

const LIGHT_AMPLITUDE: f32 = 12.0;

/// The most steps that a thread runs in one pass over its rows.
const MAX_PASS_STEPS: usize = 16;

/// Pixels drawn at a time, enough to fill several SIMD registers.
const BLOCK_LEN: usize = 32;

/// Mass outside the glass, before the color shift.
pub const CLEAR_MASS: f32 = 1.0;

/// What to simulate and how to draw it.
///
/// Waves grow without limit if [`CLEAR_MASS`] or `glass_mass` is more than 2 with any of the color shifts added.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// The light source is driven for this many steps, then switched off.
    pub light_steps: u32,

    /// Steps per cycle of the light's wave.
    pub light_period: f64,

    /// How much each step's wave height adds to the exposed image.
    pub exposure: f32,

    /// Mass inside the glass, before the color shift.
    pub glass_mass: f32,

    /// Added to every color inside the glass to make it visible, from 0 to 255.
    pub glass_tint: f32,

    /// Added to the mass for red, green and blue, so that glass bends each color differently.
    pub color_shifts: [f32; 3],
}
impl Settings {
    /// The same as [`Settings::default`], but usable in constants.
    #[must_use]
    pub const fn const_default() -> Self {
        Self {
            light_steps: 300,
            light_period: TAU / 0.8,
            exposure: 0.0005,
            glass_mass: 0.75,
            glass_tint: 25.0,
            color_shifts: [0.06, 0.0, -0.06],
        }
    }
}
impl Default for Settings {
    fn default() -> Self {
        DEFAULT_SETTINGS
    }
}

pub const DEFAULT_SETTINGS: Settings = Settings::const_default();

/// Size of the grid in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub width: NonZeroU32,
    pub height: NonZeroU32,
}
impl Size {
    #[must_use]
    pub const fn square(side: NonZeroU32) -> Self {
        Self {
            width: side,
            height: side,
        }
    }
}

fn move_waves(height: &mut [f32], accumulated_light: &mut [f32], velocity: &[f32], exposure: f32) {
    for ((height, light), velocity) in height.iter_mut().zip(accumulated_light).zip(velocity) {
        *height += velocity;
        *light += height.abs() * exposure;
    }
}

/// Pulls each pixel toward the average of its neighbors. `start` is where these pixels are in `height`.
fn accelerate_waves(velocity: &mut [f32], mass: &[f32], height: &[f32], start: usize, width: usize) {
    let len = velocity.len();

    // equal lengths let the compiler drop the bounds checks and vectorize the loop
    let mass = &mass[..len];
    let left = &height[start - 1..][..len];
    let right = &height[start + 1..][..len];
    let upper = &height[start - width..][..len];
    let lower = &height[start + width..][..len];
    let height = &height[start..][..len];

    for i in 0..len {
        let average = (left[i] + right[i] + upper[i] + lower[i]) / 4.0;
        velocity[i] += (average - height[i]) * mass[i];
    }
}

/// Converts one color of `N` pixels to bytes. `tint` is added to each.
///
/// The compiler only vectorizes this well as separate plain loops, without `round() as u8` or `map` on the arrays. Check
/// the speed of [`Simulation::render`] after changing it.
fn color_bytes<const N: usize>(accumulated_light: &[f32; N], tint: &[f32; N]) -> [u8; N] {
    /// Adding this to a whole number below it puts the number in the lowest bits of the float.
    const TWO_POW_23: f32 = 8_388_608.0;

    /// The largest float below a half. Adding exactly a half would round the float just below 0.5 up to 1.
    const ALMOST_HALF: f32 = 0.499_999_97;

    let mut values = [0.0; N];

    for i in 0..N {
        values[i] = (accumulated_light[i].min(1.0).powi(2) * 255.0 + tint[i]).min(255.0);
    }

    let mut bits = [0; N];

    for i in 0..N {
        bits[i] = ((values[i] + ALMOST_HALF).floor() + TWO_POW_23).to_bits();
    }

    let mut bytes = [0; N];

    for i in 0..N {
        bytes[i] = bits[i].to_le_bytes()[0];
    }

    bytes
}

fn draw_pixels<const N: usize>(
    pixels: &mut [[u8; 3]; N],
    glass: &[bool; N],
    accumulated_light: [&[f32; N]; 3],
    glass_tint: f32,
) {
    let mut tint = [0.0; N];

    for i in 0..N {
        tint[i] = if glass[i] { glass_tint } else { 0.0 };
    }

    let [red, green, blue] = accumulated_light.map(|light| color_bytes(light, &tint));

    for i in 0..N {
        pixels[i] = [red[i], green[i], blue[i]];
    }
}

/// Chooses how many steps to run in one pass, for bands with this many rows.
///
/// More steps use the cache better, which matters for large grids. But bands also overlap more, so for bands with few rows, a
/// lot of the work would be done twice. These numbers were the fastest on a Ryzen 9 5950X.
fn pass_steps(band_rows: usize) -> usize {
    match band_rows / 8 {
        0..8 => 4,
        8..16 => 8,
        _ => MAX_PASS_STEPS,
    }
}

/// Several steps that a thread runs without waiting for the others.
struct Pass<'a> {
    width: usize,

    /// Rows of padding on each side of a band.
    padding: usize,

    /// The rows that are part of the grid. All of these row numbers count the padding.
    grid: Range<usize>,

    /// The row and columns of the light source, if it's close enough to matter.
    light: Option<(usize, Range<usize>)>,

    /// How high the light source is in each step, as long as it's on.
    light_heights: &'a [Option<f32>],

    exposure: f32,
}

/// Represents a color channel (red, green, blue) of one band.
struct Channel {
    /// Like `velocity` and `mass`, this has extra rows before and after the band. They start as copies of the neighboring
    /// bands' rows, or zeros outside of the grid, and are simulated along with the band for as long as they're needed.
    height: Box<[f32]>,
    velocity: Box<[f32]>,
    mass: Box<[f32]>,

    /// Only for the band itself.
    accumulated_light: Box<[f32]>,
}
impl Channel {
    /// `glass` includes the padding, but `pixel_count` doesn't.
    fn new(glass: &[bool], pixel_count: usize, glass_mass: f32, color_shift: f32) -> Self {
        Self {
            height: vec![0.0; glass.len()].into(),
            velocity: vec![0.0; glass.len()].into(),
            mass: glass
                .iter()
                .map(|&is_glass| if is_glass { glass_mass } else { CLEAR_MASS } + color_shift)
                .collect(),
            accumulated_light: vec![0.0; pixel_count].into(),
        }
    }

    /// Runs all steps of a pass in a single sweep over the rows, so that they're still in the cache for the next step.
    ///
    /// Each step follows two rows behind the one before it. A row can be accelerated once the rows around it have been moved,
    /// and only then can the next step move it.
    ///
    /// The copies of other bands' rows get outdated from the outside in, by one row per step, because their neighbors are
    /// missing. Each step leaves out the rows that the steps after it don't need anymore.
    fn advance(&mut self, pass: &Pass) {
        let steps = pass.light_heights.len();
        let band = pass.padding..pass.padding + self.accumulated_light.len() / pass.width;

        let with_margin =
            |margin: usize| (band.start - margin).max(pass.grid.start)..(band.end + margin).min(pass.grid.end);

        for front in with_margin(steps).start..band.end + 2 * steps - 1 {
            for (step, &light_height) in pass.light_heights.iter().enumerate() {
                let Some(row) = front.checked_sub(2 * step) else {
                    break;
                };

                let margin = steps - step;

                if with_margin(margin).contains(&row) {
                    self.move_row(row, light_height, pass);
                }

                if row > 0 && with_margin(margin - 1).contains(&(row - 1)) {
                    self.accelerate_row(row - 1, pass.width);
                }
            }
        }
    }

    fn move_row(&mut self, row: usize, light_height: Option<f32>, pass: &Pass) {
        let width = pass.width;
        let start = row * width;

        let height = &mut self.height[start..start + width];
        let velocity = &self.velocity[start..start + width];

        if let (Some((light_row, columns)), Some(light_height)) = (&pass.light, light_height)
            && *light_row == row
        {
            height[columns.clone()].fill(light_height);
        }

        let light = row
            .checked_sub(pass.padding)
            .and_then(|row| self.accumulated_light.get_mut(row * width..(row + 1) * width));

        if let Some(light) = light {
            move_waves(height, light, velocity, pass.exposure);
        } else {
            // the light in copied rows is collected by the band that they belong to
            for (height, velocity) in height.iter_mut().zip(velocity) {
                *height += velocity;
            }
        }
    }

    fn accelerate_row(&mut self, row: usize, width: usize) {
        let start = row * width;
        let pixels = start..start + width;

        accelerate_waves(&mut self.velocity[pixels.clone()], &self.mass[pixels], &self.height, start, width);
    }
}

/// A horizontal slice of the grid.
struct Band {
    glass: Box<[bool]>,

    channels: [Channel; 3],

    /// The row and columns of the light source, if it's in this band or its padding. The row number counts the padding.
    light: Option<(usize, Range<usize>)>,
}

/// Copies of some rows of one color.
struct Rows {
    height: Box<[f32]>,
    velocity: Box<[f32]>,
}
impl Rows {
    fn new(pixel_count: usize) -> Self {
        Self {
            height: vec![0.0; pixel_count].into(),
            velocity: vec![0.0; pixel_count].into(),
        }
    }

    fn copy_from(&mut self, channel: &Channel, pixels: Range<usize>) {
        self.height.copy_from_slice(&channel.height[pixels.clone()]);
        self.velocity.copy_from_slice(&channel.velocity[pixels]);
    }

    fn copy_to(&self, channel: &mut Channel, pixels: Range<usize>) {
        channel.height[pixels.clone()].copy_from_slice(&self.height);
        channel.velocity[pixels].copy_from_slice(&self.velocity);
    }
}

/// Copies of a band's first and last rows for its neighbors to read, as many as they have padding.
struct Edges {
    first_rows: [Rows; 3],
    last_rows: [Rows; 3],
}
impl Edges {
    fn new(pixel_count: usize) -> Self {
        let rows = || [(); 3].map(|()| Rows::new(pixel_count));

        Self {
            first_rows: rows(),
            last_rows: rows(),
        }
    }
}

pub struct Simulation {
    settings: Settings,

    width: usize,
    height: usize,

    /// Pixels in each band, except that the last one can be shorter.
    band_len: usize,

    /// One per thread.
    bands: Box<[Mutex<Band>]>,

    /// The most steps that can be run in one pass, and the rows of padding that takes on each side of a band.
    pass_steps: usize,

    /// Two sets for each band, used on alternating passes: while one is being written for the next pass,
    /// neighbors may still be reading the other.
    edges: Box<[[RwLock<Edges>; 2]]>,

    pool: ThreadPool,

    steps: u64,
}
impl Simulation {
    /// Creates a simulation that uses one thread for each physical core.
    ///
    /// The glass and the light are laid out in the largest square that fits in the middle of the grid.
    ///
    /// # Panics
    ///
    /// Panics if the threads can't be started.
    #[must_use]
    pub fn new(size: Size, settings: Settings) -> Self {
        let threads = NonZeroUsize::new(num_cpus::get_physical()).unwrap_or(NonZeroUsize::MIN);

        Self::with_threads(size, threads, settings)
    }

    /// Like [`Simulation::new`], but with at most this many threads. The result is the same for any number.
    ///
    /// Threads wait for each other by spinning, so using more than there are CPUs is very slow.
    ///
    /// # Panics
    ///
    /// Panics if the threads can't be started.
    #[must_use]
    pub fn with_threads(size: Size, threads: NonZeroUsize, settings: Settings) -> Self {
        let width = size.width.get() as usize;
        let height = size.height.get() as usize;

        // side of the square that holds the glass and the light
        let scene = width.min(height);
        let left = (width - scene) / 2;
        let top = (height - scene) / 2;

        let radius = scene / 4;

        let glass: Vec<bool> = (0..width * height)
            .map(|pixel| {
                let row_distance = (pixel / width).abs_diff(top + scene / 2);

                // the disc sits one pixel right of center
                let column_distance = (pixel % width).abs_diff(left + scene / 2 + 1);

                row_distance.pow(2) + column_distance.pow(2) < radius.pow(2)
            })
            .collect();

        // the light source lies along a single row
        let light_row = top + scene / 5;
        let light_start = left + scene / 5;

        // a sixth of the scene, rounded to nearest, plus one
        let light_len = (scene + 3) / 6 + 1;

        let band_rows = height.div_ceil(threads.get());
        let band_len = band_rows * width;

        // the last band can be shorter, and a band's padding can't reach past its direct neighbors
        let last_band_rows = height - (height - 1) / band_rows * band_rows;
        let pass_steps = pass_steps(band_rows).min(last_band_rows);

        let bands: Box<[_]> = glass
            .chunks(band_len)
            .enumerate()
            .map(|(index, band_glass)| {
                let first_row = index * band_rows;
                let rows = band_glass.len() / width;

                let padded_glass: Vec<bool> = (0..rows + 2 * pass_steps)
                    .flat_map(|row| {
                        let row = (first_row + row).checked_sub(pass_steps).filter(|&row| row < height);

                        // it doesn't matter what's outside of the grid
                        (0..width).map(move |column| (row, column))
                    })
                    .map(|(row, column)| row.is_some_and(|row| glass[row * width + column]))
                    .collect();

                let light = (light_row + pass_steps)
                    .checked_sub(first_row)
                    .filter(|&row| row < rows + 2 * pass_steps)
                    .map(|row| (row, light_start..light_start + light_len));

                Mutex::new(Band {
                    glass: band_glass.into(),
                    channels: settings
                        .color_shifts
                        .map(|shift| Channel::new(&padded_glass, band_glass.len(), settings.glass_mass, shift)),
                    light,
                })
            })
            .collect();

        let edges = bands
            .iter()
            .map(|_| [(); 2].map(|()| RwLock::new(Edges::new(pass_steps * width))))
            .collect();

        let pool = ThreadPoolBuilder::new()
            .num_threads(bands.len())
            .thread_name(|index| format!("simulation {}", index + 1))
            .build()
            .expect("failed to start simulation threads");

        Self {
            settings,
            width,
            height,
            band_len,
            bands,
            pass_steps,
            edges,
            pool,
            steps: 0,
        }
    }

    /// Width of the grid in pixels.
    #[must_use]
    pub fn width(&self) -> usize {
        self.width
    }

    /// Height of the grid in pixels.
    #[must_use]
    pub fn height(&self) -> usize {
        self.height
    }

    /// Number of steps simulated so far.
    #[must_use]
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// Advances the simulation. One call with many steps is faster than many calls, because threads are only
    /// woken once per call.
    pub fn advance(&mut self, steps: u32) {
        let barrier = Barrier::new(self.bands.len());

        self.pool
            .broadcast(|context| self.advance_band(context.index(), steps, &barrier));

        self.steps += u64::from(steps);
    }

    /// Advances one band, and waits for the threads advancing the others before each pass.
    fn advance_band(&self, index: usize, steps: u32, barrier: &Barrier) {
        let width = self.width;
        let padding = self.pass_steps;
        let padding_len = padding * width;

        let mut band = self.bands[index].lock();
        let Band { glass, channels, light } = &mut *band;

        let rows = glass.len() / width;
        let has_band_below = index + 1 < self.bands.len();

        let grid_start = if index > 0 { 0 } else { padding };
        let grid_end = padding + rows + if has_band_below { padding } else { 0 };

        // where the band ends, and its padding after that starts
        let band_end = padding_len + glass.len();

        let end = self.steps + u64::from(steps);

        for (pass, first_step) in (self.steps..end).step_by(self.pass_steps).enumerate() {
            let edge_set = pass % 2;

            {
                let mut edges = self.edges[index][edge_set].write();
                let Edges { first_rows, last_rows } = &mut *edges;

                for ((channel, first_rows), last_rows) in channels.iter().zip(first_rows).zip(last_rows) {
                    first_rows.copy_from(channel, padding_len..2 * padding_len);
                    last_rows.copy_from(channel, band_end - padding_len..band_end);
                }
            }

            // every band's edges have to be written before any are read
            barrier.wait();

            if index > 0 {
                let above = self.edges[index - 1][edge_set].read();

                for (channel, rows) in channels.iter_mut().zip(&above.last_rows) {
                    rows.copy_to(channel, 0..padding_len);
                }
            }

            if has_band_below {
                let below = self.edges[index + 1][edge_set].read();

                for (channel, rows) in channels.iter_mut().zip(&below.first_rows) {
                    rows.copy_to(channel, band_end..band_end + padding_len);
                }
            }

            let mut light_heights = [None; MAX_PASS_STEPS];
            let mut pass_steps = 0;

            for (step, light_height) in (first_step..end).zip(&mut light_heights[..self.pass_steps]) {
                *light_height = self.light_height(step);
                pass_steps += 1;
            }

            let pass = Pass {
                width,
                padding,
                grid: grid_start..grid_end,
                light: light.clone(),
                light_heights: &light_heights[..pass_steps],
                exposure: self.settings.exposure,
            };

            for channel in &mut *channels {
                channel.advance(&pass);
            }
        }
    }

    /// How high the light source is, or `None` once it's off.
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
    fn light_height(&self, step: u64) -> Option<f32> {
        (step < u64::from(self.settings.light_steps))
            .then(|| (step as f64 * TAU / self.settings.light_period).sin() as f32 * LIGHT_AMPLITUDE)
    }

    /// Draws the light accumulated so far as red, green and blue bytes for each pixel, row by row from
    /// the top.
    ///
    /// # Panics
    ///
    /// Panics if `pixels` isn't exactly `width * height * 3` bytes long.
    pub fn render(&self, pixels: &mut [u8]) {
        assert_eq!(pixels.len(), self.width * self.height * 3, "wrong number of bytes");

        let glass_tint = self.settings.glass_tint;

        self.pool.install(|| {
            pixels
                .par_chunks_mut(self.band_len * 3)
                .zip(self.bands.par_iter())
                .for_each(|(pixels, band)| {
                    let band = band.lock();
                    let [red, green, blue] = band.channels.each_ref().map(|channel| &channel.accumulated_light);

                    let (pixels, last_pixels) = pixels.as_chunks_mut().0.as_chunks_mut::<BLOCK_LEN>();
                    let (glass, last_glass) = band.glass.as_chunks();
                    let (red, last_red) = red.as_chunks();
                    let (green, last_green) = green.as_chunks();
                    let (blue, last_blue) = blue.as_chunks();

                    for (i, pixels) in pixels.iter_mut().enumerate() {
                        draw_pixels(pixels, &glass[i], [&red[i], &green[i], &blue[i]], glass_tint);
                    }

                    // whatever doesn't fill a block is drawn one pixel at a time
                    for (i, pixel) in last_pixels.iter_mut().enumerate() {
                        let light = [&last_red[i], &last_green[i], &last_blue[i]].map(array::from_ref);
                        draw_pixels(array::from_mut(pixel), array::from_ref(&last_glass[i]), light, glass_tint);
                    }
                });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIDE: u32 = 100;

    /// Few enough that nothing has reached the edges of the square, since waves move at most a pixel per step.
    const STEPS: u32 = 15;

    /// Bright enough to see after so few steps.
    const SETTINGS: Settings = Settings {
        exposure: 0.1,
        ..DEFAULT_SETTINGS
    };

    fn draw(width: u32, height: u32, threads: usize, steps: u32) -> Vec<[u8; 3]> {
        let size = Size {
            width: width.try_into().unwrap(),
            height: height.try_into().unwrap(),
        };

        let mut simulation = Simulation::with_threads(size, threads.try_into().unwrap(), SETTINGS);
        simulation.advance(steps);

        let mut pixels = vec![[0; 3]; simulation.width() * simulation.height()];
        simulation.render(pixels.as_flattened_mut());
        pixels
    }

    #[test]
    fn scene_is_centered() {
        let square = draw(SIDE, SIDE, 2, STEPS);
        assert!(square.contains(&[255; 3]), "the light isn't visible");

        for (width, height) in [(250, SIDE), (SIDE, 250), (101, SIDE)] {
            let left = (width - SIDE) / 2;
            let top = (height - SIDE) / 2;

            let cropped: Vec<[u8; 3]> = draw(width, height, 2, STEPS)
                .chunks(width as usize)
                .skip(top as usize)
                .take(SIDE as usize)
                .flat_map(|row| &row[left as usize..][..SIDE as usize])
                .copied()
                .collect();

            assert!(cropped == square, "{width}x{height} has a different scene");
        }
    }

    #[test]
    fn threads_do_not_change_the_result() {
        for (width, height) in [(60, 25), (25, 60), (50, 1), (1, 50), (1, 1), (20, 133), (10, 300)] {
            let expected = draw(width, height, 1, 100);

            for threads in [2, 3, 8] {
                assert!(
                    draw(width, height, threads, 100) == expected,
                    "{width}x{height} differs with {threads} threads"
                );
            }
        }
    }

    #[test]
    fn batches_do_not_change_the_result() {
        let size = Size {
            width: 30.try_into().unwrap(),
            height: 50.try_into().unwrap(),
        };

        let draw = |batches: &[u32]| {
            let mut simulation = Simulation::with_threads(size, 3.try_into().unwrap(), SETTINGS);

            for &steps in batches {
                simulation.advance(steps);
            }

            let mut pixels = vec![0; 30 * 50 * 3];
            simulation.render(&mut pixels);
            pixels
        };

        let expected = draw(&[1; 100]);

        for batches in [&[100][..], &[7, 93], &[8, 0, 16, 1, 75], &[3, 9, 17, 33, 38]] {
            assert!(draw(batches) == expected, "{batches:?}");
        }
    }
}
