//! Optional single-sample custody outside the durable observation queue.

use anyhow::{Context, Result, ensure};
use vision_orchestration::deployment::{Media, Purpose, RawPermit, Target};
use zeroize::{Zeroize, Zeroizing};

use super::{Inference, Runtime, Store};

struct Binding {
    assignment: Target,
    report: Target,
    media: Media,
    expires: u64,
}

/// A reusable volatile buffer allocated only by the local operator. At most
/// one sample survives. Dropping the owner clears its copy.
pub struct Retention {
    bytes: Zeroizing<Vec<u8>>,
    limit: usize,
    ttl: u64,
    binding: Option<Binding>,
    clock: u64,
}

impl Retention {
    /// Reserve up to 8 MiB for at most 300 seconds.
    ///
    /// # Errors
    /// Rejects empty or excessive local budgets and allocation failures.
    pub fn new(limit: usize, ttl: u64) -> Result<Self> {
        ensure!(
            (1..=8 << 20).contains(&limit) && (1..=300).contains(&ttl),
            "invalid retention budget"
        );
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(limit)?;
        Ok(Self {
            bytes: Zeroizing::new(bytes),
            limit,
            ttl,
            binding: None,
            clock: 0,
        })
    }

    /// Erase expired bytes on the host's periodic tick, even during outages.
    ///
    /// # Errors
    /// Rejects clock regression.
    pub fn purge(&mut self, now: u64) -> Result<Option<usize>> {
        ensure!(now >= self.clock, "retention clock regression");
        self.clock = now;
        if self
            .binding
            .as_ref()
            .is_some_and(|item| now >= item.expires)
        {
            let count = self.bytes.len();
            self.clear();
            tracing::info!("expired local capture");
            return Ok(Some(count));
        }
        Ok(None)
    }

    /// Describe the exact capture for a separate approval decision without
    /// copying sensor bytes. This unsigned request grants no authority.
    ///
    /// # Errors
    /// Rejects missing or expired data and regressing time.
    pub fn request(
        &mut self,
        purpose: Purpose,
        now: u64,
    ) -> Result<RawPermit> {
        self.purge(now)?;
        let item = self.binding.as_ref().context("no retained capture")?;
        Ok(RawPermit {
            assignment: item.assignment,
            report: item.report,
            payload: Target::new(&self.bytes)?,
            media: item.media,
            purpose,
            valid_from: now,
            expires: item.expires,
        })
    }

    fn clear(&mut self) {
        self.binding = None;
        self.bytes.zeroize();
    }
}

impl<S: Store, M: Inference> Runtime<'_, S, M> {
    /// Bind one operator-selected sample to the latest accepted report before
    /// delivery. The host supplies bytes from the same observation.
    ///
    /// # Errors
    /// Rejects an absent, stale or already retained report and excess bytes.
    #[tracing::instrument(name = "ringil.capture.retain", skip_all)]
    pub fn retain_latest(
        &mut self,
        held: &mut Retention,
        media: Media,
        bytes: &[u8],
        now: u64,
    ) -> Result<()> {
        self.advance_clock(now)?;
        held.purge(now)?;
        ensure!(
            self.can_retain && !bytes.is_empty() && bytes.len() <= held.limit,
            "capture unavailable"
        );
        let report = self.state.pending.back().context("missing report")?;
        let active = self.active.as_ref().context("inactive")?;
        let record = self.device.public().observation(report)?;
        ensure!(record.assignment == active.id, "assignment changed");
        let expires = record
            .captured
            .saturating_add(held.ttl)
            .min(active.grant.export_until);
        ensure!(now < expires, "retention expired");
        let report = Target::new(report)?;
        held.clear();
        held.bytes.extend_from_slice(bytes);
        held.binding = Some(Binding {
            assignment: active.id,
            report,
            media,
            expires,
        });
        self.can_retain = false;
        tracing::info!(?media, "retained local capture");
        Ok(())
    }

    /// Release one approved capture to a trusted transport. The host must
    /// independently establish current necessity and export rights. Consume
    /// even a failed attempt because delivery may have occurred.
    ///
    /// # Errors
    /// Rejects a missing, expired or mismatched authorization before sending.
    #[tracing::instrument(name = "ringil.capture.release", skip_all)]
    pub fn release(
        &mut self,
        held: &mut Retention,
        signed: &[u8],
        necessary: Purpose,
        now: u64,
        send: impl FnOnce(&[u8]) -> Result<()>,
    ) -> Result<()> {
        self.advance_clock(now)?;
        held.purge(now)?;
        let item = held.binding.as_ref().context("no retained capture")?;
        let permit = self.director.raw_permit(signed, now)?;
        ensure!(
            self.active
                .as_ref()
                .is_some_and(|a| a.id == item.assignment) &&
                permit.assignment == item.assignment &&
                permit.report == item.report &&
                permit.media == item.media &&
                permit.purpose == necessary &&
                permit.payload == Target::new(&held.bytes)?,
            "capture export denied"
        );
        let result = send(&held.bytes);
        held.clear();
        tracing::info!(
            ?necessary,
            delivered = result.is_ok(),
            "consumed capture authorization"
        );
        result
    }
}
