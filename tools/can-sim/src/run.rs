//! The real-time loops behind each command: they own the clock and the bus
//! and hand frames to the pure modules.

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use athena_can::Mux;

use crate::bus::Bus;
use crate::codec;
use crate::frame::{self, CanFrame};
use crate::monitor::Monitor;
use crate::names;
use crate::player::{Outcome, Player, report};
use crate::scenario::{self, Scenario, fmt_ms};
use crate::value::{self, Input};

fn wall_clock_s() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn terminal_width() -> usize {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|c| c.parse().ok())
        .unwrap_or(160)
}

/// `can-sim monitor`: live table on a terminal, one line per frame
/// otherwise. Runs until interrupted.
pub fn monitor(bus: &mut dyn Bus, log: Option<&Path>) -> Result<()> {
    let mut log = match log {
        Some(p) => Some(BufWriter::new(
            File::create(p).with_context(|| format!("creating log {}", p.display()))?,
        )),
        None => None,
    };
    let live = std::io::stdout().is_terminal();
    let t0 = Instant::now();
    let now = || t0.elapsed().as_millis() as u64;
    let mut m = Monitor::new();
    let mut last_draw = 0;
    let mut last_flush = 0;
    loop {
        if let Some(f) = bus.recv(Duration::from_millis(50))? {
            let t = now();
            m.on_frame(&f, t);
            if let Some(w) = log.as_mut() {
                writeln!(
                    w,
                    "{}",
                    frame::format_log_line(wall_clock_s(), bus.iface(), &f)
                )?;
            }
            if !live {
                println!("{}", m.line(&f, t));
            }
        }
        let t = now();
        if live && t - last_draw >= 250 {
            last_draw = t;
            print!("\x1b[H\x1b[2J{}", m.render(t, terminal_width()));
            std::io::stdout().flush()?;
        }
        if t - last_flush >= 1000 {
            last_flush = t;
            if let Some(w) = log.as_mut() {
                w.flush()?;
            }
        }
    }
}

/// Build one frame of `message` from `field=value` arguments. Unset fields
/// are 0; a heartbeat's node id is filled in from its ID.
pub fn build_frame(message: &str, fields: &[String]) -> Result<CanFrame> {
    let def = names::message(message)?;
    let mut raw = vec![0u64; def.signals.len()];
    let mut mux = None;
    for (i, s) in def.signals.iter().enumerate() {
        if s.name == "NodeId" {
            raw[i] = (def.id & 0xFF) as u64;
        }
    }
    for arg in fields {
        let (name, v) = arg
            .split_once('=')
            .ok_or_else(|| anyhow!("expected field=value, got \"{arg}\""))?;
        let i = names::signal_index(def, name)?;
        let sig = &def.signals[i];
        let r = value::to_raw(sig, &Input::from_cli(v))?;
        match sig.mux {
            Mux::Multiplexor => mux = Some(r as u8),
            Mux::Muxed(m) => {
                if mux.is_some_and(|x| x != m) {
                    bail!(
                        "{name} is in multiplexer group {m}, but other fields are in group {mux:?}"
                    );
                }
                mux = Some(m);
            }
            Mux::Plain => {}
        }
        raw[i] = r;
    }
    let groups = codec::mux_values(def);
    if !groups.is_empty() {
        let m = mux.unwrap_or(groups[0]);
        if !groups.contains(&m) {
            bail!("{} has no multiplexer group {m}", def.name);
        }
        return Ok(codec::encode(def, &raw, Some(m)));
    }
    Ok(codec::encode(def, &raw, None))
}

/// `can-sim send`.
pub fn send(bus: &mut dyn Bus, message: &str, fields: &[String]) -> Result<()> {
    let f = build_frame(message, fields)?;
    bus.send(&f)?;
    println!("sent {f}");
    println!("{}", Monitor::new().line(&f, 0));
    Ok(())
}

/// `can-sim replay`: send a candump log with its original timing.
pub fn replay(bus: &mut dyn Bus, path: &Path) -> Result<()> {
    let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut frames = Vec::new();
    for (n, line) in BufReader::new(file).lines().enumerate() {
        let line = line?;
        if let Some(f) =
            frame::parse_log_line(&line).with_context(|| format!("{}:{}", path.display(), n + 1))?
        {
            frames.push(f);
        }
    }
    let Some(&(first, _)) = frames.first() else {
        bail!("{} has no frames", path.display());
    };
    let span = frames.last().map_or(0.0, |(t, _)| t - first);
    println!("replaying {} frames over {span:.1} s", frames.len());
    let t0 = Instant::now();
    for (t, f) in &frames {
        let due = Duration::from_secs_f64((t - first).max(0.0));
        if let Some(wait) = due.checked_sub(t0.elapsed()) {
            std::thread::sleep(wait);
        }
        bus.send(f)?;
    }
    println!("done");
    Ok(())
}

/// Scenario files from paths: files as given, directories' `*.toml` files
/// in name order.
pub fn scenario_files(paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for p in paths {
        if p.is_dir() {
            let mut files: Vec<PathBuf> = std::fs::read_dir(p)
                .with_context(|| format!("reading {}", p.display()))?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x == "toml"))
                .collect();
            files.sort();
            out.extend(files);
        } else {
            out.push(p.clone());
        }
    }
    if out.is_empty() {
        bail!("no scenario files found");
    }
    Ok(out)
}

/// Run one scenario in real time. Prints each check as it settles.
pub fn play_one(bus: &mut dyn Bus, sc: Scenario) -> Result<Player> {
    let t0 = Instant::now();
    let now = || t0.elapsed().as_millis() as u64;
    let mut p = Player::new(sc, 0);
    let mut shown = 0;
    loop {
        for f in p.tick(now()) {
            bus.send(&f)?;
        }
        for note in p.take_notes() {
            println!("  [{:>8}] NOTE {note}", fmt_ms(now()));
        }
        while shown < p.results().len() {
            let r = &p.results()[shown];
            let mark = if r.outcome == Outcome::Pass {
                "PASS"
            } else {
                "FAIL"
            };
            println!(
                "  [{:>8}] {mark} step {}: {} {}",
                fmt_ms(now()),
                r.step,
                r.text,
                r.detail
            );
            shown += 1;
        }
        if p.is_done() {
            return Ok(p);
        }
        let wait = p.next_wake().saturating_sub(now()).clamp(1, 5);
        if let Some(f) = bus.recv(Duration::from_millis(wait))? {
            p.on_frame(&f, now());
        }
    }
}

pub struct PlayOptions {
    pub include_slow: bool,
    /// Don't wait for Enter after a scenario's setup note.
    pub yes: bool,
}

/// `can-sim play`: load every scenario first (so a typo stops the run
/// before anything is sent), run them in order, print a summary. Returns
/// whether every check passed.
pub fn play(bus: &mut dyn Bus, paths: &[PathBuf], opts: &PlayOptions) -> Result<bool> {
    let files = scenario_files(paths)?;
    let scenarios = files
        .iter()
        .map(|f| scenario::load(f))
        .collect::<Result<Vec<_>>>()?;
    let interactive = std::io::stdin().is_terminal() && !opts.yes;

    let mut summary = Vec::new();
    for sc in scenarios {
        let name = sc.name.clone();
        if sc.slow && !opts.include_slow {
            println!("\n{name}: skipped (slow; run with --include-slow)");
            summary.push((name, None));
            continue;
        }
        let length = sc.steps.last().map_or(0, |s| {
            s.at_ms
                + match &s.action {
                    scenario::Action::Expect(e) => e.within_ms,
                    scenario::Action::ExpectAbsent { for_ms, .. } => *for_ms,
                    scenario::Action::ExpectPeriod(p) => p.over_ms,
                    _ => 0,
                }
        });
        println!("\n=== {name} (about {}) ===", fmt_ms(length));
        if !sc.description.is_empty() {
            println!("{}", sc.description.trim());
        }
        if let Some(setup) = &sc.setup {
            println!("SETUP: {}", setup.trim());
            if interactive {
                print!("Press Enter to start ");
                std::io::stdout().flush()?;
                let mut s = String::new();
                std::io::stdin().read_line(&mut s)?;
            }
        }
        let p = play_one(bus, sc)?;
        print!("{}", report(&name, p.results()));
        summary.push((name, Some(p)));
    }

    println!("\nSUMMARY");
    let mut all_passed = true;
    for (name, p) in &summary {
        let (verdict, detail) = match p {
            None => ("SKIPPED", String::new()),
            Some(p) => {
                let failed = p
                    .results()
                    .iter()
                    .filter(|r| r.outcome == Outcome::Fail)
                    .count();
                all_passed &= p.passed();
                (
                    if p.passed() { "PASS" } else { "FAIL" },
                    format!("{} checks, {failed} failed", p.results().len()),
                )
            }
        };
        println!("  {name:<24} {verdict:<8} {detail}");
    }
    Ok(all_passed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn send_builds_frames_from_named_fields() {
        let f = build_frame(
            "HVAC_CMD",
            &[
                "set_temperature=21.0C".into(),
                "auto=true".into(),
                "ac=true".into(),
                "upper=true".into(),
                "lower=true".into(),
                "sequence=3".into(),
            ],
        )
        .unwrap();
        // athena-can's golden HVAC_CMD frame.
        assert_eq!(f.to_string(), "400#34086630");
    }

    #[test]
    fn send_fills_heartbeat_node_id() {
        let f = build_frame("HEARTBEAT_PWR", &["power_state=RUNNING".into()]).unwrap();
        assert_eq!((f.id, f.data[0], f.data[1]), (0x702, 2, 2));
    }

    #[test]
    fn send_picks_the_multiplexer_group_from_the_fields() {
        let def = names::message("PWR_CURRENTS").unwrap();
        let field = def
            .signals
            .iter()
            .find(|s| s.mux == Mux::Muxed(2))
            .map(|s| names::snake(s.name))
            .unwrap();
        let f = build_frame("PWR_CURRENTS", &[format!("{field}=1.5A")]).unwrap();
        assert_eq!(f.data[0], 2);
    }

    #[test]
    fn send_rejects_typos() {
        assert!(build_frame("HVAC_CMD", &["of=true".into()]).is_err());
        assert!(build_frame("HVAC_CMD", &["off".into()]).is_err());
    }
}
