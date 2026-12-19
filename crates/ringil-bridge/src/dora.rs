//! The Dora timer bounds the evaluation rate independently of ROS arrival bursts.

use std::time::Instant;

use anyhow::{Result, bail};
use dora_node_api::{DoraNode, Event, MetadataParameters, Parameter};
use galadril_telemetry::{ConfigureTelemetry, TelemetryConfig};

use crate::{Pipeline, Reading, State, telemetry::DoraTrace};

pub fn run(mut latest: impl FnMut() -> Result<Option<Reading>>) -> Result<()> {
    let telemetry = TelemetryConfig::Library {
        name: "ringil.analysis",
        version: env!("CARGO_PKG_VERSION"),
    }
    .configure()?;
    let meter = telemetry.meter();
    let traces = DoraTrace::new(meter);
    let rejected = meter.u64_counter("ringil.observations.rejected").build();
    let elapsed = meter
        .f64_histogram("ringil.analysis.duration")
        .with_unit("s")
        .build();
    let mut pipeline = Pipeline::start(Pipeline::BUDGET)?;
    let owner = serde_json::to_string(pipeline.owner())?;
    let (mut node, mut events) = DoraNode::init_from_env_force()?;
    let mut previous = None;
    while let Some(event) = events.recv() {
        let input = match event {
            Event::Input { id, metadata, .. } if id.as_str() == "tick" => {
                metadata
            },
            Event::Stop(_) => break,
            Event::Error(_) | Event::NodeFailed { .. } => {
                bail!("Dora input failed")
            },
            _ => continue,
        };
        let span = traces.enter(
            &input.parameters,
            || tracing::info_span!(parent: None, "ringil.thermal.tick"),
        );
        let start = Instant::now();
        let (event, timestamp) = match latest().and_then(|sample| {
            sample
                .map(|r| {
                    let timestamp = i64::try_from(r.timestamp_ns())?;
                    Ok((pipeline.process(r)?, timestamp))
                })
                .transpose()
        }) {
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
        metadata.insert("gol_owner".into(), Parameter::String(owner.clone()));
        metadata.insert("timestamp_ns".into(), Parameter::Integer(timestamp));
        metadata.insert(
            "millicelsius".into(),
            Parameter::Integer(event.reading.millicelsius().into()),
        );
        metadata.insert(
            "source_sha256".into(),
            Parameter::String(pipeline.source_hash().into()),
        );
        DoraTrace::inject(&span, &mut metadata);
        node.send_output("thermal_state".into(), metadata, state)?;
    }
    Ok(())
}

/// Only the boot-relative observation time crosses the middleware boundary.
pub fn run_imu() -> Result<()> {
    use crate::{Continuity, ImuStamp};
    use dora_node_api::arrow_v59::array::{Array, UInt64Array};

    let telemetry = TelemetryConfig::Library {
        name: "ringil.imu",
        version: env!("CARGO_PKG_VERSION"),
    }
    .configure()?;
    let meter = telemetry.meter();
    let traces = DoraTrace::new(meter);
    let rejected = meter.u64_counter("ringil.imu.rejected").build();
    let gaps = meter.u64_counter("ringil.imu.gaps").build();
    let mut pipeline = Pipeline::start_imu(Pipeline::BUDGET)?;
    let owner = serde_json::to_string(pipeline.owner())?;
    let (mut node, mut events) = DoraNode::init_from_env_force()?;
    while let Some(event) = events.recv() {
        let (data, input) = match event {
            Event::Input { id, data, metadata }
                if id.as_str() == "imu_time_us" =>
            {
                (data.into_inner(), metadata)
            },
            Event::Stop(_) => break,
            Event::Error(_) | Event::NodeFailed { .. } => {
                bail!("Dora input failed")
            },
            _ => continue,
        };
        let span = traces.enter(
            &input.parameters,
            || tracing::info_span!(parent: None, "ringil.imu.observe"),
        );
        let Some(array) = data
            .as_any()
            .downcast_ref::<UInt64Array>()
            .filter(|array| array.len() == 1 && array.is_valid(0))
        else {
            rejected.add(1, &[]);
            tracing::warn!("invalid IMU timestamp layout");
            continue;
        };
        let time = array.value(0);
        let Ok(boot) = i64::try_from(time) else {
            rejected.add(1, &[]);
            tracing::warn!("IMU time exceeds Dora metadata range");
            continue;
        };
        let sample =
            ImuStamp::new(time).and_then(|stamp| pipeline.observe(stamp));
        let state = match sample {
            Ok(Continuity::First) => "First",
            Ok(Continuity::Continuous) => "Continuous",
            Ok(Continuity::Gap) => {
                gaps.add(1, &[]);
                tracing::warn!(boot_us = time, "IMU sample gap");
                "Gap"
            },
            Err(error) => {
                rejected.add(1, &[]);
                tracing::warn!(%error, "IMU timestamp rejected");
                continue;
            },
        };
        let mut metadata = MetadataParameters::default();
        metadata.insert("gol_owner".into(), Parameter::String(owner.clone()));
        metadata.insert("boot_us".into(), Parameter::Integer(boot));
        metadata.insert(
            "source_sha256".into(),
            Parameter::String(pipeline.source_hash().into()),
        );
        DoraTrace::inject(&span, &mut metadata);
        node.send_output("continuity".into(), metadata, state)?;
    }
    Ok(())
}
