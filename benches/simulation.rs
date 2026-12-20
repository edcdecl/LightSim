//! Measures the two slow parts of the simulation. Each run is compared with the one before it:
//!
//! RUSTFLAGS="-C target-cpu=native" cargo bench

use std::hint::black_box;
use std::num::NonZeroUsize;
use std::thread;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use light_sim::{DEFAULT_SETTINGS, Light, Material, Object, Point, Scene, Shape, Simulation, Size};

/// Steps per frame, like the default of `--batch`.
const BATCH: u32 = 16;

/// The second one doesn't fit in the cache of most CPUs, so it's limited by the speed of the memory.
const SIZES: [(u32, u32); 2] = [(800, 800), (1920, 1080)];

type MakeScene = fn(Size) -> Scene;

/// The name of each scene, and what makes it.
const SCENES: [(&str, MakeScene); 2] = [("disc", disc), ("many circles", many_circles)];

fn disc(size: Size) -> Scene {
    Scene::with_disc(size, Material::GLASS)
}

/// Small pieces of glass everywhere, so that the mass changes every few pixels.
fn many_circles(size: Size) -> Scene {
    let mut objects = vec![];

    for y in (4..size.height.get()).step_by(8) {
        for x in (4..size.width.get()).step_by(8) {
            objects.push(Object {
                shape: Shape::circle(Point { x: x.into(), y: y.into() }, 2.5),
                material: Material::GLASS,
            });
        }
    }

    Scene::new(size, &objects, &[Light::default_for(size)]).unwrap()
}

/// Creates a simulation that's far enough for the light to be off and for waves to be everywhere.
fn start(scene: &Scene, threads: Option<NonZeroUsize>) -> Simulation {
    let mut simulation = match threads {
        Some(threads) => Simulation::with_threads(scene, threads, DEFAULT_SETTINGS),
        None => Simulation::new(scene, DEFAULT_SETTINGS),
    };

    simulation.advance(1000);
    simulation
}

/// Creates a simulation with a single thread that always stays on the same core. Some cores are faster than others, which makes
/// up to 12% difference from one run to the next.
fn start_on_one_core(scene: &Scene) -> Simulation {
    let create = || {
        // the first core is often busy with other things
        if let Some(&core) = core_affinity::get_core_ids().unwrap_or_default().get(4) {
            core_affinity::set_for_current(core);
        }

        start(scene, Some(NonZeroUsize::MIN))
    };

    // the simulation's thread stays on the core of the thread that creates it, so this doesn't affect anything else
    thread::scope(|scope| scope.spawn(create).join().unwrap())
}

/// One frame's worth of steps.
fn advance(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("advance");

    for (width, height) in SIZES {
        group.throughput(Throughput::Elements(u64::from(width) * u64::from(height) * u64::from(BATCH)));

        for (name, scene) in SCENES {
            let mut simulation = start(&scene(Size::from_u32(width, height)), None);

            group.bench_function(BenchmarkId::new(name, format!("{width}x{height}")), |bencher| {
                bencher.iter(|| simulation.advance(BATCH));
            });
        }
    }

    // as many rows as each of 16 threads gets at 800x800. This one can show small differences, because it doesn't depend on
    // other threads, or on which core it happens to run on
    let (width, height) = (800, 50);

    group.throughput(Throughput::Elements(u64::from(width) * u64::from(height) * u64::from(BATCH)));

    for (name, scene) in SCENES {
        let mut simulation = start_on_one_core(&scene(Size::from_u32(width, height)));

        group.bench_function(BenchmarkId::new(format!("{name}, one thread"), format!("{width}x{height}")), |bencher| {
            bencher.iter(|| simulation.advance(BATCH));
        });
    }
}

/// This also runs on one thread, where it's the easiest to see if the compiler stopped vectorizing it.
fn render(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("render");

    for (width, height) in SIZES {
        for (name, threads) in [("one thread", Some(NonZeroUsize::MIN)), ("all cores", None)] {
            let simulation = start(&disc(Size::from_u32(width, height)), threads);
            let mut pixels = vec![0; simulation.width() * simulation.height() * 3];

            group.throughput(Throughput::Elements(u64::from(width) * u64::from(height)));
            group.bench_function(BenchmarkId::new(name, format!("{width}x{height}")), |bencher| {
                bencher.iter(|| simulation.render(black_box(&mut pixels)));
            });
        }
    }
}

criterion_group!(benches, advance, render);
criterion_main!(benches);
