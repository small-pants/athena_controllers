//! The power state each node acts on and reports (SPEC.md, Power states:
//! "decided by PWR, sent in its heartbeat"; CAN appendix, HEARTBEAT: "PWR's
//! value is authoritative; other nodes send the state they are acting
//! on").
//!
//! PWR uses its own state. Every other node echoes the last state PWR
//! sent, and falls back to PARKED when PWR's heartbeat is stale.

use athena_can::{Node, PowerState, freshness};

/// PWR's heartbeat goes stale after 5 × 100 ms (= the 500 ms minimum).
pub const PWR_HEARTBEAT_STALE_MS: u64 = freshness::STALE_MIN_MS as u64;

#[derive(Clone, Copy, Debug)]
pub struct PowerTracker {
    node: Node,
    /// PWR's own decision (on PWR only).
    own: PowerState,
    /// Last state in PWR's heartbeat, and when it arrived.
    from_pwr: Option<(PowerState, u64)>,
}

impl PowerTracker {
    pub const fn new(node: Node) -> Self {
        Self {
            node,
            own: PowerState::Parked,
            from_pwr: None,
        }
    }

    /// PWR's power logic decided a state (PWR only; ignored elsewhere).
    pub fn set_own(&mut self, state: PowerState) {
        self.own = state;
    }

    /// A HEARTBEAT from PWR arrived.
    pub fn pwr_heartbeat(&mut self, state: PowerState, now: u64) {
        self.from_pwr = Some((state, now));
    }

    /// Whether PWR's heartbeat is fresh (always true on PWR itself).
    pub fn pwr_fresh(&self, now: u64) -> bool {
        self.node == Node::Pwr
            || self
                .from_pwr
                .is_some_and(|(_, t)| now.saturating_sub(t) <= PWR_HEARTBEAT_STALE_MS)
    }

    /// The state to act on and report.
    pub fn current(&self, now: u64) -> PowerState {
        if self.node == Node::Pwr {
            return self.own;
        }
        match self.from_pwr {
            Some((s, _)) if self.pwr_fresh(now) => s,
            _ => PowerState::Parked,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pwr_value_is_authoritative_other_nodes_send_the_state_they_act_on() {
        let mut t = PowerTracker::new(Node::Ovhd);
        t.pwr_heartbeat(PowerState::Running, 1_000);
        assert_eq!(t.current(1_100), PowerState::Running);
        t.pwr_heartbeat(PowerState::Cranking, 1_200);
        assert_eq!(t.current(1_250), PowerState::Cranking);
    }

    #[test]
    fn parked_when_pwr_heartbeat_is_stale() {
        let mut t = PowerTracker::new(Node::Cnsl);
        assert_eq!(t.current(0), PowerState::Parked);
        t.pwr_heartbeat(PowerState::Ignition, 1_000);
        assert_eq!(t.current(1_500), PowerState::Ignition);
        assert!(!t.pwr_fresh(1_501));
        assert_eq!(t.current(1_501), PowerState::Parked);
    }

    #[test]
    fn pwr_uses_its_own_decision() {
        let mut t = PowerTracker::new(Node::Pwr);
        t.pwr_heartbeat(PowerState::Running, 0);
        assert_eq!(t.current(10), PowerState::Parked);
        t.set_own(PowerState::Ignition);
        assert_eq!(t.current(10_000), PowerState::Ignition);
        assert!(t.pwr_fresh(10_000));
    }
}
