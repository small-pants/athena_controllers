//! The climate selection OVHD keeps and sends in HVAC_CMD (SPEC.md, OVHD
//! table, "Air conditioning"; CAN appendix, HVAC_CMD).
//!
//! OVHD holds the driver's selections, not presses: each korry press
//! toggles a stored flag and HVAC_CMD carries the result. HVAC applies them
//! (HVAC brief), and the legends show what it applied.

use athena_can::Fan;
use athena_can::hvac::HvacCmd;

use crate::units::f_to_c;

pub const SET_MIN_FAHRENHEIT: i32 = 60;
pub const SET_MAX_FAHRENHEIT: i32 = 85;
pub const SET_DEFAULT_FAHRENHEIT: i32 = 70;
/// The highest value of [`HvacSelection::flags`].
pub const FLAGS_MAX: u8 = 0x7F;

/// The korries that toggle a climate selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HvacKorry {
    Off,
    Auto,
    AirConditioning,
    Recirculate,
    Defrost,
    Upper,
    Lower,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HvacSelection {
    /// 60-85 °F.
    pub set_fahrenheit: i32,
    /// The whole system off; overrides every other selection.
    pub off: bool,
    pub auto: bool,
    pub air_conditioning: bool,
    pub recirculate: bool,
    pub defrost: bool,
    pub upper: bool,
    pub lower: bool,
    /// From the FAN rotary (not stored: it's wherever the knob is).
    pub fan: Fan,
}

impl Default for HvacSelection {
    /// First boot: AUTO at 70 °F.
    fn default() -> Self {
        Self::from_stored(SET_DEFAULT_FAHRENHEIT, 0b10)
    }
}

impl HvacSelection {
    /// From settings: the set point and [`flags`](Self::flags). Values out
    /// of range are clamped (the settings store range-checks them first).
    pub fn from_stored(set_fahrenheit: i32, flags: u8) -> Self {
        let bit = |n: u8| flags & (1 << n) != 0;
        Self {
            set_fahrenheit: set_fahrenheit.clamp(SET_MIN_FAHRENHEIT, SET_MAX_FAHRENHEIT),
            off: bit(0),
            auto: bit(1),
            air_conditioning: bit(2),
            recirculate: bit(3),
            defrost: bit(4),
            upper: bit(5),
            lower: bit(6),
            fan: Fan::Auto,
        }
    }

    /// The flags to store, in HVAC_CMD byte 2's bit order (OFF bit 0 ...
    /// LOWER bit 6).
    pub fn flags(&self) -> u8 {
        [
            self.off,
            self.auto,
            self.air_conditioning,
            self.recirculate,
            self.defrost,
            self.upper,
            self.lower,
        ]
        .iter()
        .enumerate()
        .fold(0, |acc, (n, on)| acc | ((*on as u8) << n))
    }

    /// A korry press. HVAC OFF toggles the whole system. While off, AUTO
    /// and DEFROST turn the system back on with that selection on; the
    /// other korries toggle their selection and leave the system off.
    pub fn press(&mut self, korry: HvacKorry) {
        match korry {
            HvacKorry::Off => self.off = !self.off,
            HvacKorry::Auto if self.off => {
                self.off = false;
                self.auto = true;
            }
            HvacKorry::Defrost if self.off => {
                self.off = false;
                self.defrost = true;
            }
            HvacKorry::Auto => self.auto = !self.auto,
            HvacKorry::Defrost => self.defrost = !self.defrost,
            HvacKorry::AirConditioning => self.air_conditioning = !self.air_conditioning,
            HvacKorry::Recirculate => self.recirculate = !self.recirculate,
            HvacKorry::Upper => self.upper = !self.upper,
            HvacKorry::Lower => self.lower = !self.lower,
        }
    }

    /// The FAN rotary moved to a new position; turning FAN while off turns
    /// the system back on.
    pub fn fan_turned(&mut self, fan: Fan) {
        if fan != self.fan {
            self.fan = fan;
            self.off = false;
        }
    }

    /// TEMP encoder: one detent is 1 °F, held to 60-85 °F.
    pub fn turn(&mut self, detents: i32) {
        self.set_fahrenheit = self
            .set_fahrenheit
            .saturating_add(detents)
            .clamp(SET_MIN_FAHRENHEIT, SET_MAX_FAHRENHEIT);
    }

    /// The set point in HVAC_CMD's unit, 0.01 °C, rounded.
    pub fn set_centi_celsius(&self) -> i16 {
        f_to_c(self.set_fahrenheit as i64 * 100, 100) as i16
    }

    pub fn command(&self, sequence: u8) -> HvacCmd {
        HvacCmd {
            set_temp_cc: self.set_centi_celsius(),
            off: self.off,
            auto: self.auto,
            ac: self.air_conditioning,
            recirc: self.recirculate,
            defrost: self.defrost,
            upper: self.upper,
            lower: self.lower,
            fan: self.fan,
            sequence: sequence & 0x0F,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_sets_60_to_85_f_in_1_f_steps() {
        let mut s = HvacSelection::default();
        assert_eq!(s.set_fahrenheit, 70);
        s.turn(1);
        assert_eq!(s.set_fahrenheit, 71);
        s.turn(-3);
        assert_eq!(s.set_fahrenheit, 68);
        s.turn(100);
        assert_eq!(s.set_fahrenheit, 85);
        s.turn(-100);
        assert_eq!(s.set_fahrenheit, 60);
    }

    #[test]
    fn set_temperature_is_sent_in_0_01_c_rounded_70_f_is_2111() {
        let at = |f| HvacSelection::from_stored(f, 0).set_centi_celsius();
        assert_eq!(at(70), 2111);
        // HVAC_CMD: "OVHD sends 1556-2944 (60-85 °F)".
        assert_eq!(at(60), 1556);
        assert_eq!(at(85), 2944);
    }

    #[test]
    fn each_korry_press_toggles() {
        let mut s = HvacSelection::from_stored(70, 0);
        for (k, get) in [
            (
                HvacKorry::Auto,
                (|s: &HvacSelection| s.auto) as fn(&HvacSelection) -> bool,
            ),
            (HvacKorry::AirConditioning, |s| s.air_conditioning),
            (HvacKorry::Recirculate, |s| s.recirculate),
            (HvacKorry::Defrost, |s| s.defrost),
            (HvacKorry::Upper, |s| s.upper),
            (HvacKorry::Lower, |s| s.lower),
        ] {
            s.press(k);
            assert!(get(&s), "{k:?}");
            s.press(k);
            assert!(!get(&s), "{k:?}");
        }
    }

    #[test]
    fn hvac_off_toggles_the_whole_system_and_keeps_the_other_selections() {
        let mut s = HvacSelection::default();
        s.press(HvacKorry::AirConditioning);
        s.press(HvacKorry::Off);
        assert!(s.off && s.auto && s.air_conditioning);
        assert!(s.command(0).off);
        s.press(HvacKorry::Off);
        assert!(!s.off && s.auto && s.air_conditioning);
    }

    #[test]
    fn while_off_pressing_auto_or_defrost_or_turning_fan_turns_the_system_back_on() {
        let mut s = HvacSelection::default();
        s.press(HvacKorry::Off);
        // AUTO was already selected: the press turns the system on and
        // leaves AUTO on instead of toggling it off.
        s.press(HvacKorry::Auto);
        assert!(!s.off && s.auto);

        s.press(HvacKorry::Off);
        s.press(HvacKorry::Defrost);
        assert!(!s.off && s.defrost);

        s.press(HvacKorry::Off);
        s.fan_turned(Fan::High);
        assert!(!s.off);
        assert_eq!(s.fan, Fan::High);
    }

    #[test]
    fn while_off_the_other_korries_toggle_their_selection_and_stay_off() {
        let mut s = HvacSelection::default();
        s.press(HvacKorry::Off);
        s.press(HvacKorry::AirConditioning);
        s.press(HvacKorry::Recirculate);
        s.press(HvacKorry::Upper);
        s.press(HvacKorry::Lower);
        s.turn(2);
        assert!(s.off && s.air_conditioning && s.recirculate && s.upper && s.lower);
        assert_eq!(s.set_fahrenheit, 72);
        // FAN reported at the position it's already at isn't a turn.
        s.fan_turned(Fan::Auto);
        assert!(s.off);
    }

    #[test]
    fn hvac_cmd_carries_every_selection() {
        let mut s = HvacSelection::from_stored(72, 0b111_1110);
        s.fan_turned(Fan::Med);
        let c = s.command(0x13);
        assert_eq!(c.set_temp_cc, 2222);
        assert!(!c.off && c.auto && c.ac && c.recirc && c.defrost && c.upper && c.lower);
        assert_eq!((c.fan, c.sequence), (Fan::Med, 3));
    }

    #[test]
    fn selections_and_set_point_persist_in_settings() {
        let mut s = HvacSelection::default();
        s.press(HvacKorry::Recirculate);
        s.press(HvacKorry::Lower);
        s.press(HvacKorry::Off);
        s.turn(-4);
        let back = HvacSelection::from_stored(s.set_fahrenheit, s.flags());
        assert_eq!(
            back,
            HvacSelection {
                fan: Fan::Auto,
                ..s
            }
        );
        assert!(HvacSelection::default().flags() <= FLAGS_MAX);
        assert_eq!(HvacSelection::from_stored(99, 0xFF).flags(), FLAGS_MAX);
        assert_eq!(HvacSelection::from_stored(99, 0).set_fahrenheit, 85);
    }
}
