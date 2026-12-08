//! Bus backends: where frames go and come from.
//!
//! - `socketcan:<iface>`: Linux SocketCAN (candleLight adapters, vcan).
//! - `slcan:<serial port>`: a CANable or similar with slcan firmware, on
//!   macOS, Windows or Linux.
//! - `mem`: an in-process loopback, for can-sim's own tests.

use std::time::Duration;

use anyhow::{Result, bail};

use crate::frame::CanFrame;

pub mod mem;
pub mod slcan;
#[cfg(target_os = "linux")]
pub mod socketcan;

/// The Athena bus bitrate.
pub const BITRATE: u32 = 500_000;

pub trait Bus {
    fn send(&mut self, frame: &CanFrame) -> Result<()>;
    /// Wait up to `timeout` for a frame. `Ok(None)` when none arrived.
    fn recv(&mut self, timeout: Duration) -> Result<Option<CanFrame>>;
    /// Interface name for candump logs (`can0`, `slcan0`, `mem`).
    fn iface(&self) -> &str;
}

/// Open a backend from its `--bus` spec.
pub fn open(spec: &str) -> Result<Box<dyn Bus>> {
    let (kind, arg) = spec.split_once(':').unwrap_or((spec, ""));
    match kind {
        "mem" => Ok(Box::new(mem::MemHub::new().loopback())),
        "slcan" => {
            if arg.is_empty() {
                bail!(
                    "slcan needs a serial port, e.g. --bus slcan:/dev/ttyACM0 or --bus slcan:COM3"
                );
            }
            Ok(Box::new(slcan::Slcan::open(arg)?))
        }
        "socketcan" => open_socketcan(arg),
        _ => bail!(
            "unknown bus \"{spec}\": use socketcan:<iface> (Linux), slcan:<serial port>, or mem"
        ),
    }
}

#[cfg(target_os = "linux")]
fn open_socketcan(iface: &str) -> Result<Box<dyn Bus>> {
    if iface.is_empty() {
        bail!("socketcan needs an interface, e.g. --bus socketcan:can0");
    }
    Ok(Box::new(socketcan::SocketCan::open(iface)?))
}

#[cfg(not(target_os = "linux"))]
fn open_socketcan(_iface: &str) -> Result<Box<dyn Bus>> {
    bail!("socketcan is Linux only; on this system use --bus slcan:<serial port>")
}
