pub mod events;
pub mod models;
pub mod pipeline;
pub mod tracking;

pub use events::{InstinctEvent, ObjectClass, OrientedBoundingBox};
pub use pipeline::InstinctPipeline;

/// Maximum rows in an admitted end-to-end detector output.
pub const MAX_DETECTIONS: usize = 300;
