use std::num::NonZeroUsize;

use crate::{
    Event, ImuEvent, ImuSample, Reading,
    gol::{IMU_SOURCE, ImuRules, Rules, SOURCE},
};
use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};
use vision_orchestration::{
    model::{Affinity, Requirements, ResourceVector, WorkerId},
    supervisor::Supervisor,
};

/// Each instance owns one sensor stream and its own replay watermark.
pub struct Pipeline {
    stream: Stream,
    rules: Rules,
}

pub struct ImuPipeline {
    stream: Stream,
    rules: ImuRules,
}

struct Stream {
    supervisor: Supervisor,
    worker: WorkerId,
    watermark: u64,
    source_hash: String,
}

impl Stream {
    fn admit(
        capacity: ResourceVector,
        kind: &'static str,
        digest: [u8; 32],
    ) -> Result<Self> {
        let mut supervisor =
            Supervisor::new(capacity, capacity, NonZeroUsize::MIN);
        let source_hash = crate::source_hash(digest)?;
        let binding = format!("{kind}-{source_hash}");
        let affinity = Affinity::new(
            "local".try_into()?,
            binding.try_into()?,
            "cpu".try_into()?,
            kind.try_into()?,
        );
        let worker = supervisor
            .reserve(affinity, Requirements::try_from(Pipeline::BUDGET)?)?;
        supervisor.mark_ready(worker)?;
        tracing::info!(kind, "admitted local analysis");
        Ok(Self {
            supervisor,
            worker,
            source_hash,
            watermark: 0,
        })
    }

    fn evaluate<T>(
        &mut self,
        time: u64,
        apply: impl FnOnce(Option<u64>) -> Result<T>,
    ) -> Result<T> {
        ensure!(time > self.watermark, "stale or duplicate reading");
        let ticket = self.supervisor.begin(self.worker)?;
        let result =
            apply((self.watermark != 0).then_some(time - self.watermark));
        ensure!(self.supervisor.finish(ticket)?, "result fenced");
        let accepted = result?;
        self.watermark = time;
        Ok(accepted)
    }
}

impl ImuPipeline {
    pub fn owner(&self) -> &galadril_ontology::SymbolRef {
        self.rules.checks.owner()
    }

    pub fn source_hash(&self) -> &str {
        &self.stream.source_hash
    }

    pub fn sample_owner(&self) -> &galadril_ontology::SymbolRef {
        self.rules.sample_checks.owner()
    }

    /// Settle both contracts together so a rejected vector cannot hide a gap.
    pub fn process(&mut self, sample: ImuSample) -> Result<ImuEvent> {
        self.stream.evaluate(sample.stamp.boot_us(), |elapsed| {
            Ok(ImuEvent {
                clipped: self.rules.clipped(&sample)?,
                continuity: self.rules.continuity(sample.stamp, elapsed)?,
                sample,
            })
        })
    }
}

impl Pipeline {
    pub const BUDGET: ResourceVector =
        ResourceVector::new(250, 64 << 20, 0, 0);

    pub fn start(capacity: ResourceVector) -> Result<Self> {
        let rules = Rules::compile(SOURCE)?;
        Ok(Self {
            stream: Stream::admit(capacity, "thermal", rules.digest)?,
            rules,
        })
    }

    pub fn start_imu(capacity: ResourceVector) -> Result<ImuPipeline> {
        let rules = ImuRules::compile(IMU_SOURCE)?;
        let digest = Sha256::digest(IMU_SOURCE.as_bytes()).into();
        Ok(ImuPipeline {
            stream: Stream::admit(capacity, "imu", digest)?,
            rules,
        })
    }

    pub fn owner(&self) -> &galadril_ontology::SymbolRef {
        self.rules.checks.owner()
    }

    pub fn source_hash(&self) -> &str {
        &self.stream.source_hash
    }

    pub fn ingress_owner(&self) -> &galadril_ontology::SymbolRef {
        self.rules.ingress.owner()
    }

    pub fn process(&mut self, reading: Reading) -> Result<Event> {
        let state = self.stream.evaluate(reading.timestamp_ns(), |_| {
            self.rules.classify(reading)
        })?;
        Ok(Event {
            reading,
            state,
            source_sha256: self.rules.digest,
        })
    }
}

#[test]
fn rejected_fact_releases_worker_and_preserves_watermark() -> Result<()> {
    use std::time::Duration;
    let source = SOURCE.replace("derive BelowRange", "invariant SensorCeiling on Observation { millicelsius <= 52000 } derive BelowRange");
    let rules = Rules::compile(&source)?;
    let mut pipeline = Pipeline {
        stream: Stream::admit(Pipeline::BUDGET, "thermal", rules.digest)?,
        rules,
    };
    pipeline.process(Reading::new(1, 21.0, Duration::ZERO)?)?;
    assert!(
        pipeline
            .process(Reading::new(3, 53.0, Duration::ZERO)?)
            .is_err()
    );
    let corrected = Reading::new(2, 52.0, Duration::ZERO)?;
    assert_eq!(pipeline.process(corrected)?.reading, corrected);
    assert!(pipeline.process(corrected).is_err());
    Ok(())
}
