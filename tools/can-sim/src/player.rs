//! Runs a scenario. Pure: the caller passes the time in ms and the frames
//! that arrived, and sends the frames this returns, so the same code runs
//! against a real bus and against a fake clock in tests.

use std::collections::HashMap;

use athena_can::{MESSAGES, MessageDef};

use crate::codec;
use crate::frame::CanFrame;
use crate::names::snake;
use crate::scenario::{Action, Expect, ExpectPeriod, Scenario, fmt_ms};
use crate::sched::Scheduler;
use crate::value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Pass,
    Fail,
}

#[derive(Clone, Debug)]
pub struct CheckResult {
    /// 1-based step number.
    pub step: usize,
    pub at_ms: u64,
    pub text: String,
    pub outcome: Outcome,
    pub detail: String,
}

enum Watch {
    Expect(Expect),
    Absent { msg: usize, seen: Option<u64> },
    Period { p: ExpectPeriod, times: Vec<u64> },
}

struct Active {
    step: usize,
    started: u64,
    deadline: u64,
    watch: Watch,
}

pub struct Player {
    sc: Scenario,
    start: u64,
    sched: Scheduler,
    /// Raw field values of each sent message (parallel to `sc.sent`).
    raw: Vec<Vec<u64>>,
    sequence: Vec<u8>,
    next_step: usize,
    active: Vec<Active>,
    results: Vec<CheckResult>,
    /// Latest fields seen per message index, for failure details.
    last_seen: HashMap<usize, (u64, Vec<(usize, u64)>)>,
    /// `note` steps reached and not yet taken by the runner.
    notes: Vec<String>,
}

impl Player {
    pub fn new(sc: Scenario, start: u64) -> Self {
        let defs: Vec<&MessageDef> = sc.sent.iter().map(|&i| &MESSAGES[i]).collect();
        let mut raw: Vec<Vec<u64>> = defs.iter().map(|d| vec![0; d.signals.len()]).collect();
        for f in &sc.state {
            if let Some(slot) = sc.sent.iter().position(|&m| m == f.msg) {
                raw[slot][f.sig] = f.raw;
            }
        }
        Self {
            sched: Scheduler::new(&defs, start),
            sequence: vec![0; defs.len()],
            raw,
            sc,
            start,
            next_step: 0,
            active: Vec::new(),
            results: Vec::new(),
            last_seen: HashMap::new(),
            notes: Vec::new(),
        }
    }

    pub fn scenario(&self) -> &Scenario {
        &self.sc
    }

    pub fn results(&self) -> &[CheckResult] {
        &self.results
    }

    /// Notes reached since the last call, for the runner to print.
    pub fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes)
    }

    pub fn passed(&self) -> bool {
        self.is_done() && self.results.iter().all(|r| r.outcome == Outcome::Pass)
    }

    pub fn is_done(&self) -> bool {
        self.next_step == self.sc.steps.len() && self.active.is_empty()
    }

    /// The latest time `tick` needs calling again (it may be called more
    /// often).
    pub fn next_wake(&self) -> u64 {
        let step = self
            .sc
            .steps
            .get(self.next_step)
            .map_or(u64::MAX, |s| self.start + s.at_ms);
        let deadline = self
            .active
            .iter()
            .map(|a| a.deadline)
            .min()
            .unwrap_or(u64::MAX);
        step.min(deadline)
            .min(self.sched.next_due().unwrap_or(u64::MAX))
    }

    fn slot(&self, msg: usize) -> Option<usize> {
        self.sc.sent.iter().position(|&m| m == msg)
    }

    /// Run due steps, settle finished checks, and return the frames to send.
    pub fn tick(&mut self, now: u64) -> Vec<CanFrame> {
        while let Some(step) = self.sc.steps.get(self.next_step) {
            if self.start + step.at_ms > now {
                break;
            }
            let n = self.next_step;
            self.next_step += 1;
            self.apply(n, now);
        }
        self.settle(now);

        let mut out = Vec::new();
        for slot in self.sched.due(now) {
            let def = &MESSAGES[self.sc.sent[slot]];
            let mut raw = self.raw[slot].clone();
            for (i, s) in def.signals.iter().enumerate() {
                match s.name {
                    "Sequence" => {
                        raw[i] = self.sequence[slot] as u64 & s.raw_max();
                        self.sequence[slot] = self.sequence[slot].wrapping_add(1);
                    }
                    "NodeId" => raw[i] = (def.id & 0xFF) as u64,
                    "Uptime" => raw[i] = ((now - self.start) / 1000).min(s.raw_max()),
                    _ => {}
                }
            }
            out.extend(codec::encode_all(def, &raw));
        }
        out
    }

    fn apply(&mut self, n: usize, now: u64) {
        let step = self.sc.steps[n].clone();
        let begin = |watch, deadline| Active {
            step: n,
            started: now,
            deadline,
            watch,
        };
        match step.action {
            Action::Set(sets) => {
                for f in sets {
                    if let Some(slot) = self.slot(f.msg)
                        && self.raw[slot][f.sig] != f.raw
                    {
                        self.raw[slot][f.sig] = f.raw;
                        self.sched.changed(slot);
                    }
                }
            }
            Action::Press { msg, sig } => {
                if let Some(slot) = self.slot(msg) {
                    let max = MESSAGES[msg].signals[sig].raw_max();
                    self.raw[slot][sig] = (self.raw[slot][sig] + 1) & max;
                    self.sched.changed(slot);
                }
            }
            Action::Silence(msg) => {
                if let Some(slot) = self.slot(msg) {
                    self.sched.silence(slot);
                }
            }
            Action::Resume(msg) => {
                if let Some(slot) = self.slot(msg) {
                    self.sched.resume(slot, now);
                }
            }
            Action::Note(text) => self.notes.push(text),
            Action::Expect(e) => {
                let deadline = now + e.within_ms;
                self.active.push(begin(Watch::Expect(e), deadline));
            }
            Action::ExpectAbsent { msg, for_ms } => {
                self.active
                    .push(begin(Watch::Absent { msg, seen: None }, now + for_ms));
            }
            Action::ExpectPeriod(p) => {
                let deadline = now + p.over_ms;
                self.active.push(begin(
                    Watch::Period {
                        p,
                        times: Vec::new(),
                    },
                    deadline,
                ));
            }
        }
    }

    /// Feed a received frame to the open checks.
    pub fn on_frame(&mut self, frame: &CanFrame, now: u64) {
        let Some(id) = frame.std_id() else { return };
        let Some(msg) = MESSAGES.iter().position(|m| m.id == id) else {
            return;
        };
        let Ok(fields) = codec::decode(&MESSAGES[msg], frame.bytes()) else {
            return;
        };
        self.echo(msg, &fields);
        self.last_seen.insert(msg, (now, fields.clone()));

        let mut finished = Vec::new();
        for (k, a) in self.active.iter_mut().enumerate() {
            match &mut a.watch {
                Watch::Expect(e) if e.msg == msg => {
                    let def = &MESSAGES[msg];
                    let all = e.fields.iter().all(|m| {
                        fields
                            .iter()
                            .find(|(i, _)| *i == m.sig)
                            .is_some_and(|(_, raw)| m.matcher.matches(&def.signals[m.sig], *raw))
                    });
                    if all {
                        finished.push((
                            k,
                            Outcome::Pass,
                            format!("after {}", fmt_ms(now - a.started)),
                        ));
                    }
                }
                Watch::Absent { msg: m, seen } if *m == msg && seen.is_none() => {
                    *seen = Some(now - a.started);
                }
                Watch::Period { p, times } if p.msg == msg => {
                    // Multiplexed messages send a burst per period; count
                    // the burst once.
                    if times.last().is_none_or(|&t| now - t > p.period_ms / 4) {
                        times.push(now);
                    }
                }
                _ => {}
            }
        }
        for (k, outcome, detail) in finished.into_iter().rev() {
            let a = self.active.remove(k);
            self.record(&a, outcome, detail);
        }
    }

    /// Copy fields of a received frame into the messages that echo it.
    fn echo(&mut self, msg: usize, fields: &[(usize, u64)]) {
        for e in self.sc.echo.clone().iter().filter(|e| e.from == msg) {
            let Some(slot) = self.slot(e.to) else {
                continue;
            };
            for &(from, to) in &e.fields {
                if let Some(&(_, raw)) = fields.iter().find(|(i, _)| *i == from)
                    && self.raw[slot][to] != raw
                {
                    self.raw[slot][to] = raw;
                    self.sched.changed(slot);
                }
            }
        }
    }

    fn settle(&mut self, now: u64) {
        let mut k = 0;
        while k < self.active.len() {
            if now < self.active[k].deadline {
                k += 1;
                continue;
            }
            let a = self.active.remove(k);
            let (outcome, detail) = match &a.watch {
                Watch::Expect(e) => (Outcome::Fail, self.why_no_match(e, a.started)),
                Watch::Absent { seen: None, .. } => (Outcome::Pass, String::new()),
                Watch::Absent { seen: Some(t), .. } => {
                    (Outcome::Fail, format!("seen after {}", fmt_ms(*t)))
                }
                Watch::Period { p, times } => judge_period(p, times),
            };
            self.record(&a, outcome, detail);
        }
    }

    fn why_no_match(&self, e: &Expect, since: u64) -> String {
        let def = &MESSAGES[e.msg];
        match self.last_seen.get(&e.msg) {
            Some((t, fields)) if *t >= since => {
                let wrong: Vec<String> = e
                    .fields
                    .iter()
                    .filter_map(|m| {
                        let s = &def.signals[m.sig];
                        let got = fields.iter().find(|(i, _)| *i == m.sig).map(|(_, r)| *r);
                        match got {
                            Some(raw) if m.matcher.matches(s, raw) => None,
                            Some(raw) => Some(format!(
                                "{}={} (want {})",
                                snake(s.name),
                                value::display(s, raw),
                                m.matcher.describe(s)
                            )),
                            None => Some(format!("{} not in frame", snake(s.name))),
                        }
                    })
                    .collect();
                format!("last {}: {}", def.name, wrong.join(", "))
            }
            _ => format!("no {} received", def.name),
        }
    }

    fn record(&mut self, a: &Active, outcome: Outcome, detail: String) {
        let step = &self.sc.steps[a.step];
        self.results.push(CheckResult {
            step: a.step + 1,
            at_ms: step.at_ms,
            text: step.text.clone(),
            outcome,
            detail,
        });
        self.results.sort_by_key(|r| r.step);
    }
}

fn judge_period(p: &ExpectPeriod, times: &[u64]) -> (Outcome, String) {
    if times.len() < 3 {
        return (Outcome::Fail, format!("only {} frames", times.len()));
    }
    let gaps: Vec<u64> = times.windows(2).map(|w| w[1] - w[0]).collect();
    let mean = gaps.iter().sum::<u64>() as f64 / gaps.len() as f64;
    let max = gaps.iter().copied().max().unwrap_or(0);
    let err = (mean - p.period_ms as f64).abs() / p.period_ms as f64;
    let detail = format!(
        "mean {mean:.1} ms, longest gap {max} ms, {} frames",
        times.len()
    );
    // No single gap may reach two periods: that would be a missed frame.
    if err <= p.tolerance && max < 2 * p.period_ms {
        (Outcome::Pass, detail)
    } else {
        (Outcome::Fail, detail)
    }
}

/// The results table printed after a run.
pub fn report(name: &str, results: &[CheckResult]) -> String {
    let mut s = String::new();
    let width = results
        .iter()
        .map(|r| r.text.len())
        .max()
        .unwrap_or(5)
        .clamp(5, 70);
    s.push_str(&format!("\n{name}\n"));
    s.push_str(&format!(
        "  {:>4}  {:>9}  {:<width$}  {:<6} {}\n",
        "step", "at", "check", "result", "detail"
    ));
    for r in results {
        let mark = match r.outcome {
            Outcome::Pass => "PASS",
            Outcome::Fail => "FAIL",
        };
        let mut text = r.text.clone();
        if text.len() > width {
            text.truncate(width - 1);
            text.push('…');
        }
        s.push_str(&format!(
            "  {:>4}  {:>9}  {:<width$}  {:<6} {}\n",
            r.step,
            fmt_ms(r.at_ms),
            text,
            mark,
            r.detail
        ));
    }
    let failed = results
        .iter()
        .filter(|r| r.outcome == Outcome::Fail)
        .count();
    s.push_str(&format!(
        "  {} checks, {} passed, {} failed\n",
        results.len(),
        results.len() - failed,
        failed
    ));
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::parse;
    use athena_can::hvac::HvacStatus;

    fn status(off: bool) -> CanFrame {
        let s = HvacStatus::decode(&[0; 8]).unwrap();
        HvacStatus { off, ..s }.encode().into()
    }

    #[test]
    fn expect_passes_on_a_matching_frame() {
        let sc = parse(
            r#"[[step]]
            at = "1s"
            expect = { message = "HVAC_STATUS", within = "500ms", fields = { off_applied = true } }"#,
            "t",
        )
        .unwrap();
        let mut p = Player::new(sc, 0);
        p.tick(0);
        // Before the step: doesn't count.
        p.on_frame(&status(true), 500);
        p.tick(1000);
        p.on_frame(&status(false), 1100);
        assert!(!p.is_done());
        p.on_frame(&status(true), 1200);
        assert!(p.passed(), "{:?}", p.results());
        assert_eq!(p.results()[0].detail, "after 200ms");
    }

    #[test]
    fn expect_fails_with_the_wrong_value_shown() {
        let sc = parse(
            r#"[[step]]
            at = "0s"
            expect = { message = "HVAC_STATUS", within = "500ms", fields = { off_applied = true } }"#,
            "t",
        )
        .unwrap();
        let mut p = Player::new(sc, 0);
        p.tick(0);
        p.on_frame(&status(false), 100);
        p.tick(499);
        assert!(!p.is_done());
        p.tick(500);
        assert!(p.is_done() && !p.passed());
        assert_eq!(
            p.results()[0].detail,
            "last HVAC_STATUS: off_applied=false (want true)"
        );
    }

    #[test]
    fn expect_absent() {
        let sc = parse(
            r#"[[step]]
            at = "0s"
            expect_absent = { message = "HVAC_STATUS", for = "1s" }
            [[step]]
            at = "2s"
            expect_absent = { message = "HVAC_STATUS", for = "1s" }"#,
            "t",
        )
        .unwrap();
        let mut p = Player::new(sc, 0);
        p.tick(0);
        p.tick(1000);
        p.tick(2000);
        p.on_frame(&status(false), 2300);
        p.tick(3000);
        let r = p.results();
        assert_eq!((r[0].outcome, r[1].outcome), (Outcome::Pass, Outcome::Fail));
        assert_eq!(r[1].detail, "seen after 300ms");
    }

    #[test]
    fn expect_period_judges_mean_and_gaps() {
        let p = ExpectPeriod {
            msg: 0,
            period_ms: 100,
            over_ms: 1000,
            tolerance: 0.1,
        };
        let even: Vec<u64> = (0..10).map(|i| i * 100 + (i % 2) * 5).collect();
        assert_eq!(judge_period(&p, &even).0, Outcome::Pass);
        let slow: Vec<u64> = (0..10).map(|i| i * 120).collect();
        assert_eq!(judge_period(&p, &slow).0, Outcome::Fail);
        let mut missed: Vec<u64> = (0..10).map(|i| i * 100).collect();
        missed.remove(5);
        missed.push(1000);
        assert_eq!(judge_period(&p, &missed).0, Outcome::Fail);
    }

    #[test]
    fn sends_state_and_counts_sequence_and_presses() {
        let sc = parse(
            r#"nodes = ["OVHD"]
            [state.HVAC_CMD]
            set_temperature = "21.0C"
            [[step]]
            at = "50ms"
            press = "OVHD_SWITCHES.preheat_press_counter"
            [[step]]
            at = "60ms"
            set = { HVAC_CMD = { off = true } }"#,
            "t",
        )
        .unwrap();
        let mut p = Player::new(sc, 1000);
        let first = p.tick(1000);
        let cmd = |fs: &[CanFrame]| {
            fs.iter()
                .find(|f| f.id == 0x400)
                .map(|f| athena_can::hvac::HvacCmd::decode(f.bytes()).unwrap())
        };
        let c = cmd(&first).unwrap();
        assert_eq!((c.set_temp_cc, c.off, c.sequence), (2100, false, 0));
        // Heartbeat carries OVHD's node id.
        assert!(first.iter().any(|f| f.id == 0x703 && f.data[0] == 3));
        let press = p.tick(1050);
        let sw = press.iter().find(|f| f.id == 0x200).unwrap();
        assert_eq!(
            athena_can::ovhd::OvhdSwitches::decode(sw.bytes())
                .unwrap()
                .preheat_presses,
            1
        );
        // The OFF change goes out at once, with the next sequence number.
        let c = cmd(&p.tick(1060)).unwrap();
        assert_eq!((c.off, c.sequence), (true, 1));
        assert!(p.is_done());
    }

    #[test]
    fn echo_copies_received_fields_into_the_next_frame() {
        let sc = parse(
            r#"nodes = ["HVAC"]
            [[echo]]
            from = "HVAC_CMD"
            to = "HVAC_STATUS"
            fields = { off = "off_applied", ac = "compressor_running" }
            [[step]]
            at = "300ms"
            note = "watch the A/C COMP lamp""#,
            "t",
        )
        .unwrap();
        let mut p = Player::new(sc, 0);
        let st = |fs: &[CanFrame]| {
            fs.iter()
                .find(|f| f.id == 0x401)
                .map(|f| HvacStatus::decode(f.bytes()).unwrap())
        };
        let s = st(&p.tick(0)).unwrap();
        assert!(!s.off && !s.compressor_running);
        let cmd = athena_can::hvac::HvacCmd {
            set_temp_cc: 2111,
            off: true,
            auto: false,
            ac: true,
            recirc: false,
            defrost: false,
            upper: false,
            lower: false,
            fan: athena_can::Fan::Auto,
            sequence: 0,
        };
        p.on_frame(&cmd.encode().into(), 50);
        assert!(
            st(&p.tick(100)).is_none(),
            "HVAC_STATUS keeps its own 200 ms rate"
        );
        let s = st(&p.tick(200)).unwrap();
        assert!(s.off && s.compressor_running);
        assert!(p.take_notes().is_empty());
        p.tick(300);
        assert_eq!(p.take_notes(), vec!["watch the A/C COMP lamp".to_string()]);
        assert!(p.take_notes().is_empty());
        assert!(p.passed());
    }

    #[test]
    fn silenced_messages_stop_and_resume() {
        let sc = parse(
            r#"nodes = ["OVHD"]
            [[step]]
            at = "0s"
            silence = "HVAC_CMD"
            [[step]]
            at = "1s"
            resume = "HVAC_CMD""#,
            "t",
        )
        .unwrap();
        let mut p = Player::new(sc, 0);
        let mut times = Vec::new();
        for t in 0..1250 {
            if p.tick(t).iter().any(|f| f.id == 0x400) {
                times.push(t);
            }
        }
        assert_eq!(times, vec![1000, 1100, 1200]);
    }
}
