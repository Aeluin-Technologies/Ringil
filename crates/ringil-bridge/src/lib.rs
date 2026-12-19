//! Offline telemetry analysis. No control or actuator capability is exposed.

mod application;
mod domain;
mod gol;

pub use application::Pipeline;
pub use domain::{Event, Reading, State};

pub mod dora;
pub mod ros;
pub mod simulation;
