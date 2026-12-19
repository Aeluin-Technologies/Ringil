//! The Dora timer bounds the evaluation rate independently of ROS arrival bursts.

use std::time::Instant;

use anyhow::{Result, bail};
use dora_node_api::{DoraNode, Event, MetadataParameters, Parameter};
use galadril_telemetry::{ConfigureTelemetry, TelemetryConfig};

use crate::{Pipeline, Reading, State};

pub fn run(mut latest: impl FnMut() -> Result<Option<Reading>>) -> Result<()> {
    let telemetry = TelemetryConfig::Library {
        name: "ringil.analysis",
        version: env!("CARGO_PKG_VERSION"),
    }
    .configure()?;
    let meter = telemetry.meter();
    let rejected = meter.u64_counter("ringil.observations.rejected").build();
    let elapsed = meter
        .f64_histogram("ringil.analysis.duration")
        .with_unit("s")
        .build();
    let mut pipeline = Pipeline::start(Pipeline::BUDGET)?;
    let (mut node, mut events) = DoraNode::init_from_env_force()?;
    let mut previous = None;
    while let Some(event) = events.recv() {
        match event {
            Event::Input { id, .. } if id.as_str() == "tick" => {},
            Event::Stop(_) => break,
            Event::Error(_) | Event::NodeFailed { .. } => {
                bail!("Dora input failed")
            },
            _ => continue,
        }
        let start = Instant::now();
        let event = match latest()
            .and_then(|sample| sample.map(|r| pipeline.process(r)).transpose())
        {
            Ok(Some(event)) => event,
            Ok(None) => continue,
            Err(error) => {
                rejected.add(1, &[]);
                tracing::warn!(%error, "observation rejected");
                continue;
            },
        };
        elapsed.record(start.elapsed().as_secs_f64(), &[]);
        let state = match event.state {
            State::Cold => "Cold",
            State::Hot => "Hot",
            State::Nominal => "Nominal",
        };
        if previous != Some(event.state) {
            tracing::info!(state, "thermal state changed");
            previous = Some(event.state);
        }
        let mut metadata = MetadataParameters::default();
        metadata.insert(
            "timestamp_ns".into(),
            Parameter::Integer(event.reading.timestamp_ns().try_into()?),
        );
        metadata.insert(
            "millicelsius".into(),
            Parameter::Integer(event.reading.millicelsius().into()),
        );
        metadata.insert(
            "source_sha256".into(),
            Parameter::String(pipeline.source_hash().into()),
        );
        node.send_output("thermal_state".into(), metadata, state)?;
    }
    Ok(())
}
