use serde::{Deserialize, Serialize};

pub use ringil_core::ObjectClass;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
pub struct OrientedBoundingBox {
    pub cx: f32,
    pub cy: f32,
    pub width: f32,
    pub height: f32,
    pub angle: f32,
}

impl OrientedBoundingBox {
    pub fn to_tlwh(&self) -> [f32; 4] {
        let cos_a = self.angle.cos().abs();
        let sin_a = self.angle.sin().abs();
        let w = self.width * cos_a + self.height * sin_a;
        let h = self.width * sin_a + self.height * cos_a;
        [self.cx - w / 2.0, self.cy - h / 2.0, w, h]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum InstinctEvent {
    ObstacleDetected {
        id: u64,
        class: ObjectClass,
        obb: OrientedBoundingBox,
        confidence: f32,
    },
    PersonTracked {
        track_id: u64,
        obb: OrientedBoundingBox,
    },
    PersonIdentityExtracted {
        track_id: u64,
        embedding: Vec<f32>,
    },
    TrackLost(u64),
}
