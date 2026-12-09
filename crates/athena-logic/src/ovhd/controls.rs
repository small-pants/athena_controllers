//! Reading the overhead controls (SPEC.md, OVHD table; CAN appendix,
//! OVHD_SWITCHES and OVHD_ANALOG).
//!
//! The firmware reads every contact into a [`Contacts`] (true = closed, or
//! the sensed 12 V line live) and feeds it to [`Controls::update`], which
//! debounces each one (20 ms) and turns multi-contact controls into the
//! athena-can enums. A rotary or 3-position switch has one contact per
//! position: exactly one closed is a position, anything else, held past the
//! debounce, is "between positions" and goes on the bus as Invalid.

use athena_can::{Dome, Fan, FrontWiper, Head, Intercooler, Lights, RearWiper};

use super::group::group;
use crate::debounce::{Debounced, Debouncer, SWITCH_DEBOUNCE_MS};
use crate::selector::{Position, Selector};

group! {
    /// Momentary korries and the TEMP encoder's push: acted on once per
    /// press.
    Korries {
        auto,
        air_conditioning,
        recirculate,
        defrost,
        upper,
        lower,
        hvac_off,
        preheat,
        shore_power_eject,
        rear_defroster,
        temperature_push,
    }
}

group! {
    /// Contacts sent as levels: the ON/OFF toggles, the WASH buttons (sent
    /// as "held") and the sensed 12 V lines.
    Levels {
        tail,
        fog_front,
        fog_rear,
        /// Closed = AUTO.
        drl_auto,
        /// Closed = ARM.
        door_lights_arm,
        aux_fuel,
        /// Closed = ON (forced), open = AUTO.
        engine_fan_on,
        wheel_heat,
        mirror_heat,
        wash_front,
        wash_rear,
        /// Sensed: the guarded ENGINE RUN/CUTOFF toggle at CUTOFF.
        engine_cutoff,
        /// Sensed lamp states.
        engine_fire_lamp,
        agent_squib_lamp,
        agent_discharge_lamp,
    }
}

/// One reading of every overhead contact. Arrays list one contact per
/// position, in the order of the athena-can enum's values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Contacts {
    pub korries: Korries<bool>,
    pub levels: Levels<bool>,
    /// AUTO, LOW, MED, HIGH.
    pub fan: [bool; 4],
    /// PARK, INT, LOW, HIGH, MIST.
    pub front_wiper: [bool; 5],
    /// PARK, INT 1, INT 2, ON, MIST.
    pub rear_wiper: [bool; 5],
    /// OFF, LOW, HIGH.
    pub intercooler: [bool; 3],
    /// BRT, DIM, TEST.
    pub lights: [bool; 3],
    /// OFF, DOOR, ON.
    pub forward_dome: [bool; 3],
    /// OFF, DOOR, ON.
    pub aft_dome: [bool; 3],
    /// HEAD is ON-OFF-ON: OFF closes neither contact.
    pub head_low: bool,
    pub head_high: bool,
}

/// The debounced state of every control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Positions {
    /// Whether each korry is held down now.
    pub korries: Korries<bool>,
    pub levels: Levels<bool>,
    /// `None` between positions: HVAC_CMD has no invalid FAN value, so the
    /// last position is kept.
    pub fan: Option<Fan>,
    pub front_wiper: FrontWiper,
    pub rear_wiper: RearWiper,
    pub intercooler: Intercooler,
    pub lights: Lights,
    pub forward_dome: Dome,
    pub aft_dome: Dome,
    pub head: Head,
}

/// HEAD from its two contacts: neither = OFF, both = Invalid.
pub fn head(low: bool, high: bool) -> Head {
    match (low, high) {
        (false, false) => Head::Off,
        (true, false) => Head::Low,
        (false, true) => Head::High,
        (true, true) => Head::Invalid,
    }
}

/// A selector position as an athena-can enum (`invalid` = its Invalid raw
/// value).
fn wire<E>(position: Position, invalid: u64, from_raw: fn(u64) -> E) -> E {
    from_raw(position.raw(invalid as u8) as u64)
}

#[derive(Clone, Copy, Debug)]
pub struct Controls {
    korries: Korries<Debouncer>,
    levels: Levels<Debouncer>,
    fan: Selector<4>,
    front_wiper: Selector<5>,
    rear_wiper: Selector<5>,
    intercooler: Selector<3>,
    lights: Selector<3>,
    forward_dome: Selector<3>,
    aft_dome: Selector<3>,
    head: Debounced<Head>,
    last: Option<Positions>,
}

impl Default for Controls {
    fn default() -> Self {
        Self::new()
    }
}

impl Controls {
    pub fn new() -> Self {
        Self {
            korries: Korries::default(),
            levels: Levels::default(),
            fan: Selector::default(),
            front_wiper: Selector::default(),
            rear_wiper: Selector::default(),
            intercooler: Selector::default(),
            lights: Selector::default(),
            forward_dome: Selector::default(),
            aft_dome: Selector::default(),
            head: Debounced::new(SWITCH_DEBOUNCE_MS),
            last: None,
        }
    }

    /// Feed one reading taken at `now` (every 20 ms or more often). `None`
    /// until every contact has held steady for the debounce time; then the
    /// positions, and the korries pressed since the last call. A korry
    /// already held down at boot is not a press.
    pub fn update(&mut self, c: &Contacts, now: u64) -> Option<(Positions, Korries<bool>)> {
        self.korries.zip_mut(&c.korries, |d, raw| {
            d.update(*raw, now);
        });
        self.levels.zip_mut(&c.levels, |d, raw| {
            d.update(*raw, now);
        });
        let fan = self.fan.update(c.fan, now);
        let front_wiper = self.front_wiper.update(c.front_wiper, now);
        let rear_wiper = self.rear_wiper.update(c.rear_wiper, now);
        let intercooler = self.intercooler.update(c.intercooler, now);
        let lights = self.lights.update(c.lights, now);
        let forward_dome = self.forward_dome.update(c.forward_dome, now);
        let aft_dome = self.aft_dome.update(c.aft_dome, now);
        let head = self.head.update(head(c.head_low, c.head_high), now);

        if !(self.korries.all(|d| d.get().is_some()) && self.levels.all(|d| d.get().is_some())) {
            return None;
        }
        let positions = Positions {
            korries: self.korries.map(|d| d.get().unwrap_or(false)),
            levels: self.levels.map(|d| d.get().unwrap_or(false)),
            fan: match fan? {
                Position::At(i) => Some(Fan::from_raw(i as u64)),
                Position::Between => None,
            },
            front_wiper: wire(
                front_wiper?,
                FrontWiper::Invalid.raw(),
                FrontWiper::from_raw,
            ),
            rear_wiper: wire(rear_wiper?, RearWiper::Invalid.raw(), RearWiper::from_raw),
            intercooler: wire(
                intercooler?,
                Intercooler::Invalid.raw(),
                Intercooler::from_raw,
            ),
            lights: wire(lights?, Lights::Invalid.raw(), Lights::from_raw),
            forward_dome: wire(forward_dome?, Dome::Invalid.raw(), Dome::from_raw),
            aft_dome: wire(aft_dome?, Dome::Invalid.raw(), Dome::from_raw),
            head: head?,
        };
        let pressed = match &self.last {
            Some(last) => positions
                .korries
                .zip(&last.korries, |now, before| *now && !*before),
            None => Korries::splat(false),
        };
        self.last = Some(positions);
        Some((positions, pressed))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Every selector at its first position, nothing else closed.
    pub(crate) fn resting() -> Contacts {
        Contacts {
            fan: [true, false, false, false],
            front_wiper: [true, false, false, false, false],
            rear_wiper: [true, false, false, false, false],
            intercooler: [true, false, false],
            lights: [true, false, false],
            forward_dome: [true, false, false],
            aft_dome: [true, false, false],
            ..Contacts::default()
        }
    }

    fn settle(c: &mut Controls, contacts: &Contacts, from: u64) -> (Positions, Korries<bool>) {
        c.update(contacts, from);
        c.update(contacts, from + 20).unwrap()
    }

    #[test]
    fn every_input_is_debounced_20_ms() {
        let mut c = Controls::new();
        assert!(c.update(&resting(), 0).is_none());
        assert!(c.update(&resting(), 19).is_none());
        let (p, _) = c.update(&resting(), 20).unwrap();
        assert!(!p.levels.tail);
        let mut on = resting();
        on.levels.tail = true;
        // A 10 ms blip never shows.
        c.update(&on, 30);
        assert!(!c.update(&resting(), 40).unwrap().0.levels.tail);
        c.update(&on, 100);
        assert!(!c.update(&on, 119).unwrap().0.levels.tail);
        assert!(c.update(&on, 120).unwrap().0.levels.tail);
    }

    #[test]
    fn selector_between_positions_is_sent_as_invalid() {
        let mut c = Controls::new();
        let mut contacts = resting();
        contacts.front_wiper = [false; 5];
        contacts.rear_wiper = [false, true, true, false, false];
        contacts.forward_dome = [false; 3];
        contacts.lights = [false; 3];
        contacts.intercooler = [false, false, true];
        let (p, _) = settle(&mut c, &contacts, 0);
        assert_eq!(p.front_wiper, FrontWiper::Invalid);
        assert_eq!(p.rear_wiper, RearWiper::Invalid);
        assert_eq!(p.forward_dome, Dome::Invalid);
        assert_eq!(p.lights, Lights::Invalid);
        assert_eq!(p.intercooler, Intercooler::High);
        assert_eq!(p.aft_dome, Dome::Off);
    }

    #[test]
    fn every_position_maps_to_its_enum_value() {
        let mut c = Controls::new();
        let mut contacts = resting();
        contacts.front_wiper = [false, false, false, false, true];
        contacts.rear_wiper = [false, false, false, true, false];
        contacts.lights = [false, false, true];
        contacts.forward_dome = [false, true, false];
        contacts.aft_dome = [false, false, true];
        contacts.fan = [false, false, true, false];
        let (p, _) = settle(&mut c, &contacts, 0);
        assert_eq!(p.front_wiper, FrontWiper::Mist);
        assert_eq!(p.rear_wiper, RearWiper::On);
        assert_eq!(p.lights, Lights::Test);
        assert_eq!(p.forward_dome, Dome::Door);
        assert_eq!(p.aft_dome, Dome::On);
        assert_eq!(p.fan, Some(Fan::Med));
    }

    #[test]
    fn fan_between_positions_has_no_value() {
        let mut c = Controls::new();
        let mut contacts = resting();
        contacts.fan = [false; 4];
        assert_eq!(settle(&mut c, &contacts, 0).0.fan, None);
    }

    #[test]
    fn head_on_off_on_switch_neither_is_off_both_is_invalid() {
        assert_eq!(head(false, false), Head::Off);
        assert_eq!(head(true, false), Head::Low);
        assert_eq!(head(false, true), Head::High);
        assert_eq!(head(true, true), Head::Invalid);
    }

    #[test]
    fn a_korry_press_counts_once_and_one_held_at_boot_does_not() {
        let mut c = Controls::new();
        let mut held = resting();
        held.korries.preheat = true;
        let (_, pressed) = settle(&mut c, &held, 0);
        assert!(!pressed.preheat);
        let (_, pressed) = settle(&mut c, &resting(), 100);
        assert!(!pressed.preheat);
        let mut press = resting();
        press.korries.hvac_off = true;
        c.update(&press, 200);
        let (p, pressed) = c.update(&press, 220).unwrap();
        assert!(pressed.hvac_off && p.korries.hvac_off);
        let (_, pressed) = c.update(&press, 240).unwrap();
        assert!(!pressed.hvac_off, "still held: not a second press");
    }
}
