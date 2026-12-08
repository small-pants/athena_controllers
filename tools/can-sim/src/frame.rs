//! A raw CAN frame as it travels on any backend, and the candump log format.

use std::fmt;

use anyhow::{Context, Result, bail};

/// A classic CAN data frame. Athena only uses 11-bit IDs, but extended
/// frames from other equipment on the bus are kept so they can be shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CanFrame {
    pub id: u32,
    pub extended: bool,
    pub len: u8,
    pub data: [u8; 8],
}

impl CanFrame {
    /// A standard (11-bit) frame. `data` longer than 8 bytes is cut to 8.
    pub fn new(id: u16, data: &[u8]) -> Self {
        let len = data.len().min(8);
        let mut d = [0; 8];
        d[..len].copy_from_slice(&data[..len]);
        Self {
            id: id as u32,
            extended: false,
            len: len as u8,
            data: d,
        }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.data[..self.len as usize]
    }

    /// The 11-bit ID, for standard frames.
    pub fn std_id(&self) -> Option<u16> {
        (!self.extended).then_some(self.id as u16)
    }
}

impl From<athena_can::Frame> for CanFrame {
    fn from(f: athena_can::Frame) -> Self {
        Self::new(f.id, f.bytes())
    }
}

/// `ID#DATA` as candump and cansend write it: `400#34086630`.
impl fmt::Display for CanFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.extended {
            write!(f, "{:08X}#", self.id)?;
        } else {
            write!(f, "{:03X}#", self.id)?;
        }
        for b in self.bytes() {
            write!(f, "{b:02X}")?;
        }
        Ok(())
    }
}

/// One line of a candump log (`candump -L` format):
/// `(1733600000.123456) can0 400#34086630`.
pub fn format_log_line(time_s: f64, iface: &str, frame: &CanFrame) -> String {
    format!("({time_s:.6}) {iface} {frame}")
}

/// Parse a candump `-L` log line into (time in seconds, frame). Blank lines
/// and `#` comments give `None`.
pub fn parse_log_line(line: &str) -> Result<Option<(f64, CanFrame)>> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return Ok(None);
    }
    let mut parts = line.split_whitespace();
    let (Some(ts), Some(_iface), Some(body)) = (parts.next(), parts.next(), parts.next()) else {
        bail!("expected \"(time) iface ID#DATA\"");
    };
    let ts = ts
        .strip_prefix('(')
        .and_then(|t| t.strip_suffix(')'))
        .context("timestamp must be in parentheses")?;
    let time: f64 = ts.parse().context("bad timestamp")?;
    Ok(Some((time, parse_id_data(body)?)))
}

/// Parse `ID#DATA` (3 hex digits for a standard ID, 8 for extended).
pub fn parse_id_data(s: &str) -> Result<CanFrame> {
    let (id, data) = s.split_once('#').context("expected ID#DATA")?;
    if data.starts_with('R') {
        bail!("remote frames are not supported");
    }
    let extended = id.len() > 3;
    let id = u32::from_str_radix(id, 16).context("bad ID")?;
    if (!extended && id > 0x7FF) || id > 0x1FFF_FFFF {
        bail!("ID out of range");
    }
    let data = data.replace('.', "");
    if data.len() % 2 != 0 || data.len() > 16 {
        bail!("data must be 0-8 bytes of hex");
    }
    let mut d = [0u8; 8];
    for (i, pair) in data.as_bytes().chunks(2).enumerate() {
        let hex = std::str::from_utf8(pair).context("bad data")?;
        d[i] = u8::from_str_radix(hex, 16).context("bad data")?;
    }
    Ok(CanFrame {
        id,
        extended,
        len: (data.len() / 2) as u8,
        data: d,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_line_round_trip() {
        let f = CanFrame::new(0x400, &[0x34, 0x08, 0x66, 0x30]);
        let line = format_log_line(1733600000.123456, "can0", &f);
        assert_eq!(line, "(1733600000.123456) can0 400#34086630");
        assert_eq!(parse_log_line(&line).unwrap(), Some((1733600000.123456, f)));
    }

    #[test]
    fn extended_and_empty_frames() {
        let f = parse_id_data("18FF0102#").unwrap();
        assert!(f.extended);
        assert_eq!(f.id, 0x18FF0102);
        assert_eq!(f.len, 0);
        assert_eq!(f.to_string(), "18FF0102#");
    }

    #[test]
    fn bad_lines_are_errors() {
        assert!(parse_log_line("can0 400#00").is_err());
        assert!(parse_log_line("(1.0) can0 800#00").is_err());
        assert!(parse_log_line("(1.0) can0 400#0").is_err());
        assert_eq!(parse_log_line("  # comment").unwrap(), None);
    }
}
