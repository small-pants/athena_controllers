//! Unit conversions for displays (SPEC.md, Units: "imperial everywhere a
//! person reads a number (°F, psi, mph, mi, mpg, gal). Internally, use SI
//! integer fixed-point ... and convert only at the display").
//!
//! Every function takes and returns integers in a fixed-point scale the
//! caller chooses: `scale` 1 for whole units, 10 for tenths, 100 for
//! hundredths. Results are rounded to nearest (halves away from zero).

/// `n / d` rounded to nearest, halves away from zero. `d` must not be 0.
pub const fn div_round(n: i64, d: i64) -> i64 {
    let (n, d) = if d < 0 { (-n, -d) } else { (n, d) };
    if n >= 0 {
        (n + d / 2) / d
    } else {
        (n - d / 2) / d
    }
}

/// °C → °F, both in the same scale (e.g. 0.01 °C → 0.01 °F).
pub const fn c_to_f(c: i64, scale: i64) -> i64 {
    div_round(c * 9, 5) + 32 * scale
}

/// °F → °C, both in the same scale.
pub const fn f_to_c(f: i64, scale: i64) -> i64 {
    div_round((f - 32 * scale) * 5, 9)
}

/// Pascals per psi × 1000 (6894.757 Pa).
const PA_PER_PSI_X1000: i64 = 6_894_757;

/// kPa → psi, both in the same scale.
pub const fn kpa_to_psi(kpa: i64) -> i64 {
    div_round(kpa * 1_000_000, PA_PER_PSI_X1000)
}

/// psi → kPa, both in the same scale.
pub const fn psi_to_kpa(psi: i64) -> i64 {
    div_round(psi * PA_PER_PSI_X1000, 1_000_000)
}

/// Metres per mile × 1000 (1609.344 m, exact).
const M_PER_MI_X1000: i64 = 1_609_344;

/// km/h → mph, both in the same scale.
pub const fn kmh_to_mph(kmh: i64) -> i64 {
    div_round(kmh * 1_000_000, M_PER_MI_X1000)
}

/// mph → km/h, both in the same scale.
pub const fn mph_to_kmh(mph: i64) -> i64 {
    div_round(mph * M_PER_MI_X1000, 1_000_000)
}

/// Whole metres → miles in `scale` (10: tenths of a mile).
pub const fn m_to_mi(m: i64, scale: i64) -> i64 {
    div_round(m * scale * 1000, M_PER_MI_X1000)
}

/// Miles in `scale` → whole metres.
pub const fn mi_to_m(mi: i64, scale: i64) -> i64 {
    div_round(mi * M_PER_MI_X1000, 1000 * scale)
}

/// US mpg × L/100 km = 235.214583.
const MPG_L100_X1E6: i64 = 235_214_583;

/// L/100 km in `in_scale` → US mpg in `out_scale`. `None` for 0 (no
/// consumption: mpg is infinite) or a negative input.
pub const fn l100km_to_mpg(l100: i64, in_scale: i64, out_scale: i64) -> Option<i64> {
    if l100 <= 0 {
        return None;
    }
    Some(div_round(
        MPG_L100_X1E6 * in_scale * out_scale,
        l100 * 1_000_000,
    ))
}

/// US mpg in `in_scale` → L/100 km in `out_scale`. `None` for 0 or less.
pub const fn mpg_to_l100km(mpg: i64, in_scale: i64, out_scale: i64) -> Option<i64> {
    // The relation is symmetric.
    l100km_to_mpg(mpg, in_scale, out_scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imperial_where_a_person_reads_a_number_temperatures() {
        assert_eq!(c_to_f(0, 100), 3200);
        assert_eq!(c_to_f(10_000, 100), 21_200);
        assert_eq!(c_to_f(-4_000, 100), -4_000);
        assert_eq!(c_to_f(215, 10), 707); // 21.5 °C = 70.7 °F
        // OVHD set point: 70 °F sent as 0.01 °C is 2111.
        assert_eq!(f_to_c(7_000, 100), 2_111);
        assert_eq!(f_to_c(60, 1), 16);
        assert_eq!(f_to_c(-40, 1), -40);
    }

    #[test]
    fn imperial_pressures() {
        // 1 bar boost.
        assert_eq!(kpa_to_psi(1000), 145); // 100.0 kPa → 14.5 psi (tenths)
        assert_eq!(psi_to_kpa(145), 1000);
        assert_eq!(kpa_to_psi(-200), -29);
    }

    #[test]
    fn imperial_speeds_and_distances() {
        assert_eq!(kmh_to_mph(100), 62);
        assert_eq!(kmh_to_mph(10_000), 6_214); // 100.00 km/h → 62.14 mph
        assert_eq!(mph_to_kmh(65), 105);
        assert_eq!(m_to_mi(1_609, 1), 1);
        assert_eq!(m_to_mi(100_000, 10), 621); // 100 km → 62.1 mi
        assert_eq!(mi_to_m(10, 10), 1_609);
    }

    #[test]
    fn imperial_fuel_economy() {
        assert_eq!(l100km_to_mpg(1000, 100, 10), Some(235)); // 10.00 L/100 km → 23.5 mpg
        assert_eq!(l100km_to_mpg(78, 10, 1), Some(30)); // 7.8 → 30 mpg
        assert_eq!(mpg_to_l100km(300, 10, 10), Some(78)); // 30.0 mpg → 7.8
        assert_eq!(l100km_to_mpg(0, 10, 10), None);
    }

    #[test]
    fn rounding_is_to_nearest() {
        assert_eq!(div_round(5, 2), 3);
        assert_eq!(div_round(-5, 2), -3);
        assert_eq!(div_round(4, 3), 1);
        assert_eq!(div_round(7, -2), -4);
    }
}
