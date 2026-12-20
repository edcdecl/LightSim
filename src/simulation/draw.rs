//! Turns light into pixels.

use std::array;

use super::band::Band;

/// Pixels drawn at a time, enough to fill several SIMD registers.
const BLOCK_LEN: usize = 32;

/// Converts one color of `N` pixels to bytes. `tint` is added to each.
///
/// The compiler only vectorizes this well as separate plain loops, without `round() as u8` or `map` on the arrays. Check
/// the speed of [`crate::Simulation::render`] after changing it.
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

/// Draws the light of one band as red, green and blue bytes for each pixel.
pub fn draw(pixels: &mut [u8], band: &Band, glass_tint: f32) {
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
}
