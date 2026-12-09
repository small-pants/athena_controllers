//! The node's active faults. HEARTBEAT's "active fault count" comes from
//! here (CAN appendix, HEARTBEAT byte 7). Fixed size, no allocation.

/// A fault code. Codes below 0x100 are athena-node's own; each node numbers
/// its faults from 0x100.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FaultCode(pub u16);

impl FaultCode {
    /// The CAN controller went bus-off (raised on entry; cleared once a
    /// frame is sent after recovery).
    pub const CAN_BUS_OFF: Self = Self(0x01);
    /// An event frame couldn't be queued: the TX queue was full of events.
    pub const CAN_TX_OVERFLOW: Self = Self(0x02);
    /// A stored setting was out of range; its default is in use.
    pub const SETTINGS_INVALID: Self = Self(0x03);
    /// The settings partition is missing or flash access failed.
    pub const SETTINGS_STORAGE: Self = Self(0x04);
    /// PWR's HEARTBEAT is stale, so the power state reads PARKED.
    pub const PWR_HEARTBEAT_STALE: Self = Self(0x05);
    /// Some registered task missed its check-in (logged just before the
    /// watchdog resets the chip).
    pub const TASK_STUCK: Self = Self(0x06);

    /// A name for logs.
    pub fn name(self) -> &'static str {
        match self {
            Self::CAN_BUS_OFF => "CAN bus-off",
            Self::CAN_TX_OVERFLOW => "CAN TX queue overflow",
            Self::SETTINGS_INVALID => "setting out of range",
            Self::SETTINGS_STORAGE => "settings storage",
            Self::PWR_HEARTBEAT_STALE => "PWR heartbeat stale",
            Self::TASK_STUCK => "task stuck",
            _ => "node fault",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// Newly active: log it.
    Raised,
    /// Newly cleared: log it.
    Cleared,
    /// No change.
    Unchanged,
    /// The registry is full; the fault is counted but not listed.
    Full,
}

#[derive(Debug)]
pub struct FaultRegistry<const N: usize> {
    active: heapless::Vec<FaultCode, N>,
    /// Faults raised while full, so the count stays honest.
    overflow: bool,
}

impl<const N: usize> Default for FaultRegistry<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> FaultRegistry<N> {
    pub const fn new() -> Self {
        Self {
            active: heapless::Vec::new(),
            overflow: false,
        }
    }

    pub fn raise(&mut self, code: FaultCode) -> Change {
        if self.is_active(code) {
            return Change::Unchanged;
        }
        match self.active.push(code) {
            Ok(()) => Change::Raised,
            Err(_) => {
                self.overflow = true;
                Change::Full
            }
        }
    }

    pub fn clear(&mut self, code: FaultCode) -> Change {
        match self.active.iter().position(|c| *c == code) {
            Some(i) => {
                self.active.swap_remove(i);
                Change::Cleared
            }
            None => Change::Unchanged,
        }
    }

    /// Raise or clear.
    pub fn set(&mut self, code: FaultCode, active: bool) -> Change {
        if active {
            self.raise(code)
        } else {
            self.clear(code)
        }
    }

    pub fn is_active(&self, code: FaultCode) -> bool {
        self.active.contains(&code)
    }

    /// For HEARTBEAT: active faults (plus one if any couldn't be listed),
    /// saturating at 255.
    pub fn count(&self) -> u8 {
        (self.active.len() + self.overflow as usize).min(255) as u8
    }

    pub fn iter(&self) -> impl Iterator<Item = FaultCode> + '_ {
        self.active.iter().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heartbeat_fault_count_is_the_active_faults() {
        let mut r = FaultRegistry::<4>::new();
        assert_eq!(r.count(), 0);
        assert_eq!(r.raise(FaultCode::CAN_BUS_OFF), Change::Raised);
        assert_eq!(r.raise(FaultCode(0x100)), Change::Raised);
        assert_eq!(r.count(), 2);
        assert_eq!(r.clear(FaultCode::CAN_BUS_OFF), Change::Cleared);
        assert_eq!(r.count(), 1);
        assert!(r.is_active(FaultCode(0x100)));
    }

    #[test]
    fn raising_twice_counts_once() {
        let mut r = FaultRegistry::<4>::new();
        r.raise(FaultCode(0x101));
        assert_eq!(r.raise(FaultCode(0x101)), Change::Unchanged);
        assert_eq!(r.count(), 1);
        assert_eq!(r.clear(FaultCode(0x999)), Change::Unchanged);
    }

    #[test]
    fn a_full_registry_still_counts_the_extra_fault() {
        let mut r = FaultRegistry::<2>::new();
        r.raise(FaultCode(1));
        r.raise(FaultCode(2));
        assert_eq!(r.raise(FaultCode(3)), Change::Full);
        assert_eq!(r.count(), 3);
    }

    #[test]
    fn set_raises_and_clears() {
        let mut r = FaultRegistry::<2>::new();
        assert_eq!(r.set(FaultCode(7), true), Change::Raised);
        assert_eq!(r.set(FaultCode(7), true), Change::Unchanged);
        assert_eq!(r.set(FaultCode(7), false), Change::Cleared);
    }
}
