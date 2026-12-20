#![warn(clippy::pedantic)]

use std::array;
use std::f64::consts::TAU;
use std::num::{NonZeroU32, NonZeroUsize};
use std::ops::Range;

use rayon::{ThreadPool, ThreadPoolBuilder, prelude::*};
use spin::{Barrier, Mutex, RwLock};

const LIGHT_AMPLITUDE: f32 = 12.0;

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

/// Pulls each pixel toward the average of its neighbors.
fn accelerate_waves(velocity: &mut [f32], mass: &[f32], padded_height: &[f32], width: usize) {
    let len = velocity.len();

    // equal lengths let the compiler drop the bounds checks and vectorize the loop
    let mass = &mass[..len];
    let height = &padded_height[width..][..len];
    let left = &padded_height[width - 1..][..len];
    let right = &padded_height[width + 1..][..len];
    let upper = &padded_height[..][..len];
    let lower = &padded_height[2 * width..][..len];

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

/// Represents a color channel (red, green, blue) of one band.
struct Channel {
    /// Has an extra row before and after the band so every pixel has four neighbors. These hold copies of the
    /// neighboring bands' rows, or zeros at the top and bottom of the grid.
    padded_height: Box<[f32]>,
    velocity: Box<[f32]>,
    accumulated_light: Box<[f32]>,
    mass: Box<[f32]>,
}
impl Channel {
    fn new(width: usize, glass: &[bool], glass_mass: f32, color_shift: f32) -> Self {
        let pixel_count = glass.len();
        Self {
            padded_height: vec![0.0; pixel_count + 2 * width].into(),
            velocity: vec![0.0; pixel_count].into(),
            accumulated_light: vec![0.0; pixel_count].into(),
            mass: glass
                .iter()
                .map(|&is_glass| if is_glass { glass_mass } else { CLEAR_MASS } + color_shift)
                .collect(),
        }
    }

    fn move_waves(&mut self, width: usize, exposure: f32) {
        let len = self.velocity.len();

        move_waves(
            &mut self.padded_height[width..width + len],
            &mut self.accumulated_light,
            &self.velocity,
            exposure,
        );
    }

    fn accelerate_waves(&mut self, width: usize) {
        accelerate_waves(&mut self.velocity, &self.mass, &self.padded_height, width);
    }
}

/// A horizontal slice of the grid.
struct Band {
    glass: Box<[bool]>,

    channels: [Channel; 3],

    /// Where the light source is in `padded_height`, if it's in this band.
    light: Option<Range<usize>>,
}

/// Copies of a band's first and last rows for its neighbors to read.
struct Edges {
    first_rows: [Box<[f32]>; 3],
    last_rows: [Box<[f32]>; 3],
}
impl Edges {
    fn new(width: usize) -> Self {
        let rows = || [(); 3].map(|()| vec![0.0; width].into());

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

    /// Two sets for each band, used on alternating steps: while one is being written for the next step,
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
        let light_start = (top + scene / 5) * width + left + scene / 5;

        // a sixth of the scene, rounded to nearest, plus one
        let light_len = (scene + 3) / 6 + 1;

        let band_len = height.div_ceil(threads.get()) * width;

        let bands: Box<[_]> = glass
            .chunks(band_len)
            .enumerate()
            .map(|(index, glass)| {
                let band_start = index * band_len;

                let light = (band_start..band_start + glass.len())
                    .contains(&light_start)
                    .then(|| {
                        let start = width + light_start - band_start;
                        start..start + light_len
                    });

                Mutex::new(Band {
                    glass: glass.into(),
                    channels: settings
                        .color_shifts
                        .map(|shift| Channel::new(width, glass, settings.glass_mass, shift)),
                    light,
                })
            })
            .collect();

        let edges = bands
            .iter()
            .map(|_| [(); 2].map(|()| RwLock::new(Edges::new(width))))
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

    /// Advances one band, in lockstep with the threads advancing the others.
    fn advance_band(&self, index: usize, steps: u32, barrier: &Barrier) {
        let width = self.width;
        let settings = self.settings;

        let mut band = self.bands[index].lock();
        let Band { channels, light, .. } = &mut *band;

        for step in self.steps..self.steps + u64::from(steps) {
            let edge_set = usize::from(step % 2 == 1);

            if let Some(light) = light
                && step < u64::from(settings.light_steps)
            {
                #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
                let light_height = (step as f64 * TAU / settings.light_period).sin() as f32 * LIGHT_AMPLITUDE;

                for channel in &mut *channels {
                    channel.padded_height[light.clone()].fill(light_height);
                }
            }

            {
                let mut edges = self.edges[index][edge_set].write();

                for (color, channel) in channels.iter_mut().enumerate() {
                    channel.move_waves(width, settings.exposure);

                    let height = &channel.padded_height;
                    let last_row = height.len() - 2 * width;
                    edges.first_rows[color].copy_from_slice(&height[width..2 * width]);
                    edges.last_rows[color].copy_from_slice(&height[last_row..last_row + width]);
                }
            }

            // every band's edges have to be written before any are read
            barrier.wait();

            if index > 0 {
                let above = self.edges[index - 1][edge_set].read();

                for (channel, row) in channels.iter_mut().zip(&above.last_rows) {
                    channel.padded_height[..width].copy_from_slice(row);
                }
            }

            if let Some(below) = self.edges.get(index + 1) {
                let below = below[edge_set].read();

                for (channel, row) in channels.iter_mut().zip(&below.first_rows) {
                    let start = channel.padded_height.len() - width;
                    channel.padded_height[start..].copy_from_slice(row);
                }
            }

            for channel in &mut *channels {
                channel.accelerate_waves(width);
            }
        }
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
        for (width, height) in [(60, 25), (25, 60), (50, 1), (1, 50), (1, 1)] {
            let expected = draw(width, height, 1, 100);

            for threads in [2, 3, 8] {
                assert!(
                    draw(width, height, threads, 100) == expected,
                    "{width}x{height} differs with {threads} threads"
                );
            }
        }
    }
}
