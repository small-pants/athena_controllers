//! Whole-node tests, named after SPEC.md's OVHD and Safety lines.

use athena_can::eng::{Battery, EngSlow};
use athena_can::hvac::{HvacCmd, HvacStatus};
use athena_can::ovhd::{OvhdAnalog, OvhdSwitches};
use athena_can::pwr::PwrStatus;
use athena_can::{AnyMessage, ChannelState, Dome, Fan, FrontWiper, Head, Lights, PowerState};

use super::controls::tests::resting;
use super::*;

fn node() -> Ovhd {
    let mut o = Ovhd::new(HvacSelection::default(), LampTuning::default());
    o.set_power_state(PowerState::Ignition);
    o
}

/// Hold `c` long enough to debounce, starting at `t`; returns the time after.
fn hold(o: &mut Ovhd, c: &Contacts, t: u64) -> u64 {
    o.contacts(c, t);
    o.contacts(c, t + 20);
    t + 20
}

/// A korry pressed and released.
fn press(o: &mut Ovhd, t: u64, set: impl Fn(&mut Korries<bool>)) -> u64 {
    let mut c = resting();
    set(&mut c.korries);
    let t = hold(o, &c, t);
    hold(o, &resting(), t + 20)
}

fn hvac_status(f: impl Fn(&mut HvacStatus)) -> AnyMessage {
    let mut s = HvacStatus::decode(&[0; 8]).unwrap();
    s.cabin_temp_cc = Some(2220);
    f(&mut s);
    AnyMessage::HvacStatus(s)
}

fn pwr_status(f: impl Fn(&mut PwrStatus)) -> AnyMessage {
    let mut s = PwrStatus::decode(&[0; 8]).unwrap();
    f(&mut s);
    AnyMessage::PwrStatus(s)
}

fn eng_slow(low: bool) -> AnyMessage {
    let mut e = EngSlow::decode(&[0; 8]).unwrap();
    e.aux_fuel_low_pressure = low;
    AnyMessage::EngSlow(e)
}

fn battery(mv: Option<u16>) -> AnyMessage {
    let mut b = Battery::decode(&[0; 7]).unwrap();
    b.voltage_mv = mv;
    AnyMessage::Battery(b)
}

fn cmd(frames: &[Option<athena_can::Frame>; 3]) -> Option<HvacCmd> {
    frames[2].map(|f| HvacCmd::decode(f.bytes()).unwrap())
}

#[test]
fn outputs_default_to_off_at_boot_until_inputs_are_valid() {
    let mut o = node();
    o.contacts(&resting(), 0);
    assert!(!o.inputs_valid());
    assert_eq!(o.frames_due(0), [None, None, None]);
    assert_eq!(o.lamps(0), None);
    o.contacts(&resting(), 20);
    assert!(o.inputs_valid());
    assert!(o.lamps(20).is_some());
}

#[test]
fn ovhd_switches_carries_every_position_50_ms_and_on_change() {
    let mut o = node();
    let mut c = resting();
    c.head_low = true;
    c.levels.fog_front = true;
    c.levels.engine_fire_lamp = true;
    c.front_wiper = [false, false, true, false, false];
    c.forward_dome = [false, false, true];
    let t = hold(&mut o, &c, 0);
    let sw =
        |f: &[Option<athena_can::Frame>; 3]| f[0].map(|f| OvhdSwitches::decode(f.bytes()).unwrap());
    let s = sw(&o.frames_due(t)).unwrap();
    assert_eq!(s.head, Head::Low);
    assert!(s.fog_front && s.eng_fire_lamp && !s.tail);
    assert_eq!(s.front_wiper, FrontWiper::Low);
    assert_eq!(s.fwd_dome, Dome::On);
    assert!(sw(&o.frames_due(t + 49)).is_none());
    assert!(sw(&o.frames_due(t + 50)).is_some());
    // On change: at once.
    c.levels.tail = true;
    let t = hold(&mut o, &c, t + 60);
    assert!(sw(&o.frames_due(t)).unwrap().tail);
}

#[test]
fn event_counters_for_preheat_shore_eject_and_rear_def_presses() {
    let mut o = node();
    let mut t = hold(&mut o, &resting(), 0);
    for _ in 0..3 {
        t = press(&mut o, t + 20, |k| k.preheat = true);
    }
    t = press(&mut o, t + 20, |k| k.shore_power_eject = true);
    for _ in 0..17 {
        t = press(&mut o, t + 20, |k| k.rear_defroster = true);
    }
    let s = o.switches().unwrap();
    // 4-bit counters wrap 15 → 0.
    assert_eq!(
        (s.preheat_presses, s.shore_eject_presses, s.rear_def_presses),
        (3, 1, 1)
    );
}

#[test]
fn hvac_cmd_every_100_ms_and_at_once_on_change_sequence_plus_1_per_frame() {
    let mut o = node();
    let t = hold(&mut o, &resting(), 0);
    let first = cmd(&o.frames_due(t)).unwrap();
    assert_eq!(
        (first.sequence, first.set_temp_cc, first.auto),
        (0, 2111, true)
    );
    assert!(cmd(&o.frames_due(t + 99)).is_none());
    assert_eq!(cmd(&o.frames_due(t + 100)).unwrap().sequence, 1);
    let t = press(&mut o, t + 110, |k| k.air_conditioning = true);
    let c = cmd(&o.frames_due(t)).unwrap();
    assert!(c.ac);
    assert_eq!(c.sequence, 2);
    o.turn(3);
    let c = cmd(&o.frames_due(t + 1)).unwrap();
    assert_eq!((c.set_temp_cc, c.sequence), (2278, 3));
    // The sequence is 4 bits.
    let mut last = 0;
    for n in 0..40 {
        if let Some(c) = cmd(&o.frames_due(t + 200 + n * 100)) {
            last = c.sequence;
        }
    }
    assert!(last <= 15);
}

#[test]
fn temp_encoder_push_toggles_auto() {
    let mut o = node();
    let t = hold(&mut o, &resting(), 0);
    press(&mut o, t, |k| k.temperature_push = true);
    assert!(!o.hvac().auto);
}

#[test]
fn turning_fan_while_off_turns_the_system_on_but_its_position_at_boot_does_not() {
    let mut o = node();
    let mut c = resting();
    c.fan = [false, false, false, true];
    let t = hold(&mut o, &c, 0);
    assert_eq!(o.hvac().fan, Fan::High);
    let mut off = c;
    off.korries.hvac_off = true;
    let t = hold(&mut o, &off, t + 20);
    let t = hold(&mut o, &c, t + 20);
    assert!(o.hvac().off);
    // Between positions: nothing changes.
    c.fan = [false; 4];
    let t = hold(&mut o, &c, t + 20);
    assert!(o.hvac().off);
    c.fan = [false, true, false, false];
    hold(&mut o, &c, t + 20);
    assert!(!o.hvac().off);
    assert_eq!(o.hvac().fan, Fan::Low);
}

#[test]
fn selections_and_set_point_are_saved_once_per_change() {
    let mut o = node();
    let t = hold(&mut o, &resting(), 0);
    assert_eq!(o.take_unsaved_hvac(), None);
    press(&mut o, t, |k| k.recirculate = true);
    o.turn(-2);
    let saved = o.take_unsaved_hvac().unwrap();
    assert!(saved.recirculate);
    assert_eq!(saved.set_fahrenheit, 68);
    assert_eq!(o.take_unsaved_hvac(), None);
    // At the end of the range a turn changes nothing to save.
    o.turn(-100);
    o.take_unsaved_hvac();
    o.turn(-1);
    assert_eq!(o.take_unsaved_hvac(), None);
}

#[test]
fn korry_legends_follow_hvac_status_not_the_presses() {
    let mut o = node();
    let t = hold(&mut o, &resting(), 0);
    let t = press(&mut o, t, |k| k.air_conditioning = true);
    assert!(o.hvac().air_conditioning);
    // No HVAC_STATUS yet: dark, whatever was pressed.
    assert!(!o.lamp_states(t).air_conditioning);
    o.received(&hvac_status(|s| s.auto = true), t);
    let s = o.lamp_states(t);
    assert!(s.auto && !s.air_conditioning);
    o.received(
        &hvac_status(|s| {
            s.ac = true;
            s.compressor_running = true;
        }),
        t + 200,
    );
    let s = o.lamp_states(t + 200);
    assert!(s.air_conditioning && s.compressor && !s.auto);
    o.received(&hvac_status(|s| s.off = true), t + 400);
    assert!(o.lamp_states(t + 400).hvac_off);
}

#[test]
fn hvac_status_lost_hvac_korries_go_dark_and_cabin_shows_dashes() {
    let mut o = node();
    let t = hold(&mut o, &resting(), 0);
    o.received(
        &hvac_status(|s| {
            s.auto = true;
            s.compressor_running = true;
            s.off = true;
        }),
        t,
    );
    assert_eq!(o.readouts(t).cabin_set.cabin_fahrenheit, Some(72));
    // HVAC_STATUS every 200 ms: stale after 5 periods, 1 s.
    let s = o.lamp_states(t + 999);
    assert!(s.auto && s.compressor && s.hvac_off);
    let s = o.lamp_states(t + 1000);
    assert!(!s.auto && !s.compressor && !s.hvac_off);
    let r = o.readouts(t + 1000);
    assert_eq!(r.cabin_set.cabin_fahrenheit, None);
    assert_eq!(r.cabin_set.set_fahrenheit, 70);
    // An invalid cabin sensor also shows dashes.
    o.received(&hvac_status(|s| s.cabin_temp_cc = None), t + 1100);
    assert_eq!(o.readouts(t + 1100).cabin_set.cabin_fahrenheit, None);
}

#[test]
fn lamps_mirror_pwr_status_rear_def_preheat_and_shore_connected() {
    let mut o = node();
    let t = hold(&mut o, &resting(), 0);
    for (state, lit) in [
        (ChannelState::Off, false),
        (ChannelState::On, true),
        (ChannelState::AutoOn, true),
        (ChannelState::Fault, false),
    ] {
        o.received(
            &pwr_status(|p| p.channels[REAR_DEFROSTER_CHANNEL - 1] = state),
            t,
        );
        assert_eq!(o.lamp_states(t).rear_defroster, lit, "{state:?}");
    }
    o.received(
        &pwr_status(|p| {
            p.glow_active = true;
            p.shore_power = true;
        }),
        t,
    );
    let s = o.lamp_states(t);
    assert!(s.preheat && s.shore_power_connected);
}

#[test]
fn pwr_status_lost_lamps_that_mirror_pwr_go_dark() {
    let mut o = node();
    let t = hold(&mut o, &resting(), 0);
    o.received(
        &pwr_status(|p| {
            p.glow_active = true;
            p.shore_power = true;
            p.channels[REAR_DEFROSTER_CHANNEL - 1] = ChannelState::On;
        }),
        t,
    );
    // PWR_STATUS every 100 ms: stale after 500 ms.
    assert!(o.lamp_states(t + 499).preheat);
    let s = o.lamp_states(t + 500);
    assert!(!s.preheat && !s.shore_power_connected && !s.rear_defroster);
}

#[test]
fn low_press_lit_when_the_pump_is_on_and_pressure_low_for_more_than_2_s() {
    let mut o = node();
    let mut t = hold(&mut o, &resting(), 0);
    let pump = |state| pwr_status(move |p| p.channels[AUX_FUEL_CHANNEL - 1] = state);
    let feed = |o: &mut Ovhd, t: u64, state, low| {
        o.received(&pump(state), t);
        o.received(&eng_slow(low), t);
        o.lamp_states(t).low_pressure
    };
    // Low pressure with the pump off: not lit.
    for _ in 0..30 {
        assert!(!feed(&mut o, t, ChannelState::Off, true));
        t += 100;
    }
    let start = t;
    while t <= start + 2000 {
        assert!(
            !feed(&mut o, t, ChannelState::AutoOn, true),
            "at {}",
            t - start
        );
        t += 100;
    }
    assert!(feed(&mut o, t, ChannelState::On, true));
    // Pressure back: out at once, and the 2 s start again.
    assert!(!feed(&mut o, t + 100, ChannelState::On, false));
    assert!(!feed(&mut o, t + 200, ChannelState::On, true));
    assert!(!feed(&mut o, t + 2200, ChannelState::On, true));
    assert!(feed(&mut o, t + 2300, ChannelState::On, true));
    // ENG_SLOW lost (every 200 ms: stale 1 s after the last one): dark.
    o.received(&pump(ChannelState::On), t + 3300);
    assert!(o.lamp_states(t + 3299).low_pressure);
    assert!(!o.lamp_states(t + 3300).low_pressure);
}

#[test]
fn lamp_brightness_follows_lights_and_panel_and_parked_is_dark() {
    let mut o = node();
    let mut c = resting();
    c.lights = [false, true, false];
    o.pots([Some(4095), Some(0), Some(0)]);
    let t = hold(&mut o, &c, 0);
    o.received(&hvac_status(|s| s.auto = true), t);
    let out = o.lamps(t).unwrap();
    assert_eq!(
        (out.lamps.auto, out.lamps.upper, out.backlight),
        (250, 0, 1000)
    );
    c.lights = [false, false, true];
    let t = hold(&mut o, &c, t + 20);
    let out = o.lamps(t).unwrap();
    assert!(out.lamps.all(|l| *l == 1000));
    o.set_power_state(PowerState::Parked);
    assert_eq!(o.lamps(t).unwrap(), LampOutput::DARK);
}

#[test]
fn pots_to_0_255_with_hysteresis_and_held_when_ignition_is_off() {
    let mut o = node();
    let t = hold(&mut o, &resting(), 0);
    o.pots([Some(0), Some(4095), Some(2048)]);
    let a = o.analog().unwrap();
    assert_eq!((a.panel_level, a.flood_level, a.map_level), (0, 255, 128));
    assert_eq!(a.lights, Lights::Brt);
    // ADC noise of a few counts doesn't move the level.
    for raw in [2050, 2045, 2052, 2044] {
        o.pots([Some(0), Some(4095), Some(raw)]);
    }
    assert_eq!(o.analog().unwrap().map_level, 128);
    o.set_power_state(PowerState::Parked);
    for _ in 0..50 {
        o.pots([Some(4095), Some(0), Some(0)]);
    }
    assert_eq!(o.analog().unwrap(), a);
    o.set_power_state(PowerState::Ignition);
    for _ in 0..50 {
        o.pots([Some(4095), Some(0), Some(0)]);
    }
    let b = o.analog().unwrap();
    assert_eq!((b.panel_level, b.flood_level, b.map_level), (255, 0, 0));
    // OVHD_ANALOG every 100 ms.
    let analog =
        |f: &[Option<athena_can::Frame>; 3]| f[1].map(|f| OvhdAnalog::decode(f.bytes()).unwrap());
    assert_eq!(analog(&o.frames_due(t)), Some(b));
    assert!(analog(&o.frames_due(t + 99)).is_none());
    assert!(analog(&o.frames_due(t + 100)).is_some());
}

#[test]
fn ovhd_analog_waits_for_a_valid_pot_reading() {
    let mut o = node();
    let t = hold(&mut o, &resting(), 0);
    o.pots([Some(100), None, Some(100)]);
    assert!(o.analog().is_none());
    assert!(o.frames_due(t)[1].is_none());
}

#[test]
fn dc_volts_from_battery_amber_only_with_the_engine_running() {
    let mut o = node();
    o.received(&battery(Some(12_000)), 0);
    assert_eq!(
        o.readouts(0).dc_volts,
        DcVolts::Volts {
            tenths: 120,
            warning: false
        }
    );
    o.set_power_state(PowerState::Running);
    assert_eq!(
        o.readouts(0).dc_volts,
        DcVolts::Volts {
            tenths: 120,
            warning: true
        }
    );
    // BATTERY every 100 ms: stale after 500 ms.
    assert_eq!(o.readouts(500).dc_volts, DcVolts::Dashes);
    o.received(&battery(None), 600);
    assert_eq!(o.readouts(600).dc_volts, DcVolts::Dashes);
}
