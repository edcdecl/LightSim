//! What to simulate.

use std::f64::consts::TAU;
use std::num::NonZeroU32;

use clap::ValueEnum;

/// Mass where there's no object, before the color shift.
pub const CLEAR_MASS: f32 = 1.0;

/// What happens to light at the edges of the grid.
#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
pub enum Edge {
    /// It leaves and never comes back
    Bye,

    /// It comes back on the opposite edge
    Wrap,

    /// What the original version does: light that leaves on the right comes back on the left, one row further down, and the other
    /// way around. The top and bottom reflect it. It treated the picture as one long line of pixels, where the end of each row is
    /// next to the start of the one below
    Classic,

    /// It bounces back
    Reflect,
}
impl Edge {
    /// Whether the simulation can do this yet.
    #[must_use]
    pub fn is_supported(self) -> bool {
        match self {
            Self::Classic | Self::Reflect => true,
            Self::Bye | Self::Wrap => false,
        }
    }
}

/// How to simulate and draw a scene.
///
/// Waves grow without limit if [`CLEAR_MASS`] or the mass of an object is more than 2 with any of the color shifts added.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// The light source is driven for this many steps, then switched off.
    pub light_steps: u32,

    /// Steps per cycle of the light's wave.
    pub light_period: f64,

    /// How much each step's wave height adds to the exposed image.
    pub exposure: f32,

    /// Added to the mass for red, green and blue, so that objects bend each color differently.
    pub color_shifts: [f32; 3],

    pub edge: Edge,
}
impl Settings {
    /// The same as [`Settings::default`], but usable in constants.
    #[must_use]
    pub const fn const_default() -> Self {
        Self {
            light_steps: 300,
            light_period: TAU / 0.8,
            exposure: 0.0005,
            color_shifts: [0.06, 0.0, -0.06],
            edge: Edge::Reflect,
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
    pub const fn new(width: NonZeroU32, height: NonZeroU32) -> Self {
        Self { width, height }
    }

    /// # Panics
    ///
    /// Panics if the width or height is 0. [`Size::try_from_u32`] doesn't.
    #[must_use]
    pub const fn from_u32(width: u32, height: u32) -> Self {
        Self::try_from_u32(width, height).expect("the width and height can't be 0")
    }

    /// Returns `None` if the width or height is 0.
    #[must_use]
    pub const fn try_from_u32(width: u32, height: u32) -> Option<Self> {
        let (Some(width), Some(height)) = (NonZeroU32::new(width), NonZeroU32::new(height)) else {
            return None;
        };

        Some(Self::new(width, height))
    }

    #[must_use]
    pub const fn square(side: NonZeroU32) -> Self {
        Self::new(side, side)
    }

    /// Left, top and side of the largest square that fits in the middle.
    pub(super) fn square_in_the_middle(self) -> (usize, usize, usize) {
        let width = self.width.get() as usize;
        let height = self.height.get() as usize;
        let side = width.min(height);

        ((width - side) / 2, (height - side) / 2, side)
    }
}
