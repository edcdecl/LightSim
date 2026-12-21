//! Everything that changes while simulating, so that a simulation can be continued later.

use super::settings::Size;

/// Everything that changes while simulating, for the whole grid and without anything about bands or threads, so it can be
/// continued with any number of threads.
///
/// The scene isn't part of it. To continue a simulation, give [`crate::Simulation::from_state`] the same scene as before. A
/// different scene works too, and the waves just continue as they are, but whether that makes sense is up to the caller.
#[derive(Clone, PartialEq)]
pub struct SimulationState {
    pub size: Size,

    /// Steps simulated so far. The light source depends on it.
    pub steps: u64,

    /// For red, green and blue.
    pub channels: [ChannelState; 3],
}
impl SimulationState {
    /// A state of this size with no waves and no light, before the first step.
    #[must_use]
    pub fn empty(size: Size) -> Self {
        let pixels = size.width.get() as usize * size.height.get() as usize;
        let zeros = || vec![0.0; pixels].into_boxed_slice();

        Self {
            size,
            steps: 0,
            channels: [(); 3].map(|()| ChannelState { heights: zeros(), velocities: zeros(), light: zeros() }),
        }
    }

    /// Checks that it can be used for a scene of this size.
    pub(super) fn check(&self, scene_size: Size) -> Result<(), StateError> {
        if self.size != scene_size {
            return Err(StateError::DifferentSize { saved: self.size, scene: scene_size });
        }

        let pixels = self.size.width.get() as usize * self.size.height.get() as usize;
        for channel in &self.channels {
            for array in [&channel.heights, &channel.velocities, &channel.light] {
                if array.len() != pixels {
                    return Err(StateError::WrongLength);
                }
            }
        }

        Ok(())
    }
}

/// Everything about one color that changes while simulating. Each has one value for each pixel, row by row from the top.
#[derive(Clone, PartialEq)]
pub struct ChannelState {
    pub heights: Box<[f32]>,
    pub velocities: Box<[f32]>,

    /// The light added up so far, which is what's drawn.
    pub light: Box<[f32]>,
}

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum StateError {
    #[error(
        "the saved simulation is {}x{}, but the picture is {}x{}",
        saved.width, saved.height, scene.width, scene.height
    )]
    DifferentSize { saved: Size, scene: Size },

    #[error("the saved simulation doesn't have one value for each pixel")]
    WrongLength,
}
