//! Byterack model handler.
//! Combines Kalman Filtering, IoU Matching, and ByteTrack logic.

use std::collections::HashSet;

use nalgebra::{SMatrix, SVector};

pub type StateVector = SVector<f32, 8>; // [x, y, a, h, vx, vy, va, vh]
pub type MeasurementVector = SVector<f32, 4>; // [x, y, a, h]
pub type CovarianceMatrix = SMatrix<f32, 8, 8>;
pub type MeasurementMatrix = SMatrix<f32, 4, 8>;

/// Standard Kalman Filter for constant velocity motion model.
#[derive(Debug, Clone)]
pub struct KalmanFilter {
    motion_mat: SMatrix<f32, 8, 8>,
    update_mat: MeasurementMatrix,
    std_weight_position: f32,
    std_weight_velocity: f32,
}

impl Default for KalmanFilter {
    fn default() -> Self {
        Self::new()
    }
}

impl KalmanFilter {
    /// Initialize matrices for 8D state and 4D measurement.
    pub fn new() -> Self {
        let motion_mat = SMatrix::<f32, 8, 8>::from_fn(|r, c| {
            if r == c || r + 4 == c { 1.0 } else { 0.0 }
        });
        let update_mat = MeasurementMatrix::identity();

        Self {
            motion_mat,
            update_mat,
            std_weight_position: 1.0 / 20.0,
            std_weight_velocity: 1.0 / 160.0,
        }
    }

    /// Creates initial state and covariance from first detection.
    pub fn initiate(
        &self,
        measurement: &MeasurementVector,
    ) -> (StateVector, CovarianceMatrix) {
        let mut mean = StateVector::zeros();
        mean.fixed_rows_mut::<4>(0).copy_from(measurement);
        // Scale uncertainty based on object height.
        let std = [
            2.0 * self.std_weight_position * measurement[3],
            2.0 * self.std_weight_position * measurement[3],
            1e-2,
            2.0 * self.std_weight_position * measurement[3],
            10.0 * self.std_weight_velocity * measurement[3],
            10.0 * self.std_weight_velocity * measurement[3],
            1e-5,
            10.0 * self.std_weight_velocity * measurement[3],
        ];
        let covariance = CovarianceMatrix::from_diagonal(&StateVector::from(
            std.map(|s| s * s),
        ));
        (mean, covariance)
    }

    /// Predicts next state: x' = Fx and P' = FPF^T + Q.
    pub fn predict(
        &self,
        mean: &StateVector,
        covariance: &CovarianceMatrix,
    ) -> (StateVector, CovarianceMatrix) {
        let std_pos = [
            self.std_weight_position * mean[3],
            self.std_weight_position * mean[3],
            1e-2,
            self.std_weight_position * mean[3],
        ];
        let std_vel = [
            self.std_weight_velocity * mean[3],
            self.std_weight_velocity * mean[3],
            1e-5,
            self.std_weight_velocity * mean[3],
        ];
        let mut noise = StateVector::zeros();
        noise
            .fixed_rows_mut::<4>(0)
            .copy_from(&MeasurementVector::from(std_pos));
        noise
            .fixed_rows_mut::<4>(4)
            .copy_from(&MeasurementVector::from(std_vel));
        let motion_cov =
            CovarianceMatrix::from_diagonal(&noise.component_mul(&noise));
        let mean = self.motion_mat * mean;
        let mut covariance =
            self.motion_mat * covariance * self.motion_mat.transpose()
                + motion_cov;

        // Enforce numerical symmetry to prevent float32 drift over long sequences.
        covariance = (covariance + covariance.transpose()) * 0.5;

        (mean, covariance)
    }

    /// Updates state with new measurement: x = x + Ky and P = (I - KH)P.
    pub fn update(
        &self,
        mean: &StateVector,
        covariance: &CovarianceMatrix,
        measurement: &MeasurementVector,
    ) -> (StateVector, CovarianceMatrix) {
        let projected_mean = self.update_mat * mean;
        let projected_cov =
            self.update_mat * covariance * self.update_mat.transpose();
        let std = [
            self.std_weight_position * mean[3],
            self.std_weight_position * mean[3],
            1e-1,
            self.std_weight_position * mean[3],
        ];
        let diag = SMatrix::<f32, 4, 4>::from_diagonal(
            &MeasurementVector::from(std.map(|s| s * s)),
        );
        let innovation_cov = projected_cov + diag;
        // Handle matrix inversion for Kalman Gain.
        let inv_innovation_cov = innovation_cov
            .try_inverse()
            .unwrap_or_else(SMatrix::<f32, 4, 4>::identity);
        let kalman_gain =
            covariance * self.update_mat.transpose() * inv_innovation_cov;
        let innovation = measurement - projected_mean;

        let new_mean = mean + kalman_gain * innovation;
        let mut new_covariance = covariance
            - kalman_gain * innovation_cov * kalman_gain.transpose();

        // Enforce numerical symmetry to prevent float32 drift over long sequences.
        new_covariance = (new_covariance + new_covariance.transpose()) * 0.5;

        (new_mean, new_covariance)
    }
}

/// Calculate Intersection over Union for two boxes.
fn iou(box1: &[f32; 4], box2: &[f32; 4]) -> f32 {
    let x1 = box1[0].max(box2[0]);
    let y1 = box1[1].max(box2[1]);
    let x2 = (box1[0] + box1[2]).min(box2[0] + box2[2]);
    let y2 = (box1[1] + box1[3]).min(box2[1] + box2[3]);
    let w = (x2 - x1).max(0.0);
    let h = (y2 - y1).max(0.0);
    let inter_area = w * h;
    let union_area = (box1[2] * box1[3]) + (box2[2] * box2[3]) - inter_area;
    if union_area <= 0.0 {
        0.0
    } else {
        inter_area / union_area
    }
}

/// Lifecycle states of a tracklet.
#[derive(Debug, Clone, PartialEq, Eq, Copy)]
pub enum TrackState {
    New,
    Tracked,
    Lost,
    Removed,
}

/// Individual tracklet holding state and Kalman statistics.
#[derive(Debug, Clone)]
pub struct STrack {
    pub tlwh: [f32; 4], // Top-left corner, width, height.
    pub score: f32,
    pub class_id: i64,
    pub track_id: u64,
    pub state: TrackState,
    pub is_activated: bool,
    pub tracklet_len: usize,
    pub start_frame: usize,
    pub frame_id: usize,
    mean: StateVector,
    covariance: CovarianceMatrix,
}

impl STrack {
    /// Create a new [`STrack`].
    pub fn new(tlwh: [f32; 4], score: f32, class_id: i64) -> Self {
        Self {
            tlwh,
            score,
            class_id,
            track_id: 0,
            state: TrackState::New,
            is_activated: false,
            tracklet_len: 0,
            start_frame: 0,
            frame_id: 0,
            mean: StateVector::zeros(),
            covariance: CovarianceMatrix::identity(),
        }
    }

    /// Convert [x, y, w, h] to [center_x, center_y, aspect_ratio, height].
    fn tlwh_to_xyah(tlwh: &[f32; 4]) -> MeasurementVector {
        MeasurementVector::new(
            tlwh[0] + tlwh[2] / 2.0,
            tlwh[1] + tlwh[3] / 2.0,
            tlwh[2] / tlwh[3].max(1e-6),
            tlwh[3],
        )
    }

    /// Convert state vector back to bounding box format.
    fn xyah_to_tlwh(state: &StateVector) -> [f32; 4] {
        let w = state[2] * state[3];
        let h = state[3];
        [state[0] - w / 2.0, state[1] - h / 2.0, w, h]
    }

    /// Advance the track's Kalman filter to the current time.
    pub fn predict(&mut self, kf: &KalmanFilter) {
        if self.state != TrackState::Tracked {
            self.mean.fixed_rows_mut::<1>(7).fill(0.0); // Stop height velocity if lost.
        }
        let (mean, cov) = kf.predict(&self.mean, &self.covariance);
        self.mean = mean;
        self.covariance = cov;
        self.tlwh = Self::xyah_to_tlwh(&self.mean);
    }

    /// Update tracklet with a matched detection.
    pub fn update(
        &mut self,
        new_track: &STrack,
        frame_id: usize,
        kf: &KalmanFilter,
    ) {
        self.frame_id = frame_id;
        self.tracklet_len += 1;
        self.state = TrackState::Tracked;
        self.is_activated = true;
        self.score = new_track.score;
        self.tlwh = new_track.tlwh;

        let measurement = Self::tlwh_to_xyah(&self.tlwh);
        let (mean, cov) =
            kf.update(&self.mean, &self.covariance, &measurement);
        self.mean = mean;
        self.covariance = cov;
    }

    /// Activate a new tracklet.
    pub fn activate(
        &mut self,
        kf: &KalmanFilter,
        frame_id: usize,
        track_id: u64,
    ) {
        let measurement = Self::tlwh_to_xyah(&self.tlwh);
        let (mean, cov) = kf.initiate(&measurement);
        self.mean = mean;
        self.covariance = cov;
        self.track_id = track_id;
        self.state = TrackState::Tracked;
        self.is_activated = true;
        self.frame_id = frame_id;
        self.start_frame = frame_id;
        self.tracklet_len = 0;
    }

    pub fn mark_lost(&mut self) {
        self.state = TrackState::Lost;
    }
}

/// ByteTrack core manager.
pub struct ByteTrack {
    pub tracked_stracks: Vec<STrack>,
    pub lost_stracks: Vec<STrack>,
    pub lost_ids: HashSet<u64>,
    frame_id: usize,
    track_buffer: usize,
    track_thresh: f32,
    match_thresh: f32,
    det_thresh: f32,
    kalman_filter: KalmanFilter,
    next_id: u64,
    det_high_cache: Vec<STrack>,
    det_low_cache: Vec<STrack>,
    pool_cache: Vec<STrack>,
    candidates: Vec<(f32, usize, usize)>,
}

impl ByteTrack {
    pub fn new(
        track_thresh: f32,
        track_buffer: usize,
        match_thresh: f32,
        det_thresh: f32,
    ) -> Self {
        Self {
            tracked_stracks: Vec::new(),
            lost_stracks: Vec::new(),
            lost_ids: HashSet::new(),
            frame_id: 0,
            track_buffer,
            track_thresh,
            match_thresh,
            det_thresh,
            kalman_filter: KalmanFilter::new(),
            next_id: 1,
            det_high_cache: Vec::with_capacity(32),
            det_low_cache: Vec::with_capacity(32),
            pool_cache: Vec::with_capacity(64),
            candidates: Vec::with_capacity(256),
        }
    }

    /// Process a new frame of detections.
    pub fn update(
        &mut self,
        detections: &[([f32; 4], f32, i64)],
    ) -> &[STrack] {
        self.frame_id += 1;
        self.lost_ids.clear();
        self.det_high_cache.clear();
        self.det_low_cache.clear();
        for &(tlwh, score, class_id) in detections {
            let [_, _, width, height] = tlwh;
            if !tlwh.iter().all(|v| v.is_finite())
                || width <= 0.0
                || height <= 0.0
                || !(0.0..=1.0).contains(&score)
            {
                continue;
            }
            if score >= self.track_thresh {
                self.det_high_cache.push(STrack::new(tlwh, score, class_id));
            } else if score >= self.det_thresh {
                self.det_low_cache.push(STrack::new(tlwh, score, class_id));
            }
        }
        self.pool_cache.append(&mut self.tracked_stracks);
        self.pool_cache.append(&mut self.lost_stracks);
        for track in &mut self.pool_cache {
            track.predict(&self.kalman_filter);
        }
        self.associate(false);
        self.associate(true);
        for mut track in self.pool_cache.drain(..) {
            if track.frame_id == self.frame_id {
                self.tracked_stracks.push(track);
                continue;
            }
            if track.state != TrackState::Lost {
                track.mark_lost();
                self.lost_ids.insert(track.track_id);
            }
            if self.frame_id - track.frame_id <= self.track_buffer {
                self.lost_stracks.push(track);
            }
        }
        for mut track in
            self.det_high_cache.drain(..).filter(|t| !t.is_activated)
        {
            track.activate(&self.kalman_filter, self.frame_id, self.next_id);
            self.next_id += 1;
            self.tracked_stracks.push(track);
        }
        &self.tracked_stracks
    }

    /// The second pass may maintain an active identity but cannot resurrect
    /// a lost one. Reject cross-class matches even at identical coordinates.
    fn associate(&mut self, secondary: bool) {
        let (detections, threshold) = if secondary {
            (&mut self.det_low_cache, 0.5)
        } else {
            (&mut self.det_high_cache, self.match_thresh)
        };
        self.candidates.clear();
        for (r, track) in self.pool_cache.iter().enumerate() {
            if track.frame_id == self.frame_id
                || secondary && track.state != TrackState::Tracked
            {
                continue;
            }
            for (c, detection) in detections.iter().enumerate() {
                if track.class_id == detection.class_id {
                    let cost = 1.0 - iou(&track.tlwh, &detection.tlwh);
                    if cost <= threshold {
                        self.candidates.push((cost, r, c));
                    }
                }
            }
        }
        self.candidates
            .sort_unstable_by_key(|&(cost, r, c)| (cost.to_bits(), r, c));
        for &(_, r, c) in &self.candidates {
            if let (Some(track), Some(detection)) =
                (self.pool_cache.get_mut(r), detections.get_mut(c))
                && track.frame_id != self.frame_id
                && !detection.is_activated
            {
                track.update(detection, self.frame_id, &self.kalman_filter);
                detection.is_activated = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unrelated_classes_never_inherit_an_identity() -> eyre::Result<()> {
        let mut tracker = ByteTrack::new(0.5, 2, 0.8, 0.1);
        let bounds = [1., 1., 20., 30.];
        let first = tracker
            .update(&[(bounds, 0.9, 0)])
            .first()
            .map(|t| t.track_id);
        let next = tracker.update(&[(bounds, 0.9, 1)]);
        let a = first.ok_or_else(|| eyre::eyre!("missing track"))?;
        let b = next
            .first()
            .ok_or_else(|| eyre::eyre!("missing replacement"))?;
        assert_ne!(a, b.track_id);
        assert_eq!(b.class_id, 1);
        assert!(tracker.lost_ids.contains(&a));
        Ok(())
    }
}

#[test]
fn low_score_reacquisition_reuses_active_track_without_resurrecting_lost_track()
 {
    let mut tracker = ByteTrack::new(0.5, 2, 0.8, 0.1);
    let bounds = [1., 1., 20., 30.];
    assert_eq!(
        tracker
            .update(&[(bounds, 0.9, 0)])
            .first()
            .map(|t| t.track_id),
        Some(1)
    );
    assert_eq!(
        tracker
            .update(&[(bounds, 0.3, 0)])
            .first()
            .map(|t| t.track_id),
        Some(1)
    );
    assert!(tracker.update(&[]).is_empty());
    assert!(tracker.update(&[(bounds, 0.3, 0)]).is_empty());
    assert_eq!(
        tracker
            .update(&[(bounds, 0.9, 0)])
            .first()
            .map(|t| t.track_id),
        Some(1)
    );
    assert!(
        tracker
            .update(&[([0., 0., f32::NAN, 1.], 0.9, 0)])
            .is_empty()
    );
}
