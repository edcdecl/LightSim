//! The grid is divided into bands of rows, one for each thread. Each has copies of the rows around it, so that it can run
//! several steps before the threads have to wait for each other and update the copies.

use std::array;
use std::f64::consts::TAU;
use std::num::NonZeroUsize;

use rayon::{ThreadPool, ThreadPoolBuilder, prelude::*};
use spin::{Barrier, Mutex, RwLock};

use self::band::{Band, Edges};
use self::scene::Scene;
use self::schedule::{MAX_PASS_STEPS, Schedule};
use self::settings::Settings;
use self::state::{SimulationState, StateError};

mod band;
mod draw;
pub mod light;
mod mass;
pub mod object;
pub mod scene;
pub(crate) mod schedule;
pub mod settings;
pub(crate) mod state;
mod waves;

const LIGHT_AMPLITUDE: f32 = 12.0;

pub struct Simulation {
    settings: Settings,

    width: usize,
    height: usize,

    /// One per thread.
    bands: Box<[Mutex<Band>]>,

    /// Two sets for each band, used on alternating passes: while one is being written for the next pass,
    /// neighbors may still be reading the other.
    edges: Box<[[RwLock<Edges>; 2]]>,

    schedule: Schedule,

    pool: ThreadPool,

    steps: u64,
}
impl Simulation {
    /// Creates a simulation that uses one thread for each physical core.
    ///
    /// # Panics
    ///
    /// Panics if the threads can't be started, or if the edge isn't supported yet.
    #[must_use]
    pub fn new(scene: &Scene, settings: Settings) -> Self {
        Self::with_threads(scene, Self::default_threads(), settings)
    }

    /// One thread for each physical core, which is what [`Simulation::new`] uses.
    #[must_use]
    pub fn default_threads() -> NonZeroUsize {
        NonZeroUsize::new(num_cpus::get_physical()).unwrap_or(NonZeroUsize::MIN)
    }

    /// Like [`Simulation::new`], but with at most this many threads. The result is the same for any number.
    ///
    /// Threads wait for each other by spinning, so using more than there are CPUs is very slow.
    ///
    /// # Panics
    ///
    /// Panics if the threads can't be started, or if the edge isn't supported yet.
    #[must_use]
    pub fn with_threads(scene: &Scene, threads: NonZeroUsize, settings: Settings) -> Self {
        Self::with_schedule(scene, Schedule::new(scene.size(), threads), settings)
    }

    /// Like [`Simulation::new`], but with a schedule that was chosen in advance. The result is the same for any schedule.
    ///
    /// # Panics
    ///
    /// Panics if the schedule is for a different size, if the threads can't be started, or if the edge isn't supported yet.
    #[must_use]
    pub fn with_schedule(scene: &Scene, schedule: Schedule, settings: Settings) -> Self {
        assert!(settings.edge.is_supported(), "{:?} isn't supported yet", settings.edge);
        assert_eq!(schedule.size(), scene.size(), "the schedule is for a different size");

        let (width, height) = (scene.width(), scene.height());

        let bands: Box<[_]> = schedule.bands().iter()
            .map(|assignment| Band::new(scene, assignment.clone(), settings.color_shifts))
            .collect();

        let edges = bands
            .iter()
            .map(|band| [(); 2].map(|()| RwLock::new(band.new_edges())))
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
            bands: bands.into_iter().map(Mutex::new).collect(),
            edges,
            schedule,
            pool,
            steps: 0,
        }
    }

    /// Continues a simulation from a state that [`Simulation::into_state`] returned, with a schedule that was chosen in
    /// advance. The schedule can be for a different number of threads than before.
    ///
    /// The scene isn't part of the state, so it's up to the caller to give the same one as before.
    ///
    /// # Errors
    ///
    /// Fails if the state is for a different size than the scene, or doesn't have one value for each pixel.
    ///
    /// # Panics
    ///
    /// Panics like [`Simulation::with_schedule`].
    pub fn from_state(scene: &Scene, schedule: Schedule, settings: Settings, state: &SimulationState) -> Result<Self, StateError> {
        state.check(scene.size())?;

        let mut simulation = Self::with_schedule(scene, schedule, settings);

        for band in &mut simulation.bands {
            band.get_mut().load(state);
        }

        simulation.steps = state.steps;

        Ok(simulation)
    }

    /// Ends the simulation, and returns everything that's needed to continue it with [`Simulation::from_state`].
    #[must_use]
    pub fn into_state(self) -> SimulationState {
        let mut state = SimulationState::empty(self.schedule.size());
        state.steps = self.steps;

        for band in &self.bands {
            band.lock().save(&mut state);
        }

        state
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
        let mut band = self.bands[index].lock();

        for pass in self.schedule.passes(steps) {
            let edge_set = pass.index % 2;

            band.share(&mut self.edges[index][edge_set].write());

            // every band's edges have to be written before any are read
            barrier.wait();

            let assignment = &self.schedule.bands()[index];

            if let Some(above) = assignment.band_above() {
                band.update_above(&self.edges[above][edge_set].read());
            }

            if let Some(below) = assignment.band_below() {
                band.update_below(&self.edges[below][edge_set].read());
            }

            let first_step = self.steps + u64::from(pass.first_step);
            let light_heights: [_; MAX_PASS_STEPS] = array::from_fn(|i| self.light_height(first_step + i as u64));

            band.advance(pass, &light_heights[..pass.steps], self.settings.exposure, self.settings.edge);
        }
    }

    /// How high the light source is, or `None` once it's off.
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
    fn light_height(&self, step: u64) -> Option<f32> {
        if step >= u64::from(self.settings.light_steps) {
            return None;
        }

        let angle = step as f64 * TAU / self.settings.light_period;

        Some(angle.sin() as f32 * LIGHT_AMPLITUDE)
    }

    /// Draws the light accumulated so far as red, green and blue bytes for each pixel, row by row from
    /// the top.
    ///
    /// # Panics
    ///
    /// Panics if `pixels` isn't exactly `width * height * 3` bytes long.
    pub fn render(&self, pixels: &mut [u8]) {
        assert_eq!(pixels.len(), self.width * self.height * 3, "wrong number of bytes");

        self.pool.install(|| {
            pixels
                .par_chunks_mut(self.schedule.band_rows() * self.width * 3)
                .zip(self.bands.par_iter())
                .for_each(|(pixels, band)| draw::draw(pixels, &band.lock()));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::light::Light;
    use super::object::{Material, Object, Point, Shape};
    use super::settings::{DEFAULT_SETTINGS, Edge, Size};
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
        draw_scene(&Scene::with_disc(Size::from_u32(width, height), Material::GLASS), threads, steps)
    }

    fn draw_scene(scene: &Scene, threads: usize, steps: u32) -> Vec<[u8; 3]> {
        draw_with(SETTINGS, scene, threads, steps)
    }

    fn draw_with(settings: Settings, scene: &Scene, threads: usize, steps: u32) -> Vec<[u8; 3]> {
        let mut simulation = Simulation::with_threads(scene, threads.try_into().unwrap(), settings);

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
        let scene = Scene::with_disc(Size::from_u32(30, 50), Material::GLASS);

        let draw = |batches: &[u32]| {
            let mut simulation = Simulation::with_threads(&scene, 3.try_into().unwrap(), SETTINGS);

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

    /// A wall below the light that goes all the way from the left to the right.
    fn wall(absorption: [f32; 3]) -> Object {
        Object {
            shape: Shape::rectangle(Point { x: 50.0, y: 45.0 }, 200.0, 10.0),
            material: Material {
                absorption,
                ..Material::CLEAR
            },
        }
    }

    /// The sum of each color behind the wall.
    fn light_behind(objects: &[Object]) -> [u32; 3] {
        let scene = Scene::new(Size::from_u32(SIDE, SIDE), objects, &[Light::default_for(Size::from_u32(SIDE, SIDE))]).unwrap();
        let mut sums = [0; 3];

        for pixel in &draw_scene(&scene, 3, 150)[50 * SIDE as usize..] {
            for (sum, &color) in sums.iter_mut().zip(pixel) {
                *sum += u32::from(color);
            }
        }

        sums
    }

    #[test]
    fn direction_of_the_light_does_not_matter() {
        let draw = |from: [f64; 2], to: [f64; 2]| {
            let [from, to] = [from, to].map(|[x, y]| Point { x, y });
            let scene = Scene::new(Size::from_u32(SIDE, SIDE), &[], &[Light { from, to }]).unwrap();

            draw_scene(&scene, 3, 35)
        };

        let flat = draw([40.0, 45.0], [60.0, 45.0]);
        let upright = draw([45.0, 60.0], [45.0, 40.0]);
        assert!(flat.iter().any(|pixel| pixel[0] > 200));

        for row in 0..SIDE as usize {
            for column in 0..SIDE as usize {
                let a = flat[row * SIDE as usize + column];
                let b = upright[column * SIDE as usize + row];

                // neighbors are added up in a different order
                assert!(a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 1), "{row} {column}: {a:?} {b:?}");
            }
        }
    }

    /// Nothing gets through a perfect mirror, so a grid has to look the same as one that's wider, with mirrors next to it.
    #[test]
    fn sides_reflect() {
        const HEIGHT: u32 = 40;
        const MIRROR_WIDTH: u32 = 2;

        // narrow grids are completely white with more than this
        let settings = Settings {
            exposure: 0.001,
            ..DEFAULT_SETTINGS
        };

        let mirror = |x: u32| Object {
            shape: Shape::rectangle(Point { x: x.into(), y: 20.0 }, MIRROR_WIDTH.into(), 100.0),
            material: Material {
                absorption: [1.0; 3],
                ..Material::CLEAR
            },
        };

        // one at each side
        let lights = |width: u32, left: u32| {
            [(0, 5.0), (width - 1, 30.0)].map(|(x, y)| Light::point(Point { x: (left + x).into(), y }))
        };

        for width in [1, 2, 3, 4, 9, 33] {
            let scene = Scene::new(Size::from_u32(width, HEIGHT), &[], &lights(width, 0)).unwrap();

            let wide = MIRROR_WIDTH + width + MIRROR_WIDTH;
            let mirrors = [mirror(MIRROR_WIDTH / 2), mirror(wide - MIRROR_WIDTH / 2)];
            let wide_scene = Scene::new(Size::from_u32(wide, HEIGHT), &mirrors, &lights(width, MIRROR_WIDTH)).unwrap();

            let expected: Vec<[u8; 3]> = draw_with(settings, &wide_scene, 1, 100)
                .chunks(wide as usize)
                .flat_map(|row| &row[MIRROR_WIDTH as usize..][..width as usize])
                .copied()
                .collect();

            for threads in [1, 3] {
                assert!(draw_with(settings, &scene, threads, 100) == expected, "{width} wide, {threads} threads");
            }

            let classic = Settings {
                edge: Edge::Classic,
                ..settings
            };

            assert!(draw_with(classic, &scene, 1, 100) != expected, "{width} wide looks the same with the classic edge");
        }
    }

    /// Light on the left of a wall can only get to the right around the sides.
    #[test]
    fn classic_edge_goes_around_walls() {
        let wall = Object {
            shape: Shape::rectangle(Point { x: 50.0, y: 50.0 }, 10.0, 200.0),
            material: Material {
                absorption: [1.0; 3],
                ..Material::CLEAR
            },
        };

        let light = Light::point(Point { x: 5.0, y: 50.0 });
        let scene = Scene::new(Size::from_u32(SIDE, SIDE), &[wall], &[light]).unwrap();

        let is_dark_on_the_right = |edge: Edge| {
            let settings = Settings { edge, ..SETTINGS };

            draw_with(settings, &scene, 3, 100)
                .chunks(SIDE as usize)
                .all(|row| row[55..].iter().all(|pixel| *pixel == [0; 3]))
        };

        assert!(is_dark_on_the_right(Edge::Reflect));
        assert!(!is_dark_on_the_right(Edge::Classic));
    }

    #[test]
    fn walls_stop_light() {
        let open = light_behind(&[]);
        assert!(open.iter().all(|&sum| sum > 100_000), "{open:?}");

        assert_eq!(light_behind(&[wall([1.0; 3])]), [0; 3], "a mirror lets nothing through");

        let [red, green, blue] = light_behind(&[wall([0.3; 3])]);
        assert!(red.max(green).max(blue) < open[0] / 10, "{red} {green} {blue} of {open:?}");
    }

    #[test]
    fn colors_are_absorbed_separately() {
        let open = light_behind(&[]);
        let [red, green, blue] = light_behind(&[wall([0.0, 0.3, 0.3])]);

        assert_eq!(red, open[0]);
        assert!(green.max(blue) < red / 10, "{red} {green} {blue}");
    }

    /// The upper rows have too many different masses for a palette, and the others don't.
    #[test]
    fn many_masses_do_not_change_with_threads() {
        let objects: Vec<_> = (0..12_u8)
            .map(|i| Object {
                shape: Shape::rectangle(Point { x: 5.0 + f64::from(i) * 8.0, y: 20.0 }, 8.0, 40.0),
                material: Material {
                    mass: 0.6 + f32::from(i) * 0.05,
                    ..Material::GLASS
                },
            })
            .collect();

        let scene = Scene::new(Size::from_u32(SIDE, SIDE), &objects, &[Light::default_for(Size::from_u32(SIDE, SIDE))]).unwrap();
        let expected = draw_scene(&scene, 1, 200);

        for threads in [2, 3, 7, 16] {
            assert!(draw_scene(&scene, threads, 200) == expected, "{threads} threads");
        }
    }

    /// A scene with glass and something that absorbs light, and lights that cross several bands.
    fn busy_scene() -> Scene {
        let objects = [
            wall([0.1, 0.0, 1.0]),
            Object {
                shape: Shape::circle(Point { x: 50.0, y: 75.0 }, 20.0),
                material: Material::GLASS,
            },
        ];

        let light = Light {
            from: Point { x: 70.0, y: 5.0 },
            to: Point { x: 95.0, y: 90.0 },
        };

        Scene::new(Size::from_u32(SIDE, SIDE), &objects, &[Light::default_for(Size::from_u32(SIDE, SIDE)), light]).unwrap()
    }

    fn render(simulation: &Simulation) -> Vec<u8> {
        let mut pixels = vec![0; simulation.width() * simulation.height() * 3];
        simulation.render(&mut pixels);
        pixels
    }

    /// The light turns off in the middle of the second part, and passes don't line up with where it was split.
    #[test]
    fn resumed_run_matches_an_uninterrupted_one() {
        let scene = busy_scene();
        let settings = Settings { light_steps: 160, ..SETTINGS };
        let threads = |threads: usize| NonZeroUsize::new(threads).unwrap();

        let mut uninterrupted = Simulation::with_threads(&scene, threads(3), settings);
        uninterrupted.advance(130);
        uninterrupted.advance(77);
        let expected = render(&uninterrupted);

        for (before, after) in [(1, 3), (3, 1), (7, 2), (16, 16), (2, 13)] {
            let mut first = Simulation::with_threads(&scene, threads(before), settings);
            first.advance(130);
            let picture_when_saved = render(&first);

            let state = first.into_state();
            let schedule = Schedule::new(scene.size(), threads(after));
            let mut resumed = Simulation::from_state(&scene, schedule, settings, &state).unwrap();

            assert_eq!(resumed.steps(), 130);
            assert!(render(&resumed) == picture_when_saved, "{before} then {after} threads, before continuing");

            resumed.advance(77);
            assert!(render(&resumed) == expected, "{before} then {after} threads");
        }
    }

    #[test]
    fn state_comes_back_unchanged() {
        let scene = busy_scene();
        let mut simulation = Simulation::with_threads(&scene, NonZeroUsize::new(3).unwrap(), SETTINGS);
        simulation.advance(90);

        let state = simulation.into_state();

        for threads in [1, 4, 9] {
            let schedule = Schedule::new(scene.size(), NonZeroUsize::new(threads).unwrap());
            let again = Simulation::from_state(&scene, schedule, SETTINGS, &state).unwrap().into_state();

            assert!(again == state, "{threads} threads");
        }
    }

    #[test]
    fn state_of_another_size_is_an_error() {
        let scene = busy_scene();
        let state = SimulationState::empty(Size::from_u32(SIDE, SIDE + 1));
        let schedule = Schedule::new(scene.size(), NonZeroUsize::MIN);

        let error = Simulation::from_state(&scene, schedule, SETTINGS, &state).err();
        assert_eq!(error, Some(StateError::DifferentSize { saved: state.size, scene: scene.size() }));

        let mut short = SimulationState::empty(scene.size());
        short.channels[2].light = vec![0.0; 7].into();
        let schedule = Schedule::new(scene.size(), NonZeroUsize::MIN);
        assert_eq!(Simulation::from_state(&scene, schedule, SETTINGS, &short).err(), Some(StateError::WrongLength));
    }

    #[test]
    fn threads_do_not_change_objects() {
        let mut objects = vec![wall([0.1, 0.0, 1.0])];

        objects.push(Object {
            shape: Shape::circle(Point { x: 50.0, y: 75.0 }, 20.0),
            material: Material::GLASS,
        });

        // this one crosses several bands, and the wall
        let light = Light {
            from: Point { x: 70.0, y: 5.0 },
            to: Point { x: 95.0, y: 90.0 },
        };

        let scene = Scene::new(Size::from_u32(SIDE, SIDE), &objects, &[Light::default_for(Size::from_u32(SIDE, SIDE)), light]).unwrap();
        let expected = draw_scene(&scene, 1, 200);

        for threads in [2, 3, 7, 16] {
            assert!(draw_scene(&scene, threads, 200) == expected, "{threads} threads");
        }
    }
}
