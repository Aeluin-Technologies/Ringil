//! Bounded priority queue with FIFO order within each traffic class.

use std::collections::VecDeque;

use passerelle::ringil::swarm::v1::ringil_frame::Payload;
use passerelle::ringil::swarm::v1::{PriorityLevel, RingilFrame};

/// One shared capacity across four FIFO classes. Sustained higher-priority
/// traffic can starve lower classes.
pub struct PriorityFrameBuffer {
    critical_q: VecDeque<RingilFrame>,
    high_q: VecDeque<RingilFrame>,
    medium_q: VecDeque<RingilFrame>,
    low_q: VecDeque<RingilFrame>,
    max_len: usize,
    current_len: usize,
}

impl PriorityFrameBuffer {
    /// Limit retained frames across all classes. Zero disables admission.
    pub fn new(max_len: usize) -> Self {
        Self {
            critical_q: VecDeque::new(),
            high_q: VecDeque::new(),
            medium_q: VecDeque::new(),
            low_q: VecDeque::new(),
            max_len,
            current_len: 0,
        }
    }

    /// Extract priority from frame payload type or threat level.
    fn get_priority(frame: &RingilFrame) -> PriorityLevel {
        match &frame.payload {
            Some(Payload::Perception(p)) => PriorityLevel::try_from(p.threat)
                .unwrap_or(PriorityLevel::Medium),
            Some(Payload::Consensus(_)) | Some(Payload::NavGoal(_)) => {
                PriorityLevel::High
            },
            Some(Payload::Mapping(_)) => PriorityLevel::Medium,
            Some(Payload::Status(_)) | None => PriorityLevel::Low,
        }
    }

    /// At capacity, evict the oldest frame of the lowest occupied class
    /// if its priority is at most that of the new frame. Otherwise drop
    /// the incoming frame.
    pub fn push(&mut self, frame: RingilFrame) {
        let priority = Self::get_priority(&frame);

        if self.current_len == self.max_len {
            let victim = [
                (PriorityLevel::Low, &mut self.low_q),
                (PriorityLevel::Medium, &mut self.medium_q),
                (PriorityLevel::High, &mut self.high_q),
                (PriorityLevel::Critical, &mut self.critical_q),
            ]
            .into_iter()
            .find(|(level, queue)| *level <= priority && !queue.is_empty());
            let Some((_, queue)) = victim else {
                tracing::debug!(?priority, "frame rejected at capacity");
                return;
            };
            queue.pop_front();
            self.current_len -= 1;
        }

        match priority {
            PriorityLevel::Critical => self.critical_q.push_back(frame),
            PriorityLevel::High => self.high_q.push_back(frame),
            PriorityLevel::Medium => self.medium_q.push_back(frame),
            PriorityLevel::Low => self.low_q.push_back(frame),
        }
        self.current_len += 1;
    }

    /// Remove the oldest frame in the highest occupied class.
    pub fn pop(&mut self) -> Option<RingilFrame> {
        let frame = self
            .critical_q
            .pop_front()
            .or_else(|| self.high_q.pop_front())
            .or_else(|| self.medium_q.pop_front())
            .or_else(|| self.low_q.pop_front());

        if frame.is_some() {
            self.current_len -= 1;
        }
        frame
    }

    /// Whether a pop would currently yield no frame.
    pub fn is_empty(&self) -> bool {
        self.current_len == 0
    }
}

#[cfg(test)]
mod tests {
    use passerelle::ringil::swarm::v1::PerceptionEvent;

    use super::*;

    fn frame(priority: PriorityLevel, id: u32) -> RingilFrame {
        RingilFrame {
            source_node_id: id,
            payload: Some(Payload::Perception(PerceptionEvent {
                threat: priority.into(),
                ..Default::default()
            })),
            ..Default::default()
        }
    }

    #[test]
    fn zero_capacity_rejects_even_critical_frames() {
        let mut buffer = PriorityFrameBuffer::new(0);
        buffer.push(frame(PriorityLevel::Critical, 1));
        assert!(buffer.pop().is_none());
    }

    #[test]
    fn full_single_slot_keeps_the_highest_priority_and_latest_tie() {
        use PriorityLevel::*;
        for first in [Low, Medium, High, Critical] {
            for next in [Low, Medium, High, Critical] {
                let mut buffer = PriorityFrameBuffer::new(1);
                buffer.push(frame(first, 1));
                buffer.push(frame(next, 2));
                let winner = if next >= first { 2 } else { 1 };
                assert_eq!(
                    buffer.pop().map(|f| f.source_node_id),
                    Some(winner)
                );
                assert!(buffer.pop().is_none());
                assert!(buffer.is_empty());
            }
        }
    }
}
