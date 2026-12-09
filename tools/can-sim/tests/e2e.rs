//! End to end: every shipped scenario, played over the in-process bus on a
//! fake clock (so the 10-minute hold runs in well under a second). HVAC
//! scenarios run against a small fake HVAC that follows SPEC.md's HVAC
//! brief; OVHD scenarios against a fake OVHD whose driver presses on cue.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use athena_can::heartbeat::Heartbeat;
use athena_can::hvac::{HvacCmd, HvacFaults, HvacStatus};
use athena_can::{Fan, HvacMode, Node, PowerState, ResetReason, ids};
use can_sim::bus::Bus;
use can_sim::bus::mem::{MemBus, MemHub};
use can_sim::frame::CanFrame;
use can_sim::player::{Outcome, Player, report};
use can_sim::scenario;

#[derive(Clone, Copy)]
struct Settings {
    off: bool,
    auto: bool,
    ac: bool,
    recirc: bool,
    defrost: bool,
    upper: bool,
    lower: bool,
    fan: Fan,
    set_cc: i32,
}

const SAFE: Settings = Settings {
    off: false,
    auto: false,
    ac: false,
    recirc: false,
    defrost: false,
    upper: true,
    lower: true,
    fan: Fan::Low,
    set_cc: 2100,
};

/// Ways to break the fake, to prove the scenarios catch them.
#[derive(Clone, Copy, PartialEq)]
enum Bug {
    None,
    DefrostBeatsOff,
    SlowStale,
}

/// The HVAC brief, minimally: latch HVAC_CMD (OFF wins and keeps the rest),
/// stale after 1 s, hold 10 min then safe default, clamp the set point,
/// DEFROST forces fresh air and A/C. HVAC_STATUS every 200 ms, HEARTBEAT
/// every 100 ms.
struct FakeHvac {
    bus: MemBus,
    bug: Bug,
    s: Settings,
    last_cmd: u64,
    at_safe_default: bool,
    next_hb: u64,
    next_status: u64,
}

impl FakeHvac {
    fn new(bus: MemBus, bug: Bug) -> Self {
        Self {
            bus,
            bug,
            s: SAFE,
            last_cmd: 0,
            at_safe_default: true,
            next_hb: 0,
            next_status: 0,
        }
    }

    fn stale_ms(&self) -> u64 {
        if self.bug == Bug::SlowStale {
            2_000
        } else {
            1_000
        }
    }

    fn tick(&mut self, now: u64) {
        while let Ok(Some(f)) = self.bus.recv(Duration::ZERO) {
            if f.std_id() == Some(ids::HVAC_CMD)
                && let Ok(c) = HvacCmd::decode(f.bytes())
            {
                self.apply(&c);
                self.last_cmd = now;
                self.at_safe_default = false;
            }
        }
        if !self.at_safe_default && now - self.last_cmd >= self.stale_ms() + 600_000 {
            self.s = Settings {
                off: self.s.off,
                set_cc: self.s.set_cc,
                ..SAFE
            };
            self.at_safe_default = true;
        }
        if now >= self.next_hb {
            self.next_hb += 100;
            let hb = Heartbeat {
                node: Node::Hvac,
                power_state: PowerState::Running,
                reset_reason: ResetReason::PowerOn,
                uptime_s: (now / 1000) as u32,
                fw_major: 0,
                fw_minor: 1,
                fault_count: 0,
            };
            self.send(hb.encode().into());
        }
        if now >= self.next_status {
            self.next_status += 200;
            let st = self.status(now);
            self.send(st.encode().into());
        }
    }

    fn send(&mut self, f: CanFrame) {
        self.bus.send(&f).unwrap();
    }

    fn apply(&mut self, c: &HvacCmd) {
        if c.off {
            self.s.off = true;
            return;
        }
        self.s = Settings {
            off: false,
            auto: c.auto,
            ac: c.ac,
            recirc: c.recirc,
            defrost: c.defrost,
            upper: c.upper,
            lower: c.lower,
            fan: c.fan,
            set_cc: (c.set_temp_cc as i32).clamp(1550, 2950),
        };
    }

    fn mode(&self) -> HvacMode {
        let s = &self.s;
        let off = s.off && !(self.bug == Bug::DefrostBeatsOff && s.defrost);
        if off {
            HvacMode::Off
        } else if s.defrost {
            HvacMode::Defrost
        } else if s.set_cc <= 1583 {
            HvacMode::MaxCool
        } else if s.set_cc >= 2917 {
            HvacMode::MaxHeat
        } else {
            HvacMode::Auto
        }
    }

    fn status(&self, now: u64) -> HvacStatus {
        let s = &self.s;
        let mode = self.mode();
        let on = mode != HvacMode::Off;
        let normal = matches!(mode, HvacMode::Auto | HvacMode::MaxCool | HvacMode::MaxHeat);
        let (upper, lower) = match (s.upper, s.lower) {
            (false, true) => (false, true),
            (true, true) => (true, true),
            _ => (true, false),
        };
        let stale = now - self.last_cmd >= self.stale_ms() || self.at_safe_default;
        HvacStatus {
            cabin_temp_cc: Some(2100),
            off: !on,
            auto: s.auto && normal,
            ac: mode == HvacMode::Defrost || (on && s.ac),
            recirc: normal && s.recirc,
            defrost: mode == HvacMode::Defrost,
            upper: normal && upper,
            lower: normal && lower,
            compressor_running: false,
            blower_duty: match mode {
                HvacMode::Off => 0,
                HvacMode::Auto => match s.fan {
                    Fan::Low => 85,
                    Fan::Med => 170,
                    _ => 255,
                },
                _ => 255,
            },
            aux_fan_request: false,
            cmd_stale_holding: stale && !self.at_safe_default,
            safe_default_active: self.at_safe_default,
            mode,
            faults: HvacFaults::default(),
            evap_temp_cc: Some(800),
        }
    }
}

fn scenario_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("scenarios/hvac")
}

/// Play a scenario against the fake on a 1 ms fake clock.
fn play(file: &str, bug: Bug) -> Player {
    let sc = scenario::load(&scenario_dir().join(file)).unwrap();
    let hub = MemHub::new();
    let mut sim = hub.endpoint();
    let mut hvac = FakeHvac::new(hub.endpoint(), bug);
    let mut p = Player::new(sc, 0);
    for now in 0..30 * 60 * 1000 {
        for f in p.tick(now) {
            sim.send(&f).unwrap();
        }
        hvac.tick(now);
        while let Some(f) = sim.recv(Duration::ZERO).unwrap() {
            p.on_frame(&f, now);
        }
        if p.is_done() {
            return p;
        }
    }
    panic!("{file} never finished");
}

fn assert_passes(file: &str) {
    let p = play(file, Bug::None);
    assert!(p.passed(), "{}", report(file, p.results()));
    assert!(!p.results().is_empty());
}

#[test]
fn boot() {
    assert_passes("boot.toml");
}

#[test]
fn off_precedence() {
    assert_passes("off_precedence.toml");
}

#[test]
fn defrost() {
    assert_passes("defrost.toml");
}

#[test]
fn stale_hold() {
    assert_passes("stale_hold.toml");
}

#[test]
fn stale_default() {
    assert_passes("stale_default.toml");
}

#[test]
fn setpoint_clamp() {
    assert_passes("setpoint_clamp.toml");
}

fn shipped(dir: &str) -> Vec<String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("scenarios")
        .join(dir);
    let mut files: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    files.sort();
    files
}

#[test]
fn every_shipped_scenario_is_tested_here() {
    let mut dirs: Vec<String> =
        std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("scenarios"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
    dirs.sort();
    assert_eq!(dirs, ["hvac", "ovhd"]);
    assert_eq!(
        shipped("hvac"),
        [
            "boot.toml",
            "defrost.toml",
            "off_precedence.toml",
            "setpoint_clamp.toml",
            "stale_default.toml",
            "stale_hold.toml"
        ]
    );
    assert_eq!(
        shipped("ovhd"),
        ["hvac_loop.toml", "switches.toml", "with_hvac.toml"]
    );
}

/// OVHD as the scenario's notes ask the driver to work it: HVAC_CMD every
/// 100 ms, OFF pressed at 10 s, AUTO at 30 s (which clears OFF). Records the
/// HVAC_STATUS frames it gets back.
struct FakeOvhd {
    bus: MemBus,
    cmd: HvacCmd,
    next_cmd: u64,
    next_heartbeat: u64,
    status: Vec<(u64, HvacStatus)>,
}

impl FakeOvhd {
    fn tick(&mut self, now: u64) {
        if now == 10_000 {
            self.cmd.off = true;
        }
        if now == 30_000 {
            self.cmd.off = false;
            self.cmd.auto = true;
        }
        if now >= self.next_cmd {
            self.bus.send(&self.cmd.encode().into()).unwrap();
            self.cmd.sequence = (self.cmd.sequence + 1) & 0x0F;
            self.next_cmd = now + 100;
        }
        if now >= self.next_heartbeat {
            let hb = Heartbeat {
                node: Node::Ovhd,
                power_state: PowerState::Ignition,
                reset_reason: ResetReason::PowerOn,
                uptime_s: (now / 1000) as u32,
                fw_major: 0,
                fw_minor: 1,
                fault_count: 0,
            };
            self.bus.send(&hb.encode().into()).unwrap();
            self.next_heartbeat = now + 100;
        }
        while let Some(f) = self.bus.recv(Duration::ZERO).unwrap() {
            if f.std_id() == Some(ids::HVAC_STATUS) {
                self.status
                    .push((now, HvacStatus::decode(f.bytes()).unwrap()));
            }
        }
    }
}

#[test]
fn ovhd_hvac_loop() {
    let sc = scenario::load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("scenarios/ovhd/hvac_loop.toml"),
    )
    .unwrap();
    let hub = MemHub::new();
    let mut sim = hub.endpoint();
    let mut ovhd = FakeOvhd {
        bus: hub.endpoint(),
        cmd: HvacCmd {
            set_temp_cc: 2111,
            off: false,
            auto: false,
            ac: true,
            recirc: false,
            defrost: false,
            upper: true,
            lower: false,
            fan: Fan::Auto,
            sequence: 0,
        },
        next_cmd: 0,
        next_heartbeat: 0,
        status: Vec::new(),
    };
    let mut p = Player::new(sc, 0);
    let mut now = 0;
    while !p.is_done() {
        for f in p.tick(now) {
            sim.send(&f).unwrap();
        }
        ovhd.tick(now);
        while let Some(f) = sim.recv(Duration::ZERO).unwrap() {
            p.on_frame(&f, now);
        }
        now += 1;
        assert!(now < 120_000, "never finished");
    }
    assert!(p.passed(), "{}", report("hvac_loop", p.results()));
    let at = |t: u64| {
        ovhd.status
            .iter()
            .rev()
            .find(|(s, _)| *s <= t)
            .map(|(_, st)| *st)
    };
    // The echo: A/C and UPPER applied, compressor running, cabin 22.2 °C.
    let s = at(5_000).unwrap();
    assert!(s.ac && s.upper && !s.off && s.compressor_running);
    assert_eq!(s.cabin_temp_cc, Some(2220));
    assert!(at(15_000).unwrap().off);
    let s = at(35_000).unwrap();
    assert!(!s.off && s.auto);
    // Silenced from 47 s to 57 s.
    assert!(
        !ovhd
            .status
            .iter()
            .any(|(t, _)| (47_001..57_000).contains(t))
    );
    assert!(ovhd.status.iter().any(|(t, _)| *t >= 57_000));
}

#[test]
fn a_broken_hvac_fails_the_scenario() {
    let p = play("off_precedence.toml", Bug::DefrostBeatsOff);
    assert!(!p.passed());
    let fail = p
        .results()
        .iter()
        .find(|r| r.outcome == Outcome::Fail)
        .unwrap();
    assert!(
        fail.detail.contains("off_applied=false (want true)"),
        "{}",
        fail.detail
    );

    let p = play("stale_hold.toml", Bug::SlowStale);
    assert!(!p.passed());
}

/// The real-time driver the binary uses, on the wall clock, with the fake
/// HVAC running in its own thread.
#[test]
fn real_time_run_against_the_fake() {
    let sc = scenario::load(&scenario_dir().join("defrost.toml")).unwrap();
    let hub = MemHub::new();
    let mut sim = hub.endpoint();
    let mut hvac = FakeHvac::new(hub.endpoint(), Bug::None);
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop2 = stop.clone();
    let t = std::thread::spawn(move || {
        let t0 = std::time::Instant::now();
        while !stop2.load(std::sync::atomic::Ordering::Relaxed) {
            hvac.tick(t0.elapsed().as_millis() as u64);
            std::thread::sleep(Duration::from_millis(1));
        }
    });
    let p = can_sim::run::play_one(&mut sim, sc).unwrap();
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    t.join().unwrap();
    assert!(p.passed(), "{}", report("defrost", p.results()));
}

// ---- The binary: exit codes ------------------------------------------------

fn can_sim(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_can-sim"))
        .args(args)
        .output()
        .unwrap()
}

fn temp_scenario(name: &str, text: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("can-sim-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    p
}

#[test]
fn exit_code_0_when_every_check_passes() {
    // On the loopback bus can-sim hears its own frames.
    let f = temp_scenario(
        "pass.toml",
        r#"nodes = ["HVAC"]
        [[step]]
        at = "0s"
        expect_heartbeat = { node = "HVAC", within = "300ms" }"#,
    );
    let out = can_sim(&["--bus", "mem", "play", "--yes", f.to_str().unwrap()]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{stdout}");
    assert!(stdout.contains("PASS"));
}

#[test]
fn exit_code_1_when_a_check_fails() {
    let f = temp_scenario(
        "fail.toml",
        r#"[[step]]
        at = "0s"
        expect = { message = "HVAC_STATUS", within = "100ms" }"#,
    );
    let out = can_sim(&["--bus", "mem", "play", "--yes", f.to_str().unwrap()]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{stdout}");
    assert!(
        stdout.contains("FAIL") && stdout.contains("no HVAC_STATUS received"),
        "{stdout}"
    );
}

#[test]
fn load_errors_and_missing_adapters_are_errors_not_panics() {
    let f = temp_scenario(
        "typo.toml",
        r#"nodes = ["OVHD"]
        [[step]]
        at = "0s"
        set = { HVAC_CMD = { of = true } }"#,
    );
    let out = can_sim(&["--bus", "mem", "play", f.to_str().unwrap()]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        stderr.contains("no field \"of\"") && !stderr.contains("panicked"),
        "{stderr}"
    );

    let out = can_sim(&[
        "--bus",
        "slcan:/dev/does-not-exist",
        "send",
        "HVAC_CMD",
        "off=true",
    ]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        stderr.contains("can't open serial port") && !stderr.contains("panicked"),
        "{stderr}"
    );
}

/// The switch checklist: a fake OVHD that, one after another, sends a frame
/// with exactly what each check asks for (and its heartbeat and periodic
/// frames), so every check in the file is reachable and the checklist
/// passes once the driver has worked every control.
#[test]
fn ovhd_switch_checklist() {
    use can_sim::codec;
    use can_sim::scenario::{Action, Matcher};

    let sc =
        scenario::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("scenarios/ovhd/switches.toml"))
            .unwrap();
    // The frames the driver's actions would produce, in file order.
    let mut wanted: Vec<CanFrame> = Vec::new();
    for step in &sc.steps {
        if let Action::Expect(e) = &step.action
            && !athena_can::MESSAGES[e.msg].name.starts_with("HEARTBEAT")
        {
            let def = &athena_can::MESSAGES[e.msg];
            let mut raw = vec![0u64; def.signals.len()];
            for m in &e.fields {
                raw[m.sig] = match &m.matcher {
                    Matcher::Eq(v) => *v,
                    Matcher::Range { min, .. } => min.unwrap_or(0.0) as u64,
                };
            }
            wanted.extend(codec::encode_all(def, &raw));
        }
    }
    assert_eq!(wanted.len(), 70);
    let resting = |id: u16| {
        let def = athena_can::message_def(id).unwrap();
        codec::encode_all(def, &vec![0; def.signals.len()])
    };
    let hub = MemHub::new();
    let mut sim = hub.endpoint();
    let mut ovhd = hub.endpoint();
    let mut p = Player::new(sc, 0);
    let mut pwr_ignition = false;
    let mut now = 0;
    while !p.is_done() {
        for f in p.tick(now) {
            sim.send(&f).unwrap();
        }
        // Periodic frames, then one driver action every 20 ms.
        if now % 50 == 0 {
            for f in resting(ids::OVHD_SWITCHES) {
                ovhd.send(&f).unwrap();
            }
        }
        if now % 100 == 0 {
            for f in resting(ids::OVHD_ANALOG) {
                ovhd.send(&f).unwrap();
            }
            let hb = Heartbeat {
                node: Node::Ovhd,
                power_state: PowerState::Ignition,
                reset_reason: ResetReason::PowerOn,
                uptime_s: (now / 1000) as u32,
                fw_major: 0,
                fw_minor: 1,
                fault_count: 0,
            };
            ovhd.send(&hb.encode().into()).unwrap();
        }
        if now >= 3_000
            && now % 20 == 10
            && let Some(f) = wanted.get(((now - 3_000) / 20) as usize)
        {
            ovhd.send(f).unwrap();
        }
        while let Some(f) = ovhd.recv(Duration::ZERO).unwrap() {
            if f.std_id() == Some(ids::HEARTBEAT_BASE + Node::Pwr.id() as u16) {
                pwr_ignition =
                    Heartbeat::decode(f.bytes()).unwrap().power_state == PowerState::Ignition;
            }
        }
        while let Some(f) = sim.recv(Duration::ZERO).unwrap() {
            p.on_frame(&f, now);
        }
        now += 1;
        assert!(now < 11 * 60 * 1000, "never finished");
    }
    assert!(p.passed(), "{}", report("switches", p.results()));
    assert!(
        now < 5_000,
        "every check passed as soon as it could: {now} ms"
    );
    assert!(pwr_ignition, "can-sim plays PWR at IGNITION");
}

/// Bench test 3: the fake OVHD (OFF at 10 s, AUTO at 30 s) and the fake
/// HVAC together.
#[test]
fn ovhd_with_hvac() {
    let sc = scenario::load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("scenarios/ovhd/with_hvac.toml"),
    )
    .unwrap();
    let hub = MemHub::new();
    let mut sim = hub.endpoint();
    let mut hvac = FakeHvac::new(hub.endpoint(), Bug::None);
    let mut ovhd = FakeOvhd {
        bus: hub.endpoint(),
        cmd: HvacCmd {
            set_temp_cc: 2111,
            off: false,
            auto: true,
            ac: false,
            recirc: false,
            defrost: false,
            upper: true,
            lower: false,
            fan: Fan::Auto,
            sequence: 0,
        },
        next_cmd: 0,
        next_heartbeat: 0,
        status: Vec::new(),
    };
    let mut p = Player::new(sc, 0);
    let mut now = 0;
    while !p.is_done() {
        for f in p.tick(now) {
            sim.send(&f).unwrap();
        }
        ovhd.tick(now);
        hvac.tick(now);
        while let Some(f) = sim.recv(Duration::ZERO).unwrap() {
            p.on_frame(&f, now);
        }
        now += 1;
        assert!(now < 120_000, "never finished");
    }
    assert!(p.passed(), "{}", report("with_hvac", p.results()));
}
