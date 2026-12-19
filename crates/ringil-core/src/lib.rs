//! Offline telemetry analysis. No control or actuator capability is exposed.

mod application;
mod domain;
mod gol;
mod obstacle;

pub use application::{ImuContract, Pipeline, ThermalContract};
pub use domain::{
    Continuity, Event, ImuEvent, ImuSample, ImuStamp, ImuVector, Reading,
    SampleError, State,
};
pub use gol::ObstacleContract;
pub use obstacle::{ObjectClass, Obstacle};

pub mod simulation;

fn source_hash(digest: [u8; 32]) -> anyhow::Result<String> {
    use std::fmt::Write;
    let mut hash = String::with_capacity(64);
    for byte in digest {
        write!(hash, "{byte:02x}")?;
    }
    Ok(hash)
}
