//! Single-writer activation and a bounded transactional replay outbox.

use std::collections::VecDeque;
use std::fmt;
use std::time::Instant;

use anyhow::{Context, Result, bail, ensure};
use opentelemetry::metrics::{Counter, Histogram};
use opentelemetry::trace::SpanContext;
use serde::de::{Error as _, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use vision_orchestration::deployment::{
    Grant, Identity, Inventory, MAX_ENVELOPE, PublicKey, Record, Target,
};

use super::{Inference, Program, Sample};

const OUTBOX: usize = 32;

mod retention;
pub use retention::Retention;

/// Only content addresses cross the download port.
pub trait Repository {
    /// Fetch at most the declared length, including transport decoding.
    ///
    /// # Errors
    /// Rejects missing or partially transferred objects.
    fn fetch(&mut self, id: Target) -> Result<Vec<u8>>;
}

/// Exclusive, trusted persistent storage outside the untrusted mirror.
pub trait Store {
    /// Read the last durable transaction.
    ///
    /// # Errors
    /// Unprovisioned, corrupt and missing state must fail closed.
    fn checkpoint(&self) -> Result<Checkpoint>;

    /// Replace the activation pointer, watermarks and queue atomically.
    ///
    /// # Errors
    /// On uncertain durability fence the writer until the store is reopened.
    fn commit(&mut self, state: &Checkpoint) -> Result<()>;

    /// Read a bounded object, reporting a miss separately from storage errors.
    ///
    /// # Errors
    /// Fails on I/O errors or excess bytes.
    fn read(&self, id: Target) -> Result<Option<Vec<u8>>>;

    /// Persist an immutable object before committing a reference.
    ///
    /// # Errors
    /// Fails on I/O errors or insufficient space.
    fn cache(&mut self, id: Target, bytes: &[u8]) -> Result<()>;
}

/// Durable transaction. Only initial provisioning may create empty state.
#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    active: Option<Target>,
    previous: Option<Target>,
    highest_revision: u64,
    watermark: u64,
    last_time: u64,
    #[serde(deserialize_with = "decode_pending")]
    pending: VecDeque<Vec<u8>>,
}

/// Bound both dimensions during recovery. A small JSON file can otherwise
/// allocate thousands of separate reports before admission checks run.
struct Bounded<T, const LIMIT: usize>(Vec<T>);

impl<'de, T: Deserialize<'de>, const LIMIT: usize> Deserialize<'de>
    for Bounded<T, LIMIT>
{
    fn deserialize<D: Deserializer<'de>>(
        decoder: D,
    ) -> Result<Self, D::Error> {
        decoder.deserialize_seq(Self(Vec::new()))
    }
}

impl<'de, T: Deserialize<'de>, const LIMIT: usize> Visitor<'de>
    for Bounded<T, LIMIT>
{
    type Value = Self;

    fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "at most {LIMIT} entries")
    }

    fn visit_seq<A: SeqAccess<'de>>(
        mut self,
        mut seq: A,
    ) -> Result<Self, A::Error> {
        while let Some(item) = seq.next_element()? {
            if self.0.len() == LIMIT {
                return Err(A::Error::invalid_length(LIMIT + 1, &self));
            }
            self.0.push(item);
        }
        Ok(self)
    }
}

fn decode_pending<'de, D: Deserializer<'de>>(
    decoder: D,
) -> Result<VecDeque<Vec<u8>>, D::Error> {
    let Bounded(reports) =
        Bounded::<Bounded<u8, MAX_ENVELOPE>, OUTBOX>::deserialize(decoder)?;
    if reports.iter().any(|report| report.0.is_empty()) {
        return Err(D::Error::custom("empty report"));
    }
    Ok(reports.into_iter().map(|report| report.0).collect())
}

struct Active<M> {
    grant: Grant,
    id: Target,
    program: Program<M>,
}

/// Serializes the control plane and replay commits on a dedicated blocking
/// worker.
pub struct Runtime<'a, S, M> {
    store: S,
    device: &'a Identity,
    director: PublicKey,
    local: Inventory,
    active: Option<Active<M>>,
    state: Checkpoint,
    clock_dirty: bool,
    can_retain: bool,
    last_reported: Option<Record>,
    evaluation: Histogram<u64>,
    rejected: Counter<u64>,
}

impl<'a, S: Store, M: Inference> Runtime<'a, S, M> {
    /// Attach local provisioned identities. No code runs until update or
    /// resume.
    ///
    /// # Errors
    /// Rejects foreign devices, unsupported ABI, or unreadable local state.
    pub fn new(
        store: S,
        device: &'a Identity,
        director: PublicKey,
        local: Inventory,
    ) -> Result<Self> {
        ensure!(
            device.public() == local.device.key && device.public() != director,
            "enrollment mismatch"
        );
        ensure!(
            local.runtime.as_str() == "ringil.scalar.v1",
            "unknown runtime"
        );
        let mut state = store.checkpoint()?;
        ensure!(state.pending.len() <= OUTBOX, "invalid outbox");
        state.pending.reserve(OUTBOX - state.pending.len());
        let meter = opentelemetry::global::meter("ringil.deployment");
        Ok(Self {
            evaluation: meter
                .u64_histogram("ringil.deployment.evaluation")
                .with_unit("ns")
                .build(),
            rejected: meter.u64_counter("ringil.deployment.rejected").build(),
            store,
            device,
            director,
            local,
            active: None,
            state,
            clock_dirty: false,
            can_retain: false,
            last_reported: None,
        })
    }

    /// Check a fresh device grant, stage all dependencies and switch
    /// atomically. The caller supplies trustworthy Unix seconds
    /// independent of source time.
    ///
    /// # Errors
    /// A rejected grant, interrupted download or failed preparation leaves the
    /// previous activation and replay fence intact.
    #[tracing::instrument(name = "ringil.deployment.update", skip_all)]
    pub fn update(
        &mut self,
        signed: &[u8],
        source: &mut impl Repository,
        now: u64,
    ) -> Result<()> {
        self.advance_clock(now)?;
        let grant = self.director.assignment(signed)?;
        grant.admit(&self.local, now)?;
        let previous = self.predecessor(&grant)?;
        let program = self.prepare(&grant, source)?;
        let id = Target::new(signed)?;
        self.store.cache(id, signed)?;
        let mut next = Checkpoint {
            active: Some(id),
            previous,
            highest_revision: self
                .state
                .highest_revision
                .max(grant.workload.revision.get()),
            last_time: now,
            watermark: self.state.watermark,
            pending: std::mem::take(&mut self.state.pending),
        };
        if let Err(error) = self.store.commit(&next) {
            self.state.pending = std::mem::take(&mut next.pending);
            return Err(error);
        }
        tracing::info!(
            restore = grant.restore,
            "activated verified analytics"
        );
        self.state = next;
        self.last_reported = None;
        self.can_retain = false;
        self.active = Some(Active { grant, id, program });
        Ok(())
    }

    fn predecessor(&self, grant: &Grant) -> Result<Option<Target>> {
        let Some(id) = self.state.active else {
            ensure!(
                !grant.restore && self.state.highest_revision == 0,
                "missing activation history"
            );
            return Ok(None);
        };
        let current = self.cached_grant(id)?.0;
        ensure!(grant.sequence > current.sequence, "stale assignment");
        if grant.restore {
            let previous =
                self.state.previous.context("missing previous revision")?;
            ensure!(
                self.cached_grant(previous)?.0.workload == grant.workload,
                "unknown restore target"
            );
            return Ok(None);
        }
        if grant.workload == current.workload {
            return Ok(self.state.previous);
        }
        ensure!(
            grant.workload.revision.get() > self.state.highest_revision,
            "stale revision"
        );
        Ok(Some(id))
    }

    fn cached_grant(&self, id: Target) -> Result<(Grant, Vec<u8>)> {
        ensure!(
            id.len_bytes() <= u64::try_from(MAX_ENVELOPE)?,
            "oversized grant"
        );
        let signed = self.store.read(id)?.context("missing assignment")?;
        ensure!(Target::new(&signed)? == id, "corrupt assignment");
        let grant = self.director.assignment(&signed)?;
        ensure!(grant.device == self.local.device, "foreign assignment");
        Ok((grant, signed))
    }

    /// Persist the time fence even on denial. Otherwise a reboot following
    /// expiry could revive the old grant by moving the clock backwards.
    fn advance_clock(&mut self, now: u64) -> Result<()> {
        ensure!(now >= self.state.last_time, "clock regression");
        if now > self.state.last_time {
            self.state.last_time = now;
            self.clock_dirty = true;
        }
        if self.clock_dirty {
            self.store.commit(&self.state)?;
            self.clock_dirty = false;
        }
        Ok(())
    }

    fn prepare(
        &mut self,
        grant: &Grant,
        source: &mut impl Repository,
    ) -> Result<Program<M>> {
        let work = &grant.workload;
        let plan = self.object(work.pipeline, 4096, source)?;
        let ontology = self.object(work.ontology, 64 << 10, source)?;
        let model = if let Some(model) = &work.model {
            let bytes = self.object(model.weights, 32 << 20, source)?;
            Some(M::load(model.engine.as_str(), &bytes)?)
        } else {
            None
        };
        Program::compile(&plan, &ontology, model)
    }

    fn object(
        &mut self,
        id: Target,
        ceiling: u64,
        source: &mut impl Repository,
    ) -> Result<Vec<u8>> {
        ensure!(id.len_bytes() <= ceiling, "artifact exceeds local ceiling");
        if let Some(bytes) = self.store.read(id)? &&
            Target::new(&bytes)? == id
        {
            return Ok(bytes);
        }
        let bytes = source.fetch(id)?;
        ensure!(Target::new(&bytes)? == id, "artifact integrity failure");
        self.store.cache(id, &bytes)?;
        Ok(bytes)
    }

    /// Reauthenticate the active grant and every pinned byte without a mirror.
    ///
    /// # Errors
    /// Fails for missing or damaged state, an expired lease or ABI drift.
    #[tracing::instrument(name = "ringil.deployment.resume", skip_all)]
    pub fn resume(&mut self, now: u64) -> Result<()> {
        self.last_reported = None;
        self.can_retain = false;
        self.active = None;
        self.advance_clock(now)?;
        let id = self.state.active.context("not provisioned")?;
        let grant = self.cached_grant(id)?.0;
        grant.admit(&self.local, now)?;
        let program = self.prepare(&grant, &mut Offline)?;
        self.active = Some(Active { grant, id, program });
        Ok(())
    }

    /// Commit the decision and source watermark together before exposing it.
    ///
    /// # Errors
    /// Rejects replay, saturation, expired authority or failed persistence.
    pub fn observe(
        &mut self,
        sample: Sample<'_>,
        now: u64,
        span: &SpanContext,
    ) -> Result<bool> {
        self.can_retain = false;
        let result = self.capture(sample, now, span);
        if result.is_err() {
            self.rejected.add(1, &[]);
        }
        result
    }

    fn capture(
        &mut self,
        sample: Sample<'_>,
        now: u64,
        span: &SpanContext,
    ) -> Result<bool> {
        self.advance_clock(now)?;
        ensure!(span.is_valid(), "missing trace context");
        let active = self.active.as_mut().context("inactive")?;
        active.grant.admit(&self.local, now)?;
        ensure!(self.state.pending.len() < OUTBOX, "outbox full");
        ensure!(
            sample.timestamp_ns().get() > self.state.watermark,
            "replayed observation"
        );
        let started = Instant::now();
        let observation = active.program.observation(sample)?;
        let (score, event) = active.program.decide(observation)?;
        let assignment = active.id;
        let duration_ns = u64::try_from(started.elapsed().as_nanos())?;
        self.evaluation.record(duration_ns, &[]);
        let heartbeat =
            active.program.heartbeat_ns.map(std::num::NonZeroU64::get);
        self.enqueue(
            Record {
                assignment,
                timestamp_ns: sample.timestamp_ns(),
                captured: now,
                observation,
                score,
                event,
                trace_id: span.trace_id().to_bytes(),
                span_id: span.span_id().to_bytes(),
                duration_ns,
            },
            heartbeat,
        )?;
        Ok(event)
    }

    fn enqueue(
        &mut self,
        record: Record,
        heartbeat: Option<u64>,
    ) -> Result<()> {
        // Even a suppressed duplicate must advance the durable replay fence.
        let repeat = self.last_reported.as_ref().zip(heartbeat).is_some_and(
            |(last, interval)| {
                last.observation == record.observation &&
                    last.score == record.score &&
                    last.event == record.event &&
                    record.timestamp_ns.get() - last.timestamp_ns.get() <
                        interval
            },
        );
        let state = &mut self.state;
        let old = state.watermark;
        if !repeat {
            state.pending.push_back(self.device.report(&record)?);
        }
        state.watermark = record.timestamp_ns.get();
        if let Err(error) = self.store.commit(state) {
            state.watermark = old;
            if !repeat {
                state.pending.pop_back().context("missing pending entry")?;
            }
            return Err(error);
        }
        if !repeat {
            self.last_reported = Some(record);
            self.can_retain = true;
        }
        Ok(())
    }

    /// Send only the signed observation. Intake resolves its assignment digest
    /// from the director's publication history before issuing the receipt.
    ///
    /// # Errors
    /// Stops on expiry, connectivity loss, invalid receipt or storage failure.
    pub fn flush_reports(
        &mut self,
        now: u64,
        mut send: impl FnMut(&[u8]) -> Result<Vec<u8>>,
    ) -> Result<usize> {
        self.flush(now, |_, report| send(report))
    }

    /// Deliver in order and remove only individually authenticated receipts.
    /// Retries preserve the original device signature and evaluation span.
    ///
    /// # Errors
    /// Stops on expiry, connectivity loss, invalid receipt or storage failure.
    #[tracing::instrument(name = "ringil.deployment.flush", skip_all)]
    pub fn flush(
        &mut self,
        now: u64,
        mut send: impl FnMut(&[u8], &[u8]) -> Result<Vec<u8>>,
    ) -> Result<usize> {
        self.advance_clock(now)?;
        let count = self.state.pending.len();
        while let Some(report) = self.state.pending.front() {
            let record = self.device.public().observation(report)?;
            let (grant, signed) = self.cached_grant(record.assignment)?;
            ensure!(now < grant.export_until, "export expired");
            self.director.confirm(report, &send(&signed, report)?)?;
            let item = self
                .state
                .pending
                .pop_front()
                .context("missing pending entry")?;
            if let Err(error) = self.store.commit(&self.state) {
                self.state.pending.push_front(item);
                return Err(error);
            }
        }
        tracing::info!(count, "acknowledged observations");
        Ok(count)
    }
}

struct Offline;
impl Repository for Offline {
    fn fetch(&mut self, _: Target) -> Result<Vec<u8>> {
        bail!("missing cached artifact")
    }
}
