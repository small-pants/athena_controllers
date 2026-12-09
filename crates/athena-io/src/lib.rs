//! Shared panel drivers (SPEC.md, Repository layout: "athena-io: shared
//! drivers: debounced inputs, I2C expanders, PWM lamps").
//!
//! The drivers take any `embedded_hal_async::i2c::I2c`, so they know nothing
//! of esp-hal and their register traffic is tested on the host against a
//! fake bus. The readout widget draws on any embedded-graphics target.

#![cfg_attr(not(test), no_std)]

pub mod mcp23017;
pub mod pca9685;
pub mod seven_segment;

#[cfg(test)]
pub(crate) mod fake_i2c;
