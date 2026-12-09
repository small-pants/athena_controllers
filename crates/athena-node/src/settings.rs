//! Typed settings with defaults, range-checked on load, and a write rate
//! limit to spare the flash (SPEC.md, Safety: "Settings and calibrations
//! are range-checked when loaded from flash; a bad value falls back to its
//! default and raises a fault"; Toolchain: "a small wear-levelled key-value
//! store in flash (e.g. sequential-storage)").
//!
//! Every setting is an `i32` (fixed-point where needed) with a key, a
//! default and a valid range. This module holds the values in RAM and
//! decides what to write when; `hw::settings` does the flash access.

/// One setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingDef {
    /// Flash key; unique within the node, never reused for another meaning.
    pub key: u8,
    pub name: &'static str,
    pub default: i32,
    pub min: i32,
    pub max: i32,
}

impl SettingDef {
    pub fn in_range(&self, v: i32) -> bool {
        (self.min..=self.max).contains(&v)
    }
}

/// The result of loading one setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Loaded {
    pub value: i32,
    /// The stored value was out of range: the default is in use. Raise
    /// `FaultCode::SETTINGS_INVALID`.
    pub bad: bool,
}

/// Validate a value read from flash (`None`: never stored).
pub fn validate(def: &SettingDef, stored: Option<i32>) -> Loaded {
    match stored {
        None => Loaded {
            value: def.default,
            bad: false,
        },
        Some(v) if def.in_range(v) => Loaded {
            value: v,
            bad: false,
        },
        Some(_) => Loaded {
            value: def.default,
            bad: true,
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetError {
    UnknownKey,
    OutOfRange,
}

/// Minimum time between flash writes. Changes in between are coalesced:
/// the latest value is written when the time is up.
pub const MIN_WRITE_INTERVAL_MS: u64 = 10_000;

/// The settings in RAM, which ones need writing, and when writing is
/// allowed.
#[derive(Debug)]
pub struct Settings<const N: usize> {
    defs: &'static [SettingDef],
    values: [i32; N],
    dirty: [bool; N],
    last_write: Option<u64>,
}

impl<const N: usize> Settings<N> {
    /// All defaults. `defs` must have exactly N entries with unique keys
    /// (extra entries are ignored, missing ones read as 0).
    pub fn new(defs: &'static [SettingDef]) -> Self {
        let mut values = [0; N];
        for (v, d) in values.iter_mut().zip(defs) {
            *v = d.default;
        }
        Self {
            defs,
            values,
            dirty: [false; N],
            last_write: None,
        }
    }

    pub fn defs(&self) -> &'static [SettingDef] {
        self.defs
    }

    fn index(&self, key: u8) -> Option<usize> {
        self.defs.iter().take(N).position(|d| d.key == key)
    }

    /// Store a loaded value (after `validate`), not marking it dirty.
    pub fn load(&mut self, key: u8, value: i32) {
        if let Some(i) = self.index(key) {
            self.values[i] = value;
        }
    }

    pub fn get(&self, key: u8) -> Option<i32> {
        self.index(key).map(|i| self.values[i])
    }

    /// Change a setting; written to flash later, rate-limited.
    pub fn set(&mut self, key: u8, value: i32) -> Result<(), SetError> {
        let i = self.index(key).ok_or(SetError::UnknownKey)?;
        if !self.defs[i].in_range(value) {
            return Err(SetError::OutOfRange);
        }
        if self.values[i] != value {
            self.values[i] = value;
            self.dirty[i] = true;
        }
        Ok(())
    }

    /// The (key, value) pairs to write now, if any are waiting and the rate
    /// limit allows. Call `written` after writing them.
    pub fn due(&self, now: u64) -> impl Iterator<Item = (u8, i32)> + '_ {
        let allowed = self
            .last_write
            .is_none_or(|t| now.saturating_sub(t) >= MIN_WRITE_INTERVAL_MS);
        self.defs
            .iter()
            .zip(self.values.iter().zip(&self.dirty))
            .filter(move |_| allowed)
            .filter(|(_, (_, dirty))| **dirty)
            .map(|(d, (v, _))| (d.key, *v))
    }

    /// The setting with this key was written with this value at `now`.
    pub fn written(&mut self, key: u8, value: i32, now: u64) {
        if let Some(i) = self.index(key)
            && self.values[i] == value
        {
            self.dirty[i] = false;
        }
        self.last_write = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static DEFS: [SettingDef; 2] = [
        SettingDef {
            key: 1,
            name: "dim level",
            default: 64,
            min: 0,
            max: 255,
        },
        SettingDef {
            key: 2,
            name: "set point",
            default: 2100,
            min: 1550,
            max: 2950,
        },
    ];

    #[test]
    fn bad_value_falls_back_to_its_default_and_raises_a_fault() {
        assert_eq!(
            validate(&DEFS[1], Some(9999)),
            Loaded {
                value: 2100,
                bad: true
            }
        );
        assert_eq!(
            validate(&DEFS[1], Some(1549)),
            Loaded {
                value: 2100,
                bad: true
            }
        );
    }

    #[test]
    fn settings_are_range_checked_when_loaded() {
        assert_eq!(
            validate(&DEFS[1], Some(2950)),
            Loaded {
                value: 2950,
                bad: false
            }
        );
        assert_eq!(
            validate(&DEFS[0], None),
            Loaded {
                value: 64,
                bad: false
            }
        );
    }

    #[test]
    fn writes_are_rate_limited_and_coalesced() {
        let mut s = Settings::<2>::new(&DEFS);
        assert_eq!(s.get(2), Some(2100));
        s.set(1, 10).unwrap();
        let due: Vec<_> = s.due(0).collect();
        assert_eq!(due, vec![(1, 10)]);
        s.written(1, 10, 0);
        // Three changes within the interval: nothing due until it's up,
        // then only the latest.
        s.set(1, 11).unwrap();
        s.set(1, 12).unwrap();
        s.set(2, 2200).unwrap();
        assert_eq!(s.due(9_999).count(), 0);
        let due: Vec<_> = s.due(10_000).collect();
        assert_eq!(due, vec![(1, 12), (2, 2200)]);
        s.written(1, 12, 10_000);
        s.written(2, 2200, 10_000);
        assert_eq!(s.due(100_000).count(), 0);
    }

    #[test]
    fn out_of_range_and_unknown_sets_are_refused() {
        let mut s = Settings::<2>::new(&DEFS);
        assert_eq!(s.set(2, 3000), Err(SetError::OutOfRange));
        assert_eq!(s.set(9, 1), Err(SetError::UnknownKey));
        assert_eq!(s.due(0).count(), 0);
    }

    #[test]
    fn setting_the_same_value_writes_nothing() {
        let mut s = Settings::<2>::new(&DEFS);
        s.set(1, 64).unwrap();
        assert_eq!(s.due(0).count(), 0);
    }
}
