//! Analog input filtering (SPEC.md, Coding rules: "every analog reading
//! filtered and range-checked; an out-of-range sensor reports a fault value,
//! never a plausible number").
//!
//! A first-order IIR (exponential) filter on raw readings, with a valid
//! range. A reading outside the range gives `None` at once and restarts the
//! filter, so a broken wire never shows as a slowly drifting value.

#[derive(Clone, Copy, Debug)]
pub struct AnalogFilter {
    min: i32,
    max: i32,
    /// Filter weight is 1 / 2^shift per new sample.
    shift: u32,
    /// Filtered value with `FRAC` fractional bits (so the integer steps
    /// don't leave it settled short of a steady input). `None` before the
    /// first valid reading or after an out-of-range one.
    acc: Option<i64>,
}

const FRAC: u32 = 16;

impl AnalogFilter {
    /// Valid raw range `min..=max`; `shift` sets the smoothing (0 = none,
    /// 3 = each sample moves the output 1/8 of the way).
    pub const fn new(min: i32, max: i32, shift: u32) -> Self {
        Self {
            min,
            max,
            shift,
            acc: None,
        }
    }

    /// Feed one raw reading; returns the filtered value, or `None` (fault)
    /// when the reading is out of range.
    pub fn update(&mut self, raw: i32) -> Option<i32> {
        if raw < self.min || raw > self.max {
            self.acc = None;
            return None;
        }
        let x = (raw as i64) << FRAC;
        let acc = match self.acc {
            // Start from the first reading rather than ramping up from 0.
            None => x,
            Some(a) => a + ((x - a) >> self.shift),
        };
        self.acc = Some(acc);
        self.get()
    }

    /// The current filtered value, rounded; `None` if faulted or unread.
    pub fn get(&self) -> Option<i32> {
        self.acc.map(|a| ((a + (1 << (FRAC - 1))) >> FRAC) as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn out_of_range_sensor_reports_a_fault_value_never_a_plausible_number() {
        let mut f = AnalogFilter::new(100, 3900, 3);
        for _ in 0..50 {
            f.update(2000);
        }
        // Wire breaks: the very next reading is a fault, not a value
        // drifting toward the rail.
        assert_eq!(f.update(4095), None);
        assert_eq!(f.get(), None);
        assert_eq!(f.update(0), None);
    }

    #[test]
    fn every_analog_reading_is_filtered() {
        let mut f = AnalogFilter::new(0, 4095, 2);
        assert_eq!(f.update(1000), Some(1000));
        // A spike moves the output a quarter of the way.
        assert_eq!(f.update(2000), Some(1250));
        // Settles on a steady input.
        for _ in 0..40 {
            f.update(2000);
        }
        assert_eq!(f.get(), Some(2000));
    }

    #[test]
    fn filter_restarts_cleanly_after_a_fault() {
        let mut f = AnalogFilter::new(0, 100, 3);
        f.update(10);
        f.update(500);
        assert_eq!(f.update(90), Some(90));
    }

    #[test]
    fn range_ends_are_valid() {
        let mut f = AnalogFilter::new(-400, 1500, 0);
        assert_eq!(f.update(-400), Some(-400));
        assert_eq!(f.update(1500), Some(1500));
    }
}
