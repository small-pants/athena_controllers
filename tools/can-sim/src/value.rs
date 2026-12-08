//! Turning what a person writes (`21.0C`, `true`, `AUTO`, `invalid`) into a
//! signal's raw bits, and raw bits back into something readable.
//!
//! Numbers are physical values in the signal's unit. A unit suffix is
//! optional; if given it must be the signal's unit or the same unit with an
//! SI prefix (`12.6V` for a mV field, `1.5kPa`, `500ms`). `C` and `°C` mean
//! degC.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use athena_can::Signal;

/// A value as written in a scenario or on the command line.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
}

impl Input {
    pub fn from_toml(v: &toml::Value) -> Result<Self> {
        Ok(match v {
            toml::Value::Boolean(b) => Input::Bool(*b),
            toml::Value::Integer(i) => Input::Int(*i),
            toml::Value::Float(f) => Input::Float(*f),
            toml::Value::String(s) => Input::Str(s.clone()),
            other => bail!("expected a bool, number or string, got {other}"),
        })
    }

    /// A command-line value: `true`, `12`, `21.5C`, `AUTO`.
    pub fn from_cli(s: &str) -> Self {
        if let Ok(i) = s.parse::<i64>() {
            Input::Int(i)
        } else if let Ok(f) = s.parse::<f64>() {
            Input::Float(f)
        } else {
            Input::Str(s.to_string())
        }
    }
}

fn is_flag(sig: &Signal) -> bool {
    sig.len == 1 && sig.values.is_empty()
}

fn norm_label(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The raw value for this input, checked against the signal's range.
pub fn to_raw(sig: &Signal, input: &Input) -> Result<u64> {
    if is_flag(sig) {
        return match input {
            Input::Bool(b) => Ok(*b as u64),
            Input::Int(0) => Ok(0),
            Input::Int(1) => Ok(1),
            Input::Str(s) => match s.to_ascii_lowercase().as_str() {
                "true" | "on" | "1" => Ok(1),
                "false" | "off" | "0" => Ok(0),
                _ => bail!("{} is a flag: use true or false, not \"{s}\"", sig.name),
            },
            other => bail!("{} is a flag: use true or false, not {other:?}", sig.name),
        };
    }
    if !sig.values.is_empty() {
        let labels = || {
            sig.values
                .iter()
                .map(|(_, l)| format!("\"{l}\""))
                .collect::<Vec<_>>()
                .join(", ")
        };
        return match input {
            Input::Str(s) => sig
                .values
                .iter()
                .find(|(_, l)| norm_label(l) == norm_label(s))
                .map(|(r, _)| *r)
                .ok_or_else(|| {
                    anyhow!("{} has no value \"{s}\"; use one of {}", sig.name, labels())
                }),
            Input::Int(i) if *i >= 0 && (*i as u64) <= sig.raw_max() => Ok(*i as u64),
            other => bail!("{} takes one of {}, not {other:?}", sig.name, labels()),
        };
    }
    let phys = match input {
        Input::Int(i) => *i as f64,
        Input::Float(f) => *f,
        Input::Str(s) if s.eq_ignore_ascii_case("invalid") => {
            if !sig.invalid {
                bail!("{} has no invalid value", sig.name);
            }
            return Ok(sig.invalid_raw());
        }
        Input::Str(s) => {
            parse_quantity(s, sig.unit).with_context(|| format!("{}: \"{s}\"", sig.name))?
        }
        Input::Bool(_) => bail!("{} is a number, not a flag", sig.name),
    };
    physical_to_raw(sig, phys)
}

fn physical_to_raw(sig: &Signal, phys: f64) -> Result<u64> {
    let r = ((phys - sig.offset) / sig.factor).round();
    let (min, mut max) = if sig.signed {
        (-(1i64 << (sig.len - 1)), (1i64 << (sig.len - 1)) - 1)
    } else {
        (0, sig.raw_max().min(i64::MAX as u64) as i64)
    };
    if sig.invalid {
        max -= 1;
    }
    if !r.is_finite() || r < min as f64 || r > max as f64 {
        bail!(
            "{phys} is out of range for {} ({} to {} {})",
            sig.name,
            fmt_num(sig, min as f64 * sig.factor + sig.offset),
            fmt_num(sig, max as f64 * sig.factor + sig.offset),
            sig.unit
        );
    }
    Ok((r as i64 as u64) & sig.raw_max())
}

/// The physical value, or `None` for the invalid marker. Flags and enums
/// give their raw value.
pub fn physical(sig: &Signal, raw: u64) -> Option<f64> {
    if sig.invalid && raw == sig.invalid_raw() {
        return None;
    }
    let v = if sig.signed {
        let shift = 64 - sig.len as u32;
        ((raw << shift) as i64 >> shift) as f64
    } else {
        raw as f64
    };
    Some(v * sig.factor + sig.offset)
}

/// Readable value: `true`, `AUTO`, `21.00 degC`, `invalid`.
pub fn display(sig: &Signal, raw: u64) -> String {
    if is_flag(sig) {
        return (raw != 0).to_string();
    }
    if !sig.values.is_empty() {
        return sig
            .values
            .iter()
            .find(|(r, _)| *r == raw)
            .map(|(_, l)| l.to_string())
            .unwrap_or_else(|| format!("?{raw}"));
    }
    match physical(sig, raw) {
        None => "invalid".into(),
        Some(v) if sig.unit.is_empty() => fmt_num(sig, v),
        Some(v) => format!("{} {}", fmt_num(sig, v), sig.unit),
    }
}

fn fmt_num(sig: &Signal, v: f64) -> String {
    let mut decimals = 0;
    let mut f = sig.factor;
    while f < 0.999_999 && decimals < 6 {
        f *= 10.0;
        decimals += 1;
    }
    format!("{v:.decimals$}")
}

/// (base unit, scale to the base) for the units athena-can uses.
fn unit_scale(unit: &str) -> Option<(&'static str, f64)> {
    let unit = unit.trim();
    const FIXED: &[&str] = &[
        "degC", "deg", "%", "km/h", "L/100km", "counts", "pulses", "fps", "rpm", "mph",
    ];
    match unit {
        "C" | "°C" | "degc" => return Some(("degC", 1.0)),
        "°" => return Some(("deg", 1.0)),
        "min" => return Some(("s", 60.0)),
        "h" => return Some(("s", 3600.0)),
        _ => {}
    }
    if let Some(f) = FIXED.iter().find(|f| **f == unit) {
        return Some((f, 1.0));
    }
    for base in ["V", "A", "m", "s", "Pa"] {
        if unit == base {
            return Some((base, 1.0));
        }
        for (prefix, scale) in [("m", 1e-3), ("k", 1e3)] {
            if unit.strip_prefix(prefix) == Some(base) {
                return Some((base, scale));
            }
        }
    }
    None
}

/// `"21.0C"` in a degC field → 21.0; `"12.6V"` in a mV field → 12600.
pub fn parse_quantity(s: &str, target_unit: &str) -> Result<f64> {
    let s = s.trim();
    let split = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+'))
        .unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let v: f64 = num.parse().map_err(|_| anyhow!("not a number"))?;
    let unit = unit.trim();
    if unit.is_empty() {
        return Ok(v);
    }
    let (given_base, given_scale) =
        unit_scale(unit).ok_or_else(|| anyhow!("unknown unit \"{unit}\""))?;
    let Some((base, scale)) = unit_scale(target_unit) else {
        bail!("this field has no unit; write the plain number");
    };
    if given_base != base {
        bail!("wrong unit \"{unit}\"; this field is in {target_unit}");
    }
    Ok(v * given_scale / scale)
}

/// `"1.5s"`, `"500ms"`, `"10min 5s"`, `"10min5s"`.
pub fn parse_duration(s: &str) -> Result<Duration> {
    let mut rest = s.trim();
    let mut total = 0.0;
    if rest.is_empty() {
        bail!("empty duration");
    }
    while !rest.is_empty() {
        let n_end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .ok_or_else(|| anyhow!("duration \"{s}\" needs a unit (ms, s, min, h)"))?;
        let v: f64 = rest[..n_end]
            .parse()
            .map_err(|_| anyhow!("bad duration \"{s}\""))?;
        let after = &rest[n_end..];
        let u_end = after
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(after.len());
        let mult = match &after[..u_end] {
            "ms" => 0.001,
            "s" => 1.0,
            "min" | "m" => 60.0,
            "h" => 3600.0,
            u => bail!("bad duration unit \"{u}\" in \"{s}\" (use ms, s, min, h)"),
        };
        total += v * mult;
        rest = after[u_end..].trim_start();
    }
    Ok(Duration::from_secs_f64(total))
}

pub fn duration_ms(s: &str) -> Result<u64> {
    Ok(parse_duration(s)?.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use athena_can::{eng::battery, heartbeat, hvac::hvac_cmd, hvac::hvac_status};

    #[test]
    fn temperatures_with_and_without_units() {
        let s = &hvac_cmd::SET_TEMP;
        assert_eq!(to_raw(s, &Input::Str("21.0C".into())).unwrap(), 2100);
        assert_eq!(to_raw(s, &Input::Str("21 °C".into())).unwrap(), 2100);
        assert_eq!(to_raw(s, &Input::Float(15.5)).unwrap(), 1550);
        assert_eq!(
            to_raw(s, &Input::Str("-5degC".into())).unwrap(),
            (-500i64 as u64) & 0xFFFF
        );
        assert!(to_raw(s, &Input::Str("70F".into())).is_err());
        assert_eq!(display(s, 2111), "21.11 degC");
    }

    #[test]
    fn si_prefixes() {
        let v = &battery::VOLTAGE;
        assert_eq!(v.unit, "V");
        assert_eq!(to_raw(v, &Input::Str("12.6V".into())).unwrap(), 12600);
        assert_eq!(to_raw(v, &Input::Str("12600mV".into())).unwrap(), 12600);
        assert!(to_raw(v, &Input::Str("12.6A".into())).is_err());
    }

    #[test]
    fn flags_and_enums() {
        assert_eq!(to_raw(&hvac_cmd::OFF, &Input::Bool(true)).unwrap(), 1);
        assert_eq!(
            to_raw(&hvac_cmd::OFF, &Input::from_cli("false")).unwrap(),
            0
        );
        assert!(to_raw(&hvac_cmd::OFF, &Input::Int(2)).is_err());
        assert_eq!(
            to_raw(&hvac_cmd::FAN, &Input::Str("high".into())).unwrap(),
            3
        );
        assert_eq!(
            to_raw(&heartbeat::RESET_REASON, &Input::Str("power_on".into())).unwrap(),
            0
        );
        assert!(to_raw(&hvac_cmd::FAN, &Input::Str("turbo".into())).is_err());
        assert_eq!(display(&hvac_cmd::FAN, 3), "HIGH");
    }

    #[test]
    fn invalid_marker_only_by_name() {
        let s = &hvac_status::CABIN_TEMP;
        assert_eq!(to_raw(s, &Input::Str("invalid".into())).unwrap(), 0x7FFF);
        assert_eq!(display(s, 0x7FFF), "invalid");
        assert!(to_raw(s, &Input::Float(327.67)).is_err());
        assert!(to_raw(&hvac_cmd::SET_TEMP, &Input::Str("invalid".into())).is_err());
    }

    #[test]
    fn durations() {
        assert_eq!(duration_ms("1.5s").unwrap(), 1500);
        assert_eq!(duration_ms("500ms").unwrap(), 500);
        assert_eq!(duration_ms("10min 5s").unwrap(), 605_000);
        assert_eq!(duration_ms("10min5s").unwrap(), 605_000);
        assert!(duration_ms("5").is_err());
        assert!(duration_ms("5 parsecs").is_err());
    }
}
