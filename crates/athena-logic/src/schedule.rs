//! When a node's own message is due (CAN message set: each message is sent
//! "N ms", "N ms + on change", or "on change"; rates from athena-can).
//!
//! `poll` is given the message's current content (without any sequence
//! counter) and says whether to send now:
//! - periodically, keeping the phase (an on-change send between periods
//!   doesn't move the next periodic one);
//! - and, for on-change messages, as soon as the content differs from what
//!   was last sent.
//!
//! The first poll always sends.

use athena_can::Period;

#[derive(Clone, Copy, Debug)]
pub struct Schedule<T> {
    period_ms: Option<u64>,
    on_change: bool,
    next_due: Option<u64>,
    last: Option<T>,
}

impl<T: Copy + PartialEq> Schedule<T> {
    pub const fn new(period: Period) -> Self {
        let (period_ms, on_change) = match period {
            Period::Every(p) => (Some(p as u64), false),
            Period::EveryAndOnChange(p) => (Some(p as u64), true),
            Period::OnChange => (None, true),
        };
        Self {
            period_ms,
            on_change,
            next_due: None,
            last: None,
        }
    }

    /// Whether to send `content` now. If it says yes, the send is recorded:
    /// send the frame.
    pub fn poll(&mut self, now: u64, content: &T) -> bool {
        let first = self.last.is_none();
        let periodic = match (self.period_ms, self.next_due) {
            (Some(_), None) => true,
            (Some(_), Some(due)) => now >= due,
            (None, _) => false,
        };
        let changed = self.on_change && self.last.as_ref() != Some(content);
        if !(first || periodic || changed) {
            return false;
        }
        if let Some(p) = self.period_ms
            && (periodic || self.next_due.is_none())
        {
            let mut next = self.next_due.unwrap_or(now) + p;
            if next <= now {
                // Fell behind: skip, don't burst.
                next = now + p;
            }
            self.next_due = Some(next);
        }
        self.last = Some(*content);
        true
    }

    /// When the next periodic send is due, if the message has a period.
    pub fn next_due(&self) -> Option<u64> {
        self.next_due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sends<T: Copy + PartialEq>(
        s: &mut Schedule<T>,
        times: core::ops::Range<u64>,
        content: impl Fn(u64) -> T,
    ) -> Vec<u64> {
        times.filter(|&t| s.poll(t, &content(t))).collect()
    }

    #[test]
    fn heartbeat_every_100_ms() {
        let mut s = Schedule::new(Period::Every(100));
        assert_eq!(sends(&mut s, 0..450, |_| 0u8), vec![0, 100, 200, 300, 400]);
    }

    #[test]
    fn periodic_only_messages_ignore_changes() {
        let mut s = Schedule::new(Period::Every(100));
        assert_eq!(sends(&mut s, 0..250, |t| t as u32), vec![0, 100, 200]);
    }

    #[test]
    fn hvac_cmd_100_ms_and_on_change() {
        let mut s = Schedule::new(Period::EveryAndOnChange(100));
        // Content changes at 130: sent at once, period phase kept.
        let got = sends(&mut s, 0..320, |t| if t < 130 { 1u8 } else { 2 });
        assert_eq!(got, vec![0, 100, 130, 200, 300]);
    }

    #[test]
    fn disp_events_on_change_only() {
        let mut s = Schedule::new(Period::OnChange);
        let got = sends(&mut s, 0..1000, |t| if t < 500 { 7u8 } else { 8 });
        assert_eq!(got, vec![0, 500]);
    }

    #[test]
    fn falling_behind_skips_rather_than_bursts() {
        let mut s = Schedule::new(Period::Every(100));
        assert!(s.poll(0, &0u8));
        assert!(s.poll(1_000, &0u8));
        assert!(!s.poll(1_001, &0u8));
        assert_eq!(s.next_due(), Some(1_100));
    }
}
