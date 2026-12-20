// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

use super::{NX, OFFSET_SYSTEMS, POSITION_STATES, Row, SatData, carrier_frequency, sqr};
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

/// Standard deviation of the Saastamoinen model error (m). C: `ERR_SAAS`,
/// `src/pntpos.c:43`.
const ERR_SAAS: f64 = 0.3;

/// Error factor of the broadcast ionosphere model. C: `ERR_BRDCI`, `src/pntpos.c:44`.
const ERR_BRDCI: f64 = 0.5;

/// Standard deviation of the code bias (m). C: `ERR_CBIAS`, `src/pntpos.c:45`.
const ERR_CBIAS: f64 = 0.3;

/// Relative humidity of the Saastamoinen model. C: `REL_HUMI`, `src/pntpos.c:46`.
const REL_HUMI: f64 = 0.7;

/// Offset in the denominator of the troposphere variance. C: `0.1`,
/// `src/pntpos.c:263`.
const TROP_VAR_SIN_OFFSET: f64 = 0.1;

/// Smallest elevation for the measurement error: 5 degrees. C: `MIN_EL`,
/// `src/pntpos.c:47`.
const MIN_ELEVATION_DEG: f64 = 5.0;

/// Largest variance of a broadcast ephemeris that is used (m2): 300 m squared.
/// C: `MAX_VAR_EPH`, `src/rtkcmn.c:165`.
const MAX_VAR_EPH: f64 = 300.0 * 300.0;

/// Constant term of the pseudorange error (m). C: `prcopt_default.err[1]`,
/// `src/rtkcmn.c:215`.
const ERR_BASE: f64 = 0.003;

/// Elevation term of the pseudorange error (m). C: `prcopt_default.err[2]`,
/// `src/rtkcmn.c:215`.
const ERR_ELEVATION: f64 = 0.003;

/// Code error ratio. C: `prcopt_default.eratio[0]`, `src/rtkcmn.c:214`.
const CODE_ERROR_RATIO: f64 = 300.0;

/// Error factor of GPS. C: `EFACT_GPS`, `src/rtklib.h:121`.
const ERROR_FACTOR_GPS: f64 = 1.0;

/// Error factor of Galileo. C: `EFACT_GAL`, `src/rtklib.h:123`; the RTK `varerr` has the case
/// (`src/rtkpos.c:421`). The SPP `varerr` has no Galileo case and takes `EFACT_GPS` in its
/// default case (`src/pntpos.c:62`); the two values are equal (1.0).
const ERROR_FACTOR_GALILEO: f64 = 1.0;

/// Error factor of GLONASS. C: `EFACT_GLO`, `src/rtklib.h:122`.
const ERROR_FACTOR_GLONASS: f64 = 1.5;

/// Error factor of SBAS. C: `EFACT_SBS`, `src/rtklib.h:127`.
const ERROR_FACTOR_SBAS: f64 = 3.0;

/// Error factor of BeiDou. C: `EFACT_CMP`, `src/rtklib.h:125`.
const ERROR_FACTOR_BEIDOU: f64 = 1.0;

/// Error factor of QZSS. C: `EFACT_QZS`, `src/rtklib.h:124`.
const ERROR_FACTOR_QZSS: f64 = 1.0;

/// Error factor of NavIC. C: `EFACT_IRN`, `src/rtklib.h:126`.
const ERROR_FACTOR_NAVIC: f64 = 1.5;

/// The error factor of a system, the one table of the SPP and the RTK variance. C: the cases
/// of `varerr`, `src/pntpos.c:55-63` and `src/rtkpos.c:418-427`, with the values of
/// `src/rtklib.h:121-127`. C `pntpos` has no Galileo case and takes `EFACT_GPS`
/// (`src/pntpos.c:62`); `EFACT_GAL` has the same value, so one table serves both.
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

/// The health bits of QZSS that are kept: `svh&=0xFE` masks bit 0 (the LEX health). C:
/// `src/rtkcmn.c:542`.
const QZSS_HEALTH_MASK: u32 = 0xFE;

/// Health bits of GLONASS that make a satellite unhealthy at once. C: `svh & 9`,
/// `src/rtkcmn.c:544`.
const GLONASS_UNHEALTHY_BITS: u32 = 9;

/// Health bits of GLONASS that are compared with [`GLONASS_BAD_VALUE`]. C: `svh & 6`,
/// `src/rtkcmn.c:544`.
const GLONASS_VALUE_BITS: u32 = 6;

/// The value of [`GLONASS_VALUE_BITS`] that makes a GLONASS satellite unhealthy. C:
/// `(svh & 6) == 4`, `src/rtkcmn.c:544`.
const GLONASS_BAD_VALUE: u32 = 4;

/// The clock group of a system: 0 for GPS and SBAS, 1 GLONASS, 2 Galileo, 3 BeiDou, 4 NavIC,
/// 5 QZSS. C: the chain of `if` that writes `mask`, `src/pntpos.c:344-351`; the group of the
/// last `else` is 0. The order is the one of [`OFFSET_SYSTEMS`] (one owner).
fn clock_group(system: System) -> usize {
    OFFSET_SYSTEMS
        .iter()
        .position(|&offset_system| offset_system == system)
        .map_or(0, |index| index + 1)
}

/// Variance of the pseudorange error from the elevation (m2).
///
/// C: `varerr`, `src/pntpos.c:51-76`, with the default options. An elevation
/// below 5 degrees counts as 5 degrees. Note `/sin(el)`: C does not divide by the
/// square of the sine (`src/pntpos.c:66`). The error factor depends on the system
/// (`src/pntpos.c:55-63`, see [`error_factor`]); Galileo takes the default case, the factor of GPS.
pub(super) fn pseudorange_variance(elevation: f64, system: System) -> f64 {
    let fact = error_factor(system);
    let min_el = MIN_ELEVATION_DEG.to_radians();
    let mut el = elevation;
    if el < min_el {
        el = min_el;
    }
    let mut varr = sqr(ERR_BASE) + sqr(ERR_ELEVATION) / math::sin(el);
    varr *= sqr(CODE_ERROR_RATIO);
    sqr(fact) * varr
}

/// Tests if the satellite is excluded by its health or the variance of its ephemeris.
///
/// C: `satexclude`, `src/rtkcmn.c:531`, without the system test (540) and without the lists
/// of the options. The caller chooses the systems: SPP uses only the records of
/// [`SppOptions::systems`](crate::spp::SppOptions::systems); the RTK engine drops the
/// records outside `RtkOptions::systems` before the residuals (C `src/postpos.c:457-460`).
/// QZSS ignores the bit 0 of the health (542). GLONASS is unhealthy when
/// `(svh & 9) != 0 || (svh & 6) == 4` (543-547); every other system when the health is not 0
/// (548-551). A variance above 300^2 excludes (552).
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
/// C: `prange` without the iono-free option, `src/pntpos.c:161-190`. `p1` is the
/// pseudorange and `code` the code of the slot 0 (`code[0]`). A group delay of a variant
/// that does not fit the system gives no correction.
///
/// * GPS and QZSS: `P1-b1` with the TGD (164-166).
/// * GLONASS: `P1-b1/(gamma-1.0)` with `b1` the negative `dtaun` times the speed of light
///   (the group delay of `gettgd`, 82-87) and `gamma` the square of `FREQ1_GLO/FREQ2_GLO`
///   (168-171); no `dtaun` counts as 0 (the record has no value).
/// * Galileo: `P1-b1` with the BGD E5b/E1 (173-176), because `rnx2rtkp` never selects
///   F/NAV (`getseleph` is 0).
/// * BeiDou: `P1-b1` with TGD1 for the code `L2I` (179). For another code C takes `tgd[2]`
///   (`L1P`, 180) or `tgd[2]+tgd[4]` (181), which the navigation records of this crate do
///   not have, so there is no correction (the codes `L2Q` and `L2X` of RINEX 3 get none).
/// * NavIC: `P1-gamma*b1` with `gamma` the square of `FREQs/FREQL5` (184-187).
/// * SBAS: `P1` (190).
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
    rescode_with_looks(
        iteration,
        sats,
        x,
        time,
        klobuchar,
        elevation_mask,
        &mut looks,
    )
}

/// The rows of one iteration and the look angles of the used satellites.
///
/// C: `rescode`, `src/pntpos.c:277-369`. `x` is the state (the position and the clock
/// values in m, as `x` in C). `time` is the observation time. In the iteration 0 the
/// atmosphere terms and their variances are 0 (C: `iter>0`, `src/pntpos.c:313`). The
/// constraint rows of C (`src/pntpos.c:362-367`) are not built: they only fix the states
/// of groups without a used satellite.
///
/// It also gives the look angles of every record that reached `satazel` in this pass
/// (C: `azel`, set at `src/pntpos.c:311`, also for a record below the mask and for one that
/// a later test skips). `looks` has one place for each record, or is empty when the caller
/// does not want them. C clears the entry of each record that its loop reaches
/// (`src/pntpos.c:294`); here every place starts as `None` (C: 0), and the second record
/// of a side-by-side pair of one satellite is not reached (`:300-305`) and stays `None`.
pub(super) fn rescode_with_looks(
    iteration: usize,
    sats: &[SatData],
    x: &[f64; NX],
    time: Time,
    klobuchar: Option<&Klobuchar>,
    elevation_mask: f64,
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
        // satellite, both are skipped (C: `i++` and the loop `i++`, `src/pntpos.c:300`).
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
        if is_excluded(system, state) {
            continue;
        }
        // geometric distance and elevation mask
        let Some((r, e)) = geometric_distance(&EcefPosition::from_raw(state.position), &rr) else {
            continue;
        };
        if r <= 0.0 {
            continue;
        }
        let (az, el) = azimuth_elevation(&pos, &e);
        if let Some(look) = looks.get_mut(record) {
            *look = Some((az, el));
        }
        if el < elevation_mask {
            continue;
        }
        let (mut dion, mut dtrp, mut vion, mut vtrp) = (0.0, 0.0, 0.0, 0.0);
        if iteration > 0 {
            // ionospheric correction, `ionocorr` with the broadcast model of GPS for every
            // system (`src/pntpos.c:231-234`), scaled to the frequency of the code
            dion = klobuchar_delay(time, klobuchar, &pos, az, el);
            vion = sqr(dion * ERR_BRDCI);
            let Some(freq) = sat
                .observation
                .and_then(|(code, _)| carrier_frequency(sat, code))
            else {
                continue;
            };
            dion *= sqr(FREQL1 / freq);
            vion *= sqr(sqr(FREQL1 / freq));
            // tropospheric correction, `tropcorr` (`src/pntpos.c:261-264`)
            dtrp = saastamoinen_delay(&pos, el, REL_HUMI);
            vtrp = sqr(ERR_SAAS / (math::sin(el) + TROP_VAR_SIN_OFFSET));
        }
        // pseudorange with the group delay (C: `prange`, `src/pntpos.c:110-191`)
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
        // design matrix and time system offset (C: `src/pntpos.c:340-350`)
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
        var += pseudorange_variance(el, system);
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
