//! Decision logic for the Athena nodes: plain state machines and functions
//! with no hardware types, so every rule runs under `cargo test` on a laptop
//! (SPEC.md, "Coding rules"). Firmware crates only wire inputs to this logic
//! and its results to outputs.
//!
//! Time is always passed in as milliseconds; nothing here reads a clock.

#![no_std]
