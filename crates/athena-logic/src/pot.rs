//! Dimmer potentiometers to a 0-255 level (CAN message set, OVHD_ANALOG:
//! "PANEL, FLOOD and MAP dimmer levels (0–255)").
//!
//! The level only moves when the pot has moved clearly past the next step,
//! so a pot resting on a step boundary (plus ADC noise) doesn't make the
//! level, and the bus, jitter between two values.

#[derive(Clone, Copy, Debug)]
pub struct PotLevel {
    raw_max: u32,
    /// Extra travel past the half-step needed to change level, in 1/16
    /// steps.
    hysteresis_16ths: u32,
    level: Option<u8>,
}

impl PotLevel {
    /// `raw_max` is the reading at full travel (e.g. 4095 for a 12-bit
    /// ADC). The default hysteresis is a quarter step.
    pub const fn new(raw_max: u32) -> Self {
        Self::with_hysteresis(raw_max, 4)
    }

    pub const fn with_hysteresis(raw_max: u32, hysteresis_16ths: u32) -> Self {
        Self {
            raw_max,
            hysteresis_16ths,
            level: None,
        }
    }

    /// Feed a (filtered) reading; returns the level 0-255.
    pub fn update(&mut self, raw: u32) -> u8 {
        let raw = raw.min(self.raw_max);
        // Position in 1/16 steps: 0 ..= 255 * 16.
        let x = (raw as u64 * 255 * 16 / self.raw_max.max(1) as u64) as i64;
        let nearest = ((x + 8) / 16) as u8;
        let level = match self.level {
            None => nearest,
            Some(l) => {
                let dist = (x - l as i64 * 16).unsigned_abs();
                if dist >= 8 + self.hysteresis_16ths as u64 {
                    nearest
                } else {
                    l
                }
            }
        };
        self.level = Some(level);
        level
    }

    pub fn get(&self) -> Option<u8> {
        self.level
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimmer_levels_0_to_255() {
        let mut p = PotLevel::new(4095);
        assert_eq!(p.update(0), 0);
        assert_eq!(p.update(4095), 255);
        assert_eq!(p.update(9999), 255);
        let mut p = PotLevel::new(4095);
        assert_eq!(p.update(2048), 128);
    }

    #[test]
    fn pot_resting_between_steps_does_not_jitter() {
        // Raw full scale 255*16 so one raw count is 1/16 step.
        let mut p = PotLevel::new(255 * 16);
        assert_eq!(p.update(100 * 16), 100);
        // Noise around the 100/101 boundary (100.5 steps = 1608).
        for raw in [1606, 1610, 1608, 1611, 1605, 1609] {
            assert_eq!(p.update(raw), 100);
        }
        // Clearly past it (100.75 steps): moves.
        assert_eq!(p.update(1612), 101);
        // And the same noise now holds 101.
        for raw in [1606, 1610, 1608] {
            assert_eq!(p.update(raw), 101);
        }
    }

    #[test]
    fn fast_moves_jump_straight_to_the_new_level() {
        let mut p = PotLevel::new(4095);
        p.update(0);
        assert_eq!(p.update(4095), 255);
        assert_eq!(p.update(0), 0);
    }
}
