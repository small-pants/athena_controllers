//! Why the node last reset, for HEARTBEAT (SPEC.md, Coding rules: "A panic
//! handler logs, then resets; the reset reason is reported in the next
//! heartbeat"). Same approach as athena_hvac.
//!
//! The firmware maps the chip's reset cause to `HwReset` and reads a flag
//! the panic handler leaves in RTC memory (which survives every reset but a
//! power cycle). `classify` combines them.

use athena_can::ResetReason;

/// The chip's reset cause, reduced to what HEARTBEAT reports.
///
/// On the ESP32-C6 a reset from the EN pin reports the same cause as
/// power-on, as does a chip-level brownout, so there's no external-pin
/// variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HwReset {
    PowerOn,
    Brownout,
    /// Any watchdog: the supervisor's MWDT, or the RTC/super watchdogs.
    Watchdog,
    /// Software reset request (the panic handler uses this).
    Software,
    DeepSleepWake,
    /// Debugger, USB, eFuse error, or a cause the chip doesn't report.
    Unknown,
}

/// Written to RTC memory by the panic handler before it resets. Any other
/// value means no panic; a distinctive word, so leftover memory contents
/// are very unlikely to look like one.
pub const PANIC_MAGIC: u32 = 0x5041_4E43; // "PANC"

pub fn panic_flag_set(raw: u32) -> bool {
    raw == PANIC_MAGIC
}

/// Combine the hardware cause with the panic flag. A panic wins over
/// whatever reset followed it (software or watchdog). Power-on, brownout
/// and deep-sleep wake win over the flag, since RTC memory isn't trusted
/// across them.
pub fn classify(hw: HwReset, panic_flag: bool) -> ResetReason {
    match hw {
        HwReset::PowerOn => ResetReason::PowerOn,
        HwReset::Brownout => ResetReason::Brownout,
        HwReset::DeepSleepWake => ResetReason::DeepSleepWake,
        _ if panic_flag => ResetReason::Panic,
        HwReset::Watchdog => ResetReason::Watchdog,
        HwReset::Software => ResetReason::Software,
        HwReset::Unknown => ResetReason::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_reason_is_reported_in_the_next_heartbeat() {
        assert_eq!(classify(HwReset::PowerOn, false), ResetReason::PowerOn);
        assert_eq!(classify(HwReset::Brownout, false), ResetReason::Brownout);
        assert_eq!(classify(HwReset::Watchdog, false), ResetReason::Watchdog);
        assert_eq!(classify(HwReset::Software, false), ResetReason::Software);
        assert_eq!(
            classify(HwReset::DeepSleepWake, false),
            ResetReason::DeepSleepWake
        );
        assert_eq!(classify(HwReset::Unknown, false), ResetReason::Unknown);
    }

    #[test]
    fn panic_wins_over_watchdog() {
        assert_eq!(classify(HwReset::Watchdog, true), ResetReason::Panic);
        assert_eq!(classify(HwReset::Software, true), ResetReason::Panic);
        assert_eq!(classify(HwReset::Unknown, true), ResetReason::Panic);
    }

    #[test]
    fn panic_flag_not_trusted_across_power_loss() {
        assert_eq!(classify(HwReset::PowerOn, true), ResetReason::PowerOn);
        assert_eq!(classify(HwReset::Brownout, true), ResetReason::Brownout);
        assert_eq!(
            classify(HwReset::DeepSleepWake, true),
            ResetReason::DeepSleepWake
        );
    }

    #[test]
    fn only_the_magic_word_is_a_panic() {
        assert!(panic_flag_set(PANIC_MAGIC));
        assert!(!panic_flag_set(0));
        assert!(!panic_flag_set(1));
        assert!(!panic_flag_set(0xFFFF_FFFF));
    }
}
