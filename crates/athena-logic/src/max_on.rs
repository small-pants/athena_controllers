//! Hard cap on heating outputs (SPEC.md, Safety, Firmware rules: "Every
//! output that can heat something (seat, wheel, mirror, rear defroster,
//! glow request) has a maximum on-time enforced in athena-logic,
//! independent of switch position.").
//!
//! Wraps the output's on/off request. After the output has been on
//! continuously for the maximum time it is forced off, and stays off until
//! the request goes away and comes back, however the request is held.

#[derive(Clone, Copy, Debug)]
pub struct MaxOnTime {
    max_ms: u64,
    on_since: Option<u64>,
    tripped: bool,
}

impl MaxOnTime {
    pub const fn new(max_ms: u64) -> Self {
        Self {
            max_ms,
            on_since: None,
            tripped: false,
        }
    }

    /// Feed the request at `now`; returns whether the output may be on.
    pub fn update(&mut self, requested: bool, now: u64) -> bool {
        if !requested {
            self.on_since = None;
            self.tripped = false;
            return false;
        }
        if self.tripped {
            return false;
        }
        let since = *self.on_since.get_or_insert(now);
        if now.saturating_sub(since) >= self.max_ms {
            self.tripped = true;
            self.on_since = None;
            return false;
        }
        true
    }

    /// The cap has cut the output off and the request is still held.
    pub fn tripped(&self) -> bool {
        self.tripped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60_000;

    #[test]
    fn heating_output_has_a_maximum_on_time_independent_of_switch_position() {
        let mut cap = MaxOnTime::new(30 * MIN);
        assert!(cap.update(true, 0));
        assert!(cap.update(true, 30 * MIN - 1));
        assert!(!cap.update(true, 30 * MIN));
        assert!(cap.tripped());
        // The switch is still on, hours later: still off.
        assert!(!cap.update(true, 300 * MIN));
    }

    #[test]
    fn re_selecting_restarts_the_cap() {
        let mut cap = MaxOnTime::new(10 * MIN);
        cap.update(true, 0);
        assert!(!cap.update(true, 10 * MIN));
        assert!(!cap.update(false, 10 * MIN + 1));
        assert!(!cap.tripped());
        assert!(cap.update(true, 10 * MIN + 2));
        assert!(cap.update(true, 20 * MIN + 1));
        assert!(!cap.update(true, 20 * MIN + 2));
    }

    #[test]
    fn switching_off_resets_the_on_time() {
        let mut cap = MaxOnTime::new(1_000);
        cap.update(true, 0);
        cap.update(true, 900);
        cap.update(false, 901);
        assert!(cap.update(true, 902));
        assert!(cap.update(true, 1_901));
    }
}
