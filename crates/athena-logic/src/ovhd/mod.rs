//! OVHD, the overhead panel node (SPEC.md, "Overhead panel node (OVHD)").
//!
//! [`Ovhd`] is the whole node's logic. The firmware feeds it the contacts,
//! encoder detents, pot readings, its power state and every received
//! message, and asks it for the frames to send, the lamp brightnesses and
//! the readouts. OVHD only reports what the driver asked for; the rules
//! that switch loads run on PWR ("Who decides what").

pub mod controls;
mod group;
pub mod hvac;
pub mod lamps;
pub mod readouts;

use athena_can::eng::{Battery, EngSlow, battery, eng_slow};
use athena_can::hvac::{HvacCmd, HvacStatus, hvac_cmd, hvac_status};
use athena_can::ovhd::{OvhdAnalog, OvhdSwitches, ovhd_analog, ovhd_switches};
use athena_can::pwr::{PwrStatus, pwr_status};
use athena_can::{AnyMessage, ChannelState, Frame, Lights, MessageDef, PowerState};

pub use controls::{Contacts, Controls, Korries, Levels, Positions};
pub use hvac::{HvacKorry, HvacSelection};
pub use lamps::{LampOutput, LampTuning, Lamps};
pub use readouts::{CabinSet, DcVolts, Readouts};

use crate::analog::AnalogFilter;
use crate::pot::PotLevel;
use crate::schedule::Schedule;

/// PWR channel numbers OVHD's lamps mirror (SPEC.md, PWR channel list).
pub const AUX_FUEL_CHANNEL: usize = 5;
pub const REAR_DEFROSTER_CHANNEL: usize = 8;
/// LOW PRESS: "pressure switch reads low for more than 2 s".
pub const LOW_PRESSURE_DELAY_MS: u64 = 2_000;
/// Full-scale ADC reading of a pot (12-bit).
pub const POT_RAW_MAX: u16 = 4095;

/// The last frame of a received message and when it came; fresh until the
/// message's stale timeout (CAN message set, "Timeouts").
#[derive(Clone, Copy, Debug)]
struct Received<T> {
    last: Option<(T, u64)>,
    stale_after_ms: u64,
}

impl<T: Copy> Received<T> {
    const fn new(def: &MessageDef) -> Self {
        Self {
            last: None,
            stale_after_ms: match def.stale_after_ms() {
                Some(ms) => ms as u64,
                None => u64::MAX,
            },
        }
    }

    fn fresh(&self, now: u64) -> Option<T> {
        match self.last {
            Some((value, at)) if now.saturating_sub(at) < self.stale_after_ms => Some(value),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Pot {
    filter: AnalogFilter,
    level: PotLevel,
    /// The level sent: follows the pot with ignition on, held with it off.
    held: Option<u8>,
}

impl Pot {
    const fn new() -> Self {
        Self {
            filter: AnalogFilter::new(0, POT_RAW_MAX as i32, 2),
            level: PotLevel::new(POT_RAW_MAX as u32),
            held: None,
        }
    }

    fn update(&mut self, raw: Option<u16>, ignition_on: bool) {
        let Some(filtered) = raw.and_then(|r| self.filter.update(r as i32)) else {
            return;
        };
        let level = self.level.update(filtered as u32);
        // Hold the last level with ignition off, but take a first one.
        if ignition_on || self.held.is_none() {
            self.held = Some(level);
        }
    }
}

/// Which pot is which in [`Ovhd::pots`].
pub const PANEL: usize = 0;
pub const FLOOD: usize = 1;
pub const MAP: usize = 2;

pub struct Ovhd {
    controls: Controls,
    positions: Option<Positions>,
    hvac: HvacSelection,
    hvac_unsaved: bool,
    preheat_presses: u8,
    shore_eject_presses: u8,
    rear_def_presses: u8,
    pots: [Pot; 3],
    power: PowerState,
    tuning: LampTuning,
    hvac_status: Received<HvacStatus>,
    pwr_status: Received<PwrStatus>,
    eng_slow: Received<EngSlow>,
    battery: Received<Battery>,
    low_pressure_since: Option<u64>,
    switches_schedule: Schedule<OvhdSwitches>,
    analog_schedule: Schedule<OvhdAnalog>,
    hvac_schedule: Schedule<HvacCmd>,
    hvac_sequence: u8,
}

impl Ovhd {
    /// `hvac` as restored from settings. The power state starts PARKED
    /// until PWR says otherwise.
    pub fn new(hvac: HvacSelection, tuning: LampTuning) -> Self {
        Self {
            controls: Controls::new(),
            positions: None,
            hvac,
            hvac_unsaved: false,
            preheat_presses: 0,
            shore_eject_presses: 0,
            rear_def_presses: 0,
            pots: [Pot::new(); 3],
            power: PowerState::Parked,
            tuning,
            hvac_status: Received::new(&hvac_status::DEF),
            pwr_status: Received::new(&pwr_status::DEF),
            eng_slow: Received::new(&eng_slow::DEF),
            battery: Received::new(&battery::DEF),
            low_pressure_since: None,
            switches_schedule: Schedule::new(ovhd_switches::DEF.period),
            analog_schedule: Schedule::new(ovhd_analog::DEF.period),
            hvac_schedule: Schedule::new(hvac_cmd::DEF.period),
            hvac_sequence: 0,
        }
    }

    /// Whether every control has a debounced reading; nothing is sent and
    /// every lamp stays off until then.
    pub fn inputs_valid(&self) -> bool {
        self.positions.is_some()
    }

    pub fn positions(&self) -> Option<&Positions> {
        self.positions.as_ref()
    }

    pub fn hvac(&self) -> &HvacSelection {
        &self.hvac
    }

    /// The power state the node acts on (from athena-node).
    pub fn set_power_state(&mut self, state: PowerState) {
        self.power = state;
    }

    /// One reading of every contact, every 20 ms or more often.
    pub fn contacts(&mut self, contacts: &Contacts, now: u64) {
        let first = self.positions.is_none();
        let Some((positions, pressed)) = self.controls.update(contacts, now) else {
            return;
        };
        let before = self.hvac;
        for (press, korry) in [
            (pressed.hvac_off, HvacKorry::Off),
            (pressed.auto, HvacKorry::Auto),
            // The TEMP encoder's push toggles AUTO.
            (pressed.temperature_push, HvacKorry::Auto),
            (pressed.air_conditioning, HvacKorry::AirConditioning),
            (pressed.recirculate, HvacKorry::Recirculate),
            (pressed.defrost, HvacKorry::Defrost),
            (pressed.upper, HvacKorry::Upper),
            (pressed.lower, HvacKorry::Lower),
        ] {
            if press {
                self.hvac.press(korry);
            }
        }
        if let Some(fan) = positions.fan {
            if first {
                // Where the knob is at boot isn't a turn.
                self.hvac.fan = fan;
            } else {
                self.hvac.fan_turned(fan);
            }
        }
        self.note_hvac_change(&before);
        let bump = |counter: &mut u8, press: bool| {
            if press {
                *counter = (*counter + 1) & 0x0F;
            }
        };
        bump(&mut self.preheat_presses, pressed.preheat);
        bump(&mut self.shore_eject_presses, pressed.shore_power_eject);
        bump(&mut self.rear_def_presses, pressed.rear_defroster);
        self.positions = Some(positions);
    }

    /// TEMP encoder detents since the last call (clockwise positive).
    pub fn turn(&mut self, detents: i32) {
        let before = self.hvac;
        self.hvac.turn(detents);
        self.note_hvac_change(&before);
    }

    fn note_hvac_change(&mut self, before: &HvacSelection) {
        if before.flags() != self.hvac.flags() || before.set_fahrenheit != self.hvac.set_fahrenheit
        {
            self.hvac_unsaved = true;
        }
    }

    /// The selection to store, once per change (the settings store
    /// rate-limits the flash writes).
    pub fn take_unsaved_hvac(&mut self) -> Option<HvacSelection> {
        core::mem::take(&mut self.hvac_unsaved).then_some(self.hvac)
    }

    /// Raw ADC readings of PANEL, FLOOD and MAP (`None` if a read failed).
    /// The levels follow the pots with ignition on and are held with it
    /// off.
    pub fn pots(&mut self, raw: [Option<u16>; 3]) {
        let ignition_on = self.power != PowerState::Parked;
        for (pot, raw) in self.pots.iter_mut().zip(raw) {
            pot.update(raw, ignition_on);
        }
    }

    /// Every decoded frame from the bus.
    pub fn received(&mut self, msg: &AnyMessage, now: u64) {
        match msg {
            AnyMessage::HvacStatus(m) => self.hvac_status.last = Some((*m, now)),
            AnyMessage::PwrStatus(m) => self.pwr_status.last = Some((*m, now)),
            AnyMessage::EngSlow(m) => self.eng_slow.last = Some((*m, now)),
            AnyMessage::Battery(m) => self.battery.last = Some((*m, now)),
            _ => {}
        }
    }

    pub fn switches(&self) -> Option<OvhdSwitches> {
        let p = self.positions.as_ref()?;
        let l = &p.levels;
        Some(OvhdSwitches {
            head: p.head,
            tail: l.tail,
            fog_front: l.fog_front,
            fog_rear: l.fog_rear,
            drl_auto: l.drl_auto,
            door_lights_arm: l.door_lights_arm,
            engine_cutoff: l.engine_cutoff,
            front_wiper: p.front_wiper,
            rear_wiper: p.rear_wiper,
            wash_front: l.wash_front,
            wash_rear: l.wash_rear,
            fwd_dome: p.forward_dome,
            aft_dome: p.aft_dome,
            intercooler: p.intercooler,
            aux_fuel: l.aux_fuel,
            eng_fan_on: l.engine_fan_on,
            wheel_heat: l.wheel_heat,
            mirror_heat: l.mirror_heat,
            eng_fire_lamp: l.engine_fire_lamp,
            agent_squib_lamp: l.agent_squib_lamp,
            agent_disch_lamp: l.agent_discharge_lamp,
            preheat_presses: self.preheat_presses,
            shore_eject_presses: self.shore_eject_presses,
            rear_def_presses: self.rear_def_presses,
        })
    }

    pub fn analog(&self) -> Option<OvhdAnalog> {
        let p = self.positions.as_ref()?;
        Some(OvhdAnalog {
            panel_level: self.pots[PANEL].held?,
            flood_level: self.pots[FLOOD].held?,
            map_level: self.pots[MAP].held?,
            lights: p.lights,
        })
    }

    /// The frames due now: OVHD_SWITCHES (50 ms and on change), OVHD_ANALOG
    /// (100 ms) and HVAC_CMD (100 ms and on change, sequence +1 per frame).
    /// Call every 10 ms or so.
    pub fn frames_due(&mut self, now: u64) -> [Option<Frame>; 3] {
        let mut out = [None, None, None];
        if !self.inputs_valid() {
            return out;
        }
        if let Some(s) = self.switches()
            && self.switches_schedule.poll(now, &s)
        {
            out[0] = Some(s.encode());
        }
        if let Some(a) = self.analog()
            && self.analog_schedule.poll(now, &a)
        {
            out[1] = Some(a.encode());
        }
        let cmd = self.hvac.command(0);
        if self.hvac_schedule.poll(now, &cmd) {
            out[2] = Some(self.hvac.command(self.hvac_sequence).encode());
            self.hvac_sequence = (self.hvac_sequence + 1) & 0x0F;
        }
        out
    }

    /// What each lamp shows, before brightness. HVAC legends follow
    /// HVAC_STATUS (what HVAC applied, not the presses); PREHEAT, SHORE
    /// CONNECTED, REAR DEF and LOW PRESS mirror PWR_STATUS (and ENG_SLOW).
    /// A stale message darkens its lamps.
    pub fn lamp_states(&mut self, now: u64) -> Lamps<bool> {
        let mut s = Lamps::splat(false);
        if let Some(h) = self.hvac_status.fresh(now) {
            s.auto = h.auto;
            s.air_conditioning = h.ac;
            s.recirculate = h.recirc;
            s.defrost = h.defrost;
            s.upper = h.upper;
            s.lower = h.lower;
            s.hvac_off = h.off;
            s.compressor = h.compressor_running;
        }
        let on = |c: ChannelState| matches!(c, ChannelState::On | ChannelState::AutoOn);
        let pwr = self.pwr_status.fresh(now);
        if let Some(p) = pwr {
            s.preheat = p.glow_active;
            s.shore_power_connected = p.shore_power;
            s.rear_defroster = on(p.channel(REAR_DEFROSTER_CHANNEL));
        }
        let low = pwr.is_some_and(|p| on(p.channel(AUX_FUEL_CHANNEL)))
            && self
                .eng_slow
                .fresh(now)
                .is_some_and(|e| e.aux_fuel_low_pressure);
        self.low_pressure_since = match (low, self.low_pressure_since) {
            (false, _) => None,
            (true, None) => Some(now),
            (true, since) => since,
        };
        s.low_pressure = self
            .low_pressure_since
            .is_some_and(|since| now - since > LOW_PRESSURE_DELAY_MS);
        s
    }

    /// Every lamp's and backlight's brightness, or `None` (all outputs off)
    /// until the inputs are valid. Call every 20 ms or so.
    pub fn lamps(&mut self, now: u64) -> Option<LampOutput> {
        let lights = self.positions.as_ref()?.lights;
        let states = self.lamp_states(now);
        Some(lamps::output(
            &states,
            lights,
            self.pots[PANEL].held,
            self.power,
            self.tuning,
        ))
    }

    pub fn lights(&self) -> Option<Lights> {
        self.positions.as_ref().map(|p| p.lights)
    }

    pub fn readouts(&self, now: u64) -> Readouts {
        Readouts {
            cabin_set: CabinSet {
                cabin_fahrenheit: self
                    .hvac_status
                    .fresh(now)
                    .and_then(|h| h.cabin_temp_cc)
                    .map(readouts::whole_fahrenheit),
                set_fahrenheit: self.hvac.set_fahrenheit,
            },
            dc_volts: readouts::dc_volts(
                self.battery.fresh(now).and_then(|b| b.voltage_mv),
                self.power == PowerState::Running,
            ),
        }
    }
}

#[cfg(test)]
mod tests;
