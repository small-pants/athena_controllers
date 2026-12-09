//! When each message was last received, and whether it's still fresh by
//! athena-can's rule (SPEC.md, CAN message set, Timeouts: "a message not
//! seen for 5 of its periods (minimum 500 ms) is stale"; HVAC_CMD 1 s).

use athena_can::{MESSAGES, message_def};

const COUNT: usize = MESSAGES.len();

#[derive(Debug)]
pub struct FreshnessTable {
    last: [Option<u64>; COUNT],
}

impl Default for FreshnessTable {
    fn default() -> Self {
        Self::new()
    }
}

impl FreshnessTable {
    pub const fn new() -> Self {
        Self {
            last: [None; COUNT],
        }
    }

    fn index(id: u16) -> Option<usize> {
        MESSAGES.iter().position(|m| m.id == id)
    }

    /// A frame with this ID arrived at `now`. Unknown IDs are ignored.
    pub fn seen(&mut self, id: u16, now: u64) {
        if let Some(i) = Self::index(id) {
            self.last[i] = Some(now);
        }
    }

    /// Fresh: received, and not overdue. Never received is not fresh. An
    /// on-change-only message is fresh once received.
    pub fn is_fresh(&self, id: u16, now: u64) -> bool {
        let Some(last) = Self::index(id).and_then(|i| self.last[i]) else {
            return false;
        };
        match message_def(id).and_then(|m| m.stale_after_ms()) {
            Some(limit) => now.saturating_sub(last) <= limit as u64,
            None => true,
        }
    }

    /// Milliseconds since the last frame, if any.
    pub fn age(&self, id: u16, now: u64) -> Option<u64> {
        Self::index(id)
            .and_then(|i| self.last[i])
            .map(|t| now.saturating_sub(t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use athena_can::ids;

    #[test]
    fn message_not_seen_for_5_periods_is_stale() {
        let mut t = FreshnessTable::new();
        t.seen(ids::ENG_SLOW, 1_000); // 200 ms period
        assert!(t.is_fresh(ids::ENG_SLOW, 2_000));
        assert!(!t.is_fresh(ids::ENG_SLOW, 2_001));
    }

    #[test]
    fn minimum_500_ms() {
        let mut t = FreshnessTable::new();
        let pwr_hb = ids::HEARTBEAT_BASE + 2;
        t.seen(pwr_hb, 0);
        assert!(t.is_fresh(pwr_hb, 500));
        assert!(!t.is_fresh(pwr_hb, 501));
    }

    #[test]
    fn hvac_cmd_stale_after_1_s() {
        let mut t = FreshnessTable::new();
        t.seen(ids::HVAC_CMD, 0);
        assert!(t.is_fresh(ids::HVAC_CMD, 1_000));
        assert!(!t.is_fresh(ids::HVAC_CMD, 1_001));
    }

    #[test]
    fn never_received_is_not_fresh() {
        let t = FreshnessTable::new();
        assert!(!t.is_fresh(ids::PWR_STATUS, 0));
        assert_eq!(t.age(ids::PWR_STATUS, 0), None);
    }

    #[test]
    fn unknown_ids_are_ignored() {
        let mut t = FreshnessTable::new();
        t.seen(0x123, 0);
        assert!(!t.is_fresh(0x123, 0));
    }
}
