use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use crate::CameraFrame;
use eyre::{Context, Result};
use flume;
use image::{DynamicImage, RgbImage};

use crate::events::{InstinctEvent, ObjectClass, OrientedBoundingBox};
use crate::models::buffalo::BuffaloExtractor;
use crate::models::yolo::YoloDetector;
use crate::tracking::bytetrack::ByteTrack;

struct BuffaloJob {
    track_id: u64,
    full_image: Arc<DynamicImage>,
    bbox: [f32; 4],
}

pub struct InstinctPipeline {
    yolo: YoloDetector,
    tracker: ByteTrack,
    buffalo_tx: Option<flume::Sender<BuffaloJob>>,
    buffalo_rx: Option<flume::Receiver<InstinctEvent>>,
    tracking_cache: Vec<([f32; 4], f32, i64)>,
    evicted: opentelemetry::metrics::Counter<u64>,
}

impl InstinctPipeline {
    /// Create a new [`InstinctPipeline`].
    pub fn new() -> Result<Self> {
        let yolo = YoloDetector::new(get_model_path("yolo26s.onnx"))
            .context("Failed to load YOLO model")?;
        let tracker = ByteTrack::new(0.5, 180, 0.8, 0.1);

        Ok(Self {
            yolo,
            tracker,
            buffalo_tx: None,
            buffalo_rx: None,
            tracking_cache: Vec::with_capacity(crate::MAX_DETECTIONS),
            evicted: opentelemetry::global::meter("ringil.perception")
                .u64_counter("ringil.perception.tracks.evicted")
                .build(),
        })
    }

    /// Initialize optional inference outside the frame loop and retain at most
    /// one queued image. Dropping the receiver fences results from a prior run.
    pub fn extract_embeddings(&mut self, enabled: bool) -> Result<()> {
        if !enabled {
            self.buffalo_tx = None;
            self.buffalo_rx = None;
        } else if self.buffalo_tx.is_none() {
            let model = BuffaloExtractor::new(get_model_path("buffalo_s"))?;
            let (tx, rx) = flume::bounded(1);
            let (results, events) = flume::bounded(16);
            Self::spawn_buffalo_worker(model, rx, results)?;
            self.buffalo_tx = Some(tx);
            self.buffalo_rx = Some(events);
        }
        Ok(())
    }

    pub fn embeddings(&self) -> Option<&flume::Receiver<InstinctEvent>> {
        self.buffalo_rx.as_ref()
    }

    /// Processes a single frame and returns a batch of immediate events.
    pub fn process_frame(
        &mut self,
        image: DynamicImage,
    ) -> Result<Vec<InstinctEvent>> {
        let rgb = image.into_rgb8();
        self.detect(CameraFrame::rgb(&rgb)?)?;
        let mut events = Vec::with_capacity(self.tracking_cache.len() * 2);
        self.track(&mut events, || Ok(rgb))?;
        Ok(events)
    }

    /// Synchronous callers retain ownership of both the camera frame and event buffer.
    pub fn process_camera(
        &mut self,
        frame: CameraFrame<'_>,
        events: &mut Vec<InstinctEvent>,
    ) -> Result<()> {
        events.clear();
        self.detect(frame)?;
        self.track(events, || frame.to_rgb())
    }

    fn detect(&mut self, frame: CameraFrame<'_>) -> Result<()> {
        self.tracking_cache.clear();
        self.yolo.detect_frame(frame, |obb, score, class| {
            self.tracking_cache
                .push((obb.to_tlwh(), score, class as i64));
        })
    }

    fn track(
        &mut self,
        events: &mut Vec<InstinctEvent>,
        retain: impl FnOnce() -> Result<RgbImage>,
    ) -> Result<()> {
        let active_tracks = self.tracker.update(&self.tracking_cache)?;
        let shared_image = if self.buffalo_tx.is_some()
            && active_tracks.iter().any(|track| {
                track.tracklet_len == 0
                    && track.is_activated
                    && track.class_id == ObjectClass::Person as i64
            }) {
            Some(Arc::new(DynamicImage::ImageRgb8(retain()?)))
        } else {
            None
        };

        for track in active_tracks {
            let class = ObjectClass::from(track.class_id);

            let [left, top, width, height] = track.tlwh;
            let obb = OrientedBoundingBox {
                cx: left + width / 2.0,
                cy: top + height / 2.0,
                width,
                height,
                angle: 0.0,
            };

            events.push(InstinctEvent::ObstacleDetected {
                id: track.track_id,
                class,
                obb,
                confidence: track.score,
            });

            if class == ObjectClass::Person {
                events.push(InstinctEvent::PersonTracked {
                    track_id: track.track_id,
                    obb,
                });

                if let (Some(tx), Some(shared)) =
                    (&self.buffalo_tx, &shared_image)
                    && track.tracklet_len == 0
                    && track.is_activated
                    && let Err(err) = tx.try_send(BuffaloJob {
                        track_id: track.track_id,
                        full_image: Arc::clone(shared),
                        bbox: track.tlwh,
                    })
                {
                    tracing::warn!(
                        disconnected = matches!(
                            err,
                            flume::TrySendError::Disconnected(_)
                        ),
                        "embedding work rejected"
                    );
                }
            }
        }

        if self.tracker.evicted() != 0 {
            self.evicted
                .add(u64::try_from(self.tracker.evicted())?, &[]);
            tracing::warn!(
                evicted = self.tracker.evicted(),
                "lost track history saturated"
            );
        }
        for &lost_id in self.tracker.lost_ids() {
            events.push(InstinctEvent::TrackLost(lost_id));
        }

        Ok(())
    }

    fn spawn_buffalo_worker(
        mut buffalo: BuffaloExtractor,
        rx: flume::Receiver<BuffaloJob>,
        event_tx: flume::Sender<InstinctEvent>,
    ) -> Result<()> {
        thread::Builder::new()
            .name("ringil-embedding".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    if event_tx.is_disconnected() {
                        break;
                    }
                    let [left, top, width, height] = job.bbox;
                    let x = left.max(0.0) as u32;
                    let y = top.max(0.0) as u32;
                    let w = width
                        .min(job.full_image.width().saturating_sub(x) as f32)
                        as u32;
                    let h = height
                        .min(job.full_image.height().saturating_sub(y) as f32)
                        as u32;

                    if w > 0 && h > 0 {
                        let cropped = job.full_image.crop_imm(x, y, w, h);

                        let local_box = [
                            0.0,
                            0.0,
                            cropped.width() as f32,
                            cropped.height() as f32,
                        ];

                        match buffalo.extract(&cropped, local_box) {
                            Ok(embedding) => {
                                if let Err(err) = event_tx.try_send(
                                    InstinctEvent::PersonIdentityExtracted {
                                        track_id: job.track_id,
                                        embedding,
                                    },
                                ) {
                                    if matches!(
                                        err,
                                        flume::TrySendError::Disconnected(_)
                                    ) {
                                        break;
                                    }
                                    tracing::warn!(
                                        "embedding queue saturated"
                                    );
                                }
                            },
                            Err(err) => {
                                tracing::debug!(
                                    track_id = ?job.track_id,
                                    ?err,
                                    "failed to extract person re-id embedding"
                                );
                            },
                        }
                    }
                }
            })?;
        Ok(())
    }
}

fn get_model_path(model_name: &str) -> PathBuf {
    if let Ok(env_path) = std::env::var("MODEL_DIR") {
        return Path::new(&env_path).join(model_name);
    }

    if let Some(manifest_dir) = option_env!("CARGO_MANIFEST_DIR") {
        let crate_path = Path::new(manifest_dir);
        if let Some(workspace_root) =
            crate_path.parent().and_then(|p| p.parent())
        {
            let model_path = workspace_root.join("models").join(model_name);
            if model_path.exists() {
                return model_path;
            }
        }
    }

    Path::new("models").join(model_name)
}

#[cfg(all(test, feature = "onnx-tests"))]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn disabled_worker_owns_no_frames_and_opt_in_preserves_track_identity()
    -> Result<()> {
        let mut pipeline = InstinctPipeline::new()?;
        assert!(pipeline.buffalo_tx.is_none());
        pipeline.extract_embeddings(true)?;
        let frame = DynamicImage::new_rgb8(64, 64);
        let events = pipeline.process_frame(frame)?;
        let id = events
            .iter()
            .find_map(|event| match event {
                InstinctEvent::PersonTracked { track_id, .. } => {
                    Some(*track_id)
                },
                _ => None,
            })
            .ok_or_else(|| eyre::eyre!("missing track"))?;
        let event = pipeline
            .embeddings()
            .ok_or_else(|| eyre::eyre!("missing worker"))?
            .recv_timeout(Duration::from_secs(8))?;
        let InstinctEvent::PersonIdentityExtracted {
            track_id,
            embedding,
        } = event
        else {
            eyre::bail!("unexpected worker response");
        };
        assert_eq!(track_id, id);
        assert_eq!(embedding.len(), 512);
        assert!(embedding.iter().all(|value| *value == 0.125));
        pipeline.extract_embeddings(false)?;
        assert!(pipeline.buffalo_tx.is_none());
        Ok(())
    }
}

#[cfg(all(test, feature = "onnx-tests"))]
#[test]
fn borrowed_frames_reuse_storage_and_never_repeat_stale_events() -> Result<()>
{
    use crate::{CameraFrame, MAX_DETECTIONS, PixelOrder};
    let mut pipeline = InstinctPipeline::new()?;
    let mut events = Vec::with_capacity(MAX_DETECTIONS * 3);
    let buffers = (events.as_ptr(), pipeline.tracking_cache.as_ptr());
    let mut bytes = vec![0u8; 64 * 193];
    for (order, expected) in
        [(PixelOrder::Rgb, 0.75), (PixelOrder::Bgr, 0.5625)]
    {
        *bytes
            .get_mut(63 * 193)
            .ok_or_else(|| eyre::eyre!("missing last row"))? = 255;
        let frame = CameraFrame::new(64, 64, 193, order, &bytes)?;
        pipeline.process_camera(frame, &mut events)?;
        assert_eq!(events.len(), 2);
        let Some(InstinctEvent::ObstacleDetected { id, confidence, .. }) =
            events.first()
        else {
            eyre::bail!("missing detection")
        };
        assert_eq!((*id, *confidence), (1, expected));
        assert_eq!(
            buffers,
            (events.as_ptr(), pipeline.tracking_cache.as_ptr())
        );
    }
    Ok(())
}
