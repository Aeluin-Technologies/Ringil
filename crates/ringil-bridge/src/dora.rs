//! The Dora timer bounds the evaluation rate independently of ROS arrival bursts.

use std::time::Instant;

use anyhow::{Result, bail};
use dora_node_api::{DoraNode, Event, Parameter};
use galadril_telemetry::{ConfigureTelemetry, TelemetryConfig};

use ringil_core::{Pipeline, Reading, State};
use ringil_dora::{Provenance, telemetry::DoraTrace};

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
    let queue_age = meter
        .f64_histogram("ringil.thermal.queue_age")
        .with_unit("s")
        .build();
    let mut pipeline = Pipeline::start(Pipeline::BUDGET)?;
    let constraint =
        dora_node_api::serde_json::to_string(pipeline.ingress_owner())?;
    let provenance =
        Provenance::new(pipeline.owner(), pipeline.source_hash())?;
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
                    queue_age.record(
                        std::time::Duration::from_nanos(r.queue_age_ns())
                            .as_secs_f64(),
                        &[],
                    );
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
        let mut metadata = provenance.metadata(&span);
        metadata.insert("timestamp_ns".into(), Parameter::Integer(timestamp));
        metadata.insert(
            "constraint_owner".into(),
            Parameter::String(constraint.clone()),
        );
        metadata.insert(
            "queue_age_ns".into(),
            Parameter::Integer(event.reading.queue_age_ns().try_into()?),
        );
        metadata.insert(
            "millicelsius".into(),
            Parameter::Integer(event.reading.millicelsius().into()),
        );
        node.send_output("thermal_state".into(), metadata, state)?;
    }
    Ok(())
}

/// Accept a single ROS message per Arrow array and publish only checked facts.
pub fn run_imu() -> Result<()> {
    use crate::imu;
    use ringil_core::Continuity;

    let telemetry = TelemetryConfig::Library {
        name: "ringil.imu",
        version: env!("CARGO_PKG_VERSION"),
    }
    .configure()?;
    let meter = telemetry.meter();
    let traces = DoraTrace::new(meter);
    let rejected = meter.u64_counter("ringil.imu.rejected").build();
    let gaps = meter.u64_counter("ringil.imu.gaps").build();
    let clipped = meter.u64_counter("ringil.imu.clipped").build();
    let mut pipeline = Pipeline::start_imu(Pipeline::BUDGET)?;
    let owner = dora_node_api::serde_json::to_string(pipeline.sample_owner())?;
    let provenance =
        Provenance::new(pipeline.owner(), pipeline.source_hash())?;
    let (mut node, mut events) = DoraNode::init_from_env_force()?;
    while let Some(event) = events.recv() {
        let (data, input) = match event {
            Event::Input { id, data, metadata }
                if id.as_str() == "sensor_combined_cdr" =>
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
        let identity = dora_node_api::get_string_param(
            &input.parameters,
            "ros_type_hash",
        )
        .unwrap_or_default();
        let event = match imu::decode(data.as_ref(), identity)
            .and_then(|sample| pipeline.process(sample))
        {
            Ok(event) => event,
            Err(error) => {
                rejected.add(1, &[]);
                tracing::warn!(%error, "IMU sample rejected");
                continue;
            },
        };
        if event.clipped {
            clipped.add(1, &[]);
        }
        let state = match event.continuity {
            Continuity::First => "First",
            Continuity::Continuous => "Continuous",
            Continuity::Gap => {
                gaps.add(1, &[]);
                tracing::warn!(
                    boot_us = event.sample.stamp.boot_us(),
                    "IMU sample gap"
                );
                "Gap"
            },
        };
        let mut metadata = provenance.metadata(&span);
        imu::annotate(&mut metadata, &event, &owner)?;
        node.send_output("continuity".into(), metadata, state)?;
    }
    Ok(())
}
