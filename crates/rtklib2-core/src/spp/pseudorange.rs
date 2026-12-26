// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

use super::{
    NX, OFFSET_SYSTEMS, POSITION_STATES, Row, SatData, SppIonosphere, SppOptions,
    carrier_frequency, snr_power_term, sqr,
};
use crate::atmos::{Klobuchar, klobuchar_delay, saastamoinen_delay};
use crate::consts::{CLIGHT, FREQ1_GLO, FREQ2_GLO, FREQL1, FREQL5, FREQS};
use crate::coord::{EcefPosition, ecef_to_geodetic};
use crate::ephemeris::{GroupDelay, SatState};
use crate::geometry::{azimuth_elevation, geometric_distance};
use crate::math;
use crate::sat::System;
use crate::signal::Code;
use crate::time::Time;
#[cfg(test)]
use alloc::vec;
use alloc::vec::Vec;

/// Standard deviation of the Saastamoinen model error (m). RTKLIB-EX value.
const ERR_SAAS: f64 = 0.3;

/// Error factor of the broadcast ionosphere model. RTKLIB-EX value.
const ERR_BRDCI: f64 = 0.5;

/// Standard deviation of the code bias (m). RTKLIB-EX value.
const ERR_CBIAS: f64 = 0.3;

/// Relative humidity of the Saastamoinen model. RTKLIB-EX value.
const REL_HUMI: f64 = 0.7;

/// Offset in the denominator of the troposphere variance. RTKLIB-EX value.
const TROP_VAR_SIN_OFFSET: f64 = 0.1;

/// Smallest elevation for the measurement error: 5 degrees. RTKLIB-EX value.
const MIN_ELEVATION_DEG: f64 = 5.0;

/// Largest variance of a broadcast ephemeris that is used (m2): 300 m squared.
/// RTKLIB-EX value.
const MAX_VAR_EPH: f64 = 300.0 * 300.0;

/// Error factor of GPS. RTKLIB-EX value.
const ERROR_FACTOR_GPS: f64 = 1.0;

/// Error factor of Galileo. The single point variance of RTKLIB-EX has no Galileo case and
/// takes the factor of GPS; the two values are equal (1.0). RTKLIB-EX value.
const ERROR_FACTOR_GALILEO: f64 = 1.0;

/// Error factor of GLONASS. RTKLIB-EX value.
const ERROR_FACTOR_GLONASS: f64 = 1.5;

/// Error factor of SBAS. RTKLIB-EX value.
const ERROR_FACTOR_SBAS: f64 = 3.0;

/// Error factor of BeiDou. RTKLIB-EX value.
const ERROR_FACTOR_BEIDOU: f64 = 1.0;

/// Error factor of QZSS. RTKLIB-EX value.
const ERROR_FACTOR_QZSS: f64 = 1.0;

/// Error factor of NavIC. RTKLIB-EX value.
const ERROR_FACTOR_NAVIC: f64 = 1.5;

/// The error factor of a system, the one table of the SPP and the RTK variance. The single
/// point variance of RTKLIB-EX has no Galileo case and takes the factor of GPS; both have
/// the same value, so one table serves both.
pub(crate) fn error_factor(system: System) -> f64 {
    match system {
        System::Gps => ERROR_FACTOR_GPS,
        System::Glonass => ERROR_FACTOR_GLONASS,
        System::Galileo => ERROR_FACTOR_GALILEO,
        System::Qzss => ERROR_FACTOR_QZSS,
        System::BeiDou => ERROR_FACTOR_BEIDOU,
        System::Navic => ERROR_FACTOR_NAVIC,
        System::Sbas => ERROR_FACTOR_SBAS,
    }
}

/// The health bits of QZSS that are kept: the mask drops bit 0 (the LEX health).
/// RTKLIB-EX value.
const QZSS_HEALTH_MASK: u32 = 0xFE;

/// Health bits of GLONASS that make a satellite unhealthy at once. RTKLIB-EX value.
const GLONASS_UNHEALTHY_BITS: u32 = 9;

/// Health bits of GLONASS that are compared with [`GLONASS_BAD_VALUE`]. RTKLIB-EX value.
const GLONASS_VALUE_BITS: u32 = 6;

/// The value of [`GLONASS_VALUE_BITS`] that makes a GLONASS satellite unhealthy.
/// RTKLIB-EX value.
const GLONASS_BAD_VALUE: u32 = 4;

/// The clock group of a system: 0 for GPS and SBAS, 1 GLONASS, 2 Galileo, 3 BeiDou, 4 NavIC,
/// 5 QZSS. The order is the one of [`OFFSET_SYSTEMS`] (one owner).
fn clock_group(system: System) -> usize {
    OFFSET_SYSTEMS
        .iter()
        .position(|&offset_system| offset_system == system)
        .map_or(0, |index| index + 1)
}

/// Variance of the pseudorange error from the elevation, the signal strength and the
/// deviation of the receiver (m2).
///
/// The terms and the ratio are those of `options`, see
/// [`SppOptions::phase_error`](crate::spp::SppOptions::phase_error). An elevation below
/// 5 degrees counts as 5 degrees. As in RTKLIB-EX, the elevation term is divided by the
/// sine, not by the square of the sine. `snr` (dB-Hz) is the 32-bit signal strength of
/// the record, 0.0 when it has none; it acts only when `snr_error` is above 0. `std` (m)
/// is the 32-bit pseudorange standard deviation of the record, 0.0 when it has none; it
/// acts only when `receiver_error` is above 0 and the ratio does not scale it. The error
/// factor depends on the system, see [`error_factor`], and scales every term.
pub(super) fn pseudorange_variance(
    options: &SppOptions,
    elevation: f64,
    system: System,
    snr: f32,
    std: f32,
) -> f64 {
    let fact = error_factor(system);
    let min_el = MIN_ELEVATION_DEG.to_radians();
    let mut el = elevation;
    if el < min_el {
        el = min_el;
    }
    let mut varr = sqr(options.phase_error) + sqr(options.phase_error_elevation) / math::sin(el);
    if options.snr_error > 0.0 {
        varr += sqr(options.snr_error) * snr_power_term(options.snr_max, snr);
    }
    varr *= sqr(options.error_ratio);
    if options.receiver_error > 0.0 {
        varr += sqr(options.receiver_error * f64::from(std));
    }
    sqr(fact) * varr
}

/// Tests if the satellite is excluded by its health or the variance of its ephemeris.
///
/// There is no system test and no list of satellites. The caller chooses the systems and
/// satellites: SPP uses only the records of
/// [`SppOptions::systems`](crate::spp::SppOptions::systems) without the excluded ones,
/// and does not call this function for an included satellite; the RTK engine drops the
/// records outside `RtkOptions::systems` before the residuals. QZSS ignores the bit 0 of
/// the health. GLONASS is unhealthy when bit 0 or bit 3 of the health is set, or bit 2 is
/// set with bit 1 clear; every other system when the health is not 0. A variance above
/// 300^2 excludes.
pub(crate) fn is_excluded(system: System, state: &SatState) -> bool {
    let mut svh = state.health;
    if system == System::Qzss {
        svh &= QZSS_HEALTH_MASK;
    }
    let unhealthy = if system == System::Glonass {
        svh & GLONASS_UNHEALTHY_BITS != 0 || svh & GLONASS_VALUE_BITS == GLONASS_BAD_VALUE
    } else {
        svh != 0
    };
    unhealthy || state.variance > MAX_VAR_EPH
}

/// The first frequency pseudorange (m) with the group delay of the satellite.
///
/// The iono-free option is not used. `p1` is the pseudorange and `code` the code of the
/// first slot. A group delay of a variant that does not fit the system gives no correction.
///
/// * GPS and QZSS: `P1-b1` with the TGD.
/// * GLONASS: `P1-b1/(gamma-1.0)` with `b1` the negative `dtaun` times the speed of light
///   (the group delay) and `gamma` the square of `FREQ1_GLO/FREQ2_GLO`; no `dtaun` counts as
///   0 (the record has no value).
/// * Galileo: `P1-b1` with the BGD E5b/E1, because `rnx2rtkp` never selects F/NAV.
/// * BeiDou: `P1-b1` with TGD1 for the code `L2I`. For another code RTKLIB-EX takes other
///   group delays, which the navigation records of this crate do not have, so there is no
///   correction (the codes `L2Q` and `L2X` of RINEX 3 get none).
/// * NavIC: `P1-gamma*b1` with `gamma` the square of `FREQS/FREQL5`.
/// * SBAS: `P1`.
pub(super) fn corrected_pseudorange(
    system: System,
    code: Code,
    group_delay: GroupDelay,
    p1: f64,
) -> f64 {
    match (system, group_delay) {
        (System::Gps | System::Qzss, GroupDelay::Tgd(delay)) => p1 - delay * CLIGHT,
        (System::Glonass, GroupDelay::Glonass { dtaun }) => {
            let gamma = sqr(FREQ1_GLO / FREQ2_GLO);
            let b1 = -dtaun.unwrap_or(0.0) * CLIGHT;
            p1 - b1 / (gamma - 1.0)
        }
        (System::Galileo, GroupDelay::Galileo { e1_e5b, .. }) => p1 - e1_e5b * CLIGHT,
        (System::BeiDou, GroupDelay::BeiDou { tgd1, .. }) if code == Code::L2I => {
            p1 - tgd1 * CLIGHT
        }
        (System::Navic, GroupDelay::Tgd(delay)) => {
            let gamma = sqr(FREQS / FREQL5);
            p1 - gamma * (delay * CLIGHT)
        }
        _ => p1,
    }
}

/// [`rescode_with_looks`] without the look angles of the other records.
#[cfg(test)]
pub(super) fn rescode(
    iteration: usize,
    sats: &[SatData],
    x: &[f64; NX],
    time: Time,
    klobuchar: Option<&Klobuchar>,
    elevation_mask: f64,
) -> (Vec<Row>, Vec<(f64, f64)>) {
    let mut looks = vec![None; sats.len()];
    let options = SppOptions {
        elevation_mask,
        ..SppOptions::default()
    };
    rescode_with_looks(iteration, sats, x, time, klobuchar, &options, &mut looks)
}

/// The rows of one iteration and the look angles of the used satellites.
///
/// `x` is the state (the position and the clock values in m). `time` is the observation
/// time. In the iteration 0 the atmosphere terms and their variances are 0. The constraint
/// rows of RTKLIB-EX are not built: they only fix the states of groups without a used
/// satellite.
///
/// It also gives the look angles of every record that reached the elevation step in this
/// pass, also for a record below the mask and for one that a later test skips. `looks` has
/// one place for each record, or is empty when the caller does not want them. Every place
/// starts as `None`, and the second record of a side-by-side pair of one satellite is not
/// reached and stays `None`.
pub(super) fn rescode_with_looks(
    iteration: usize,
    sats: &[SatData],
    x: &[f64; NX],
    time: Time,
    klobuchar: Option<&Klobuchar>,
    options: &SppOptions,
    looks: &mut [Option<(f64, f64)>],
) -> (Vec<Row>, Vec<(f64, f64)>) {
    looks.fill(None);
    let rr = EcefPosition::from_raw([x[0], x[1], x[2]]);
    let dtr = x[3];
    let pos = ecef_to_geodetic(&rr);
    let mut rows = Vec::new();
    let mut azels = Vec::new();
    let mut i = 0;
    while i < sats.len() {
        let sat = &sats[i];
        // Reject duplicated observation data: when the next record has the same
        // satellite, both are skipped.
        if sats
            .get(i + 1)
            .is_some_and(|next| next.satellite == sat.satellite)
        {
            i += 2;
            continue;
        }
        let record = i;
        i += 1;
        let system = sat.satellite.system();
        let Some(state) = &sat.state else {
            continue;
        };
        // a forced satellite skips the health and variance tests
        if !options.included_satellites.contains(&sat.satellite) && is_excluded(system, state) {
            continue;
        }
        // geometric distance and elevation mask
        let Some((r, e)) = geometric_distance(&state.position, &rr) else {
            continue;
        };
        if r <= 0.0 {
            continue;
        }
        let (az, el) = azimuth_elevation(&pos, &e);
        if let Some(look) = looks.get_mut(record) {
            *look = Some((az, el));
        }
        if el < options.elevation_mask {
            continue;
        }
        let (mut dion, mut dtrp, mut vion, mut vtrp) = (0.0, 0.0, 0.0, 0.0);
        if iteration > 0 {
            if let Some(mask) = &options.snr_mask
                && mask.rejects(0, el, f64::from(sat.snr))
            {
                continue;
            }
            // ionospheric correction with the broadcast model of GPS for every system,
            // scaled to the frequency of the code; without values of QZSS the delay is 0,
            // where GPS has a default set
            dion = match (options.ionosphere, klobuchar) {
                (SppIonosphere::BroadcastQzss, None) => 0.0,
                _ => klobuchar_delay(time, klobuchar, &pos, az, el),
            };
            vion = sqr(dion * ERR_BRDCI);
            let Some(freq) = sat
                .observation
                .and_then(|(code, _)| carrier_frequency(sat, code))
            else {
                continue;
            };
            dion *= sqr(FREQL1 / freq);
            vion *= sqr(sqr(FREQL1 / freq));
            // tropospheric correction
            dtrp = saastamoinen_delay(&pos, el, REL_HUMI);
            vtrp = sqr(ERR_SAAS / (math::sin(el) + TROP_VAR_SIN_OFFSET));
        }
        // pseudorange with the group delay
        let Some((code, pr)) = sat.observation else {
            continue;
        };
        if pr == 0.0 {
            continue;
        }
        let p = corrected_pseudorange(system, code, state.group_delay, pr);
        if p == 0.0 {
            continue;
        }
        let vmeas = sqr(ERR_CBIAS);
        let mut v = p - (r + dtr - CLIGHT * state.clock_bias + dion + dtrp);
        // design matrix and time system offset
        let mut h = [0.0; NX];
        for (out, e) in h.iter_mut().zip(e.as_array()) {
            *out = -e;
        }
        h[POSITION_STATES] = 1.0;
        let group = clock_group(system);
        if group > 0 {
            let column = POSITION_STATES + group;
            v -= x[column];
            h[column] = 1.0;
        }
        let mut var = state.variance + vmeas + vion + vtrp;
        var += pseudorange_variance(options, el, system, sat.snr, sat.pseudorange_std);
        rows.push(Row {
            v,
            h,
            var,
            group,
            record,
        });
        azels.push((az, el));
    }
    (rows, azels)
}
