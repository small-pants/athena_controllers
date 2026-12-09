//! Shared plumbing for the Athena ESP32-C6 nodes (OVHD, CNSL, ENG, PWR):
//! CAN, heartbeat, faults, watchdog supervisor, panic and reset reason,
//! settings and power state.
//!
//! The decisions live in plain modules with no hardware types, tested on
//! the host with `cargo test -p athena-node`: the fault registry, the reset
//! reason mapping, the TX queue's drop policy, the supervisor's deadlines,
//! message freshness, the power-state echo and settings validation. `hw`
//! wires them to esp-hal and Embassy, and only builds for the ESP32-C6.

#![cfg_attr(not(test), no_std)]

pub mod faults;
pub mod freshness;
pub mod power;
pub mod reset;
pub mod settings;
pub mod supervisor;
pub mod txqueue;

#[cfg(target_arch = "riscv32")]
pub mod hw;

/// Firmware version for HEARTBEAT from a crate's `CARGO_PKG_VERSION_MAJOR`
/// and `_MINOR` (pass `env!(...)` from the node binary).
pub const fn version_part(s: &str) -> u8 {
    match u8::from_str_radix(s, 10) {
        Ok(v) => v,
        Err(_) => 0,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn firmware_version_from_cargo_pkg_version() {
        assert_eq!(super::version_part("1"), 1);
        assert_eq!(super::version_part("12"), 12);
        assert_eq!(super::version_part("x"), 0);
        assert_eq!(super::version_part("300"), 0);
    }
}
