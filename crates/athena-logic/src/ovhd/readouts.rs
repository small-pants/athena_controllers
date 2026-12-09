//! The two panel readouts (SPEC.md, OVHD: CABIN / SET display, "Cabin temp
//! and set temp in °F"; DC VOLTS display, "Battery volts from BATTERY, one
//! decimal; amber below 12.2 V or above 14.8 V with engine running").

use crate::units::{c_to_f, div_round};

pub const LOW_VOLTS_MV: u16 = 12_200;
pub const HIGH_VOLTS_MV: u16 = 14_800;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DcVolts {
    /// BATTERY stale or its voltage invalid.
    Dashes,
    Volts {
        /// 0.1 V.
        tenths: u16,
        /// Draw in amber.
        warning: bool,
    },
}

/// `millivolts` is `None` when BATTERY is stale or reports invalid.
pub fn dc_volts(millivolts: Option<u16>, engine_running: bool) -> DcVolts {
    match millivolts {
        None => DcVolts::Dashes,
        Some(mv) => DcVolts::Volts {
            tenths: div_round(mv as i64, 100) as u16,
            warning: engine_running && !(LOW_VOLTS_MV..=HIGH_VOLTS_MV).contains(&mv),
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CabinSet {
    /// Whole °F; `None` (dashes) when HVAC_STATUS is stale or the cabin
    /// sensor invalid.
    pub cabin_fahrenheit: Option<i32>,
    /// The local selection, always shown.
    pub set_fahrenheit: i32,
}

/// 0.01 °C → whole °F, rounded.
pub fn whole_fahrenheit(centi_celsius: i16) -> i32 {
    div_round(c_to_f(centi_celsius as i64, 100), 100) as i32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Readouts {
    pub cabin_set: CabinSet,
    pub dc_volts: DcVolts,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dc_volts_one_decimal_amber_below_12_2_or_above_14_8_with_engine_running() {
        let v = |mv, running| dc_volts(Some(mv), running);
        assert_eq!(
            v(12_640, true),
            DcVolts::Volts {
                tenths: 126,
                warning: false
            }
        );
        assert_eq!(
            v(12_150, true),
            DcVolts::Volts {
                tenths: 122,
                warning: true
            }
        );
        assert_eq!(
            v(14_850, true),
            DcVolts::Volts {
                tenths: 149,
                warning: true
            }
        );
        // The limits themselves are fine.
        assert!(matches!(
            v(12_200, true),
            DcVolts::Volts { warning: false, .. }
        ));
        assert!(matches!(
            v(14_800, true),
            DcVolts::Volts { warning: false, .. }
        ));
        // Engine not running: never amber.
        assert!(matches!(
            v(11_900, false),
            DcVolts::Volts { warning: false, .. }
        ));
    }

    #[test]
    fn dc_volts_dashes_when_battery_is_stale_or_invalid() {
        assert_eq!(dc_volts(None, true), DcVolts::Dashes);
    }

    #[test]
    fn cabin_temperature_in_whole_f() {
        assert_eq!(whole_fahrenheit(2220), 72);
        assert_eq!(whole_fahrenheit(2111), 70);
        assert_eq!(whole_fahrenheit(-4000), -40);
        assert_eq!(whole_fahrenheit(0), 32);
    }
}
