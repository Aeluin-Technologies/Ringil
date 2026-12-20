//! Offline telemetry analysis. No control or actuator capability is exposed.

pub mod deployment;

#[cfg(feature = "phase-one")]
mod application;
#[cfg(feature = "phase-one")]
mod domain;
mod gol;
#[cfg(feature = "phase-one")]
mod obstacle;

#[cfg(feature = "phase-one")]
pub use application::{ImuContract, Pipeline, ThermalContract};
#[cfg(feature = "phase-one")]
pub use domain::{
    Continuity, Event, ImuEvent, ImuSample, ImuStamp, ImuVector, Reading,
    SampleError, State,
};
#[cfg(feature = "phase-one")]
pub use gol::ObstacleContract;
#[cfg(feature = "phase-one")]
pub use obstacle::{ObjectClass, Obstacle};

#[cfg(feature = "phase-one")]
pub mod simulation;

#[cfg(feature = "phase-one")]
fn source_hash(digest: [u8; 32]) -> anyhow::Result<String> {
    use std::fmt::Write;
    let mut hash = String::with_capacity(64);
    for byte in digest {
        write!(hash, "{byte:02x}")?;
    }
    Ok(hash)
}
