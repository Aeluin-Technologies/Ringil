//! Borrow camera frames for detection, tracking and checked obstacle
//! publication.

mod events;
mod frame;
mod models;
mod obstacles;
mod pipeline;
mod tracking;

pub use events::{InstinctEvent, ObjectClass, OrientedBoundingBox};
pub use frame::{CameraFrame, PixelOrder};
pub use obstacles::encode_obstacles_to_arrow;
pub use pipeline::InstinctPipeline;

/// Maximum rows in an admitted end-to-end detector output.
pub const MAX_DETECTIONS: usize = 300;
pub use models::ScalarModel;
pub use models::tensor::TensorModel;
