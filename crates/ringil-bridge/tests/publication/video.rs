//! Isolated CPU replay with an integer oracle independent of model execution.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use opentelemetry::trace::{Span, Tracer, TracerProvider};
use opentelemetry_sdk::trace::SdkTracerProvider;
use ringil_bridge::distribution::{Disk, Tuf};
use ringil_core::deployment::{Backend, Runtime, Sample};
use ringil_perception::TensorModel;
use vision_orchestration::deployment::{Model, Target};

use super::{GOL, Lab, publication};

const FRAMES: usize = 577;
const PIXELS: usize = 64 * 64;
const VIDEO: &str = "../ringil-perception/tests/test_sample.mp4";

#[test]
fn signed_video_returns_only_changed_gol_facts() -> Result<()> {
    let mut lab = Lab::new()?;
    let engine = Backend::Cpu.abi();
    lab.inventory.inference = Some(engine.try_into()?);
    let weights =
        include_bytes!("../../../../tests/fixtures/onnx/yolo26s.onnx");
    let plan = include_str!("../../../../tests/fixtures/tensor.json").replace(
        "\"max_age_ms\"",
        "\"heartbeat_ns\":1000000000,\"max_age_ms\"",
    );
    let source = std::str::from_utf8(GOL)?.replace(">= 40", ">= 68");
    let mut grant = lab.grant(1, 1, source.as_bytes())?;
    grant.workload.pipeline = Target::new(plan.as_bytes())?;
    grant.workload.model = Some(Model {
        engine: engine.try_into()?,
        weights: Target::new(weights)?,
    });
    let signed = lab.sign(&grant)?;
    let repo = publication::publish(
        &signed,
        &[plan.as_bytes(), source.as_bytes(), weights],
    )?;
    let mut download = 0;
    for name in ["metadata", "targets"] {
        for entry in std::fs::read_dir(repo.base.path().join(name))? {
            download += entry?.metadata()?.len();
        }
    }
    let metadata = tempfile::tempdir()?;
    let disk = tempfile::tempdir()?;
    let mut mirror = Tuf::open(&repo.root, repo.base.path(), metadata.path())?;
    let mut worker = Runtime::<_, TensorModel>::new(
        Disk::provision(disk.path())?,
        &lab.device,
        lab.director.public(),
        lab.inventory.clone(),
    )?;
    worker.update(&mirror.assignment()?, &mut mirror, 10)?;
    drop(mirror);
    drop(repo);
    let mut decoder = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-xerror",
            "-protocol_whitelist",
            "file",
            "-threads",
            "1",
            "-i",
            VIDEO,
            "-vf",
            "scale=64:64:flags=bilinear",
            "-fps_mode",
            "passthrough",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .spawn()?;
    let stream = decoder.stdout.take().context("missing decoded video")?;
    let result = replay(stream, &mut worker, &lab, &signed);
    let status = decoder.wait()?;
    result?;
    ensure!(status.success(), "video decoder failed");
    println!(
        "distribution_bytes={download} compressed_clip_bytes={}",
        std::fs::metadata(VIDEO)?.len()
    );
    Ok(())
}

fn replay(
    mut stream: impl Read,
    worker: &mut Runtime<'_, Disk, TensorModel>,
    lab: &Lab,
    signed: &[u8],
) -> Result<()> {
    let provider = SdkTracerProvider::default();
    let tracer = provider.tracer("ringil.video");
    let mut rgb = vec![0u8; PIXELS * 3];
    let mut input = vec![0f32; PIXELS * 3];
    let mut local = Vec::with_capacity(FRAMES);
    let mut roundtrip = Vec::with_capacity(FRAMES);
    let mut compute = Vec::with_capacity(FRAMES);
    let mut latest = None;
    let mut uploaded = 0;
    let mut receipts = 0;
    let mut positive = 0;
    let mut max_error = 0;
    let assignment = Target::new(signed)?;
    for index in 0..FRAMES {
        stream.read_exact(&mut rgb)?;
        let expected = prepare(&rgb, &mut input)?;
        let tick = u64::try_from(index)?;
        let now = 10 + tick / 60;
        let stamp = 1 + tick * 1_000_000_000 / 60;
        let mut span = tracer.start("ringil.video.evaluate");
        let start = Instant::now();
        let event = worker.observe(
            Sample::tensor(stamp, &input, 0)?,
            now,
            span.span_context(),
        )?;
        local.push(start.elapsed().as_nanos());
        span.end();
        worker.flush_reports(now, |message| {
            uploaded += message.len();
            let receipt = lab.director.receive(
                &lab.inventory.device,
                signed,
                message,
                now,
                |_, record| {
                    assert_eq!(record.assignment, assignment);
                    assert_eq!(record.timestamp_ns.get(), stamp);
                    assert_eq!(record.score, record.observation);
                    compute.push(u128::from(record.duration_ns));
                    latest = Some((record.score, record.event));
                    Ok(())
                },
            )?;
            receipts += receipt.len();
            Ok(receipt)
        })?;
        roundtrip.push(start.elapsed().as_nanos());
        let (score, reported) =
            latest.context("missing initial observation")?;
        max_error = max_error.max(expected.abs_diff(score));
        assert_eq!(reported, event);
        assert_eq!(event, expected >= 68);
        positive += usize::from(event);
    }
    assert_eq!(stream.read(&mut [0])?, 0);
    assert!((1..FRAMES).contains(&positive));
    assert!(max_error <= 1);
    assert!(compute.len() < FRAMES);
    assert!(uploaded + receipts < FRAMES * rgb.len());
    println!(
        "frames={FRAMES} events={positive} max_error={max_error} reports={} input_bytes={} report_bytes={uploaded} receipt_bytes={receipts} raw_export_bytes=0",
        compute.len(),
        FRAMES * rgb.len()
    );
    for (name, times) in [
        ("compute", compute),
        ("durable", local),
        ("roundtrip", roundtrip),
    ] {
        percentiles(name, times)?;
    }
    Ok(())
}

fn prepare(rgb: &[u8], input: &mut [f32]) -> Result<i32> {
    for (index, plane) in
        input.as_chunks_mut::<PIXELS>().0.iter_mut().enumerate()
    {
        for (out, value) in
            plane.iter_mut().zip(rgb.iter().skip(index).step_by(3))
        {
            *out = f32::from(*value) / 255.0;
        }
    }
    // The synthetic graph adds 1/2 to a weighted sample at (0, 63).
    let [r, g, b] = rgb
        .as_chunks::<3>()
        .0
        .get(63 * 64)
        .context("missing pixel")?
        .map(i32::from);
    Ok(50 + ((4 * r + 2 * g + b) * 100 + 2040) / 4080)
}

fn percentiles(name: &str, mut values: Vec<u128>) -> Result<()> {
    values.sort_unstable();
    for p in [50, 95, 99] {
        let rank = (p * values.len()).div_ceil(100);
        let value = values
            .get(rank.checked_sub(1).context("empty timing series")?)
            .context("missing percentile")?;
        println!("{name}_p{p}_ns={value}");
    }
    Ok(())
}
