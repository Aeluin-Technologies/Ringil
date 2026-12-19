//! Offline telemetry analysis. No control or actuator capability is exposed.

mod application;
mod domain;
mod gol;

pub use application::{ImuPipeline, Pipeline};
pub use domain::{Continuity, Event, ImuStamp, Reading, State};

pub mod dora;
pub mod ros;
pub mod simulation;
pub mod telemetry;
