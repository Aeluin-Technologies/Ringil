//! Exercise the shipping RGB, ONNX, tracker, GOL and Arrow path on a fixed
//! clip.
#![cfg(feature = "onnx-tests")]

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use dora_node_api::arrow_v59::array::{Array, UInt64Array};
use ringil_core::ObstacleContract;
use ringil_perception::{
    CameraFrame, InstinctEvent, InstinctPipeline, MAX_DETECTIONS, PixelOrder,
    encode_obstacles_to_arrow,
};

const WIDTH: u32 = 640;
const HEIGHT: u32 = 286;
const FRAMES: usize = 577;

#[test]
fn video_replay_keeps_tracks_and_validates_every_batch() -> Result<()> {
    let contract = ObstacleContract::load()?;
    let mut pipeline = InstinctPipeline::new(std::env::var("MODEL_DIR")?)
        .map_err(|error| anyhow::anyhow!("{error:#}"))?;
    ensure!(
        pipeline.embeddings().is_none(),
        "unexpected embedding capability"
    );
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
            "tests/test_sample.mp4",
            "-map",
            "0:v:0",
            "-fps_mode",
            "passthrough",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .context("missing FFmpeg")?;
    let output = decoder.stdout.take().context("missing frame stream")?;
    let result = measure(output, &mut pipeline, &contract);
    let status = decoder.wait()?;
    result?;
    ensure!(status.success(), "video decode failed: {status}");
    Ok(())
}

fn measure(
    mut output: impl Read,
    pipeline: &mut InstinctPipeline,
    contract: &ObstacleContract,
) -> Result<()> {
    let mut pixels = vec![0u8; (WIDTH * HEIGHT * 3) as usize];
    let mut events = Vec::with_capacity(MAX_DETECTIONS * 3);
    let mut times = Vec::with_capacity(FRAMES);
    let (mut batches, mut observations, mut continuations) = (0, 0, 0);
    let mut previous = Vec::with_capacity(MAX_DETECTIONS);
    let mut current = Vec::with_capacity(MAX_DETECTIONS);
    for index in 0..FRAMES {
        output
            .read_exact(&mut pixels)
            .with_context(|| format!("incomplete frame {index}"))?;
        let start = Instant::now();
        let frame = CameraFrame::new(
            WIDTH,
            HEIGHT,
            WIDTH * 3,
            PixelOrder::Rgb,
            &pixels,
        )
        .map_err(|e| anyhow::anyhow!("{e}"))?;
        pipeline
            .process_camera(frame, &mut events)
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        let batch = encode_obstacles_to_arrow(contract, &events)?;
        times.push(start.elapsed());
        ensure!(
            !events.iter().any(|e| matches!(
                e,
                InstinctEvent::PersonIdentityExtracted { .. }
            )),
            "unexpected embedding"
        );
        current.clear();
        let expected = events
            .iter()
            .filter(|e| matches!(e, InstinctEvent::ObstacleDetected { .. }))
            .count();
        ensure!(
            batch.as_ref().map_or(0, Array::len) == expected,
            "partial frame"
        );
        if let Some(batch) = batch {
            ensure!(
                (1..=MAX_DETECTIONS).contains(&batch.len()),
                "invalid batch size"
            );
            let ids = batch
                .column_by_name("id")
                .and_then(|a| a.as_any().downcast_ref::<UInt64Array>())
                .context("invalid ID column")?;
            ensure!(ids.null_count() == 0, "missing ID");
            for &id in ids.values() {
                ensure!(
                    id != 0 && !current.contains(&id),
                    "invalid or duplicate ID"
                );
                continuations += usize::from(previous.contains(&id));
                current.push(id);
            }
            batches += 1;
            observations += batch.len();
        }
        std::mem::swap(&mut previous, &mut current);
    }
    ensure!(
        output.read(&mut [0u8; 1])? == 0,
        "unexpected trailing frames"
    );
    times.sort_unstable();
    let percentile = |p: usize| -> Result<Duration> {
        times
            .get((FRAMES * p).div_ceil(100) - 1)
            .copied()
            .context("missing timings")
    };
    eprintln!(
        "frames={FRAMES} batches={batches} observations={observations} matched_previous={continuations} p50={:?} p95={:?} p99={:?}",
        percentile(50)?,
        percentile(95)?,
        percentile(99)?
    );
    ensure!(
        batches == FRAMES,
        "unexpected empty frames in reference clip"
    );
    if std::env::var_os("RINGIL_TEST_YOLO26S").is_some() {
        ensure!(
            observations > FRAMES && continuations >= FRAMES - 1,
            "expected multiple tracked obstacles"
        );
    } else {
        ensure!(
            observations == FRAMES && continuations == FRAMES - 1,
            "synthetic detection lost its track"
        );
    }
    Ok(())
}

#[test]
fn scalar_adapter_denies_incompatible_engines_and_malformed_sessions()
-> Result<()> {
    use ringil_core::deployment::Inference;
    use ringil_perception::ScalarModel;
    assert!(ScalarModel::load("unavailable", b"").is_err());
    assert!(ScalarModel::load("onnx.i32.v1", b"invalid").is_err());
    let path = std::path::PathBuf::from(std::env::var("MODEL_DIR")?);
    let detector = std::fs::read(path.join("yolo26s.onnx"))?;
    assert!(ScalarModel::load("onnx.i32.v1", &detector).is_err());
    Ok(())
}
