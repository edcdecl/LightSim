//! What to simulate.

use std::f64::consts::TAU;
use std::num::NonZeroU32;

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
