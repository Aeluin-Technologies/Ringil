use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use eyre::{Context, Result};
use image::DynamicImage;
use num_traits::ToPrimitive;

use crate::CameraFrame;
use crate::events::{InstinctEvent, ObjectClass, OrientedBoundingBox};
use crate::models::buffalo::BuffaloExtractor;
use crate::models::yolo::YoloDetector;
use crate::tracking::bytetrack::ByteTrack;

struct BuffaloJob {
    track_id: u64,
    full_image: Arc<DynamicImage>,
    bbox: [f32; 4],
}

impl BuffaloJob {
    /// Constrain a predicted track to the retained image before copying
    /// pixels.
    fn crop_bounds(&self) -> Option<[u32; 4]> {
        let [left, top, width, height] = self.bbox;
        if !self.bbox.iter().all(|v| v.is_finite()) {
            return None;
        }
        let x = left.max(0.0).floor().to_u32()?;
        let y = top.max(0.0).floor().to_u32()?;
        let w = width
            .floor()
            .to_u32()?
            .min(self.full_image.width().checked_sub(x)?);
        let h = height
            .floor()
            .to_u32()?
            .min(self.full_image.height().checked_sub(y)?);
        (w != 0 && h != 0).then_some([x, y, w, h])
    }
}

#[test]
fn worker_crops_reject_invalid_geometry_and_clip_to_the_frame() {
    let job = |bbox| BuffaloJob {
        track_id: 7,
        full_image: Arc::new(DynamicImage::new_rgb8(8, 6)),
        bbox,
    };
    assert_eq!(job([3.8, 4.1, 50.0, 4.0]).crop_bounds(), Some([3, 4, 5, 2]));
    assert_eq!(job([-1.0, 1.0, 2.0, 3.0]).crop_bounds(), Some([0, 1, 2, 3]));
    for bbox in [
        [f32::NAN, 1.0, 4.0, 4.0],
        [1.0, 1.0, f32::INFINITY, 4.0],
        [8.0, 1.0, 4.0, 4.0],
        [1.0, 1.0, -4.0, 4.0],
        [1.0, 1.0, 0.1, 4.0],
    ] {
        assert_eq!(job(bbox).crop_bounds(), None);
    }
}

/// Stateful detector and tracker for one ordered camera stream.
pub struct InstinctPipeline {
    model_dir: PathBuf,
    yolo: YoloDetector,
    tracker: ByteTrack,
    buffalo_tx: Option<flume::Sender<BuffaloJob>>,
    buffalo_rx: Option<flume::Receiver<InstinctEvent>>,
    tracking_cache: Vec<([f32; 4], f32, i64)>,
    evicted: opentelemetry::metrics::Counter<u64>,
}

impl InstinctPipeline {
    /// Bind all workers to the same deployment directory, independent of the
    /// working directory.
    ///
    /// # Errors
    /// Rejects relative paths, unavailable runtimes and incompatible model
    /// graphs.
    pub fn new(model_dir: impl Into<PathBuf>) -> Result<Self> {
        let model_dir = model_dir.into();
        eyre::ensure!(
            model_dir.is_absolute(),
            "expected an absolute model directory"
        );
        let yolo = YoloDetector::new(model_dir.join("yolo26s.onnx"))
            .context("Failed to load YOLO model")?;
        let tracker = ByteTrack::new(0.5, 180, 0.8, 0.1);

        Ok(Self {
            model_dir,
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
    /// one queued image. Dropping the receiver fences results from a prior
    /// run.
    ///
    /// # Errors
    /// Fails on model initialization or worker creation. Disabling closes the
    /// queues without waiting for an in-flight inference to finish.
    pub fn extract_embeddings(&mut self, enabled: bool) -> Result<()> {
        if !enabled {
            self.buffalo_tx = None;
            self.buffalo_rx = None;
        } else if self.buffalo_tx.is_none() {
            let model =
                BuffaloExtractor::new(self.model_dir.join("buffalo_s"))?;
            let (tx, rx) = flume::bounded(1);
            let (results, events) = flume::bounded(16);
            Self::spawn_buffalo_worker(model, rx, results)?;
            self.buffalo_tx = Some(tx);
            self.buffalo_rx = Some(events);
        }
        Ok(())
    }

    /// Borrow the optional result queue. Saturation may drop results.
    pub fn embeddings(&self) -> Option<&flume::Receiver<InstinctEvent>> {
        self.buffalo_rx.as_ref()
    }

    /// Synchronous callers retain ownership of both the camera frame and event
    /// buffer. Previous events are cleared before inference. Only the
    /// optional asynchronous worker may retain an owned copy of the input.
    ///
    /// # Errors
    /// Propagates projection, inference, association and image retention
    /// errors. Discard the output buffer on failure. Tracking state may
    /// have advanced.
    pub fn process_camera(
        &mut self,
        frame: CameraFrame<'_>,
        events: &mut Vec<InstinctEvent>,
    ) -> Result<()> {
        events.clear();
        self.detect(frame)?;
        self.track(events, frame)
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
        frame: CameraFrame<'_>,
    ) -> Result<()> {
        let active_tracks = self.tracker.update(&self.tracking_cache)?;
        let shared_image = if self.buffalo_tx.is_some() &&
            active_tracks.iter().any(|track| {
                track.tracklet_len == 0 &&
                    track.is_activated &&
                    track.class_id == ObjectClass::Person as i64
            }) {
            Some(Arc::new(DynamicImage::ImageRgb8(frame.to_rgb()?)))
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
                    (&self.buffalo_tx, &shared_image) &&
                    track.tracklet_len == 0 &&
                    track.is_activated &&
                    let Err(err) = tx.try_send(BuffaloJob {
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
                    if let Some([x, y, w, h]) = job.crop_bounds() {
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

#[cfg(all(test, feature = "onnx-tests"))]
mod tests {
    use std::time::Duration;

    use image::RgbImage;

    use super::*;

    #[test]
    fn refuses_implicit_model_search_paths() {
        for directory in ["", ".", "models"] {
            assert!(InstinctPipeline::new(directory).is_err_and(|error| {
                error.to_string().contains("absolute model directory")
            }));
        }
    }

    #[test]
    fn disabled_worker_owns_no_frames_and_opt_in_preserves_track_identity()
    -> Result<()> {
        let mut pipeline = InstinctPipeline::new(std::env::var("MODEL_DIR")?)?;
        assert!(pipeline.buffalo_tx.is_none());
        pipeline.extract_embeddings(true)?;
        let frame = RgbImage::new(64, 64);
        let mut events = Vec::new();
        pipeline.process_camera(CameraFrame::rgb(&frame)?, &mut events)?;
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
    let mut pipeline = InstinctPipeline::new(std::env::var("MODEL_DIR")?)?;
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
