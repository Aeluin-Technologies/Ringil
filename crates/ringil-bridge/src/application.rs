use std::fmt::Write;
use std::num::NonZeroUsize;

use crate::{
    Event, Reading,
    gol::{Rules, SOURCE},
};
use anyhow::{Result, ensure};
use vision_orchestration::{
    model::{Affinity, Requirements, ResourceVector, WorkerId},
    supervisor::Supervisor,
};

/// Each instance owns one sensor stream and its own replay watermark.
pub struct Pipeline {
    supervisor: Supervisor,
    worker: WorkerId,
    rules: Rules,
    watermark: u64,
    source_hash: String,
}

impl Pipeline {
    pub const BUDGET: ResourceVector =
        ResourceVector::new(250, 64 << 20, 0, 0);

    pub fn start(capacity: ResourceVector) -> Result<Self> {
        let mut supervisor =
            Supervisor::new(capacity, capacity, NonZeroUsize::MIN);
        let rules = Rules::compile(SOURCE)?;
        let mut source_hash = String::with_capacity(64);
        for byte in rules.digest {
            write!(source_hash, "{byte:02x}")?;
        }
        let binding = format!("thermal-{source_hash}");
        let affinity = Affinity::new(
            "local".try_into()?,
            binding.try_into()?,
            "cpu".try_into()?,
            "thermal".try_into()?,
        );
        let worker = supervisor
            .reserve(affinity, Requirements::try_from(Self::BUDGET)?)?;
        supervisor.mark_ready(worker)?;
        tracing::info!("admitted thermal analysis");
        Ok(Self {
            supervisor,
            worker,
            rules,
            source_hash,
            watermark: 0,
        })
    }

    pub fn source_hash(&self) -> &str {
        &self.source_hash
    }

    pub fn process(&mut self, reading: Reading) -> Result<Event> {
        ensure!(
            reading.timestamp_ns() > self.watermark,
            "stale or duplicate reading"
        );
        let ticket = self.supervisor.begin(self.worker)?;
        let state = self.rules.classify(reading);
        ensure!(self.supervisor.finish(ticket)?, "result fenced");
        self.watermark = reading.timestamp_ns();
        Ok(Event {
            reading,
            state,
            source_sha256: self.rules.digest,
        })
    }
}
