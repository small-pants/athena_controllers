//! The CAN transmit queue's drop policy.
//!
//! Bounded. When it's full, the oldest *periodic* frame goes: its next
//! period will carry fresher content anyway. An event frame (an on-change
//! send that carries a press or a state change) is never dropped to make
//! room; if the queue is full of events and another event arrives, that
//! one is refused and counted, and the caller raises a fault.

use athena_can::Frame;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A periodic refresh: superseded by the next one.
    Periodic,
    /// Carries an event or change that must not be lost.
    Event,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pushed {
    Queued,
    /// Queued after dropping the oldest periodic frame.
    DroppedOldestPeriodic,
    /// The queue was full of events: this periodic frame was dropped.
    DroppedNewPeriodic,
    /// The queue was full of events: this event couldn't be queued.
    RefusedEvent,
}

#[derive(Debug)]
pub struct TxQueue<const N: usize> {
    q: heapless::Deque<(Frame, Kind), N>,
    /// Periodic frames dropped since boot.
    pub dropped_periodic: u32,
    /// Event frames refused since boot.
    pub refused_events: u32,
}

impl<const N: usize> Default for TxQueue<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> TxQueue<N> {
    pub const fn new() -> Self {
        Self {
            q: heapless::Deque::new(),
            dropped_periodic: 0,
            refused_events: 0,
        }
    }

    pub fn push(&mut self, frame: Frame, kind: Kind) -> Pushed {
        if !self.q.is_full() {
            let _ = self.q.push_back((frame, kind));
            return Pushed::Queued;
        }
        if self.remove_oldest_periodic() {
            self.dropped_periodic = self.dropped_periodic.saturating_add(1);
            let _ = self.q.push_back((frame, kind));
            return Pushed::DroppedOldestPeriodic;
        }
        match kind {
            Kind::Periodic => {
                self.dropped_periodic = self.dropped_periodic.saturating_add(1);
                Pushed::DroppedNewPeriodic
            }
            Kind::Event => {
                self.refused_events = self.refused_events.saturating_add(1);
                Pushed::RefusedEvent
            }
        }
    }

    fn remove_oldest_periodic(&mut self) -> bool {
        let Some(i) = self.q.iter().position(|(_, k)| *k == Kind::Periodic) else {
            return false;
        };
        // Rotate the others past it, keeping their order.
        let len = self.q.len();
        for j in 0..len {
            if let Some(item) = self.q.pop_front()
                && j != i
            {
                let _ = self.q.push_back(item);
            }
        }
        true
    }

    pub fn pop(&mut self) -> Option<Frame> {
        self.q.pop_front().map(|(f, _)| f)
    }

    /// Put a frame back at the front (a send that couldn't start).
    pub fn push_front(&mut self, frame: Frame, kind: Kind) -> bool {
        self.q.push_front((frame, kind)).is_ok()
    }

    pub fn len(&self) -> usize {
        self.q.len()
    }

    pub fn is_empty(&self) -> bool {
        self.q.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(id: u16) -> Frame {
        Frame::new(id, 1)
    }

    fn ids<const N: usize>(q: &mut TxQueue<N>) -> Vec<u16> {
        core::iter::from_fn(|| q.pop()).map(|f| f.id).collect()
    }

    #[test]
    fn full_queue_drops_the_oldest_periodic_frame() {
        let mut q = TxQueue::<3>::new();
        q.push(f(1), Kind::Periodic);
        q.push(f(2), Kind::Event);
        q.push(f(3), Kind::Periodic);
        assert_eq!(q.push(f(4), Kind::Periodic), Pushed::DroppedOldestPeriodic);
        assert_eq!(q.dropped_periodic, 1);
        assert_eq!(ids(&mut q), vec![2, 3, 4]);
    }

    #[test]
    fn never_drops_an_event_frame() {
        let mut q = TxQueue::<3>::new();
        q.push(f(1), Kind::Event);
        q.push(f(2), Kind::Periodic);
        q.push(f(3), Kind::Event);
        assert_eq!(q.push(f(4), Kind::Event), Pushed::DroppedOldestPeriodic);
        assert_eq!(ids(&mut q), vec![1, 3, 4]);
    }

    #[test]
    fn full_of_events_refuses_and_counts() {
        let mut q = TxQueue::<2>::new();
        q.push(f(1), Kind::Event);
        q.push(f(2), Kind::Event);
        assert_eq!(q.push(f(3), Kind::Periodic), Pushed::DroppedNewPeriodic);
        assert_eq!(q.push(f(4), Kind::Event), Pushed::RefusedEvent);
        assert_eq!((q.dropped_periodic, q.refused_events), (1, 1));
        assert_eq!(ids(&mut q), vec![1, 2]);
    }

    #[test]
    fn fifo_order_otherwise() {
        let mut q = TxQueue::<4>::new();
        for i in 1..=4 {
            assert_eq!(q.push(f(i), Kind::Periodic), Pushed::Queued);
        }
        assert_eq!(ids(&mut q), vec![1, 2, 3, 4]);
        assert!(q.is_empty());
    }
}
