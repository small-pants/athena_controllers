//! Scenario files: which nodes can-sim plays, their starting field state,
//! and a timed list of actions and expectations. Everything is checked when
//! the file loads; a misspelt message, field or value is a load error.
//!
//! ```toml
//! name = "OFF wins"            # optional, defaults to the file name
//! description = "..."
//! setup = "Power-cycle HVAC"   # printed before the run
//! slow = false                 # true: skipped unless --include-slow
//! nodes = ["OVHD"]             # can-sim sends every periodic message these own
//!
//! [state.HVAC_CMD]             # starting field values
//! set_temperature = "21.0C"
//!
//! [[step]]
//! at = "1.5s"
//! set = { HVAC_CMD = { off = true } }
//! ```
//!
//! Step actions (exactly one per step): `set`, `press`, `silence`, `resume`,
//! `note`, `expect`, `expect_absent`, `expect_heartbeat`, `expect_period`.
//!
//! `[[echo]]` makes a played node answer another: every frame of `from`
//! that arrives copies the listed fields into `to`, which can-sim then
//! sends at its own rate.
//!
//! ```toml
//! [[echo]]
//! from = "HVAC_CMD"
//! to = "HVAC_STATUS"
//! fields = { off = "off_applied", auto = "auto_applied" }
//! ```

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use athena_can::{MESSAGES, MessageDef, Mux, Node};
use serde::Deserialize;

use crate::names;
use crate::value::{self, Input};

#[derive(Clone, Debug)]
pub struct Scenario {
    pub name: String,
    pub description: String,
    pub setup: Option<String>,
    pub slow: bool,
    pub nodes: Vec<Node>,
    /// Messages can-sim sends: indices into `athena_can::MESSAGES`.
    pub sent: Vec<usize>,
    /// Starting values: (message index, signal index, raw).
    pub state: Vec<FieldSet>,
    pub echo: Vec<Echo>,
    pub steps: Vec<Step>,
}

/// Copy fields from each received frame of `from` into sent message `to`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Echo {
    pub from: usize,
    pub to: usize,
    /// (signal in `from`, signal in `to`)
    pub fields: Vec<(usize, usize)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldSet {
    pub msg: usize,
    pub sig: usize,
    pub raw: u64,
}

#[derive(Clone, Debug)]
pub struct Step {
    pub at_ms: u64,
    pub action: Action,
    /// Short description for the results table.
    pub text: String,
}

#[derive(Clone, Debug)]
pub enum Action {
    Set(Vec<FieldSet>),
    Press {
        msg: usize,
        sig: usize,
    },
    Silence(usize),
    Resume(usize),
    /// Print a line for whoever watches the bench (things can-sim can't
    /// see, such as lamps).
    Note(String),
    Expect(Expect),
    ExpectAbsent {
        msg: usize,
        for_ms: u64,
    },
    ExpectPeriod(ExpectPeriod),
}

impl Action {
    pub fn is_check(&self) -> bool {
        matches!(
            self,
            Action::Expect(_) | Action::ExpectAbsent { .. } | Action::ExpectPeriod(_)
        )
    }
}

#[derive(Clone, Debug)]
pub struct Expect {
    pub msg: usize,
    pub within_ms: u64,
    pub fields: Vec<FieldMatch>,
}

#[derive(Clone, Debug)]
pub struct ExpectPeriod {
    pub msg: usize,
    pub period_ms: u64,
    pub over_ms: u64,
    /// Allowed relative error of the mean interval, e.g. 0.1.
    pub tolerance: f64,
}

#[derive(Clone, Debug)]
pub struct FieldMatch {
    pub sig: usize,
    pub matcher: Matcher,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Matcher {
    /// Exactly this raw value.
    Eq(u64),
    /// Physical value within [min, max]; the invalid marker never matches.
    Range { min: Option<f64>, max: Option<f64> },
}

impl Matcher {
    pub fn matches(&self, sig: &athena_can::Signal, raw: u64) -> bool {
        match self {
            Matcher::Eq(want) => raw == *want,
            Matcher::Range { min, max } => value::physical(sig, raw).is_some_and(|v| {
                min.is_none_or(|m| v >= m - 1e-9) && max.is_none_or(|m| v <= m + 1e-9)
            }),
        }
    }

    pub fn describe(&self, sig: &athena_can::Signal) -> String {
        match self {
            Matcher::Eq(raw) => value::display(sig, *raw),
            Matcher::Range { min, max } => {
                let f = |v: &Option<f64>| v.map_or("…".to_string(), |v| format!("{v}"));
                format!("{}..={} {}", f(min), f(max), sig.unit)
            }
        }
    }
}

/// Fields can-sim fills in itself, so a scenario can't set them.
pub fn is_auto_field(def: &MessageDef, sig: usize) -> bool {
    let name = def.signals[sig].name;
    name == "Sequence"
        || (def.name.starts_with("HEARTBEAT") && (name == "NodeId" || name == "Uptime"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawScenario {
    name: Option<String>,
    #[serde(default)]
    description: String,
    setup: Option<String>,
    #[serde(default)]
    slow: bool,
    #[serde(default)]
    nodes: Vec<String>,
    #[serde(default)]
    state: toml::Table,
    #[serde(default)]
    echo: Vec<toml::Table>,
    #[serde(default, rename = "step")]
    steps: Vec<toml::Table>,
}

pub fn load(path: &Path) -> Result<Scenario> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let default_name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    parse(&text, &default_name).with_context(|| format!("in {}", path.display()))
}

pub fn parse(text: &str, default_name: &str) -> Result<Scenario> {
    let raw: RawScenario = toml::from_str(text)?;
    let mut nodes = Vec::new();
    for n in &raw.nodes {
        let node = Node::ALL
            .iter()
            .find(|x| x.name().eq_ignore_ascii_case(n))
            .ok_or_else(|| {
                let all: Vec<_> = Node::ALL.iter().map(|x| x.name()).collect();
                anyhow!("unknown node \"{n}\"; nodes are: {}", all.join(", "))
            })?;
        nodes.push(*node);
    }
    let sent: Vec<usize> = MESSAGES
        .iter()
        .enumerate()
        .filter(|(_, m)| nodes.iter().any(|n| n.name() == m.sender))
        .map(|(i, _)| i)
        .collect();

    let mut sc = Scenario {
        name: raw.name.unwrap_or_else(|| default_name.to_string()),
        description: raw.description,
        setup: raw.setup,
        slow: raw.slow,
        nodes,
        sent,
        state: Vec::new(),
        echo: Vec::new(),
        steps: Vec::new(),
    };
    sc.state = parse_sets(&sc, &raw.state).context("in [state]")?;
    for (n, t) in raw.echo.iter().enumerate() {
        let echo = parse_echo(&sc, t).with_context(|| format!("in echo {}", n + 1))?;
        sc.echo.push(echo);
    }

    let mut last_at = 0;
    for (n, table) in raw.steps.iter().enumerate() {
        let step = parse_step(&sc, table).with_context(|| format!("in step {}", n + 1))?;
        if step.at_ms < last_at {
            bail!(
                "step {} is at {} ms, before the step above it; keep steps in time order",
                n + 1,
                step.at_ms
            );
        }
        last_at = step.at_ms;
        sc.steps.push(step);
    }
    Ok(sc)
}

fn sent_check(sc: &Scenario, msg: usize) -> Result<()> {
    if sc.sent.contains(&msg) {
        return Ok(());
    }
    let def = &MESSAGES[msg];
    bail!(
        "can-sim only sends {} if the scenario plays its sender: add \"{}\" to nodes",
        def.name,
        def.sender
    )
}

/// `{ MSG = { field = value, ... }, ... }`
fn parse_sets(sc: &Scenario, table: &toml::Table) -> Result<Vec<FieldSet>> {
    let mut out = Vec::new();
    for (mname, fields) in table {
        let msg = names::message_index(mname)?;
        sent_check(sc, msg)?;
        let def = &MESSAGES[msg];
        let fields = fields
            .as_table()
            .ok_or_else(|| anyhow!("{mname} must be a table of field = value"))?;
        for (fname, v) in fields {
            let sig = names::signal_index(def, fname)?;
            if is_auto_field(def, sig) {
                bail!("{mname}.{fname} is filled in by can-sim and can't be set");
            }
            if def.signals[sig].mux == Mux::Multiplexor {
                bail!("{mname}.{fname} is the multiplexer; can-sim sends every group");
            }
            let raw = value::to_raw(&def.signals[sig], &Input::from_toml(v)?)?;
            out.push(FieldSet { msg, sig, raw });
        }
    }
    Ok(out)
}

fn parse_echo(sc: &Scenario, t: &toml::Table) -> Result<Echo> {
    check_keys(t, &["from", "to", "fields"])?;
    let from = names::message_index(get_str(t, "from")?)?;
    let to = names::message_index(get_str(t, "to")?)?;
    sent_check(sc, to)?;
    if sc.sent.contains(&from) {
        bail!(
            "echo copies from frames another node sends; can-sim itself sends {}",
            MESSAGES[from].name
        );
    }
    let (fd, td) = (&MESSAGES[from], &MESSAGES[to]);
    let ft = t
        .get("fields")
        .ok_or_else(|| anyhow!("missing \"fields\""))?
        .as_table()
        .ok_or_else(|| anyhow!("\"fields\" must be a table of from_field = \"to_field\""))?;
    if ft.is_empty() {
        bail!("\"fields\" is empty");
    }
    let mut fields = Vec::new();
    for (fname, v) in ft {
        let tname = v
            .as_str()
            .ok_or_else(|| anyhow!("{fname} must name a field of {}", td.name))?;
        let fs = names::signal_index(fd, fname)?;
        let ts = names::signal_index(td, tname)?;
        if is_auto_field(td, ts) {
            bail!("{}.{tname} is filled in by can-sim", td.name);
        }
        let (a, b) = (&fd.signals[fs], &td.signals[ts]);
        if a.raw_max() != b.raw_max() || a.values != b.values {
            bail!(
                "{}.{fname} and {}.{tname} aren't the same kind of field, so a raw copy \
                 would change its meaning",
                fd.name,
                td.name
            );
        }
        fields.push((fs, ts));
    }
    Ok(Echo { from, to, fields })
}

fn get_str<'a>(t: &'a toml::Table, key: &str) -> Result<&'a str> {
    t.get(key)
        .ok_or_else(|| anyhow!("missing \"{key}\""))?
        .as_str()
        .ok_or_else(|| anyhow!("\"{key}\" must be a string"))
}

fn get_duration(t: &toml::Table, key: &str) -> Result<u64> {
    value::duration_ms(get_str(t, key)?).with_context(|| format!("in \"{key}\""))
}

fn check_keys(t: &toml::Table, allowed: &[&str]) -> Result<()> {
    for k in t.keys() {
        if !allowed.contains(&k.as_str()) {
            bail!("unexpected key \"{k}\" (allowed: {})", allowed.join(", "));
        }
    }
    Ok(())
}

fn parse_matchers(def: &MessageDef, t: &toml::Table) -> Result<Vec<FieldMatch>> {
    let mut out = Vec::new();
    for (fname, v) in t {
        let sig = names::signal_index(def, fname)?;
        let s = &def.signals[sig];
        let matcher = match v {
            toml::Value::Table(r) => {
                check_keys(r, &["min", "max"]).with_context(|| format!("in {fname}"))?;
                let bound = |k: &str| -> Result<Option<f64>> {
                    r.get(k)
                        .map(|b| {
                            let raw = value::to_raw(s, &Input::from_toml(b)?)?;
                            value::physical(s, raw).ok_or_else(|| anyhow!("{k} can't be invalid"))
                        })
                        .transpose()
                };
                Matcher::Range {
                    min: bound("min")?,
                    max: bound("max")?,
                }
            }
            v => Matcher::Eq(value::to_raw(s, &Input::from_toml(v)?)?),
        };
        out.push(FieldMatch { sig, matcher });
    }
    Ok(out)
}

const ACTIONS: &[&str] = &[
    "set",
    "press",
    "silence",
    "resume",
    "note",
    "expect",
    "expect_absent",
    "expect_heartbeat",
    "expect_period",
];

fn parse_step(sc: &Scenario, t: &toml::Table) -> Result<Step> {
    let at_ms = get_duration(t, "at")?;
    let actions: Vec<&str> = t
        .keys()
        .map(|k| k.as_str())
        .filter(|k| *k != "at")
        .collect();
    let [kind] = actions.as_slice() else {
        bail!(
            "each step needs \"at\" and exactly one action ({}); found {:?}",
            ACTIONS.join(", "),
            actions
        );
    };
    let v = &t[*kind];
    let table = || {
        v.as_table()
            .ok_or_else(|| anyhow!("\"{kind}\" must be a table"))
    };
    let msg_name = |v: &toml::Value| -> Result<usize> {
        let name = v
            .as_str()
            .ok_or_else(|| anyhow!("\"{kind}\" must be a message name"))?;
        names::message_index(name)
    };
    let (action, text) = match *kind {
        "set" => {
            let sets = parse_sets(sc, table()?)?;
            let text = sets
                .iter()
                .map(|f| {
                    let def = &MESSAGES[f.msg];
                    let s = &def.signals[f.sig];
                    format!(
                        "{}.{}={}",
                        def.name,
                        names::snake(s.name),
                        value::display(s, f.raw)
                    )
                })
                .collect::<Vec<_>>()
                .join(" ");
            (Action::Set(sets), format!("set {text}"))
        }
        "press" => {
            let path = v
                .as_str()
                .ok_or_else(|| anyhow!("press takes \"MESSAGE.field\""))?;
            let (msg, sig) = names::qualified(path)?;
            sent_check(sc, msg)?;
            let s = &MESSAGES[msg].signals[sig];
            if !s.name.ends_with("Counter") || !s.values.is_empty() {
                bail!("press works on event counters; {path} isn't one");
            }
            (Action::Press { msg, sig }, format!("press {path}"))
        }
        "silence" | "resume" => {
            let msg = msg_name(v)?;
            sent_check(sc, msg)?;
            let text = format!("{kind} {}", MESSAGES[msg].name);
            if *kind == "silence" {
                (Action::Silence(msg), text)
            } else {
                (Action::Resume(msg), text)
            }
        }
        "note" => {
            let text = v
                .as_str()
                .ok_or_else(|| anyhow!("note takes a string"))?
                .trim()
                .to_string();
            (Action::Note(text.clone()), format!("note: {text}"))
        }
        "expect" => {
            let t = table()?;
            check_keys(t, &["message", "within", "fields"])?;
            let msg = names::message_index(get_str(t, "message")?)?;
            let within_ms = get_duration(t, "within")?;
            let empty = toml::Table::new();
            let ft = match t.get("fields") {
                Some(f) => f
                    .as_table()
                    .ok_or_else(|| anyhow!("\"fields\" must be a table"))?,
                None => &empty,
            };
            let fields = parse_matchers(&MESSAGES[msg], ft)?;
            let text = expect_text(msg, &fields, within_ms);
            (
                Action::Expect(Expect {
                    msg,
                    within_ms,
                    fields,
                }),
                text,
            )
        }
        "expect_heartbeat" => {
            // { node = "HVAC", within = "3s", <heartbeat fields>... }
            let t = table()?;
            let node = get_str(t, "node")?;
            let msg = names::message_index(&format!("HEARTBEAT_{node}"))
                .with_context(|| format!("no heartbeat for node \"{node}\""))?;
            let within_ms = get_duration(t, "within")?;
            let mut ft = t.clone();
            ft.remove("node");
            ft.remove("within");
            let fields = parse_matchers(&MESSAGES[msg], &ft)?;
            let text = expect_text(msg, &fields, within_ms);
            (
                Action::Expect(Expect {
                    msg,
                    within_ms,
                    fields,
                }),
                text,
            )
        }
        "expect_absent" => {
            let t = table()?;
            check_keys(t, &["message", "for"])?;
            let msg = names::message_index(get_str(t, "message")?)?;
            let for_ms = get_duration(t, "for")?;
            let text = format!("no {} for {}", MESSAGES[msg].name, fmt_ms(for_ms));
            (Action::ExpectAbsent { msg, for_ms }, text)
        }
        "expect_period" => {
            let t = table()?;
            check_keys(t, &["message", "period", "over", "tolerance"])?;
            let msg = names::message_index(get_str(t, "message")?)?;
            let period_ms = get_duration(t, "period")?;
            let over_ms = get_duration(t, "over")?;
            let tolerance = match t.get("tolerance") {
                None => 0.1,
                Some(v) => {
                    let s = v
                        .as_str()
                        .ok_or_else(|| anyhow!("tolerance must be a string like \"10%\""))?;
                    s.trim_end_matches('%')
                        .trim()
                        .parse::<f64>()
                        .map_err(|_| anyhow!("bad tolerance \"{s}\""))?
                        / 100.0
                }
            };
            if period_ms == 0 || over_ms < 3 * period_ms {
                bail!("\"over\" must cover at least 3 periods");
            }
            let text = format!(
                "{} every {} ±{:.0}% over {}",
                MESSAGES[msg].name,
                fmt_ms(period_ms),
                tolerance * 100.0,
                fmt_ms(over_ms)
            );
            (
                Action::ExpectPeriod(ExpectPeriod {
                    msg,
                    period_ms,
                    over_ms,
                    tolerance,
                }),
                text,
            )
        }
        other => bail!(
            "unknown action \"{other}\"; actions are: {}",
            ACTIONS.join(", ")
        ),
    };
    Ok(Step {
        at_ms,
        action,
        text,
    })
}

fn expect_text(msg: usize, fields: &[FieldMatch], within_ms: u64) -> String {
    let def = &MESSAGES[msg];
    let f: Vec<String> = fields
        .iter()
        .map(|m| {
            let s = &def.signals[m.sig];
            format!("{}={}", names::snake(s.name), m.matcher.describe(s))
        })
        .collect();
    format!("{} within {} {}", def.name, fmt_ms(within_ms), f.join(" "))
}

pub fn fmt_ms(ms: u64) -> String {
    if ms >= 60_000 && ms.is_multiple_of(1000) {
        let (m, s) = (ms / 60_000, (ms % 60_000) / 1000);
        if s == 0 {
            format!("{m}min")
        } else {
            format!("{m}min {s}s")
        }
    } else if ms >= 1000 {
        format!("{}s", ms as f64 / 1000.0)
    } else {
        format!("{ms}ms")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"
        description = "test"
        nodes = ["OVHD"]
        [state.HVAC_CMD]
        set_temperature = "21.0C"
        upper = true

        [[step]]
        at = "0s"
        expect = { message = "HVAC_STATUS", within = "500ms", fields = { off_applied = false, cabin_temperature = { min = "15C", max = "30C" } } }
        [[step]]
        at = "1.5s"
        set = { HVAC_CMD = { off = true } }
        [[step]]
        at = "1.5s"
        press = "OVHD_SWITCHES.preheat_press_counter"
        [[step]]
        at = "2s"
        silence = "HVAC_CMD"
        [[step]]
        at = "3s"
        expect_heartbeat = { node = "HVAC", reset_reason = "watchdog", within = "3s" }
        [[step]]
        at = "4s"
        expect_absent = { message = "HVAC_CMD", for = "1s" }
        [[step]]
        at = "5s"
        expect_period = { message = "HEARTBEAT_HVAC", period = "100ms", over = "1s" }
    "#;

    fn err(text: &str) -> String {
        format!("{:#}", parse(text, "t").unwrap_err())
    }

    #[test]
    fn good_file_loads() {
        let sc = parse(GOOD, "good").unwrap();
        assert_eq!(sc.name, "good");
        assert_eq!(sc.nodes, vec![Node::Ovhd]);
        // OVHD sends OVHD_SWITCHES, OVHD_ANALOG, HVAC_CMD and its heartbeat.
        let sent: Vec<_> = sc.sent.iter().map(|&i| MESSAGES[i].name).collect();
        assert_eq!(
            sent,
            vec!["OVHD_SWITCHES", "OVHD_ANALOG", "HVAC_CMD", "HEARTBEAT_OVHD"]
        );
        assert_eq!(sc.state.len(), 2);
        assert_eq!(sc.steps.len(), 7);
        assert_eq!(sc.steps[1].at_ms, 1500);
        let Action::Expect(e) = &sc.steps[4].action else {
            panic!()
        };
        assert_eq!(MESSAGES[e.msg].name, "HEARTBEAT_HVAC");
        assert_eq!(e.fields.len(), 1);
        assert_eq!(e.fields[0].matcher, Matcher::Eq(2));
    }

    #[test]
    fn misspelt_field_is_a_load_error() {
        let e = err(r#"nodes = ["OVHD"]
            [[step]]
            at = "0s"
            set = { HVAC_CMD = { of = true } }"#);
        assert!(e.contains("step 1") && e.contains("no field \"of\""), "{e}");
    }

    #[test]
    fn misspelt_message_and_node_are_load_errors() {
        assert!(err(r#"nodes = ["OVHDD"]"#).contains("unknown node"));
        let e = err(r#"[[step]]
            at = "0s"
            expect = { message = "HVAC_STAT", within = "1s" }"#);
        assert!(e.contains("unknown message"), "{e}");
    }

    #[test]
    fn bad_values_are_load_errors() {
        let e = err(r#"nodes = ["OVHD"]
            [state.HVAC_CMD]
            fan = "TURBO""#);
        assert!(e.contains("no value \"TURBO\""), "{e}");
        let e = err(r#"[[step]]
            at = "0s"
            expect = { message = "HVAC_STATUS", within = "soon" }"#);
        assert!(e.contains("within"), "{e}");
    }

    #[test]
    fn setting_a_message_nobody_plays_is_an_error() {
        let e = err(r#"[[step]]
            at = "0s"
            set = { HVAC_CMD = { off = true } }"#);
        assert!(e.contains("add \"OVHD\" to nodes"), "{e}");
    }

    #[test]
    fn steps_need_exactly_one_action_in_time_order() {
        assert!(
            err(r#"[[step]]
            at = "0s""#)
            .contains("exactly one action")
        );
        assert!(
            err(r#"nodes = ["OVHD"]
            [[step]]
            at = "0s"
            silence = "HVAC_CMD"
            resume = "HVAC_CMD""#)
            .contains("exactly one action")
        );
        assert!(
            err(r#"nodes = ["OVHD"]
            [[step]]
            at = "2s"
            silence = "HVAC_CMD"
            [[step]]
            at = "1s"
            resume = "HVAC_CMD""#)
            .contains("time order")
        );
    }

    #[test]
    fn auto_fields_and_non_counters_rejected() {
        assert!(
            err(r#"nodes = ["OVHD"]
            [state.HVAC_CMD]
            sequence = 3"#)
            .contains("filled in by can-sim")
        );
        assert!(
            err(r#"nodes = ["OVHD"]
            [[step]]
            at = "0s"
            press = "HVAC_CMD.off""#)
            .contains("event counters")
        );
    }

    #[test]
    fn echo_copies_named_fields_between_matching_signals() {
        let sc = parse(
            r#"
            nodes = ["HVAC"]
            [[echo]]
            from = "HVAC_CMD"
            to = "HVAC_STATUS"
            fields = { off = "off_applied", ac = "compressor_running" }
            [[step]]
            at = "1s"
            note = "  look at the lamps  "
            "#,
            "t",
        )
        .unwrap();
        let cmd = names::message_index("HVAC_CMD").unwrap();
        let status = names::message_index("HVAC_STATUS").unwrap();
        assert_eq!(sc.echo.len(), 1);
        assert_eq!((sc.echo[0].from, sc.echo[0].to), (cmd, status));
        assert_eq!(sc.echo[0].fields.len(), 2);
        assert!(matches!(&sc.steps[0].action, Action::Note(t) if t == "look at the lamps"));
        assert!(!sc.steps[0].action.is_check());
    }

    #[test]
    fn echo_mistakes_are_load_errors() {
        let base = |from: &str, to: &str, fields: &str| {
            format!(
                "nodes = [\"HVAC\"]\n[[echo]]\nfrom = \"{from}\"\nto = \"{to}\"\nfields = {fields}\n"
            )
        };
        let e = err(&base(
            "HVAC_CMD",
            "HVAC_STATUS",
            r#"{ off = "of_applied" }"#,
        ));
        assert!(e.contains("of_applied"), "{e}");
        // HVAC_CMD isn't played here.
        let e = err(&base(
            "HVAC_STATUS",
            "HVAC_CMD",
            r#"{ off_applied = "off" }"#,
        ));
        assert!(e.contains("add \"OVHD\" to nodes"), "{e}");
        // 2-bit FAN into a 1-bit flag.
        let e = err(&base(
            "HVAC_CMD",
            "HVAC_STATUS",
            r#"{ fan = "off_applied" }"#,
        ));
        assert!(e.contains("same kind of field"), "{e}");
        let e = err(&base("HVAC_CMD", "HVAC_STATUS", "{}"));
        assert!(e.contains("empty"), "{e}");
        // Copying from a message can-sim sends itself.
        let e = err(&base(
            "HVAC_STATUS",
            "HVAC_STATUS",
            r#"{ off_applied = "auto_applied" }"#,
        ));
        assert!(e.contains("can-sim itself sends"), "{e}");
    }

    #[test]
    fn unknown_top_level_keys_rejected() {
        assert!(parse("nods = [\"OVHD\"]", "t").is_err());
    }
}
