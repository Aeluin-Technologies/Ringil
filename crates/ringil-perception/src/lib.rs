pub mod events;
mod frame;
pub mod models;
mod obstacles;
pub mod pipeline;
pub mod tracking;

pub use events::{InstinctEvent, ObjectClass, OrientedBoundingBox};
pub use frame::{CameraFrame, PixelOrder};
pub use obstacles::encode_obstacles_to_arrow;
pub use pipeline::InstinctPipeline;

/// Maximum rows in an admitted end-to-end detector output.
pub const MAX_DETECTIONS: usize = 300;
