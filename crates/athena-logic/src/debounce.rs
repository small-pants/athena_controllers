//! Debouncing (SPEC.md, Coding rules: "Every input is debounced (20 ms for
//! switches)").
//!
//! A reading becomes the output only once it has held steady for the
//! debounce time. Until the first steady reading there is no output at all,
//! so a node can keep its outputs off until its inputs are valid (Safety:
//! "Outputs default to off at boot until the node has received valid
//! inputs").

/// Switch debounce time.
pub const SWITCH_DEBOUNCE_MS: u32 = 20;

/// Debounces any value that can be compared: a contact, a selector reading.
#[derive(Clone, Copy, Debug)]
pub struct Debounced<T> {
    period_ms: u32,
    /// The latest raw reading and when it was first seen.
    candidate: Option<(T, u64)>,
    stable: Option<T>,
}

impl<T: Copy + PartialEq> Debounced<T> {
    pub const fn new(period_ms: u32) -> Self {
        Self {
            period_ms,
            candidate: None,
            stable: None,
        }
    }

    /// Feed a raw reading taken at `now`; returns the debounced value, or
    /// `None` until a reading has held steady for the debounce time.
    ///
    /// Call at least as often as the debounce time (e.g. every 5-10 ms for
    /// switches).
    pub fn update(&mut self, raw: T, now: u64) -> Option<T> {
        match self.candidate {
            Some((c, _)) if c == raw => {}
            _ => self.candidate = Some((raw, now)),
        }
        if let Some((c, since)) = self.candidate
            && now.saturating_sub(since) >= self.period_ms as u64
        {
            self.stable = Some(c);
        }
        self.stable
    }

    /// The debounced value without a new reading.
    pub fn get(&self) -> Option<T> {
        self.stable
    }
}

/// A debounced contact with the 20 ms switch default.
pub type Debouncer = Debounced<bool>;

impl Default for Debouncer {
    fn default() -> Self {
        Self::new(SWITCH_DEBOUNCE_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_input_is_debounced_20_ms_for_switches() {
        let mut d = Debouncer::default();
        assert_eq!(d.update(true, 0), None);
        assert_eq!(d.update(true, 19), None);
        assert_eq!(d.update(true, 20), Some(true));
    }

    #[test]
    fn contact_bounce_shorter_than_20_ms_is_ignored() {
        let mut d = Debouncer::default();
        d.update(false, 0);
        assert_eq!(d.update(false, 20), Some(false));
        // Bounces: closed, open, closed, each under 20 ms.
        for (t, v) in [(30, true), (35, false), (40, true), (45, false), (55, true)] {
            assert_eq!(d.update(v, t), Some(false));
        }
        assert_eq!(d.update(true, 74), Some(false));
        assert_eq!(d.update(true, 75), Some(true));
    }

    #[test]
    fn outputs_default_to_off_until_inputs_are_valid() {
        // No output at all before the first steady reading.
        let mut d = Debouncer::default();
        assert_eq!(d.get(), None);
        d.update(true, 100);
        assert_eq!(d.get(), None);
    }

    #[test]
    fn debounce_time_is_per_input() {
        let mut slow: Debounced<bool> = Debounced::new(2_000);
        slow.update(true, 0);
        assert_eq!(slow.update(true, 1_999), None);
        assert_eq!(slow.update(true, 2_000), Some(true));
    }
}
