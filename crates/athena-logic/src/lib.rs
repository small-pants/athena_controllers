//! Decision logic for the Athena nodes: plain state machines and functions
//! with no hardware types, so every rule runs under `cargo test` on a laptop
//! (SPEC.md, "Coding rules"). Firmware crates only wire inputs to this logic
//! and its results to outputs.
//!
//! Time is always passed in as milliseconds; nothing here reads a clock.
//! Tests are named after the SPEC.md rule they check.

#![cfg_attr(not(test), no_std)]

pub mod analog;
pub mod debounce;
pub mod max_on;
pub mod ovhd;
pub mod pot;
pub mod schedule;
pub mod selector;
pub mod units;

pub use analog::AnalogFilter;
pub use debounce::{Debounced, Debouncer, SWITCH_DEBOUNCE_MS};
pub use max_on::MaxOnTime;
pub use pot::PotLevel;
pub use schedule::Schedule;
pub use selector::{Position, Selector};
