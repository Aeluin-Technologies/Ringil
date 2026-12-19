//! One event loop serializes admission tickets without sharing mutable sensor
//! state.

use std::time::Instant;

use anyhow::{Result, bail};
use dora_node_api::arrow_v59::array::Array;
use dora_node_api::{DoraNode, Event, MetadataParameters, Parameter};
use galadril_telemetry::{ConfigureTelemetry, TelemetryConfig};
use opentelemetry::metrics::{Counter, Histogram, Meter};
use ringil_core::{Continuity, Pipeline, Reading, State};
use ringil_dora::Provenance;
use ringil_dora::telemetry::DoraTrace;

use crate::imu;

type Latest<'a> = &'a mut dyn FnMut() -> Result<Option<Reading>>;

/// Sensors admitted before the event loop starts.
pub enum Inputs<'a> {
    /// Poll at most one pending reading per timer tick.
    Thermal(Latest<'a>),
    /// Receive serialized IMU observations without opening a ROS session.
    Imu,
    /// Interleave both sources on a shared supervisor with independent clocks.
    Combined(Latest<'a>),
}

/// Process events synchronously until Dora stops or closes the input stream.
/// Rejected measurements are counted and skipped without advancing time.
///
/// # Errors
/// Propagates instrumentation, admission, node, input and publication
/// failures.
pub fn run(inputs: Inputs<'_>) -> Result<()> {
    let telemetry = TelemetryConfig::Library {
        name: "ringil.analysis",
        version: env!("CARGO_PKG_VERSION"),
    }
    .configure()?;
    let meter = telemetry.meter();
    let traces = DoraTrace::new(meter);
    let mut pipeline = Pipeline::new(match inputs {
        Inputs::Combined(_) => Pipeline::COMBINED_BUDGET,
        _ => Pipeline::BUDGET,
    });
    let imu = match inputs {
        Inputs::Imu | Inputs::Combined(_) => {
            Some(Inertial::admit(&mut pipeline, meter)?)
        },
        Inputs::Thermal(_) => None,
    };
    let mut thermal = match inputs {
        Inputs::Thermal(port) | Inputs::Combined(port) => {
            Some(Thermal::admit(&mut pipeline, meter, port)?)
        },
        Inputs::Imu => None,
    };
    let (mut node, mut events) = DoraNode::init_from_env_force()?;
    while let Some(event) = events.recv() {
        match event {
            Event::Input { id, metadata, .. } if id.as_str() == "tick" => {
                if let Some(handler) = &mut thermal {
                    let span = traces.enter(&metadata.parameters, || {
                        tracing::info_span!(parent: None, "ringil.thermal.tick")
                    });
                    handler.tick(&mut pipeline, &mut node, &span)?;
                }
            },
            Event::Input { id, data, metadata }
                if id.as_str() == "sensor_combined_cdr" =>
            {
                if let Some(handler) = &imu {
                    let span = traces.enter(&metadata.parameters, || {
                        tracing::info_span!(parent: None, "ringil.imu.observe")
                    });
                    handler.observe(
                        &mut pipeline,
                        &mut node,
                        &span,
                        data.into_inner().as_ref(),
                        &metadata.parameters,
                    )?;
                }
            },
            Event::Stop(_) => break,
            Event::Error(_) | Event::NodeFailed { .. } => {
                bail!("Dora input failed")
            },
            _ => continue,
        }
    }
    Ok(())
}

struct Thermal<'a> {
    latest: Latest<'a>,
    previous: Option<State>,
    constraint: String,
    provenance: Provenance,
    rejected: Counter<u64>,
    elapsed: Histogram<f64>,
    queue_age: Histogram<f64>,
}

impl<'a> Thermal<'a> {
    fn admit(
        pipeline: &mut Pipeline,
        meter: &Meter,
        latest: Latest<'a>,
    ) -> Result<Self> {
        let contract = pipeline.admit_thermal()?;
        Ok(Self {
            latest,
            previous: None,
            constraint: dora_node_api::serde_json::to_string(
                contract.constraint,
            )?,
            provenance: Provenance::new(
                contract.observation,
                contract.source_hash,
            )?,
            rejected: meter
                .u64_counter("ringil.observations.rejected")
                .build(),
            elapsed: meter
                .f64_histogram("ringil.analysis.duration")
                .with_unit("s")
                .build(),
            queue_age: meter
                .f64_histogram("ringil.thermal.queue_age")
                .with_unit("s")
                .build(),
        })
    }

    fn tick(
        &mut self,
        pipeline: &mut Pipeline,
        node: &mut DoraNode,
        span: &tracing::Span,
    ) -> Result<()> {
        let start = Instant::now();
        let (event, timestamp) = match (self.latest)().and_then(|sample| {
            sample
                .map(|r| {
                    self.queue_age.record(
                        std::time::Duration::from_nanos(r.queue_age_ns())
                            .as_secs_f64(),
                        &[],
                    );
                    let timestamp = i64::try_from(r.timestamp_ns())?;
                    Ok((pipeline.process_thermal(r)?, timestamp))
                })
                .transpose()
        }) {
            Ok(Some(event)) => event,
            Ok(None) => return Ok(()),
            Err(error) => {
                self.rejected.add(1, &[]);
                tracing::warn!(%error, "observation rejected");
                return Ok(());
            },
        };
        self.elapsed.record(start.elapsed().as_secs_f64(), &[]);
        let state = match event.state {
            State::Cold => "Cold",
            State::Hot => "Hot",
            State::Nominal => "Nominal",
        };
        if self.previous != Some(event.state) {
            tracing::info!(state, "thermal state changed");
            self.previous = Some(event.state);
        }
        let mut metadata = self.provenance.metadata(span);
        metadata.insert("timestamp_ns".into(), Parameter::Integer(timestamp));
        metadata.insert(
            "constraint_owner".into(),
            Parameter::String(self.constraint.clone()),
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
        Ok(())
    }
}

struct Inertial {
    owner: String,
    provenance: Provenance,
    rejected: Counter<u64>,
    gaps: Counter<u64>,
    clipped: Counter<u64>,
}

impl Inertial {
    fn admit(pipeline: &mut Pipeline, meter: &Meter) -> Result<Self> {
        let contract = pipeline.admit_imu()?;
        Ok(Self {
            owner: dora_node_api::serde_json::to_string(contract.sample)?,
            provenance: Provenance::new(
                contract.interval,
                contract.source_hash,
            )?,
            rejected: meter.u64_counter("ringil.imu.rejected").build(),
            gaps: meter.u64_counter("ringil.imu.gaps").build(),
            clipped: meter.u64_counter("ringil.imu.clipped").build(),
        })
    }

    fn observe(
        &self,
        pipeline: &mut Pipeline,
        node: &mut DoraNode,
        span: &tracing::Span,
        data: &dyn Array,
        parameters: &MetadataParameters,
    ) -> Result<()> {
        let identity =
            dora_node_api::get_string_param(parameters, "ros_type_hash")
                .unwrap_or_default();
        let event = match imu::decode(data, identity)
            .and_then(|sample| pipeline.process_imu(sample))
        {
            Ok(event) => event,
            Err(error) => {
                self.rejected.add(1, &[]);
                tracing::warn!(%error, "IMU sample rejected");
                return Ok(());
            },
        };
        if event.clipped {
            self.clipped.add(1, &[]);
        }
        let state = match event.continuity {
            Continuity::First => "First",
            Continuity::Continuous => "Continuous",
            Continuity::Gap => {
                self.gaps.add(1, &[]);
                tracing::warn!(
                    boot_us = event.sample.stamp.boot_us(),
                    "IMU sample gap"
                );
                "Gap"
            },
        };
        let mut metadata = self.provenance.metadata(span);
        imu::annotate(&mut metadata, &event, &self.owner)?;
        node.send_output("continuity".into(), metadata, state)?;
        Ok(())
    }
}
