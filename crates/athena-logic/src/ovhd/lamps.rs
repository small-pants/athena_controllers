//! Lamp brightness (SPEC.md, OVHD: "Lamp brightness: each lamp's final PWM
//! = its own state × LIGHTS BRT/DIM level, and backlight = PANEL level.
//! LIGHTS TEST overrides everything to 100 %"; Displays: "switch backlights
//! fully off in PARKED state").
//!
//! Brightness is in permille (0-1000); the firmware scales it to its PWM.

use athena_can::{Lights, PowerState};

use super::group::group;

/// 100 %.
pub const FULL: u16 = 1000;

group! {
    /// Every lamp whose state OVHD decides.
    Lamps {
        auto,
        air_conditioning,
        recirculate,
        defrost,
        upper,
        lower,
        /// The amber OFF legend.
        hvac_off,
        /// A/C COMP annunciator.
        compressor,
        /// PREHEAT GLOW/ACTIVE.
        preheat,
        shore_power_connected,
        /// REAR DEF ON.
        rear_defroster,
        /// LOW PRESS annunciator.
        low_pressure,
    }
}

/// LIGHTS BRT and DIM levels, in permille. Tunable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LampTuning {
    pub bright: u16,
    pub dim: u16,
}

impl Default for LampTuning {
    /// SPEC.md's example: 100 % / 25 %.
    fn default() -> Self {
        Self {
            bright: FULL,
            dim: 250,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LampOutput {
    pub lamps: Lamps<u16>,
    /// Panel backlight, the backlit korry legends and both display
    /// backlights.
    pub backlight: u16,
}

impl LampOutput {
    pub const DARK: LampOutput = LampOutput {
        lamps: Lamps {
            auto: 0,
            air_conditioning: 0,
            recirculate: 0,
            defrost: 0,
            upper: 0,
            lower: 0,
            hvac_off: 0,
            compressor: 0,
            preheat: 0,
            shore_power_connected: 0,
            rear_defroster: 0,
            low_pressure: 0,
        },
        backlight: 0,
    };
}

/// PANEL level 0-255 → permille.
pub fn panel_permille(level: u8) -> u16 {
    ((level as u32 * FULL as u32 + 127) / 255) as u16
}

/// Brightness of every lamp from its state, LIGHTS, PANEL and the power
/// state. LIGHTS between positions counts as BRT, so the panel stays
/// readable. `panel_level` is `None` until the PANEL pot has been read.
pub fn output(
    states: &Lamps<bool>,
    lights: Lights,
    panel_level: Option<u8>,
    power: PowerState,
    tuning: LampTuning,
) -> LampOutput {
    if power == PowerState::Parked {
        return LampOutput::DARK;
    }
    if lights == Lights::Test {
        return LampOutput {
            lamps: Lamps::splat(FULL),
            backlight: FULL,
        };
    }
    let level = match lights {
        Lights::Dim => tuning.dim,
        _ => tuning.bright,
    }
    .min(FULL);
    LampOutput {
        lamps: states.map(|on| if *on { level } else { 0 }),
        backlight: panel_level.map_or(0, panel_permille),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some_on() -> Lamps<bool> {
        Lamps {
            auto: true,
            low_pressure: true,
            ..Lamps::splat(false)
        }
    }

    #[test]
    fn lamp_pwm_is_its_state_times_lights_brt_or_dim_level() {
        let t = LampTuning::default();
        let brt = output(&some_on(), Lights::Brt, Some(0), PowerState::Ignition, t);
        assert_eq!((brt.lamps.auto, brt.lamps.low_pressure), (1000, 1000));
        assert_eq!(brt.lamps.upper, 0);
        let dim = output(&some_on(), Lights::Dim, Some(0), PowerState::Running, t);
        assert_eq!((dim.lamps.auto, dim.lamps.upper), (250, 0));
        let tuned = LampTuning {
            bright: 800,
            dim: 100,
        };
        let dim = output(&some_on(), Lights::Dim, Some(0), PowerState::Running, tuned);
        assert_eq!(dim.lamps.auto, 100);
        // Between positions: as BRT.
        let between = output(
            &some_on(),
            Lights::Invalid,
            None,
            PowerState::Running,
            tuned,
        );
        assert_eq!(between.lamps.auto, 800);
    }

    #[test]
    fn backlight_is_the_panel_level() {
        let t = LampTuning::default();
        let at = |level| output(&some_on(), Lights::Dim, level, PowerState::Ignition, t).backlight;
        assert_eq!(at(Some(255)), 1000);
        assert_eq!(at(Some(128)), 502);
        assert_eq!(at(Some(0)), 0);
        assert_eq!(at(None), 0);
    }

    #[test]
    fn lights_test_lights_every_lamp_and_backlight_at_full_brightness() {
        let o = output(
            &Lamps::splat(false),
            Lights::Test,
            Some(10),
            PowerState::Ignition,
            LampTuning::default(),
        );
        assert!(o.lamps.all(|l| *l == FULL));
        assert_eq!(o.backlight, FULL);
    }

    #[test]
    fn parked_turns_every_lamp_and_backlight_off_even_in_test() {
        for lights in [Lights::Brt, Lights::Test] {
            let o = output(
                &Lamps::splat(true),
                lights,
                Some(255),
                PowerState::Parked,
                LampTuning::default(),
            );
            assert_eq!(o, LampOutput::DARK);
        }
    }
}
