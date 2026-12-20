//! Isolated Galadril assignment, differential staging and receipt replay.

use std::collections::HashMap;
use std::num::NonZeroU64;

use anyhow::{Context, Result, bail};
use ringil_bridge::distribution::Disk;
use ringil_core::deployment::{NoInference, Repository, Runtime, Sample};
use vision_orchestration::deployment::*;
use vision_orchestration::model::ResourceVector;

const GOL: &[u8] = include_bytes!("../../../tests/fixtures/gol/scalar.gol");
const PLAN: &[u8] = include_bytes!("../../../tests/fixtures/scalar.json");

fn trace(tag: u8) -> opentelemetry::trace::SpanContext {
    use opentelemetry::trace::{
        SpanContext, SpanId, TraceFlags, TraceId, TraceState,
    };
    SpanContext::new(
        TraceId::from_bytes([tag; 16]),
        SpanId::from_bytes([tag; 8]),
        TraceFlags::SAMPLED,
        false,
        TraceState::default(),
    )
}

struct Mirror {
    objects: HashMap<Target, Vec<u8>>,
    fetches: usize,
}

impl Repository for Mirror {
    fn fetch(&mut self, id: Target) -> Result<Vec<u8>> {
        self.fetches += 1;
        self.objects.get(&id).cloned().context("disconnected")
    }
}

struct Lab {
    director: Identity,
    device: Identity,
    inventory: Inventory,
    mirror: Mirror,
}

impl Lab {
    fn new() -> Result<Self> {
        let device = Identity::generate()?;
        let inventory = Inventory {
            device: Device {
                tenant: "simulation".try_into()?,
                key: device.public(),
            },
            challenge: [7; 32],
            capacity: ResourceVector::new(500, 128 << 20, 0, 0),
            runtime: "ringil.scalar.v1".try_into()?,
            inference: None,
        };
        let mirror = Mirror {
            objects: HashMap::from([
                (Target::new(GOL)?, GOL.to_vec()),
                (Target::new(PLAN)?, PLAN.to_vec()),
            ]),
            fetches: 0,
        };
        Ok(Self {
            director: Identity::generate()?,
            device,
            inventory,
            mirror,
        })
    }

    fn grant(
        &self,
        sequence: u64,
        revision: u64,
        source: &[u8],
    ) -> Result<Grant> {
        Ok(Grant {
            device: self.inventory.device.clone(),
            sequence: NonZeroU64::new(sequence).context("zero")?,
            valid_from: 1,
            execute_until: 100,
            export_until: 200,
            restore: false,
            workload: Workload {
                revision: NonZeroU64::new(revision).context("zero")?,
                runtime: self.inventory.runtime.clone(),
                resources: self.inventory.capacity.try_into()?,
                pipeline: Target::new(PLAN)?,
                ontology: Target::new(source)?,
                model: None,
            },
        })
    }

    fn sign(&self, grant: &Grant) -> Result<Vec<u8>> {
        Ok(self.director.publish(
            grant,
            &self.device.attest(&self.inventory)?,
            self.inventory.challenge,
            1,
        )?)
    }
}

#[test]
fn restart_retains_observations_and_retries_only_until_a_signed_receipt()
-> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut lab = Lab::new()?;
    let signed = lab.sign(&lab.grant(1, 1, GOL)?)?;
    let open = |disk| {
        Runtime::<_, NoInference>::new(
            disk,
            &lab.device,
            lab.director.public(),
            lab.inventory.clone(),
        )
    };
    let mut runtime = open(Disk::provision(dir.path())?)?;
    assert!(Disk::open(dir.path()).is_err());
    runtime.update(&signed, &mut lab.mirror, 2)?;
    assert_eq!(lab.mirror.fetches, 2);
    let sample = Sample::scalar(1, 41, 5)?;
    assert!(runtime.observe(sample, 2, &trace(1))?);
    drop(runtime);
    let mut offline = open(Disk::open(dir.path())?)?;
    offline.resume(3)?;
    assert!(offline.observe(sample, 3, &trace(1)).is_err());
    assert!(
        offline
            .observe(Sample::scalar(2, 10, 5)?, 2, &trace(1))
            .is_err()
    );
    assert!(!offline.observe(Sample::scalar(2, 10, 5)?, 4, &trace(1))?);
    assert!(
        offline
            .observe(Sample::scalar(3, 10, 5)?, 100, &trace(1))
            .is_err()
    );
    assert!(offline.flush(101, |_, _| bail!("unreachable")).is_err());
    assert!(offline.flush(101, |_, _| Ok(vec![0; 64])).is_err());
    let mut committed = HashMap::new();
    let mut intake = |assignment: &[u8], report: &[u8]| -> Result<Vec<u8>> {
        Ok(lab.director.receive(
            &lab.inventory.device,
            assignment,
            report,
            101,
            |id, record| {
                committed.entry(id).or_insert_with(|| record.clone());
                Ok(())
            },
        )?)
    };
    assert!(
        offline
            .flush(101, |grant, report| {
                intake(grant, report)?;
                bail!("lost acknowledgment")
            })
            .is_err()
    );
    drop(offline);
    let mut retry = open(Disk::open(dir.path())?)?;
    assert!(retry.resume(101).is_err());
    assert_eq!(retry.flush(101, &mut intake)?, 2);
    assert_eq!(retry.flush(101, &mut intake)?, 0);
    assert_eq!(committed.len(), 2);
    assert!(
        committed
            .values()
            .any(|r| r.event && r.observation == 41 && r.trace_id == [1; 16])
    );
    Ok(())
}

#[test]
fn partial_or_invalid_download_never_supersedes_last_good_state() -> Result<()>
{
    let dir = tempfile::tempdir()?;
    let mut lab = Lab::new()?;
    let mut runtime = Runtime::<_, NoInference>::new(
        Disk::provision(dir.path())?,
        &lab.device,
        lab.director.public(),
        lab.inventory.clone(),
    )?;
    let first = lab.sign(&lab.grant(1, 1, GOL)?)?;
    runtime.update(&first, &mut lab.mirror, 1)?;
    let next = std::str::from_utf8(GOL)?.replace(">= 40", ">= 50");
    let id = Target::new(next.as_bytes())?;
    let second = lab.sign(&lab.grant(2, 2, next.as_bytes())?)?;
    assert!(runtime.update(&second, &mut lab.mirror, 2).is_err());
    lab.mirror.objects.insert(id, GOL.to_vec());
    assert!(runtime.update(&second, &mut lab.mirror, 2).is_err());
    assert!(runtime.observe(Sample::scalar(1, 41, 0)?, 2, &trace(2))?);
    lab.mirror.objects.insert(id, next.into_bytes());
    runtime.update(&second, &mut lab.mirror, 2)?;
    assert_eq!(lab.mirror.fetches, 5);
    assert!(!runtime.observe(Sample::scalar(2, 41, 0)?, 3, &trace(2))?);
    assert!(runtime.update(&first, &mut lab.mirror, 3).is_err());
    let mut restore = lab.grant(3, 1, GOL)?;
    assert!(
        runtime
            .update(&lab.sign(&restore)?, &mut lab.mirror, 3)
            .is_err()
    );
    restore.restore = true;
    runtime.update(&lab.sign(&restore)?, &mut lab.mirror, 3)?;
    assert!(runtime.observe(Sample::scalar(3, 41, 0)?, 3, &trace(2))?);
    assert!(runtime.update(&second, &mut lab.mirror, 3).is_err());
    assert_eq!(lab.mirror.fetches, 5);
    Ok(())
}

#[test]
fn repository_refuses_an_untrusted_root_before_fetching_targets() -> Result<()>
{
    use ringil_bridge::distribution::Tuf;
    let dir = tempfile::tempdir()?;
    assert!(Tuf::open(b"{}", dir.path(), dir.path()).is_err());
    Ok(())
}

#[path = "publication/repository.rs"]
mod publication;

#[test]
fn expired_or_foreign_metadata_cannot_supply_a_valid_assignment() -> Result<()>
{
    use ringil_bridge::distribution::Tuf;
    let lab = Lab::new()?;
    let signed = lab.sign(&lab.grant(1, 1, GOL)?)?;
    let expired = publication::expired(&signed, &[PLAN, GOL])?;
    let cache = tempfile::tempdir()?;
    let error = Tuf::open(&expired.root, expired.base.path(), cache.path())
        .err()
        .context("accepted expired timestamp")?;
    assert!(
        error.to_string().to_lowercase().contains("expir"),
        "{error}"
    );
    let other = publication::publish(&signed, &[PLAN, GOL])?;
    let cache = tempfile::tempdir()?;
    assert!(
        Tuf::open(&expired.root, other.base.path(), cache.path()).is_err()
    );
    Ok(())
}

#[test]
fn tuf_checks_the_whole_object_before_exposing_it() -> Result<()> {
    use ringil_bridge::distribution::Tuf;
    let lab = Lab::new()?;
    let assignment = lab.sign(&lab.grant(1, 1, GOL)?)?;
    let repo = publication::publish(&assignment, &[PLAN, GOL])?;
    let cache = tempfile::tempdir()?;
    let mut trusted = Tuf::open(&repo.root, repo.base.path(), cache.path())?;
    assert_eq!(trusted.assignment()?, assignment);
    let id = Target::new(GOL)?;
    assert_eq!(trusted.fetch(id)?, GOL);
    std::fs::write(
        repo.base.path().join("targets").join(id.to_string()),
        b"truncated",
    )?;
    assert!(trusted.fetch(id).is_err());
    Ok(())
}

#[cfg(feature = "onnx-tests")]
#[test]
fn signed_onnx_release_replays_offline_and_returns_a_bound_observation()
-> Result<()> {
    use opentelemetry::trace::{Span, Tracer, TracerProvider};
    use opentelemetry_sdk::trace::SdkTracerProvider;
    use ringil_bridge::distribution::Tuf;
    use ringil_core::deployment::Store;
    use ringil_perception::ScalarModel;
    let mut lab = Lab::new()?;
    lab.inventory.inference = Some("onnx.i32.v1".try_into()?);
    let mut grant = lab.grant(1, 1, GOL)?;
    let plan = std::str::from_utf8(PLAN)?.replace("false", "true");
    let weights = include_bytes!("../../../tests/fixtures/onnx/scalar.onnx");
    grant.workload.pipeline = Target::new(plan.as_bytes())?;
    grant.workload.model = Some(Model {
        engine: "onnx.i32.v1".try_into()?,
        weights: Target::new(weights)?,
    });
    let signed = lab.sign(&grant)?;
    let repo =
        publication::publish(&signed, &[plan.as_bytes(), GOL, weights])?;
    let cache = tempfile::tempdir()?;
    let disk = tempfile::tempdir()?;
    let mut source = Tuf::open(&repo.root, repo.base.path(), cache.path())?;
    let open = |store| {
        Runtime::<_, ScalarModel>::new(
            store,
            &lab.device,
            lab.director.public(),
            lab.inventory.clone(),
        )
    };
    let mut first = open(Disk::provision(disk.path())?)?;
    first.update(&source.assignment()?, &mut source, 10)?;
    drop(first);
    drop(source);
    drop(repo);
    let mut reboot = open(Disk::open(disk.path())?)?;
    reboot.resume(11)?;
    let provider = SdkTracerProvider::default();
    let tracer = provider.tracer("ringil.replay");
    let mut span = tracer.start("ringil.replay.evaluate");
    let context = span.span_context().clone();
    assert!(reboot.observe(Sample::scalar(1, 21, 10)?, 11, &context)?);
    span.end();
    drop(reboot);
    let sink = tempfile::tempdir()?;
    let mut ledger = Disk::provision(sink.path())?;
    let mut accepted = None;
    let mut reboot = open(Disk::open(disk.path())?)?;
    let sent = reboot.flush(12, |assignment, report| {
        Ok(lab.director.receive(
            &grant.device,
            assignment,
            report,
            12,
            |id, record| {
                assert_eq!(record.assignment, Target::new(&signed)?);
                assert_eq!(record.span_id, context.span_id().to_bytes());
                assert_eq!(record.trace_id, context.trace_id().to_bytes());
                ledger.cache(id, report).map_err(|_| Error::Denied)?;
                accepted = Some(id);
                Ok(())
            },
        )?)
    })?;
    assert_eq!(sent, 1);
    drop(ledger);
    let bytes = Disk::open(sink.path())?
        .read(accepted.context("missing commit")?)?
        .context("missing durable observation")?;
    let stored = grant.device.key.observation(&bytes)?;
    assert_eq!(
        (stored.observation, stored.score, stored.event),
        (21, 42, true)
    );
    println!(
        "Offline replay verified input={} score={} event={} trace_matched=true receipts={sent}",
        stored.observation, stored.score, stored.event
    );
    Ok(())
}

#[test]
fn checkpoint_enforces_queue_limits_before_reopening() -> Result<()> {
    let dir = tempfile::tempdir()?;
    drop(Disk::provision(dir.path())?);
    let path = dir.path().join("state");
    let checkpoint = |pending: Vec<Vec<u8>>| -> Result<_> {
        let value = serde_json::json!({
            "active": Target::new(b"assignment")?,
            "previous": null,
            "highest_revision": 1,
            "watermark": 32,
            "last_time": 1,
            "pending": pending,
        });
        std::fs::write(&path, serde_json::to_vec(&value)?)?;
        Ok(Disk::open(dir.path()).is_ok())
    };
    assert!(checkpoint(vec![vec![255; MAX_ENVELOPE]; 32])?);
    assert!(!checkpoint(vec![vec![1]; 33])?);
    assert!(!checkpoint(vec![vec![1; MAX_ENVELOPE + 1]])?);
    assert!(!checkpoint(vec![Vec::new()])?);
    let mut bytes =
        serde_json::to_vec(&ringil_core::deployment::Checkpoint::default())?;
    bytes.extend_from_slice(b"{}");
    std::fs::write(&path, &bytes)?;
    assert!(Disk::open(dir.path()).is_err());
    bytes.truncate(bytes.len() - 2);
    bytes.resize(1_100_001, b' ');
    std::fs::write(&path, bytes)?;
    assert!(Disk::open(dir.path()).is_err());
    Ok(())
}

#[test]
fn outbox_preserves_capture_signature_and_enforces_backpressure() -> Result<()>
{
    use ringil_core::deployment::Store;
    let dir = tempfile::tempdir()?;
    let mut lab = Lab::new()?;
    let signed = lab.sign(&lab.grant(1, 1, GOL)?)?;
    let open = |store| {
        Runtime::<_, NoInference>::new(
            store,
            &lab.device,
            lab.director.public(),
            lab.inventory.clone(),
        )
    };
    let mut run = open(Disk::provision(dir.path())?)?;
    run.update(&signed, &mut lab.mirror, 1)?;
    assert!(
        run.observe(Sample::scalar(1, 41, 0)?, 2, &trace(0))
            .is_err()
    );
    for id in 1..=32 {
        assert!(run.observe(Sample::scalar(id, 41, 0)?, 2, &trace(1))?);
    }
    assert!(
        run.observe(Sample::scalar(33, 41, 0)?, 2, &trace(1))
            .is_err()
    );

    drop(run);
    let path = dir.path().join("state");
    let mut state =
        serde_json::to_value(Disk::open(dir.path())?.checkpoint()?)?;
    let byte = state
        .get_mut("pending")
        .and_then(|queue| queue.get_mut(0))
        .and_then(|bytes| bytes.get_mut(0))
        .context("missing signature")?;
    *byte = serde_json::json!(
        byte.as_u64().context("missing signature byte")? ^ 1
    );
    std::fs::write(path, serde_json::to_vec(&state)?)?;
    let mut retry = open(Disk::open(dir.path())?)?;
    let mut attempts = 0;
    assert!(
        retry
            .flush(3, |_, _| {
                attempts += 1;
                bail!("invalid report sent")
            })
            .is_err()
    );
    assert_eq!(attempts, 0);
    Ok(())
}

#[test]
fn rollback_of_the_clock_cannot_revive_an_expired_assignment_after_reboot()
-> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut lab = Lab::new()?;
    let signed = lab.sign(&lab.grant(1, 1, GOL)?)?;
    let open = |store| {
        Runtime::<_, NoInference>::new(
            store,
            &lab.device,
            lab.director.public(),
            lab.inventory.clone(),
        )
    };
    let mut run = open(Disk::provision(dir.path())?)?;
    run.update(&signed, &mut lab.mirror, 1)?;
    run.observe(Sample::scalar(1, 41, 0)?, 2, &trace(1))?;
    assert!(
        run.observe(Sample::scalar(2, 41, 0)?, 100, &trace(1))
            .is_err()
    );
    drop(run);
    let mut reboot = open(Disk::open(dir.path())?)?;
    assert!(reboot.resume(99).is_err());
    let mut sends = 0;
    assert!(
        reboot
            .flush(200, |_, _| {
                sends += 1;
                bail!("expired")
            })
            .is_err()
    );
    assert_eq!(sends, 0);
    Ok(())
}

#[test]
fn disconnect_before_receipt_keeps_report_for_redelivery() -> Result<()> {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::Duration;
    let dir = tempfile::tempdir()?;
    let mut lab = Lab::new()?;
    let signed = lab.sign(&lab.grant(1, 1, GOL)?)?;
    let mut run = Runtime::<_, NoInference>::new(
        Disk::provision(dir.path())?,
        &lab.device,
        lab.director.public(),
        lab.inventory.clone(),
    )?;
    run.update(&signed, &mut lab.mirror, 1)?;
    run.observe(Sample::scalar(1, 41, 0)?, 2, &trace(1))?;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let mut client = TcpStream::connect_timeout(
        &listener.local_addr()?,
        Duration::from_secs(2),
    )?;
    client.set_read_timeout(Some(Duration::from_secs(2)))?;
    client.set_write_timeout(Some(Duration::from_secs(2)))?;
    let (mut peer, _) = listener.accept()?;
    peer.set_read_timeout(Some(Duration::from_secs(2)))?;
    assert!(
        run.flush(3, |_, report| {
            client.write_all(report)?;
            let mut bytes = vec![0; report.len()];
            peer.read_exact(&mut bytes)?;
            assert_eq!(report, bytes);
            peer.shutdown(std::net::Shutdown::Both)?;
            let mut missing = [0; 1];
            client.read_exact(&mut missing)?;
            Ok(missing.to_vec())
        })
        .is_err()
    );
    assert_eq!(
        run.flush(4, |grant, report| {
            Ok(lab.director.receive(
                &lab.inventory.device,
                grant,
                report,
                4,
                |_, _| Ok(()),
            )?)
        })?,
        1
    );
    Ok(())
}

#[test]
fn failure_to_commit_does_not_replace_the_program_or_advance_input()
-> Result<()> {
    use std::cell::Cell;

    use ringil_core::deployment::{Checkpoint, Store};

    struct Fallible<'a>(Disk, &'a Cell<bool>);
    impl Store for Fallible<'_> {
        fn checkpoint(&self) -> Result<Checkpoint> {
            self.0.checkpoint()
        }

        fn commit(&mut self, state: &Checkpoint) -> Result<()> {
            if self.1.get() {
                bail!("disk full");
            }
            self.0.commit(state)
        }

        fn read(&self, id: Target) -> Result<Option<Vec<u8>>> {
            self.0.read(id)
        }

        fn cache(&mut self, id: Target, bytes: &[u8]) -> Result<()> {
            self.0.cache(id, bytes)
        }
    }
    let dir = tempfile::tempdir()?;
    let fail = Cell::new(false);
    let mut lab = Lab::new()?;
    let mut run = Runtime::<_, NoInference>::new(
        Fallible(Disk::provision(dir.path())?, &fail),
        &lab.device,
        lab.director.public(),
        lab.inventory.clone(),
    )?;
    run.update(&lab.sign(&lab.grant(1, 1, GOL)?)?, &mut lab.mirror, 1)?;
    let next = std::str::from_utf8(GOL)?.replace(">= 40", ">= 50");
    let second = lab.sign(&lab.grant(2, 2, next.as_bytes())?)?;
    lab.mirror
        .objects
        .insert(Target::new(next.as_bytes())?, next.into_bytes());
    let sample = Sample::scalar(1, 41, 0)?;
    run.resume(2)?;
    fail.set(true);
    assert!(run.update(&second, &mut lab.mirror, 2).is_err());
    assert!(run.observe(sample, 2, &trace(1)).is_err());
    fail.set(false);
    assert!(run.observe(sample, 2, &trace(1))?);
    let intake = |grant: &[u8], report: &[u8]| -> Result<Vec<u8>> {
        Ok(lab.director.receive(
            &lab.inventory.device,
            grant,
            report,
            3,
            |_, _| Ok(()),
        )?)
    };
    fail.set(true);
    let mut sends = 0;
    for now in [3, 2, 3] {
        assert!(
            run.flush(now, |_, _| {
                sends += 1;
                bail!("time fence unavailable")
            })
            .is_err()
        );
    }
    assert_eq!(sends, 0);
    fail.set(false);
    run.resume(3)?;
    fail.set(true);
    assert!(run.flush(3, intake).is_err());
    fail.set(false);
    assert_eq!(run.flush(3, intake)?, 1);
    Ok(())
}

#[test]
fn corrupted_cache_and_missing_history_do_not_bootstrap_trust() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut lab = Lab::new()?;
    let signed = lab.sign(&lab.grant(1, 1, GOL)?)?;
    let open = |store| {
        Runtime::<_, NoInference>::new(
            store,
            &lab.device,
            lab.director.public(),
            lab.inventory.clone(),
        )
    };
    let mut run = open(Disk::provision(dir.path())?)?;
    let mut invalid = lab.grant(1, 1, GOL)?;
    invalid.restore = true;
    assert!(
        run.update(&lab.sign(&invalid)?, &mut lab.mirror, 1)
            .is_err()
    );
    assert_eq!(lab.mirror.fetches, 0);
    run.update(&signed, &mut lab.mirror, 1)?;
    drop(run);
    let path = dir.path().join(Target::new(GOL)?.to_string());
    std::fs::write(&path, vec![b'x'; GOL.len()])?;
    let mut reboot = open(Disk::open(dir.path())?)?;
    assert!(reboot.resume(3).is_err());
    assert!(
        reboot
            .observe(Sample::scalar(1, 41, 0)?, 4, &trace(1))
            .is_err()
    );
    let renewed = lab.sign(&lab.grant(2, 1, GOL)?)?;
    reboot.update(&renewed, &mut lab.mirror, 4)?;
    assert_eq!(lab.mirror.fetches, 3);
    drop(reboot);
    std::fs::remove_file(dir.path().join("state"))?;
    assert!(Disk::open(dir.path()).is_err());
    assert!(Disk::provision(dir.path()).is_err());
    Ok(())
}

#[test]
fn invalid_authority_abi_or_broken_dependencies_cannot_activate() -> Result<()>
{
    let dir = tempfile::tempdir()?;
    let mut lab = Lab::new()?;
    let grant = lab.grant(1, 1, GOL)?;
    let signed = lab.sign(&grant)?;
    let mut local = lab.inventory.clone();
    local.capacity = ResourceVector::new(1, 1, 0, 0);
    let mut small = Runtime::<_, NoInference>::new(
        Disk::provision(dir.path())?,
        &lab.device,
        lab.director.public(),
        local,
    )?;
    assert!(small.update(&signed, &mut lab.mirror, 1).is_err());
    drop(small);
    let mut runtime = Runtime::<_, NoInference>::new(
        Disk::open(dir.path())?,
        &lab.device,
        lab.director.public(),
        lab.inventory.clone(),
    )?;
    let mut forged = signed.clone();
    forged.pop().context("missing signature")?;
    assert!(runtime.update(&forged, &mut lab.mirror, 2).is_err());
    let foreign = Lab::new()?;
    let other = lab.director.publish(
        &foreign.grant(1, 1, GOL)?,
        &foreign.device.attest(&foreign.inventory)?,
        foreign.inventory.challenge,
        1,
    )?;
    assert!(runtime.update(&other, &mut lab.mirror, 2).is_err());
    assert_eq!(lab.mirror.fetches, 0);
    runtime.update(&signed, &mut lab.mirror, 2)?;
    let broken = b"invalid GOL";
    lab.mirror
        .objects
        .insert(Target::new(broken)?, broken.to_vec());
    let candidate = lab.sign(&lab.grant(2, 2, broken)?)?;
    assert!(runtime.update(&candidate, &mut lab.mirror, 3).is_err());
    assert!(runtime.observe(Sample::scalar(1, 41, 0)?, 3, &trace(1))?);
    Ok(())
}

#[test]
fn raw_capture_requires_local_necessity_and_a_matching_one_shot_permit()
-> Result<()> {
    use ringil_core::deployment::Retention;
    let dir = tempfile::tempdir()?;
    let mut lab = Lab::new()?;
    let signed = lab.sign(&lab.grant(1, 1, GOL)?)?;
    let mut run = Runtime::<_, NoInference>::new(
        Disk::provision(dir.path())?,
        &lab.device,
        lab.director.public(),
        lab.inventory.clone(),
    )?;
    run.update(&signed, &mut lab.mirror, 1)?;
    let bytes = b"private sample";
    let mut held = Retention::new(32, 5)?;
    assert!(Retention::new(0, 5).is_err());
    assert!(Retention::new(9 << 20, 1).is_err());
    assert!(Retention::new(32, 301).is_err());
    assert!(
        run.retain_latest(&mut held, Media::Audio, bytes, 2)
            .is_err()
    );
    run.observe(Sample::scalar(1, 41, 0)?, 2, &trace(3))?;
    assert!(
        run.retain_latest(&mut held, Media::Audio, &[0; 33], 2)
            .is_err()
    );
    run.retain_latest(&mut held, Media::Audio, bytes, 2)?;
    let mut report = Vec::new();
    run.flush_reports(3, |message| {
        assert!(!message.windows(bytes.len()).any(|w| w == bytes));
        report.extend_from_slice(message);
        Ok(lab.director.receive(
            &lab.inventory.device,
            &signed,
            message,
            3,
            |_, _| Ok(()),
        )?)
    })?;
    let request = held.request(Purpose::Incident, 3)?;
    assert_eq!(
        request,
        RawPermit {
            assignment: Target::new(&signed)?,
            report: Target::new(&report)?,
            payload: Target::new(bytes)?,
            media: Media::Audio,
            purpose: Purpose::Incident,
            valid_from: 3,
            expires: 7,
        }
    );
    let sign = |request| {
        lab.director.authorize_raw(
            &lab.inventory.device,
            &signed,
            &report,
            request,
            3,
        )
    };
    let permit = sign(&request)?;
    let mut calls = 0;
    let mut send = |payload: &[u8]| {
        calls += 1;
        assert_eq!(payload, bytes);
        Ok(())
    };
    for bad in [
        &signed,
        &sign(&RawPermit {
            media: Media::Video,
            ..request
        })?,
        &sign(&RawPermit {
            payload: Target::new(b"other")?,
            ..request
        })?,
    ] {
        assert!(
            run.release(&mut held, bad, Purpose::Incident, 3, &mut send)
                .is_err()
        );
    }
    assert!(
        run.release(&mut held, &permit, Purpose::Calibration, 3, &mut send)
            .is_err()
    );
    run.release(&mut held, &permit, Purpose::Incident, 4, &mut send)?;
    assert!(
        run.release(&mut held, &permit, Purpose::Incident, 4, &mut send)
            .is_err()
    );
    assert_eq!(calls, 1);
    assert!(held.request(Purpose::Incident, 4).is_err());
    run.observe(Sample::scalar(2, 41, 0)?, 5, &trace(4))?;
    run.retain_latest(&mut held, Media::Lidar, bytes, 5)?;
    assert!(held.purge(9)?.is_none());
    assert_eq!(held.purge(10)?, Some(bytes.len()));
    assert!(held.purge(11)?.is_none());
    assert!(held.purge(10).is_err());
    run.observe(Sample::scalar(3, 43, 0)?, 12, &trace(5))?;
    run.retain_latest(&mut held, Media::Video, bytes, 12)?;
    let request = held.request(Purpose::Calibration, 12)?;
    let mut approval = None;
    run.flush_reports(12, |message| {
        let receipt = lab.director.receive(
            &lab.inventory.device,
            &signed,
            message,
            12,
            |_, _| Ok(()),
        )?;
        if Target::new(message)? == request.report {
            approval = Some(lab.director.authorize_raw(
                &lab.inventory.device,
                &signed,
                message,
                &request,
                12,
            )?);
        }
        Ok(receipt)
    })?;
    let permit = approval.context("missing calibration approval")?;
    let mut attempts = 0;
    for _ in 0..2 {
        assert!(
            run.release(&mut held, &permit, Purpose::Calibration, 12, |_| {
                attempts += 1;
                bail!("transport disconnected")
            })
            .is_err()
        );
    }
    assert_eq!(attempts, 1);
    Ok(())
}

#[cfg(feature = "onnx-tests")]
#[test]
fn tensor_abi_checks_layout_values_and_provider_before_activation()
-> Result<()> {
    use ringil_core::deployment::{Inference, Program};
    use ringil_perception::TensorModel;
    use vision_orchestration::inference::TensorSession;
    let model = include_bytes!("../../../tests/fixtures/onnx/yolo26s.onnx");
    let load = || TensorModel::load("onnx.f32.v1", model);
    let mut session = load()?;
    assert_eq!(session.shapes().0.dimensions(), &[1, 3, 64, 64]);
    assert!(session.score(0).is_err());
    assert!(session.run(&[0.0], |_| Ok(())).is_err());
    let mut input = vec![0.0; 12288];
    assert_eq!(session.run(&input, |out| Ok(out.len()))?, 6);
    let plan = include_str!("../../../tests/fixtures/tensor.json");
    for invalid in [
        plan.replace("64,64", "64,65"),
        plan.replace("1,1,6", "1,1,7"),
        plan.replace(":4,", ":6,"),
        plan.replace(":100}", ":0}"),
    ] {
        assert!(
            Program::compile(invalid.as_bytes(), GOL, Some(load()?)).is_err()
        );
    }
    assert!(Program::compile(PLAN, GOL, Some(load()?)).is_err());
    let scalar = std::str::from_utf8(PLAN)?.replace("false", "true");
    assert!(Program::compile(scalar.as_bytes(), GOL, Some(load()?)).is_err());
    let mut run = Program::compile(plan.as_bytes(), GOL, Some(session))?;
    assert_eq!(run.evaluate(Sample::tensor(1, &input, 0)?)?, (50, true));
    input.fill(f32::NAN);
    assert!(run.evaluate(Sample::tensor(2, &input, 0)?).is_err());
    assert!(TensorModel::load("unknown", model).is_err());
    assert!(
        TensorModel::load(
            "onnx.f32.v1",
            include_bytes!("../../../tests/fixtures/onnx/scalar.onnx")
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn signed_heartbeat_only_elides_repeats_and_preserves_watermarks() -> Result<()>
{
    use ringil_core::deployment::Retention;
    let mut lab = Lab::new()?;
    let plan =
        std::str::from_utf8(PLAN)?.replace('}', r#","heartbeat_ns":10}"#);
    let mut grant = lab.grant(1, 1, GOL)?;
    grant.workload.pipeline = Target::new(plan.as_bytes())?;
    lab.mirror
        .objects
        .insert(grant.workload.pipeline, plan.into_bytes());
    let dir = tempfile::tempdir()?;
    let mut run = Runtime::<_, NoInference>::new(
        Disk::provision(dir.path())?,
        &lab.device,
        lab.director.public(),
        lab.inventory.clone(),
    )?;
    run.update(&lab.sign(&grant)?, &mut lab.mirror, 1)?;
    let mut held = Retention::new(8, 1)?;
    for (t, value) in
        [(1, 41), (10, 41), (11, 41), (12, 42), (13, 30), (14, 30)]
    {
        assert_eq!(
            run.observe(Sample::scalar(t, value, 0)?, 2, &trace(1))?,
            value >= 40
        );
    }
    assert!(
        run.retain_latest(&mut held, Media::Audio, b"stale", 2)
            .is_err()
    );
    drop(run);
    let mut run = Runtime::<_, NoInference>::new(
        Disk::open(dir.path())?,
        &lab.device,
        lab.director.public(),
        lab.inventory.clone(),
    )?;
    run.resume(3)?;
    assert!(
        run.observe(Sample::scalar(14, 30, 0)?, 3, &trace(1))
            .is_err()
    );
    run.observe(Sample::scalar(15, 30, 0)?, 3, &trace(1))?;
    let mut received = Vec::new();
    let signed = lab.sign(&grant)?;
    run.flush_reports(3, |bytes| {
        Ok(lab.director.receive(
            &grant.device,
            &signed,
            bytes,
            3,
            |_, record| {
                received.push(record.timestamp_ns.get());
                Ok(())
            },
        )?)
    })?;
    assert_eq!(received, [1, 11, 12, 13, 15]);
    Ok(())
}

#[cfg(feature = "onnx-tests")]
#[path = "publication/video.rs"]
mod video;
