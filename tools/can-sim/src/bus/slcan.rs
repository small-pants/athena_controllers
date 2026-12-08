//! slcan (Lawicel ASCII) adapters over a serial port: CANable with slcan
//! firmware, and similar. Works on macOS, Windows and Linux.
//!
//! Commands are ASCII lines ending in CR: `S6` sets 500 kbit/s, `O` opens
//! the channel, `C` closes it, `tIIILDD..` is a standard data frame and
//! `TIIIIIIIILDD..` an extended one. The adapter answers CR for OK and BEL
//! for an error.

use std::io::{ErrorKind, Read, Write};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serialport::SerialPort;

use super::Bus;
use crate::frame::CanFrame;

/// slcan bitrate code for 500 kbit/s.
const BITRATE_500K: &str = "S6";

pub struct Slcan {
    port: Box<dyn SerialPort>,
    rx: Vec<u8>,
}

impl Slcan {
    pub fn open(path: &str) -> Result<Self> {
        let port = serialport::new(path, 115_200)
            .timeout(Duration::from_millis(50))
            .open()
            .with_context(|| {
                format!(
                    "can't open serial port {path}; is the adapter plugged in?{}",
                    available_ports()
                )
            })?;
        let mut s = Self {
            port,
            rx: Vec::new(),
        };
        // Close first in case a previous run left the channel open; its
        // answer (OK or error) doesn't matter.
        s.command("C").ok();
        s.command(BITRATE_500K).context(
            "adapter refused the 500 kbit/s bitrate command; is it running slcan firmware?",
        )?;
        s.command("O")
            .context("adapter refused to open the CAN channel")?;
        Ok(s)
    }

    /// Send a command and wait for its CR (OK) or BEL (error). Frames that
    /// arrive meanwhile are kept for `recv`.
    fn command(&mut self, cmd: &str) -> Result<()> {
        self.port.write_all(format!("{cmd}\r").as_bytes())?;
        let deadline = Instant::now() + Duration::from_millis(500);
        let mut byte = [0u8; 1];
        while Instant::now() < deadline {
            match self.port.read(&mut byte) {
                Ok(1) => match byte[0] {
                    b'\r' if self.rx.is_empty() => return Ok(()),
                    0x07 => bail!("adapter answered {cmd} with an error"),
                    b => self.rx.push(b),
                },
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::TimedOut => {}
                Err(e) => return Err(e.into()),
            }
        }
        bail!("no answer from the adapter to {cmd}")
    }

    /// Take one complete line out of the receive buffer.
    fn take_line(&mut self) -> Option<String> {
        let end = self.rx.iter().position(|&b| b == b'\r' || b == 0x07)?;
        let line: Vec<u8> = self.rx.drain(..=end).collect();
        Some(String::from_utf8_lossy(&line[..end]).into_owned())
    }
}

impl Bus for Slcan {
    fn send(&mut self, frame: &CanFrame) -> Result<()> {
        self.port
            .write_all(format_frame(frame).as_bytes())
            .context("writing to the slcan adapter")
    }

    fn recv(&mut self, timeout: Duration) -> Result<Option<CanFrame>> {
        let deadline = Instant::now() + timeout;
        loop {
            while let Some(line) = self.take_line() {
                if let Some(f) = parse_frame(&line) {
                    return Ok(Some(f));
                }
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(None);
            }
            self.port
                .set_timeout((deadline - now).max(Duration::from_millis(1)))?;
            let mut buf = [0u8; 256];
            match self.port.read(&mut buf) {
                Ok(n) => self.rx.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::TimedOut => {}
                Err(e) => return Err(e).context("reading from the slcan adapter (unplugged?)"),
            }
        }
    }

    fn iface(&self) -> &str {
        "slcan0"
    }
}

impl Drop for Slcan {
    fn drop(&mut self) {
        let _ = self.port.write_all(b"C\r");
    }
}

fn available_ports() -> String {
    match serialport::available_ports() {
        Ok(ports) if !ports.is_empty() => {
            let names: Vec<_> = ports.into_iter().map(|p| p.port_name).collect();
            format!(" Ports found: {}", names.join(", "))
        }
        _ => " No serial ports found.".into(),
    }
}

/// `t40043408663` + CR for a standard frame.
pub fn format_frame(f: &CanFrame) -> String {
    let mut s = if f.extended {
        format!("T{:08X}{}", f.id, f.len)
    } else {
        format!("t{:03X}{}", f.id, f.len)
    };
    for b in f.bytes() {
        s.push_str(&format!("{b:02X}"));
    }
    s.push('\r');
    s
}

/// Parse a received data-frame line (without its CR). Remote frames,
/// command answers and anything malformed give `None`. A trailing 4-digit
/// timestamp, if the adapter adds one, is ignored.
pub fn parse_frame(line: &str) -> Option<CanFrame> {
    let (extended, rest) = match line.as_bytes().first()? {
        b't' => (false, &line[1..]),
        b'T' => (true, &line[1..]),
        _ => return None,
    };
    let id_len = if extended { 8 } else { 3 };
    let id = u32::from_str_radix(rest.get(..id_len)?, 16).ok()?;
    let len = rest.get(id_len..id_len + 1)?.parse::<u8>().ok()?;
    if len > 8 {
        return None;
    }
    let hex = rest.get(id_len + 1..id_len + 1 + 2 * len as usize)?;
    let mut data = [0u8; 8];
    for i in 0..len as usize {
        data[i] = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(CanFrame {
        id,
        extended,
        len,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_frame_round_trip() {
        let f = CanFrame::new(0x400, &[0x34, 0x08, 0x66, 0x30]);
        let s = format_frame(&f);
        assert_eq!(s, "t400434086630\r");
        assert_eq!(parse_frame(s.trim_end()), Some(f));
    }

    #[test]
    fn extended_frame_and_timestamp() {
        let f = parse_frame("T18FF01022ABCD1234").unwrap();
        assert!(f.extended);
        assert_eq!(f.id, 0x18FF0102);
        assert_eq!(f.bytes(), &[0xAB, 0xCD]);
    }

    #[test]
    fn non_frames_ignored() {
        assert_eq!(parse_frame(""), None);
        assert_eq!(parse_frame("r4000"), None);
        assert_eq!(parse_frame("t4009"), None);
        assert_eq!(parse_frame("t4002AB"), None);
    }
}
