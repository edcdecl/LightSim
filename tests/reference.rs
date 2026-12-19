//! Compares the simulation with an image drawn by the original C++ version.
//!
//! This doesn't run with the other tests. To run it: `cargo test --test reference`

use std::io::Cursor;
use std::num::NonZeroU32;

use light_sim::{DEFAULT_SETTINGS, Simulation, Size};

const SIZE: Size = Size::square(NonZeroU32::new(200).unwrap());

/// The light has been off for a while by now.
const STEPS: u32 = 464;

#[test]
fn matches_cpp_version() {
    let mut reader = png::Decoder::new(Cursor::new(include_bytes!("reference.png")))
        .read_info()
        .unwrap();

    let mut expected = vec![0; reader.output_buffer_size().unwrap()];

    reader.next_frame(&mut expected).unwrap();

    let mut simulation = Simulation::new(SIZE, DEFAULT_SETTINGS);

    simulation.advance(STEPS);

    let mut pixels = vec![0; simulation.width() * simulation.height()];

    simulation.render(&mut pixels);

    let actual: Vec<u8> = pixels
        .iter()
        .flat_map(|pixel| {
            let [_, red, green, blue] = pixel.to_be_bytes();
            [red, green, blue]
        })
        .collect();

    assert_eq!(actual.len(), expected.len());

    // rounding can differ between compilers and CPUs
    let worst = actual.iter().zip(&expected).map(|(a, b)| a.abs_diff(*b)).max();

    assert!(worst <= Some(1), "a color is off by {worst:?}");
}
