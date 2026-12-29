// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The troposphere model of the minimum operational performance standards for SBAS
//! receivers (MOPS, RTCA DO-229).

use crate::coord::Geodetic;
use crate::math;
use crate::time::Time;
use core::f64::consts::PI;

// The constants and the table of the model are RTKLIB-EX values.

/// Height below which there is no MOPS delay (m).
const MIN_HEIGHT: f64 = -100.0;
/// Height above which there is no MOPS delay (m).
const MAX_HEIGHT: f64 = 1e4;
/// Refractivity constant of the hydrostatic delay (K/hPa).
const K1: f64 = 77.604;
/// Refractivity constant of the wet delay (K^2/hPa).
const K2: f64 = 382_000.0;
/// Gas constant of dry air (J/(kg K)).
const RD: f64 = 287.054;
/// Mean gravity at the centre of the air column (m/s^2).
const GM: f64 = 9.784;
/// Standard gravity (m/s^2).
const G: f64 = 9.80665;
/// Standard deviation of the zenith delay (m).
const ZENITH_SIGMA: f64 = 0.12;
/// Numerator of the mapping function.
const MAP_NUMERATOR: f64 = 1.001;
/// Constant under the root of the mapping function.
const MAP_OFFSET: f64 = 0.002001;
/// Day of year of the smallest value of the season, northern hemisphere.
const DOY_MIN_NORTH: f64 = 28.0;
/// Day of year of the smallest value of the season, southern hemisphere.
const DOY_MIN_SOUTH: f64 = 211.0;
/// Days of a year of the season.
const DAYS_PER_YEAR: f64 = 365.25;
/// Latitude step of the table and latitude of its first row (degrees).
const LATITUDE_STEP: f64 = 15.0;
/// Latitude of the last row of the table (degrees).
const LATITUDE_LAST: f64 = 75.0;
/// Number of weather values of the model.
const VALUES: usize = 5;

/// One row of the table: pressure (hPa), temperature (K), water vapour pressure (hPa),
/// temperature lapse rate (K/m) and water vapour lapse rate, first the yearly means and then
/// the amplitudes of the season.
type Row = [f64; 2 * VALUES];

/// The table for the latitudes 15, 30, 45, 60 and 75 degrees.
#[rustfmt::skip]
const TABLE: [Row; 5] = [
    [1013.25, 299.65, 26.31, 6.30E-3, 2.77,  0.00,  0.00, 0.00, 0.00E-3, 0.00],
    [1017.25, 294.15, 21.79, 6.05E-3, 3.15, -3.75,  7.00, 8.85, 0.25E-3, 0.33],
    [1015.75, 283.15, 11.66, 5.58E-3, 2.57, -2.25, 11.00, 7.24, 0.32E-3, 0.46],
    [1011.75, 272.15,  6.78, 5.39E-3, 1.81, -1.75, 15.00, 5.36, 0.81E-3, 0.74],
    [1013.00, 263.65,  4.11, 4.53E-3, 1.55, -0.50, 14.50, 3.39, 0.62E-3, 0.30],
];

/// The row of the table at the latitude `latitude` (degrees, not negative): the first row up
/// to 15 degrees, the last one from 75 degrees on and a linear mix of two rows between.
fn table_row(latitude: f64) -> Row {
    let [first, .., last] = TABLE;
    if latitude <= LATITUDE_STEP {
        return first;
    }
    if latitude >= LATITUDE_LAST {
        return last;
    }
    // the cast truncates: 1 to 4 here
    let j = (latitude / LATITUDE_STEP) as usize;
    let a = (latitude - j as f64 * LATITUDE_STEP) / LATITUDE_STEP;
    core::array::from_fn(|i| (1.0 - a) * TABLE[j - 1][i] + a * TABLE[j][i])
}

/// The troposphere delay (m) of the MOPS model along the line of sight and its variance
/// (m^2), as `(delay, variance)`.
///
/// `pos` is the receiver position `[latitude (rad), longitude (rad), height (m)]`,
/// `elevation` the elevation of the satellite (rad) and `time` gives the season. The
/// longitude is not used. `None` when the height is below -100 m or above 10000 m, or the
/// elevation is not above 0.
///
/// RTKLIB-EX keeps the zenith delay of the last place and computes it again only when the
/// place moves; here each call computes it from its own time and place (known difference
/// KD-PV1 of the module documentation of `rtklib2_core::ppp`).
///
/// A latitude, a height or an elevation that is NaN gives NaN values. The function does not
/// panic.
///
/// ```
/// use rtklib2_core::atmos::mops_delay;
/// use rtklib2_core::coord::Geodetic;
/// use rtklib2_core::time::Time;
///
/// let time = Time::from_gps_week(2000, 0.0)?;
/// let place = Geodetic::try_new(0.8, 0.0, 100.0)?;
/// let (zenith, variance) = mops_delay(time, &place, core::f64::consts::FRAC_PI_2).unwrap();
/// assert!(zenith > 2.2 && zenith < 2.6 && variance > 0.0);
/// # Ok::<(), rtklib2_core::Error>(())
/// ```
#[allow(
    clippy::manual_range_contains,
    reason = "a height that is NaN is not outside the limits"
)]
pub fn mops_delay(time: Time, pos: &Geodetic, elevation: f64) -> Option<(f64, f64)> {
    let [latitude, _, height] = pos.into_array();
    if height < MIN_HEIGHT || MAX_HEIGHT < height || elevation <= 0.0 {
        return None;
    }
    let degrees = latitude * (180.0 / PI);
    if degrees.is_nan() {
        return Some((f64::NAN, f64::NAN));
    }
    let row = table_row(degrees.abs());
    let start = if latitude >= 0.0 {
        DOY_MIN_NORTH
    } else {
        DOY_MIN_SOUTH
    };
    let season = math::cos(2.0 * PI * (time.day_of_year() - start) / DAYS_PER_YEAR);
    let [pressure, temperature, vapour, beta, lambda]: [f64; VALUES] =
        core::array::from_fn(|i| row[i] - row[i + VALUES] * season);
    let dry = 1E-6 * K1 * RD * pressure / GM;
    let wet = 1E-6 * K2 * RD / (GM * (lambda + 1.0) - beta * RD) * vapour / temperature;
    let ratio = 1.0 - beta * height / temperature;
    let dry = dry * math::powf(ratio, G / (RD * beta));
    let wet = wet * math::powf(ratio, (lambda + 1.0) * G / (RD * beta) - 1.0);
    let sine = math::sin(elevation);
    let map = MAP_NUMERATOR / math::sqrt(MAP_OFFSET + sine * sine);
    Some(((dry + wet) * map, ZENITH_SIGMA * ZENITH_SIGMA * map * map))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The limits of the height and the elevation, and input that is not finite. The values
    /// follow the rustdoc of [`mops_delay`]; the delays themselves are compared with the C
    /// program in `crates/rtklib2-formats/tests/ppp_reference.rs`.
    #[test]
    fn the_limits_give_no_delay() {
        let time = Time::from_gps_week(2000, 0.0).unwrap();
        let at = |latitude: f64, height: f64, el: f64| {
            mops_delay(time, &Geodetic::from_raw([latitude, 0.0, height]), el)
        };
        for height in [MIN_HEIGHT, MAX_HEIGHT] {
            assert!(at(0.5, height, 1.0).is_some(), "{height}");
        }
        assert_eq!(at(0.5, MIN_HEIGHT - 1.0, 1.0), None);
        assert_eq!(at(0.5, MAX_HEIGHT + 1.0, 1.0), None);
        assert_eq!(at(0.5, 0.0, 0.0), None);
        let (delay, variance) = at(f64::NAN, 0.0, 1.0).unwrap();
        assert!(delay.is_nan() && variance.is_nan());
        assert!(at(0.5, f64::NAN, 1.0).unwrap().0.is_nan());
        assert!(at(f64::INFINITY, 0.0, 1.0).is_some());
    }
}
