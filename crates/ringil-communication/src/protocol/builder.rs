//! Construct an outbound Passerelle frame before transport admission.

use std::time::{SystemTime, UNIX_EPOCH};

use passerelle::ringil::swarm::v1::ringil_frame::Payload;
use passerelle::ringil::swarm::v1::{
    ConsensusNode, GeoPoint, MappingUpdate, PerceptionEvent, RingilFrame,
    UnitStatus,
};

/// Mutable envelope with at most one payload. The last payload setter wins.
pub struct FrameBuilder {
    frame: RingilFrame,
}

impl FrameBuilder {
    /// Capture Unix microseconds once and default to three hops.
    ///
    /// # Errors
    /// Returns an error before the Unix epoch or beyond the wire clock range.
    pub fn new(source_node_id: u32) -> anyhow::Result<Self> {
        Self::at(source_node_id, SystemTime::now())
    }

    fn at(source_node_id: u32, now: SystemTime) -> anyhow::Result<Self> {
        let timestamp_us =
            now.duration_since(UNIX_EPOCH)?.as_micros().try_into()?;

        Ok(Self {
            frame: RingilFrame {
                source_node_id,
                timestamp_us,
                hop_limit: 3,
                payload: None,
            },
        })
    }

    /// Override the forwarding budget before serialization.
    pub fn with_hop_limit(mut self, limit: u32) -> Self {
        self.frame.hop_limit = limit;
        self
    }

    /// Attach a perception event whose threat level determines queue priority.
    pub fn perception(mut self, event: PerceptionEvent) -> Self {
        self.frame.payload = Some(Payload::Perception(event));
        self
    }

    /// Attach a map update for medium-priority delivery.
    pub fn mapping(mut self, update: MappingUpdate) -> Self {
        self.frame.payload = Some(Payload::Mapping(update));
        self
    }

    /// Attach a consensus message for high-priority delivery.
    pub fn consensus(mut self, node: ConsensusNode) -> Self {
        self.frame.payload = Some(Payload::Consensus(node));
        self
    }

    /// Attach a low-priority unit status report.
    pub fn status(mut self, status: UnitStatus) -> Self {
        self.frame.payload = Some(Payload::Status(status));
        self
    }

    /// Encode a geographic goal as data without dispatching a flight command.
    pub fn nav_goal(mut self, goal: GeoPoint) -> Self {
        self.frame.payload = Some(Payload::NavGoal(goal));
        self
    }

    /// Consume the builder. An unset payload remains absent on the wire.
    pub fn build(self) -> RingilFrame {
        self.frame
    }
}

#[test]
fn frame_clock_rejects_pre_epoch_time_and_preserves_wire_units()
-> anyhow::Result<()> {
    use std::time::Duration;
    assert!(FrameBuilder::at(7, UNIX_EPOCH - Duration::from_secs(1)).is_err());
    let frame =
        FrameBuilder::at(7, UNIX_EPOCH + Duration::from_nanos(45_999))?
            .with_hop_limit(2)
            .status(UnitStatus::default())
            .build();
    assert_eq!(
        (frame.source_node_id, frame.timestamp_us, frame.hop_limit),
        (7, 45, 2)
    );
    assert!(matches!(frame.payload, Some(Payload::Status(_))));
    assert!(FrameBuilder::new(7)?.build().timestamp_us > 0);
    Ok(())
}
