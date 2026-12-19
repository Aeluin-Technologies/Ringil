pub use ringil_core::ObjectClass;
use serde::{Deserialize, Serialize};

/// Image-plane rectangle before projection to the tracker's enclosing box.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
pub struct OrientedBoundingBox {
    /// Horizontal centre in pixels from the left image edge.
    pub cx: f32,
    /// Vertical centre in pixels from the top image edge.
    pub cy: f32,
    /// Extent in pixels along the first local axis.
    pub width: f32,
    /// Extent in pixels along the second local axis.
    pub height: f32,
    /// Rotation in radians. The Arrow obstacle contract admits only zero.
    pub angle: f32,
}

impl OrientedBoundingBox {
    /// Return the enclosing left, top, width and height in image pixels.
    pub fn to_tlwh(&self) -> [f32; 4] {
        let cos_a = self.angle.cos().abs();
        let sin_a = self.angle.sin().abs();
        let w = self.width * cos_a + self.height * sin_a;
        let h = self.width * sin_a + self.height * cos_a;
        [self.cx - w / 2.0, self.cy - h / 2.0, w, h]
    }
}

/// Local tracking events. Only obstacle rows can cross the Arrow output.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum InstinctEvent {
    /// One active track associated with an accepted detection.
    ObstacleDetected {
        /// Tracker identity within this camera stream.
        id: u64,
        /// Mapped Ringil class, including the unknown fallback.
        class: ObjectClass,
        /// Estimated position in source image coordinates.
        obb: OrientedBoundingBox,
        /// Score of the associated observation.
        confidence: f32,
    },
    /// An active person track eligible for optional local extraction.
    PersonTracked {
        /// Identifier linking the event to its originating track.
        track_id: u64,
        /// Estimated position in source image coordinates.
        obb: OrientedBoundingBox,
    },
    /// Asynchronous local result which may arrive after track loss.
    PersonIdentityExtracted {
        /// Identifier linking the event to its originating track.
        track_id: u64,
        /// Model-specific feature vector excluded from obstacle publication.
        embedding: Vec<f32>,
    },
    /// The identified track left the active set and may be reacquired.
    TrackLost(u64),
}
