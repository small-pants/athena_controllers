//! The live bus table for `can-sim monitor`. Pure: frames and times in,
//! text out.
//!
//! Every frame is decoded with athena-can. Each known message gets a row
//! with its latest fields, measured period and STALE when it is overdue by
//! athena-can's freshness rule. Heartbeats get their own table. Unknown IDs
//! and frames that fail to decode are listed, never dropped.

use std::collections::BTreeMap;

use athena_can::{DecodeError, MessageDef, heartbeat};

use crate::codec;
use crate::frame::CanFrame;
use crate::names::{self, snake};
use crate::value;

struct Row {
    def: &'static MessageDef,
    count: u64,
    last: u64,
    /// When the current period started: the first frame of a multiplexed
    /// burst, or simply the last frame.
    period_start: u64,
    /// Smoothed interval between frames (between bursts for multiplexed
    /// messages), ms.
    period: Option<f64>,
    /// Latest raw value of each signal (multiplexed groups fill in as
    /// their frames arrive).
    fields: Vec<Option<u64>>,
}

struct Odd {
    count: u64,
    last: u64,
    frame: CanFrame,
    why: String,
}

#[derive(Default)]
pub struct Monitor {
    rows: BTreeMap<u16, Row>,
    unknown: BTreeMap<(bool, u32), Odd>,
    errors: BTreeMap<u32, Odd>,
    total: u64,
}

fn describe_error(e: DecodeError) -> String {
    match e {
        DecodeError::TooShort { expected, got } => {
            format!("too short: {got} bytes, needs {expected}")
        }
        DecodeError::BadMux(m) => format!("undefined multiplexer value {m}"),
        DecodeError::UnknownId(id) => format!("unknown ID 0x{id:03X}"),
    }
}

impl Monitor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn on_frame(&mut self, f: &CanFrame, now: u64) {
        self.total += 1;
        let odd = |why: String| Odd {
            count: 1,
            last: now,
            frame: *f,
            why,
        };
        let Some(id) = f.std_id() else {
            self.bump_unknown((true, f.id), odd("extended ID".into()));
            return;
        };
        let Some(def) = names::message_by_id(id) else {
            self.bump_unknown((false, f.id), odd("not an Athena message".into()));
            return;
        };
        // Named messages go through athena-can's typed decoder; heartbeats
        // from other node ids only need the length check.
        let checked = if athena_can::message_def(id).is_some() {
            athena_can::decode(id, f.bytes()).map(|_| ())
        } else {
            def.check_len(f.bytes())
        };
        match checked {
            Err(e) => {
                let why = describe_error(e);
                let entry = self.errors.entry(f.id).or_insert_with(|| Odd {
                    count: 0,
                    ..odd(String::new())
                });
                entry.count += 1;
                entry.last = now;
                entry.frame = *f;
                entry.why = why;
            }
            Ok(()) => self.record(def, f, now),
        }
    }

    fn bump_unknown(&mut self, key: (bool, u32), new: Odd) {
        let e = self.unknown.entry(key).or_insert(Odd { count: 0, ..new });
        e.count += 1;
        e.last = new.last;
        e.frame = new.frame;
    }

    fn record(&mut self, def: &'static MessageDef, f: &CanFrame, now: u64) {
        let row = self.rows.entry(def.id).or_insert_with(|| Row {
            def,
            count: 0,
            last: now,
            period_start: now,
            period: None,
            fields: vec![None; def.signals.len()],
        });
        // Frames of one multiplexed burst arrive back to back: measure from
        // burst start to burst start.
        let in_burst = row.count > 0 && !codec::mux_values(def).is_empty() && now - row.last < 5;
        if row.count > 0 && !in_burst {
            let gap = (now - row.period_start) as f64;
            row.period = Some(row.period.map_or(gap, |p| p * 0.8 + gap * 0.2));
        }
        if !in_burst {
            row.period_start = now;
        }
        row.count += 1;
        row.last = now;
        if let Ok(fields) = codec::decode(def, f.bytes()) {
            for (i, raw) in fields {
                row.fields[i] = Some(raw);
            }
        }
    }

    /// Is the message with this ID overdue now? Unseen messages aren't.
    pub fn is_stale(&self, id: u16, now: u64) -> bool {
        self.rows.get(&id).is_some_and(|r| {
            r.def
                .stale_after_ms()
                .is_some_and(|limit| now - r.last > limit as u64)
        })
    }

    /// One line for a frame, for when output isn't a terminal.
    pub fn line(&self, f: &CanFrame, now: u64) -> String {
        let t = now as f64 / 1000.0;
        let Some(id) = f.std_id() else {
            return format!("{t:10.3}  {f}  extended ID");
        };
        let Some(def) = names::message_by_id(id) else {
            return format!("{t:10.3}  {f}  unknown ID");
        };
        match codec::decode(def, f.bytes()) {
            Ok(fields) => {
                let text: Vec<String> = fields
                    .iter()
                    .map(|(i, raw)| {
                        let s = &def.signals[*i];
                        format!("{}={}", snake(s.name), value::display(s, *raw))
                    })
                    .collect();
                format!("{t:10.3}  {:<15} {}", def.name, text.join(" "))
            }
            Err(e) => format!("{t:10.3}  {f}  {}: {}", def.name, describe_error(e)),
        }
    }

    /// The whole table.
    pub fn render(&self, now: u64, width: usize) -> String {
        let mut s = String::new();
        let age = |last: u64| format!("{:.1}s", (now - last) as f64 / 1000.0);
        let period = |p: Option<f64>| p.map_or("-".to_string(), |p| format!("{p:.0}ms"));

        s.push_str(&format!(
            "can-sim monitor   {} frames   {:.1}s\n\n",
            self.total,
            now as f64 / 1000.0
        ));
        s.push_str(&format!(
            "{:<6} {:<15} {:>7} {:>6} {:<5}  fields\n",
            "ID", "MESSAGE", "PERIOD", "COUNT", ""
        ));
        let field_width = width.saturating_sub(45).max(30);
        for (id, row) in &self.rows {
            if is_heartbeat(*id) {
                continue;
            }
            let def = &row.def;
            let fields: Vec<String> = def
                .signals
                .iter()
                .zip(&row.fields)
                .filter_map(|(sig, raw)| {
                    raw.map(|r| format!("{}={}", snake(sig.name), value::display(sig, r)))
                })
                .collect();
            let mut lines = wrap(&fields, field_width).into_iter();
            s.push_str(&format!(
                "0x{:03X}  {:<15} {:>7} {:>6} {:<5}  {}\n",
                id,
                def.name,
                period(row.period),
                row.count,
                if self.is_stale(*id, now) { "STALE" } else { "" },
                lines.next().unwrap_or_default()
            ));
            for l in lines {
                s.push_str(&format!("{:43}{}\n", "", l));
            }
        }

        s.push_str(&format!(
            "\n{:<6} {:<9} {:<18} {:>10} {:>6} {:>6} {:>7} {:<5}\n",
            "NODE", "POWER", "RESET REASON", "UPTIME", "FW", "FAULTS", "PERIOD", ""
        ));
        for (id, row) in &self.rows {
            if !is_heartbeat(*id) {
                continue;
            }
            let get = |sig: &athena_can::Signal| -> String {
                let i = row.def.signals.iter().position(|x| x.name == sig.name);
                i.and_then(|i| row.fields[i])
                    .map_or("-".into(), |r| value::display(sig, r))
            };
            let raw = |sig: &athena_can::Signal| -> u64 {
                row.def
                    .signals
                    .iter()
                    .position(|x| x.name == sig.name)
                    .and_then(|i| row.fields[i])
                    .unwrap_or(0)
            };
            s.push_str(&format!(
                "{:<6} {:<9} {:<18} {:>10} {:>6} {:>6} {:>7} {:<5}\n",
                row.def.sender,
                get(&heartbeat::POWER_STATE),
                get(&heartbeat::RESET_REASON),
                fmt_uptime(raw(&heartbeat::UPTIME)),
                format!(
                    "{}.{}",
                    raw(&heartbeat::FW_MAJOR),
                    raw(&heartbeat::FW_MINOR)
                ),
                raw(&heartbeat::FAULT_COUNT),
                period(row.period),
                if self.is_stale(*id, now) { "STALE" } else { "" },
            ));
        }

        if !self.unknown.is_empty() {
            s.push_str("\nUNKNOWN IDS\n");
            for odd in self.unknown.values() {
                s.push_str(&format!(
                    "  {:<24} x{:<6} {} ago  {}\n",
                    odd.frame.to_string(),
                    odd.count,
                    age(odd.last),
                    odd.why
                ));
            }
        }
        if !self.errors.is_empty() {
            s.push_str("\nDECODE ERRORS\n");
            for odd in self.errors.values() {
                let name = odd
                    .frame
                    .std_id()
                    .and_then(names::message_by_id)
                    .map_or("?", |d| d.name);
                s.push_str(&format!(
                    "  {:<24} x{:<6} {} ago  {}: {}\n",
                    odd.frame.to_string(),
                    odd.count,
                    age(odd.last),
                    name,
                    odd.why
                ));
            }
        }
        s
    }
}

/// HEARTBEAT IDs: 0x700 + node id, named or not.
fn is_heartbeat(id: u16) -> bool {
    (0x701..=0x7FF).contains(&id)
}

fn fmt_uptime(s: u64) -> String {
    format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

fn wrap(items: &[String], width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for it in items {
        if !cur.is_empty() && cur.len() + 1 + it.len() > width {
            lines.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(it);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use athena_can::{Node, PowerState, ResetReason, heartbeat::Heartbeat, hvac::HvacStatus};

    fn hb(uptime: u32) -> CanFrame {
        Heartbeat {
            node: Node::Hvac,
            power_state: PowerState::Running,
            reset_reason: ResetReason::Watchdog,
            uptime_s: uptime,
            fw_major: 1,
            fw_minor: 2,
            fault_count: 3,
        }
        .encode()
        .into()
    }

    #[test]
    fn rows_show_fields_period_and_staleness() {
        let mut m = Monitor::new();
        let st: CanFrame = HvacStatus::decode(&[0; 8]).unwrap().encode().into();
        for t in [0, 200, 400, 600] {
            m.on_frame(&st, t);
        }
        let out = m.render(700, 160);
        assert!(
            out.contains("HVAC_STATUS")
                && out.contains("200ms")
                && out.contains("off_applied=false"),
            "{out}"
        );
        assert!(!m.is_stale(0x401, 1600));
        // 5 periods of 200 ms after the last frame.
        assert!(m.is_stale(0x401, 1601));
        assert!(m.render(1601, 160).contains("STALE"));
    }

    #[test]
    fn heartbeats_get_their_own_table() {
        let mut m = Monitor::new();
        m.on_frame(&hb(3661), 0);
        m.on_frame(&hb(3661), 100);
        let out = m.render(150, 160);
        let line = out.lines().find(|l| l.starts_with("HVAC")).unwrap();
        for want in ["RUNNING", "watchdog", "1:01:01", "1.2", "3", "100ms"] {
            assert!(line.contains(want), "{want} missing from {line}");
        }
    }

    #[test]
    fn heartbeats_from_test_node_ids_are_decoded() {
        // The athena-node demo runs as node 15: HEARTBEAT 0x70F.
        let mut f = hb(12);
        f.id = 0x70F;
        f.data[0] = 15;
        let mut m = Monitor::new();
        m.on_frame(&f, 0);
        m.on_frame(&f, 100);
        let out = m.render(150, 160);
        let line = out.lines().find(|l| l.starts_with("node 15")).unwrap();
        assert!(line.contains("watchdog") && line.contains("100ms"), "{out}");
        assert!(!out.contains("UNKNOWN"), "{out}");
        assert!(m.line(&f, 0).contains("HEARTBEAT_15"));
    }

    #[test]
    fn unknown_ids_and_bad_frames_are_listed() {
        let mut m = Monitor::new();
        m.on_frame(&CanFrame::new(0x123, &[1, 2]), 0);
        m.on_frame(&CanFrame::new(0x123, &[1, 2]), 10);
        m.on_frame(&CanFrame::new(0x401, &[1, 2]), 20);
        m.on_frame(&CanFrame::new(0x301, &[9, 0, 0, 0, 0, 0, 0]), 30);
        let mut ext = CanFrame::new(0, &[]);
        ext.id = 0x18FF0102;
        ext.extended = true;
        m.on_frame(&ext, 40);
        let out = m.render(50, 160);
        assert!(out.contains("123#0102") && out.contains("x2"), "{out}");
        assert!(
            out.contains("HVAC_STATUS: too short: 2 bytes, needs 8"),
            "{out}"
        );
        assert!(
            out.contains("PWR_CURRENTS: undefined multiplexer value 9"),
            "{out}"
        );
        assert!(
            out.contains("18FF0102#") && out.contains("extended ID"),
            "{out}"
        );
    }

    #[test]
    fn multiplexed_bursts_count_as_one_period() {
        let def = crate::names::message("PWR_CURRENTS").unwrap();
        let raw = vec![0; def.signals.len()];
        let mut m = Monitor::new();
        for burst in 0..3u64 {
            for (k, f) in codec::encode_all(def, &raw).iter().enumerate() {
                m.on_frame(f, burst * 500 + k as u64);
            }
        }
        assert!(m.render(1100, 200).contains("500ms"));
    }
}
