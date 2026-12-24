// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The solution status file of RTKLIB (`.stat`).
//!
//! [`StatusWriter`] writes the lines of one epoch after each solution of the RTK engine,
//! [`rtklib2_core::rtk::Rtk::solve`], or of single point positioning,
//! [`rtklib2_core::spp::Spp::solve_with_satellites`]. The file holds what `rnx2rtkp` of
//! RTKLIB-EX writes with its option `-y`. The lines of PPP are not written.
//!
//! # Lines
//!
//! Each line ends with LF and its fields are separated by commas. Every line starts with
//! its kind, the GPS week and the time of week of the solution (s, 3 decimals). `stat` is
//! the number of the solution status. The lines of one epoch come in the order of this
//! table.
//!
//! - `$POS`: stat, x, y, z of the float states, then of the fixed states (ECEF, m).
//! - `$VELACC`: stat, velocity east, north, up (m/s), acceleration east, north, up
//!   (m/s^2), then the same six of the fixed states.
//! - `$CLK`: stat, the constant 1, the receiver clock bias, then the clock offsets of
//!   GLONASS, Galileo, BeiDou, NavIC and QZSS (ns).
//! - `$ION`, only when the ionosphere is estimated: stat, satellite, azimuth and elevation
//!   (deg), the vertical ionosphere delay at L1 of the float states and of the fixed
//!   states (m).
//! - `$TROP`, only when the troposphere is estimated: stat, receiver (1 rover, 2 base),
//!   zenith delay of the float states and of the fixed states (m).
//! - `$HWBIAS`, only with [`rtklib2_core::rtk::GlonassAmbiguity::AutoCalibration`] (option
//!   `pos2-gloarmode=autocal`): stat, frequency, the GLONASS receiver bias of the float
//!   states and of the fixed states (m for each step of the channel number). One line for
//!   each of the first two frequencies of the run, one with the ionosphere-free combination
//!   (KD-ST5). The values are those of [`rtklib2_core::rtk::RtkStates::glonass_bias`], 0
//!   without a state.
//! - `$SAT`, only with [`StatusLevel::Residual`]: satellite, frequency, azimuth,
//!   elevation, code residual, phase residual, valid, signal strength, ambiguity, slip,
//!   lock, outage, slips, rejects, bias, bias variance, channel bias. No `stat`.
//!
//! `$SAT` lines: one for each frequency of each satellite that the single point step used,
//! in the order of [`rtklib2_core::sat::Satellite`], the frequency from 1. Azimuth and
//! elevation are in degrees, residuals in m, the signal strength of the rover in dB-Hz.
//! `valid` is 1 when the update used the satellite; without a base epoch it is old (see
//! below). `ambiguity` is 0 (no search looked at it), 1 (left out), 2 (used) or 3 (held).
//! `slip` has bit 0 for a cycle slip and bit 1 for a half cycle that is not resolved.
//! `lock` counts epochs and can be negative; `outage`, `slips` and `rejects` are counts.
//! The phase bias and its variance are in cycles and cycles^2 (m and m^2 with the
//! ionosphere-free combination). The channel bias (cycles) is
//! [`rtklib2_core::rtk::FrequencyStatus::channel_bias`]: it is 0 unless a hold of fixed
//! integers has moved it in the engine (GLONASS mode fix-and-hold).
//!
//! An epoch of single point positioning has the lines `$POS`, `$VELACC`, `$CLK` and `$SAT`.
//! `$POS` holds the position of the solution, and its three fields of the fixed states are
//! 0. The `$SAT` lines have one frequency and hold the azimuth, the elevation, the code
//! residual and the signal strength; the other fields are 0.
//!
//! Without dynamics the velocity is that of the Doppler measurements and the other nine
//! fields of `$VELACC` are 0. The RINEX reader keeps the Doppler with more digits than
//! RTKLIB-EX (known difference K8 of [`crate::rinex`]), so the last digit of this velocity
//! can differ.
//!
//! # Old values
//!
//! Some values are those of an earlier epoch, as in RTKLIB-EX:
//!
//! - `$POS`, `$ION`, `$TROP`, `$HWBIAS` and, with dynamics, `$VELACC` print the states of
//!   the filter also when the status of the epoch is single point, so they can be old
//!   values.
//! - The fields of the fixed states keep the last fix in the float epochs after it.
//! - The `ambiguity` number stays until the next integer search.
//! - `$SAT` in an epoch with the status single point: when the relative step ended before
//!   the update of the states (for example no base epoch, or one that is too old), `slip`,
//!   `lock`, `outage`, `slips`, `rejects`, the bias, its variance and the residuals of the
//!   frequencies after the first are those of an earlier epoch. The code residual of the
//!   first frequency is that of the single point step, and its phase residual is 0. Without
//!   a base epoch, `valid` of every frequency is old too, so it can be 1 in an epoch
//!   without an update, and so is the signal strength of the frequencies after the first.
//!
//! The lines come in the order of the calls, with no mark between two passes over the
//! data.
//!
//! # Values that are not finite
//!
//! A value that is not finite prints as `NaN`, `inf` or `-inf`; RTKLIB-EX prints the text
//! of the C library for NaN, as for the solution file (known difference KD-PS2 of
//! [`crate::pos`]).
//!
//! # Example
//!
//! The caller pairs the epochs, solves each pair and writes it before the next call.
//!
//! ```
//! use rtklib2_core::coord::EcefPosition;
//! use rtklib2_core::ephemeris::Navigation;
//! use rtklib2_core::obs::ObsEpoch;
//! use rtklib2_core::rtk::{Rtk, RtkOptions};
//! use rtklib2_formats::status::{StatusLevel, StatusWriter};
//!
//! fn status_text(
//!     pairs: &[(ObsEpoch, ObsEpoch)],
//!     base_position: &EcefPosition,
//!     nav: &Navigation,
//! ) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
//!     let mut rtk = Rtk::new(RtkOptions::default())?;
//!     let mut writer = StatusWriter::new(Vec::new(), StatusLevel::Residual);
//!     for (rover, base) in pairs {
//!         // an epoch with no solution has no lines
//!         if let Ok(solution) = rtk.solve(rover, base, base_position, nav) {
//!             writer.write_rtk(&solution, &rtk)?;
//!         }
//!     }
//!     Ok(writer.into_inner())
//! }
//! # let base = EcefPosition::from_raw([0.0; 3]);
//! # assert!(status_text(&[], &base, &Navigation::new(Vec::new(), None))?.is_empty());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Known differences from RTKLIB-EX
//!
//! - KD-ST1: a time less than half a print step before the end of a week. RTKLIB-EX prints
//!   604800.000 of the old week, while the solution file has 0.000 of the next week. The
//!   status file has the week and the time of the solution file.
//! - KD-ST2: the clock line of a system with no used satellite. RTKLIB-EX can print a
//!   number that is left from an early step of the single point computation. The writer
//!   prints 0.000.
//! - KD-ST3: RTKLIB-EX puts the text of one epoch into a buffer of 32769 bytes without a
//!   check, so a longer text writes past its end. The writer has no limit.
//! - KD-ST4: RTKLIB-EX does not look at the result of a write, so a full disk leaves a cut
//!   file with no message. The writer returns the error.
//! - KD-ST5: the receiver bias lines with three or more frequencies. The engine has a
//!   GLONASS receiver bias for the first two frequencies only. RTKLIB-EX writes one line
//!   for each frequency, so the third line holds the phase bias of satellite G01 under the
//!   name of a receiver bias. The writer writes the lines of the two biases only.

use std::fmt::Write as _;
use std::io::Write;

use rtklib2_core::coord::{EcefVector, Geodetic, ecef_to_enu, ecef_to_geodetic};
use rtklib2_core::rtk::{
    AmbiguityUse, FrequencyStatus, GlonassAmbiguity, Rtk, RtkIonosphere, RtkStates, RtkTroposphere,
    SatelliteStatus,
};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::spp::{Solution, SppSatellite};
use rtklib2_core::time::Time;

use crate::Error;
use crate::pos::week_for_text;

/// Decimals of the time of week of every line.
const TOW_DECIMALS: usize = 3;

/// Nanoseconds in one second.
const NANOSECONDS_PER_SECOND: f64 = 1e9;

/// The systems whose clock offset the clock line holds, in the order of its fields.
const CLOCK_SYSTEMS: [System; 5] = [
    System::Glonass,
    System::Galileo,
    System::BeiDou,
    System::Navic,
    System::Qzss,
];

/// How much a status file holds.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusLevel {
    /// The states: position, velocity, clocks and atmosphere (RTKLIB-EX level `state`).
    State,
    /// The states, and one line for each satellite and frequency (RTKLIB-EX level
    /// `residual`).
    Residual,
}

/// The number of a held ambiguity in a satellite line (RTKLIB-EX value).
const HELD_AMBIGUITY: u8 = 3;

/// Writes the lines of a solution status file.
pub struct StatusWriter<W: Write> {
    output: W,
    level: StatusLevel,
    /// The text of one epoch; its memory is used again.
    text: String,
}

/// The first fields of every line except `$SAT`: GPS week, time of week (s) and the
/// status number of the solution.
#[derive(Clone, Copy)]
struct Stamp {
    week: i64,
    tow: f64,
    status: u8,
}

impl<W: Write> StatusWriter<W> {
    /// A writer of the given level into `output`.
    pub fn new(output: W, level: StatusLevel) -> StatusWriter<W> {
        StatusWriter {
            output,
            level,
            text: String::new(),
        }
    }

    /// Writes the lines of one epoch. `solution` is the `Ok` value of the last
    /// [`Rtk::solve`] of `rtk`; call this before the next `solve`.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the output does not take the text. The text of the epoch goes to
    /// the output in one `write_all` call.
    pub fn write_rtk(&mut self, solution: &Solution, rtk: &Rtk) -> Result<(), Error> {
        self.text.clear();
        let stamp = stamp_of(solution.time, solution.status.q());
        let states = rtk.states();
        let fixed = rtk.fixed_states();
        position_line(
            &mut self.text,
            stamp,
            position_of(Some(&states)),
            position_of(fixed.as_ref()),
        );
        // The RTK filter has the velocity only with dynamics. Without it the velocity is
        // that of the single point step, and the other nine fields are zero.
        let motion = if rtk.options().dynamics {
            let frame = ecef_to_geodetic(&solution.position);
            let turned = |block: Option<[f64; 3]>| local(&frame, block);
            let fixed_velocity = fixed.as_ref().and_then(|states| states.velocity);
            let fixed_acceleration = fixed.as_ref().and_then(|states| states.acceleration);
            [
                turned(states.velocity),
                turned(states.acceleration),
                turned(fixed_velocity),
                turned(fixed_acceleration),
            ]
        } else {
            doppler_motion(solution)
        };
        velocity_line(&mut self.text, stamp, motion);
        solution_clock_line(&mut self.text, stamp, solution);
        let views = rtk.satellites();
        if rtk.options().ionosphere == RtkIonosphere::Estimate {
            for view in views.iter().filter(|view| view.spp_valid) {
                ionosphere_line(&mut self.text, stamp, view);
            }
        }
        if rtk.options().troposphere != RtkTroposphere::Model {
            for (index, number) in [(0, 1), (1, 2)] {
                let delay = zenith_delay(Some(&states), index);
                let fixed_delay = zenith_delay(fixed.as_ref(), index);
                troposphere_line(&mut self.text, stamp, number, delay, fixed_delay);
            }
        }
        if rtk.options().ambiguity.glonass == GlonassAmbiguity::AutoCalibration {
            let frequencies = match rtk.options().ionosphere {
                RtkIonosphere::IonoFree => 1,
                _ => rtk.options().frequencies,
            };
            let fixed_bias = fixed
                .as_ref()
                .map_or([None; 2], |states| states.glonass_bias);
            receiver_bias_lines(
                &mut self.text,
                stamp,
                frequencies,
                states.glonass_bias,
                fixed_bias,
            );
        }
        if self.level == StatusLevel::Residual {
            for view in views.iter().filter(|view| view.spp_valid) {
                for (number, status) in (1..).zip(&view.frequencies) {
                    let row = satellite_row(view, number, status);
                    satellite_line(&mut self.text, stamp.week, stamp.tow, &row);
                }
            }
        }
        self.output.write_all(self.text.as_bytes())?;
        Ok(())
    }

    /// Writes the lines of one epoch of single point positioning. `solution` and
    /// `satellites` are the `Ok` value of
    /// [`Spp::solve_with_satellites`](rtklib2_core::spp::Spp::solve_with_satellites). With
    /// [`StatusLevel::Residual`] each used entry has one line, in the order of
    /// [`Satellite`].
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the output does not take the text. The text of the epoch goes to
    /// the output in one `write_all` call.
    pub fn write_single(
        &mut self,
        solution: &Solution,
        satellites: &[SppSatellite],
    ) -> Result<(), Error> {
        self.text.clear();
        let stamp = stamp_of(solution.time, solution.status.q());
        let position = solution.position.into_array();
        position_line(&mut self.text, stamp, position, [0.0; 3]);
        velocity_line(&mut self.text, stamp, doppler_motion(solution));
        solution_clock_line(&mut self.text, stamp, solution);
        if self.level == StatusLevel::Residual {
            let mut used: Vec<_> = satellites.iter().filter(|entry| entry.used).collect();
            used.sort_by_key(|entry| entry.satellite);
            for entry in used {
                satellite_line(&mut self.text, stamp.week, stamp.tow, &single_row(entry));
            }
        }
        self.output.write_all(self.text.as_bytes())?;
        Ok(())
    }

    /// Returns the output.
    pub fn into_inner(self) -> W {
        self.output
    }
}

/// The first fields of the lines of a solution at `time` (GPST), by the week rule of the
/// solution file (KD-ST1).
fn stamp_of(time: Time, status: u8) -> Stamp {
    let (week, tow) = week_for_text(time, TOW_DECIMALS);
    Stamp { week, tow, status }
}

/// The position of `states` (ECEF, m), zero without it.
fn position_of(states: Option<&RtkStates>) -> [f64; 3] {
    states
        .and_then(|states| states.position)
        .map_or([0.0; 3], |position| position.into_array())
}

/// The zenith delay of receiver `index` (0 rover, 1 base) in `states` (m), zero without it.
fn zenith_delay(states: Option<&RtkStates>, index: usize) -> f64 {
    states
        .and_then(|states| states.troposphere[index])
        .map_or(0.0, |troposphere| troposphere[0])
}

/// The line `$ION` of one satellite: azimuth and elevation (deg), then the vertical
/// ionosphere delay at L1 of the float states and of the fixed states (m).
fn ionosphere_line(text: &mut String, stamp: Stamp, view: &SatelliteStatus) {
    let delays = [view.ionosphere, view.fixed_ionosphere];
    let look = [view.azimuth, view.elevation];
    delay_line(text, stamp, view.satellite, look, delays);
}

/// The text of a `$ION` line from plain values.
fn delay_line(
    text: &mut String,
    stamp: Stamp,
    satellite: Satellite,
    look: [Option<f64>; 2],
    delays: [Option<f64>; 2],
) {
    let Stamp { week, tow, status } = stamp;
    let [azimuth, elevation] = look.map(|angle| angle.unwrap_or(0.0).to_degrees());
    let [delay, fixed] = delays.map(|delay| delay.unwrap_or(0.0));
    let _ = writeln!(
        text,
        "$ION,{week},{tow:.3},{status},{satellite},{azimuth:.1},{elevation:.1},\
         {delay:.4},{fixed:.4}"
    );
}

/// The line `$TROP` of receiver `number` (1 rover, 2 base): the zenith delay of the float
/// states and of the fixed states (m).
fn troposphere_line(text: &mut String, stamp: Stamp, number: u8, delay: f64, fixed: f64) {
    let Stamp { week, tow, status } = stamp;
    let _ = writeln!(
        text,
        "$TROP,{week},{tow:.3},{status},{number},{delay:.4},{fixed:.4}"
    );
}

/// The lines `$HWBIAS` of a run with `frequencies` frequencies: the GLONASS receiver bias of
/// the float states and of the fixed states (m for each step of the channel number), at most
/// one line for each bias of the engine (KD-ST5).
fn receiver_bias_lines(
    text: &mut String,
    stamp: Stamp,
    frequencies: usize,
    float: [Option<f64>; 2],
    fixed: [Option<f64>; 2],
) {
    let Stamp { week, tow, status } = stamp;
    for (number, (float, fixed)) in (1..).zip(float.into_iter().zip(fixed).take(frequencies)) {
        let [float, fixed] = [float, fixed].map(|bias| bias.unwrap_or(0.0));
        let _ = writeln!(
            text,
            "$HWBIAS,{week},{tow:.3},{status},{number},{float:.4},{fixed:.4}"
        );
    }
}

/// The values of one `$SAT` line; `None` is a value that the engine does not hold.
struct SatelliteRow {
    satellite: Satellite,
    /// The frequency, from 1.
    frequency: usize,
    /// Azimuth and elevation (rad).
    look: [Option<f64>; 2],
    /// Code and phase residual (m).
    residuals: [Option<f64>; 2],
    valid: bool,
    /// Signal strength of the rover (dB-Hz).
    snr: Option<f64>,
    /// The number of the last integer search: 0 not used, 1 left out, 2 used, 3 held.
    ambiguity: u8,
    slip: u8,
    lock: i32,
    outage: u32,
    slips: u32,
    rejects: u32,
    /// Phase bias (cycles; m with the ionosphere-free combination) and its variance.
    bias: [Option<f64>; 2],
    /// Inter-channel bias of the satellite (cycles).
    channel_bias: Option<f64>,
}

/// The row of frequency `frequency` (from 1) of a satellite.
fn satellite_row(
    view: &SatelliteStatus,
    frequency: usize,
    status: &FrequencyStatus,
) -> SatelliteRow {
    let ambiguity = match status.ambiguity {
        AmbiguityUse::NotUsed => 0,
        AmbiguityUse::LeftOut => 1,
        AmbiguityUse::Used => 2,
        _ => HELD_AMBIGUITY,
    };
    SatelliteRow {
        satellite: view.satellite,
        frequency,
        look: [view.azimuth, view.elevation],
        residuals: [status.code_residual, status.phase_residual],
        valid: status.valid,
        snr: status.snr_rover,
        ambiguity,
        slip: status.slip,
        lock: status.lock,
        outage: status.outage,
        slips: status.slip_count,
        rejects: status.reject_count,
        bias: [status.bias, status.bias_variance],
        channel_bias: status.channel_bias,
    }
}

/// The row of a used satellite of single point positioning: the values of the RTK engine
/// are 0.
fn single_row(entry: &SppSatellite) -> SatelliteRow {
    SatelliteRow {
        satellite: entry.satellite,
        frequency: 1,
        look: [entry.azimuth, entry.elevation],
        residuals: [entry.residual, None],
        valid: false,
        snr: entry.snr,
        ambiguity: 0,
        slip: 0,
        lock: 0,
        outage: 0,
        slips: 0,
        rejects: 0,
        bias: [None, None],
        channel_bias: None,
    }
}

/// The line `$SAT`. The last field is the inter-channel bias of the satellite.
fn satellite_line(text: &mut String, week: i64, tow: f64, row: &SatelliteRow) {
    let SatelliteRow {
        satellite,
        frequency,
        valid,
        ambiguity,
        slip,
        lock,
        outage,
        slips,
        rejects,
        ..
    } = *row;
    let [azimuth, elevation] = row.look.map(|angle| angle.unwrap_or(0.0).to_degrees());
    let [code, phase] = row.residuals.map(|residual| residual.unwrap_or(0.0));
    let snr = row.snr.unwrap_or(0.0);
    let [bias, variance] = row.bias.map(|value| value.unwrap_or(0.0));
    let valid = u8::from(valid);
    let channel_bias = row.channel_bias.unwrap_or(0.0);
    let _ = writeln!(
        text,
        "$SAT,{week},{tow:.3},{satellite},{frequency},{azimuth:.1},{elevation:.1},\
         {code:.4},{phase:.4},{valid},{snr:.0},{ambiguity},{slip},{lock},{outage},{slips},\
         {rejects},{bias:.2},{variance:.6},{channel_bias:.5}"
    );
}

/// An ECEF vector as east, north, up at `frame`; zero without the vector.
fn local(frame: &Geodetic, ecef: Option<[f64; 3]>) -> [f64; 3] {
    let ecef = EcefVector::from_raw(ecef.unwrap_or([0.0; 3]));
    ecef_to_enu(frame, &ecef).into_array()
}

/// The motion of a line `$VELACC` from the velocity of the solution, which comes from the
/// Doppler measurements: the other nine fields are zero.
fn doppler_motion(solution: &Solution) -> [[f64; 3]; 4] {
    let frame = ecef_to_geodetic(&solution.position);
    let velocity = solution.velocity.map(|velocity| velocity.ecef);
    [local(&frame, velocity), [0.0; 3], [0.0; 3], [0.0; 3]]
}

/// The line `$CLK` of the receiver clock values of `solution`.
fn solution_clock_line(text: &mut String, stamp: Stamp, solution: &Solution) {
    let offsets = clock_offsets(|system| {
        let entry = solution
            .time_offsets
            .iter()
            .find(|entry| entry.system == system);
        entry.map(|entry| entry.offset)
    });
    clock_line(text, stamp, solution.clock_bias, offsets);
}

/// The line `$POS`: the position of the float states and of the fixed states (ECEF, m).
fn position_line(text: &mut String, stamp: Stamp, float: [f64; 3], fixed: [f64; 3]) {
    let Stamp { week, tow, status } = stamp;
    let ([x, y, z], [fx, fy, fz]) = (float, fixed);
    // writing into a `String` cannot fail
    let _ = writeln!(
        text,
        "$POS,{week},{tow:.3},{status},{x:.4},{y:.4},{z:.4},{fx:.4},{fy:.4},{fz:.4}"
    );
}

/// The line `$VELACC`: velocity (m/s) and acceleration (m/s^2) as east, north, up, of the
/// float states, then of the fixed states.
fn velocity_line(text: &mut String, stamp: Stamp, motion: [[f64; 3]; 4]) {
    let Stamp { week, tow, status } = stamp;
    let [[ve, vn, vu], [ae, an, au], [fe, f_n, fu], [ge, gn, gu]] = motion;
    let _ = writeln!(
        text,
        "$VELACC,{week},{tow:.3},{status},{ve:.4},{vn:.4},{vu:.4},{ae:.5},{an:.5},{au:.5},\
         {fe:.4},{f_n:.4},{fu:.4},{ge:.5},{gn:.5},{gu:.5}"
    );
}

/// The clock offset (s) of each system of [`CLOCK_SYSTEMS`]. A system without a used
/// satellite has no offset in the solution and prints 0 (KD-ST2).
fn clock_offsets(offset_of: impl Fn(System) -> Option<f64>) -> [f64; 5] {
    CLOCK_SYSTEMS.map(|system| offset_of(system).unwrap_or(0.0))
}

/// The line `$CLK`: the constant 1 (the receiver), the receiver clock bias and the offsets
/// of [`CLOCK_SYSTEMS`] (ns).
fn clock_line(text: &mut String, stamp: Stamp, bias: f64, offsets: [f64; 5]) {
    let Stamp { week, tow, status } = stamp;
    let bias = bias * NANOSECONDS_PER_SECOND;
    let [r, e, c, i, j] = offsets.map(|offset| offset * NANOSECONDS_PER_SECOND);
    let _ = writeln!(
        text,
        "$CLK,{week},{tow:.3},{status},1,{bias:.3},{r:.3},{e:.3},{c:.3},{i:.3},{j:.3}"
    );
}

#[cfg(test)]
mod tests;
