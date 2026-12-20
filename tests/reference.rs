//! Compares the simulation with an image drawn by the original C++ version.
//!
//! This doesn't run with the other tests. To run it: `cargo test --test reference`

use std::io::Cursor;
use std::num::NonZeroU32;

use light_sim::{DEFAULT_SETTINGS, Edge, Material, Scene, Settings, Simulation, Size};

const SIZE: Size = Size::square(NonZeroU32::new(200).unwrap());

/// The light has been off for a while by now.
const STEPS: u32 = 464;

const SETTINGS: Settings = Settings {
    edge: Edge::Classic,
    ..DEFAULT_SETTINGS
};

#[test]
fn matches_cpp_version() {
    let mut reader = png::Decoder::new(Cursor::new(include_bytes!("reference.png")))
        .read_info()
        .unwrap();

    let mut expected = vec![0; reader.output_buffer_size().unwrap()];

    reader.next_frame(&mut expected).unwrap();

    let mut simulation = Simulation::new(&Scene::with_disc(SIZE, Material::GLASS), SETTINGS);

    simulation.advance(STEPS);

    let mut actual = vec![0; expected.len()];
    simulation.render(&mut actual);

    // rounding can differ between compilers and CPUs
    let worst = actual.iter().zip(&expected).map(|(a, b)| a.abs_diff(*b)).max();

    assert!(worst <= Some(1), "a color is off by {worst:?}");
}
