//! One synchronous Galadril controller per analytics process.

use std::num::NonZeroUsize;

use anyhow::{Context, Result, ensure};
use galadril_ontology::SymbolRef;
use sha2::{Digest, Sha256};
use vision_orchestration::model::{
    Affinity, Requirements, ResourceVector, WorkerId,
};
use vision_orchestration::supervisor::Supervisor;

use crate::gol::{IMU_SOURCE, ImuRules, THERMAL_SOURCE, ThermalRules};
use crate::{Event, ImuEvent, ImuSample, Reading};

/// An admitted stream owns its replay fence until the whole runtime stops.
/// No external caller can replace a worker or present a foreign ticket.
pub struct Pipeline {
    supervisor: Supervisor,
    thermal: Option<Stream<ThermalRules>>,
    imu: Option<Stream<ImuRules>>,
}

/// Borrowed publication identities for one admitted thermal worker.
pub struct ThermalContract<'a> {
    /// Owner of the thermal classification predicates.
    pub observation: &'a SymbolRef,
    /// Owner of the receiver queue deadline.
    pub constraint: &'a SymbolRef,
    /// Lowercase SHA-256 of the exact source compiled at admission.
    pub source_hash: &'a str,
}

/// Both IMU owners share one source revision and one replay fence.
pub struct ImuContract<'a> {
    /// Owner of the sample gap predicate.
    pub interval: &'a SymbolRef,
    /// Owner of the vector invariants and clipping predicate.
    pub sample: &'a SymbolRef,
    /// Lowercase SHA-256 of the exact source compiled at admission.
    pub source_hash: &'a str,
}

struct Stream<R> {
    worker: WorkerId,
    watermark: u64,
    rules: R,
    digest: [u8; 32],
    source_hash: String,
}

impl<R> Stream<R> {
    fn admit(
        supervisor: &mut Supervisor,
        kind: &'static str,
        source: &str,
        compile: impl FnOnce(&str) -> Result<R>,
    ) -> Result<Self> {
        let digest = Sha256::digest(source.as_bytes()).into();
        let source_hash = crate::source_hash(digest)?;
        let affinity = Affinity::new(
            "local".try_into()?,
            format!("{kind}-{source_hash}").try_into()?,
            "cpu".try_into()?,
            kind.try_into()?,
        );
        let worker = supervisor
            .reserve(affinity, Requirements::try_from(Pipeline::BUDGET)?)?;
        let rules = match compile(source) {
            Ok(rules) => rules,
            Err(error) => {
                // Compilation is synchronous. No task or device may survive a
                // rejected contract, so its reservation can be returned here.
                supervisor.retire(worker)?;
                supervisor.confirm_terminated(worker)?;
                tracing::warn!(kind, "rejected local GOL contract");
                return Err(error);
            },
        };
        supervisor.mark_ready(worker)?;
        tracing::info!(kind, %source_hash, "admitted local analysis");
        Ok(Self {
            worker,
            watermark: 0,
            rules,
            digest,
            source_hash,
        })
    }

    fn evaluate<T>(
        &mut self,
        supervisor: &mut Supervisor,
        time: u64,
        apply: impl FnOnce(&R, Option<u64>) -> Result<T>,
    ) -> Result<T> {
        ensure!(time > self.watermark, "stale or duplicate reading");
        let ticket = supervisor.begin(self.worker)?;
        let elapsed = (self.watermark != 0).then_some(time - self.watermark);
        let result = apply(&self.rules, elapsed);
        ensure!(supervisor.finish(ticket)?, "result fenced");
        let accepted = result?;
        self.watermark = time;
        Ok(accepted)
    }
}

impl Pipeline {
    /// Logical CPU and memory reservation for a single stream.
    pub const BUDGET: ResourceVector =
        ResourceVector::new(250, 64 << 20, 0, 0);
    /// Capacity for both workers in one process, excluding transport costs.
    pub const COMBINED_BUDGET: ResourceVector =
        ResourceVector::new(500, 128 << 20, 0, 0);

    /// Create an empty supervisor. Capacity checks occur at stream admission.
    pub fn new(capacity: ResourceVector) -> Self {
        let workers = NonZeroUsize::MIN.saturating_add(1);
        Self {
            supervisor: Supervisor::new(capacity, capacity, workers),
            thermal: None,
            imu: None,
        }
    }

    /// Reserve the thermal worker and compile its embedded rules once.
    ///
    /// # Errors
    /// Rejects duplicate admission, insufficient resources, invalid GOL or
    /// a failed supervisor transition.
    pub fn admit_thermal(&mut self) -> Result<ThermalContract<'_>> {
        self.load_thermal(THERMAL_SOURCE)
    }

    fn load_thermal(&mut self, source: &str) -> Result<ThermalContract<'_>> {
        ensure!(self.thermal.is_none(), "thermal stream already admitted");
        let stream = self.thermal.insert(Stream::admit(
            &mut self.supervisor,
            "thermal",
            source,
            ThermalRules::compile,
        )?);
        Ok(ThermalContract {
            observation: stream.rules.checks.owner(),
            constraint: stream.rules.ingress.owner(),
            source_hash: &stream.source_hash,
        })
    }

    /// Reserve one inertial worker for a single vehicle boot epoch.
    ///
    /// # Errors
    /// Rejects a second admission, insufficient resources, invalid sample
    /// or interval contracts and failed supervisor transitions.
    pub fn admit_imu(&mut self) -> Result<ImuContract<'_>> {
        ensure!(self.imu.is_none(), "IMU stream already admitted");
        let stream = self.imu.insert(Stream::admit(
            &mut self.supervisor,
            "imu",
            IMU_SOURCE,
            ImuRules::compile,
        )?);
        Ok(ImuContract {
            interval: stream.rules.checks.owner(),
            sample: stream.rules.sample_checks.owner(),
            source_hash: &stream.source_hash,
        })
    }

    /// Classify a reading and advance source time only after acceptance.
    ///
    /// # Errors
    /// Fails for an absent worker, replay, expired input, rule failure or
    /// an invalid supervisor ticket.
    pub fn process_thermal(&mut self, reading: Reading) -> Result<Event> {
        let stream = self
            .thermal
            .as_mut()
            .context("thermal stream unavailable")?;
        let state = stream.evaluate(
            &mut self.supervisor,
            reading.timestamp_ns(),
            |rules, _| rules.classify(reading),
        )?;
        Ok(Event {
            reading,
            state,
            source_sha256: stream.digest,
        })
    }

    /// Settle both contracts together so a rejected vector cannot hide a gap.
    ///
    /// # Errors
    /// Rejects missing admission, stale boot times, invalid vectors, failed
    /// predicates and invalid supervisor tickets.
    pub fn process_imu(&mut self, sample: ImuSample) -> Result<ImuEvent> {
        let stream = self.imu.as_mut().context("IMU stream unavailable")?;
        stream.evaluate(
            &mut self.supervisor,
            sample.stamp.boot_us(),
            |rules, elapsed| {
                Ok(ImuEvent {
                    clipped: rules.clipped(&sample)?,
                    continuity: rules.continuity(sample.stamp, elapsed)?,
                    sample,
                })
            },
        )
    }
}

#[test]
fn rejected_fact_releases_worker_and_preserves_watermark() -> Result<()> {
    use std::time::Duration;
    let source = THERMAL_SOURCE.replace("derive BelowRange", "invariant SensorCeiling on Observation { millicelsius <= 52000 } derive BelowRange");
    let mut pipeline = Pipeline::new(Pipeline::BUDGET);
    pipeline.load_thermal(&source)?;
    pipeline.process_thermal(Reading::new(1, 21.0, Duration::ZERO)?)?;
    assert!(
        pipeline
            .process_thermal(Reading::new(3, 53.0, Duration::ZERO)?)
            .is_err()
    );
    let corrected = Reading::new(2, 52.0, Duration::ZERO)?;
    assert_eq!(pipeline.process_thermal(corrected)?.reading, corrected);
    assert!(pipeline.process_thermal(corrected).is_err());
    Ok(())
}

#[test]
fn one_owner_enforces_total_capacity_before_loading_a_second_worker()
-> Result<()> {
    use vision_orchestration::supervisor::LifecycleError;
    for limit in [
        ResourceVector::new(499, 128 << 20, 0, 0),
        ResourceVector::new(500, (128 << 20) - 1, 0, 0),
    ] {
        let mut runtime = Pipeline::new(limit);
        runtime.admit_thermal()?;
        let err = runtime
            .admit_imu()
            .err()
            .ok_or_else(|| anyhow::anyhow!("overcommitted"))?;
        assert!(matches!(
            err.downcast_ref::<LifecycleError>(),
            Some(LifecycleError::TenantBudget | LifecycleError::GlobalBudget)
        ));
        assert!(runtime.admit_thermal().is_err());
        let reading = Reading::new(1, 21.0, std::time::Duration::ZERO)?;
        assert_eq!(runtime.process_thermal(reading)?.reading, reading);
    }
    Ok(())
}

#[test]
fn failed_compilation_releases_only_the_unstarted_worker() -> Result<()> {
    let mut pipeline = Pipeline::new(Pipeline::BUDGET);
    assert!(pipeline.load_thermal("invalid GOL").is_err());
    pipeline.admit_thermal()?;
    assert!(pipeline.admit_imu().is_err());
    Ok(())
}
