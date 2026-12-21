#![warn(clippy::pedantic)]
//! Simulates light as waves that pass through a glass disc.

pub use self::simulation::Simulation;
pub use self::simulation::schedule::{Action, BandAssignment, MAX_PASS_STEPS, Pass, Schedule};
pub use self::simulation::light::Light;
pub use self::simulation::scene::{Scene, SceneError};
pub use self::simulation::object::{Material, Object, Point, Shape};
pub use self::simulation::settings::{CLEAR_MASS, DEFAULT_SETTINGS, Edge, Settings, Size};
pub use self::simulation::state::{ChannelState, SimulationState, StateError};

mod simulation;
