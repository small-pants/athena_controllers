//! Finding messages and signals by name.
//!
//! Message names are athena-can's (`HVAC_CMD`, `HEARTBEAT_HVAC`), matched
//! without regard to case. Signal names are athena-can's signal names
//! (`OffApplied`), written either that way or in snake_case (`off_applied`).
//! A name that doesn't exist is an error listing the valid ones.

use anyhow::{Result, bail};
use athena_can::{MESSAGES, MessageDef, Signal};

/// `OffApplied` → `off_applied`, `ACApplied` → `ac_applied`.
pub fn snake(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if c.is_ascii_uppercase() && i > 0 {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(|n| n.is_ascii_lowercase());
            if prev.is_ascii_lowercase()
                || prev.is_ascii_digit()
                || (prev.is_ascii_uppercase() && next_lower)
            {
                out.push('_');
            }
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

fn norm(name: &str) -> String {
    name.chars()
        .filter(|c| *c != '_')
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Index into `athena_can::MESSAGES`.
pub fn message_index(name: &str) -> Result<usize> {
    if let Some(i) = MESSAGES
        .iter()
        .position(|m| m.name.eq_ignore_ascii_case(name))
    {
        return Ok(i);
    }
    let names: Vec<_> = MESSAGES.iter().map(|m| m.name).collect();
    bail!(
        "unknown message \"{name}\"; messages are: {}",
        names.join(", ")
    )
}

pub fn message(name: &str) -> Result<&'static MessageDef> {
    Ok(&MESSAGES[message_index(name)?])
}

/// Index into the message's `signals`.
pub fn signal_index(def: &MessageDef, name: &str) -> Result<usize> {
    let n = norm(name);
    if let Some(i) = def.signals.iter().position(|s| norm(s.name) == n) {
        return Ok(i);
    }
    let names: Vec<_> = def.signals.iter().map(|s| snake(s.name)).collect();
    bail!(
        "{} has no field \"{name}\"; its fields are: {}",
        def.name,
        names.join(", ")
    )
}

pub fn signal(def: &'static MessageDef, name: &str) -> Result<&'static Signal> {
    Ok(&def.signals[signal_index(def, name)?])
}

/// The definition for a frame ID: an athena-can message, or a HEARTBEAT
/// from a node id athena-can doesn't name (0x708-0x7FF, e.g. a test node),
/// which has the same layout as every heartbeat and shows as
/// `HEARTBEAT_<id>`.
pub fn message_by_id(id: u16) -> Option<&'static MessageDef> {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    if let Some(def) = athena_can::message_def(id) {
        return Some(def);
    }
    if !(0x701..=0x7FF).contains(&id) {
        return None;
    }
    static OTHERS: Mutex<BTreeMap<u16, &'static MessageDef>> = Mutex::new(BTreeMap::new());
    let mut others = OTHERS.lock().unwrap_or_else(|e| e.into_inner());
    let def = others.entry(id).or_insert_with(|| {
        let n = id - athena_can::ids::HEARTBEAT_BASE;
        // At most 248 of these, made once each: leaking is fine.
        Box::leak(Box::new(MessageDef {
            id,
            name: Box::leak(format!("HEARTBEAT_{n}").into_boxed_str()),
            sender: Box::leak(format!("node {n}").into_boxed_str()),
            ..athena_can::heartbeat::def(athena_can::Node::Unknown)
        }))
    });
    Some(*def)
}

/// `MESSAGE.field` → (message index, signal index).
pub fn qualified(path: &str) -> Result<(usize, usize)> {
    let Some((m, s)) = path.split_once('.') else {
        bail!("expected MESSAGE.field, e.g. OVHD_SWITCHES.preheat_press_counter; got \"{path}\"");
    };
    let mi = message_index(m)?;
    Ok((mi, signal_index(&MESSAGES[mi], s)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snake_case_names() {
        assert_eq!(snake("OffApplied"), "off_applied");
        assert_eq!(snake("ACApplied"), "ac_applied");
        assert_eq!(snake("FaultADC"), "fault_adc");
        assert_eq!(snake("SetTemperature"), "set_temperature");
        assert_eq!(snake("Channel1Current"), "channel1_current");
    }

    #[test]
    fn lookups_accept_either_spelling() {
        let def = message("hvac_status").unwrap();
        assert_eq!(def.name, "HVAC_STATUS");
        assert_eq!(signal(def, "off_applied").unwrap().name, "OffApplied");
        assert_eq!(signal(def, "OffApplied").unwrap().name, "OffApplied");
    }

    #[test]
    fn heartbeats_from_unnamed_node_ids() {
        assert_eq!(message_by_id(0x706).unwrap().name, "HEARTBEAT_HVAC");
        let d = message_by_id(0x70F).unwrap();
        assert_eq!((d.id, d.name, d.sender), (0x70F, "HEARTBEAT_15", "node 15"));
        assert!(std::ptr::eq(d, message_by_id(0x70F).unwrap()));
        assert!(message_by_id(0x123).is_none());
        assert!(message_by_id(0x700).is_none());
    }

    #[test]
    fn typos_are_errors_that_list_the_fields() {
        let def = message("HVAC_STATUS").unwrap();
        let e = signal(def, "of_applied").unwrap_err().to_string();
        assert!(e.contains("off_applied"), "{e}");
        assert!(message("HVAC_CMMD").is_err());
        assert!(qualified("OVHD_SWITCHES").is_err());
    }
}
