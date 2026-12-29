// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! One epoch of the RTK engine: float solution and integer search.
//!
//! The functions here work on the private parts of [`Rtk`]. The order of the steps is the
//! order of RTKLIB-EX. The solution that RTKLIB-EX keeps between the epochs is a private
//! copy of the fields that the engine writes ([`SolutionCopy`]): the single point
//! position writes some of them, the relative positioning writes the others, and a later
//! epoch reads what an earlier one left (for example the start position of the single point
//! position and the time difference `tt`).
//!
//! The time interpolation of the base residuals (module `interpolation`) is part of the
//! engine. The baseline length constraint is a row of each pass of the double
//! differences, and its post-fit test is in [`post_fit_test`].
//!
//! The integer search (module `ambiguity`) runs after a float solution; its fixed values
//! are those of this epoch only. With the mode fix-and-hold the integers then go back into
//! the filter after enough fixed epochs in a row.
//!
//! A static start is static until enough epochs in a row are fixed, and static again after
//! a long time without rover data.
//!
//! Not part of this engine: the status output, the moving base and the single and PPP
//! modes.

use super::ambiguity::{self, AmbiguityMode, Fixed, Search};
use super::filter;
use super::interpolation::{BaseInterpolation, interpolate_base};
use super::residuals::{
    BASELINE_REFERENCE_VARIANCE, DoubleDifferenceInput, common_satellites,
    double_difference_covariance, double_differences, nonzero, zero_difference,
};
use super::slip::{LLI_SLIP, save_phases, state_frequencies, track_for};
use super::state::{MAX_FREQUENCIES, ObsRecord, SatTrack, StateKey, States};
use super::update::{POSITION_STATES, TimeUpdate, position, restart_static_states, update_states};
use super::{
    BaselineResidual, DoubleDifference, DoubleDifferencePass, Receiver, ResidualKind, Rtk,
    RtkEvent, RtkMode, RtkOptions,
};
use crate::coord::EcefPosition;
use crate::ephemeris::{EphemerisSource, Navigation, SatState};
use crate::error::Error;
use crate::geometry::sqrt_or_zero;
use crate::obs::{CodeSelection, ObsEpoch, SatObs};
use crate::sat::{Satellite, System};
use crate::spp::{Solution, SolutionStatus, TimeOffset, Velocity};
use crate::time::Time;
use alloc::vec::Vec;
use core::array;

/// The threshold of the post-fit residual test. RTKLIB-EX value.
const POST_FIT_THRESHOLD: f64 = 4.0;
/// The single point position is skipped when the variance of the first position state is
/// not 0.0 and not above this value (a negative variance, or NaN, or between 0.0 and the
/// value). RTKLIB-EX value.
const STD_PREC_VAR_THRESH: f64 = 0.0;
/// The least number of double differences of an iteration. The baseline length row does not
/// count (KD-RK12 of the module documentation of `rtklib2_core::rtk`; RTKLIB-EX counts it).
/// The least number is an RTKLIB-EX value.
const MIN_DOUBLE_DIFFERENCES: usize = 4;
/// The least number of satellites with a valid phase for a `Float` solution; below it the
/// status is `Dgps`. RTKLIB-EX value.
const MIN_VALID_SATELLITES: usize = 4;
/// A time since the last epoch above this (s) leads a static start back to its static phase.
/// RTKLIB-EX value.
const STATIC_START_GAP: f64 = 300.0;
/// The index of the first velocity state.
const VELOCITY_STATE: usize = POSITION_STATES;
/// The element `yz` of the position block.
const POSITION_YZ: (usize, usize) = (1, 2);
/// The element `yz` of the velocity block.
const VELOCITY_YZ: (usize, usize) = (2, 1);

/// Which code wrote the velocity part of the solution last. It is written in three places:
/// the single point position (zeros), the velocity estimate and the relative positioning
/// (the filter velocity).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum VelocityWriter {
    /// Nothing wrote it yet: it holds 0 from the start; there is no velocity.
    #[default]
    Nothing,
    /// The single point position wrote zeros: there is no velocity.
    Zero,
    /// The velocity estimate wrote this velocity.
    SinglePoint(Velocity),
    /// The relative positioning wrote the filter velocity and its covariance.
    Filter,
}

/// The fields of the solution that the engine writes or reads. `None` for `time` is the
/// time 0 of the start, and `None` for `status` is no solution. The covariances are `f64`
/// (known difference K10 of `rtklib2_core::spp`); RTKLIB-EX stores single precision. The
/// age is `f32`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct SolutionCopy {
    /// The time.
    time: Option<Time>,
    /// The position and the velocity (ECEF).
    rr: [f64; 6],
    /// The position covariance.
    covariance: [[f64; 3]; 3],
    /// The velocity covariance.
    velocity_covariance: [[f64; 3]; 3],
    /// Which code wrote the velocity and its covariance last.
    writer: VelocityWriter,
    /// The receiver clock bias.
    clock_bias: f64,
    /// The clock offsets of the other systems.
    time_offsets: Vec<TimeOffset>,
    /// The number of satellites.
    ns: usize,
    /// The age of the solution (s), an `f32`.
    age: f32,
    /// The ratio of the integer search, `None` when no ratio test ran.
    ratio: Option<f32>,
    /// The status.
    status: Option<SolutionStatus>,
    /// The satellite that RAIM left out in this epoch. `None` when RAIM did not run, when the
    /// single point position failed, and when it was skipped (a port-only field: C has no such
    /// value).
    raim_excluded: Option<Satellite>,
}

impl SolutionCopy {
    /// Whether every float of the copy is finite (known difference D20 of
    /// `rtklib2_core::rtk`).
    fn is_finite(&self) -> bool {
        let velocity = match &self.writer {
            VelocityWriter::SinglePoint(v) => {
                v.ecef
                    .iter()
                    .chain(v.covariance.iter().flatten())
                    .all(|x| x.is_finite())
                    && v.clock_drift.is_none_or(f64::is_finite)
            }
            _ => true,
        };
        self.time.is_none_or(|t| t.frac().is_finite())
            && self.rr.iter().all(|v| v.is_finite())
            && self
                .covariance
                .iter()
                .chain(&self.velocity_covariance)
                .flatten()
                .all(|v| v.is_finite())
            && velocity
            && self.clock_bias.is_finite()
            && self.time_offsets.iter().all(|o| o.offset.is_finite())
            && self.age.is_finite()
            && self.ratio.is_none_or(f32::is_finite)
    }

    /// The solution of the epoch: `Some` exactly when there is a status (RTKLIB-EX prints a
    /// line exactly then). The status is `None` only after a failed step.
    fn to_solution(&self) -> Option<Solution> {
        let status = self.status?;
        let time = self.time?;
        let velocity = match self.writer {
            VelocityWriter::Nothing | VelocityWriter::Zero => None,
            VelocityWriter::SinglePoint(velocity) => Some(velocity),
            VelocityWriter::Filter => Some(Velocity {
                ecef: [self.rr[3], self.rr[4], self.rr[5]],
                covariance: self.velocity_covariance,
                clock_drift: None,
            }),
        };
        Some(Solution {
            time,
            position: EcefPosition::from_raw([self.rr[0], self.rr[1], self.rr[2]]),
            covariance: self.covariance,
            clock_bias: self.clock_bias,
            time_offsets: self.time_offsets.clone(),
            status,
            satellites: self.ns,
            age: Some(f64::from(self.age)),
            ratio: self.ratio.map(f64::from),
            raim_excluded: self.raim_excluded,
            velocity,
        })
    }
}

/// A copy of the epoch for the engine: the records of the systems of `systems` only, without
/// the `excluded` satellites, sorted by satellite, one record for each satellite. RTKLIB-EX
/// drops these records too, and sorts by time, receiver and satellite, and drops a record
/// that equals the one before in these three. Its sort does not keep the order of equal
/// records, so it keeps one of two records of a satellite without a fixed rule; the port
/// keeps the first (known difference K19 of the module documentation of
/// `rtklib2_formats::rinex::read_obs`).
fn prepare(epoch: &ObsEpoch, systems: &[System], excluded: &[Satellite]) -> ObsEpoch {
    let mut satellites: Vec<SatObs> = epoch
        .satellites
        .iter()
        .filter(|sat| {
            systems.contains(&sat.satellite.system()) && !excluded.contains(&sat.satellite)
        })
        .cloned()
        .collect();
    satellites.sort_by_key(|sat| sat.satellite);
    satellites.dedup_by_key(|sat| sat.satellite);
    ObsEpoch {
        time: epoch.time,
        satellites,
        code_selection: epoch.code_selection,
    }
}

/// The records of an epoch in the slot layout of RTKLIB-EX. The decoder code comes from its
/// source record, independently of pseudorange presence. RINEX/header and explicit best mode
/// keep code-from-pseudorange semantics.
fn records(epoch: &ObsEpoch, receiver: Receiver) -> Vec<ObsRecord> {
    let selection = epoch.code_selection.as_ref();
    epoch
        .satellites
        .iter()
        .map(|sat| ObsRecord {
            satellite: sat.satellite,
            receiver,
            time: epoch.time,
            code: array::from_fn(|f| sat.positioning_code(f, selection)),
            phase: array::from_fn(|f| sat.phase(f, selection).map(|(_, value)| value)),
            pseudorange: array::from_fn(|f| sat.pseudorange(f, selection).map(|(_, value)| value)),
            doppler: array::from_fn(|f| sat.doppler(f, selection).map(|(_, value)| value as f32)),
            snr: array::from_fn(|f| sat.snr(f, selection).map(|(_, value)| value as f32)),
            pseudorange_std: array::from_fn(|f| {
                sat.pseudorange_std(f, selection)
                    .map_or(0.0, |(_, value)| value as f32)
            }),
            phase_std: array::from_fn(|f| {
                sat.phase_std(f, selection)
                    .map_or(0.0, |(_, value)| value as f32)
            }),
            lli: array::from_fn(|f| sat.lli(f, selection)),
        })
        .collect()
}

/// The satellite states of the records of an epoch. The record of the ephemeris is chosen
/// with `selection_time`, the time of the first rover observation, the transmission time
/// comes from the first pseudorange of the record.
pub(super) fn satellite_states(
    epoch: &ObsEpoch,
    selection_time: Time,
    nav: &Navigation,
    source: EphemerisSource,
) -> Vec<Option<SatState>> {
    let selection = epoch.code_selection.as_ref();
    epoch
        .satellites
        .iter()
        .map(|sat| {
            sat.transmission_pseudorange(selection)
                .and_then(|pseudorange| {
                    let satellite = sat.satellite;
                    let time = epoch.time;
                    nav.satellite_state_from(source, satellite, selection_time, time, pseudorange)
                })
        })
        .collect()
}

// The record check reads every pseudorange slot below `MAX_FREQUENCIES`, and the transmission
// pseudorange is one of the slots below `CodeSelection::FREQUENCY_INDEXES`, so the first must
// not be smaller than the second.
const _: () = assert!(MAX_FREQUENCIES >= CodeSelection::FREQUENCY_INDEXES);

/// One epoch. See [`Rtk::solve`] for the rules of the
/// result.
pub(super) fn solve(
    rtk: &mut Rtk,
    rover: &ObsEpoch,
    base: &ObsEpoch,
    base_position: &EcefPosition,
    nav: &Navigation,
) -> Result<Solution, Error> {
    rtk.events.clear();
    rtk.double_differences.clear();
    rtk.baseline_residuals.clear();
    rtk.attempts.clear();
    rtk.processed = None;
    // an epoch without records is skipped (known difference D15)
    let excluded = &rtk.options.excluded_satellites;
    let rover = prepare(rover, &rtk.options.systems, excluded);
    if rover.satellites.is_empty() {
        return Err(Error::NoObservations);
    }
    let base = prepare(base, &rtk.options.systems, excluded);
    let mut obs = records(&rover, Receiver::Rover);
    let rover_count = obs.len();
    obs.extend(records(&base, Receiver::Base));
    // known difference D20 of `rtklib2_core::rtk`: a value that is not finite is refused
    // first. This check reads each value that a step reads from the two epochs: the slots of
    // the records; the pseudorange of a transmission time is one of them. The base epochs that
    // the interpolation keeps are copies of `base` of their calls, so a later call reads from
    // them only values that this check has read.
    if !obs.iter().all(ObsRecord::is_finite)
        || !base_position.as_array().iter().all(|v| v.is_finite())
    {
        rtk.events.push(RtkEvent::NotFinite);
        return Err(Error::NotFinite);
    }
    let start = rtk.clone();
    let result = solve_epoch(rtk, (&rover, &base), &obs, rover_count, base_position, nav);
    if !engine_is_finite(rtk) {
        *rtk = start;
        rtk.events.push(RtkEvent::NotFinite);
        return Err(Error::NotFinite);
    }
    result
}

/// Whether every value that the engine keeps for the next call is finite (known difference D20
/// of `rtklib2_core::rtk`).
fn engine_is_finite(rtk: &Rtk) -> bool {
    rtk.states.is_finite()
        && rtk.tracks.is_finite()
        && rtk.solution.is_finite()
        && rtk.ambiguity.is_finite()
        && rtk.tt.is_finite()
}

/// The steps of one epoch after the input test of [`solve`].
fn solve_epoch(
    rtk: &mut Rtk,
    (rover, base): (&ObsEpoch, &ObsEpoch),
    obs: &[ObsRecord],
    rover_count: usize,
    base_position: &EcefPosition,
    nav: &Navigation,
) -> Result<Solution, Error> {
    let previous = rtk.solution.time;
    // the position is skipped when the variance of the first position state is neither
    // 0.0 nor above the threshold (negative or NaN); the time is the observation time.
    let variance = rtk.states.variance(StateKey::Position(0));
    let mut failure = if variance == 0.0 || variance > STD_PREC_VAR_THRESH {
        single_point(rtk, rover, base, &obs[..rover_count], nav)
    } else {
        rtk.solution.time = Some(rover.time);
        rtk.solution.raim_excluded = None;
        None
    };
    if let Some(error) = &failure {
        rtk.events.push(RtkEvent::PointPositionFailed {
            error: error.clone(),
        });
        if !rtk.options.dynamics {
            return Err(error.clone());
        }
    }
    rtk.processed = rtk.solution.time;
    if let (Some(previous), Some(time)) = (previous, rtk.solution.time) {
        rtk.tt = time - previous;
    }
    restart_static_start(rtk);
    // with a static mode in use the time update of the position keeps the position
    // (`update_position`)
    if !rtk.options.output_single {
        rtk.solution.status = None;
    }
    if base.satellites.is_empty() {
        rtk.events.push(RtkEvent::NoBaseObservations);
        failure = Some(Error::NoBaseObservations);
    } else {
        let result = relative_position(rtk, (rover, base), obs, rover_count, base_position, nav);
        if let Err(error) = result {
            failure = Some(error);
        }
    }
    debug_assert!(
        rtk.states.keys().iter().all(|key| match key {
            StateKey::Bias(_, satellite) => rtk.tracks.get(*satellite).is_some(),
            _ => true,
        }),
        "a held bias state has no track"
    );
    // A solution is given exactly when there is a status; RTKLIB-EX prints a line exactly
    // then. The status is `None` only after a failed step: `relative_position` sets it when
    // it ends well, and the other paths that end without its call have an error.
    match (rtk.solution.to_solution(), failure) {
        (Some(solution), _) => Ok(solution),
        (None, Some(error)) => Err(error),
        (None, None) => {
            debug_assert!(false, "no solution and no failed step");
            Err(Error::NoObservations)
        }
    }
}

/// Goes back to the static phase of a static start after a long time without rover data:
/// the position and, with dynamics, the velocity and acceleration start again. The number of
/// fixed epochs in a row stays, as in RTKLIB-EX.
fn restart_static_start(rtk: &mut Rtk) {
    if rtk.options.mode != RtkMode::StaticStart || rtk.tt.abs() <= STATIC_START_GAP {
        return;
    }
    rtk.mode = RtkMode::StaticStart;
    restart_static_states(&mut rtk.states, &rtk.solution.rr, rtk.options.dynamics);
    rtk.events.push(RtkEvent::StaticStartAgain { gap: rtk.tt });
}

/// The single point position of the rover, and the writes into the solution and the satellite
/// tracks. Gives the error of the position, `None` when it is valid.
fn single_point(
    rtk: &mut Rtk,
    rover: &ObsEpoch,
    base: &ObsEpoch,
    rover_records: &[ObsRecord],
    nav: &Navigation,
) -> Option<Error> {
    let Rtk {
        options,
        spp,
        tracks,
        solution,
        ..
    } = rtk;
    let start = [solution.rr[0], solution.rr[1], solution.rr[2]];
    let result = spp.solve_for_rtk(start, rover, nav);
    solution.status = None;
    solution.time = Some(result.time);
    if let Some(estimate) = &result.estimate {
        // the position at convergence, also when the validation rejects it
        let [x, y, z] = estimate.position.into_array();
        solution.rr = [x, y, z, 0.0, 0.0, 0.0];
        solution.covariance = estimate.covariance;
        solution.clock_bias = estimate.clock_bias;
        solution.time_offsets = estimate.time_offsets.clone();
        solution.ns = estimate.satellites;
        solution.age = 0.0;
        solution.ratio = None;
        solution.writer = VelocityWriter::Zero;
    }
    let mut failure = None;
    match &result.result {
        Ok(single) => {
            solution.status = Some(SolutionStatus::Single);
            solution.raim_excluded = single.raim_excluded;
            if let Some(velocity) = single.velocity {
                // the velocity estimate
                solution.rr[VELOCITY_STATE..].copy_from_slice(&velocity.ecef);
                solution.velocity_covariance = velocity.covariance;
                solution.writer = VelocityWriter::SinglePoint(velocity);
            }
        }
        Err(error) => {
            solution.raim_excluded = None;
            failure = Some(error.clone());
        }
    }
    // the tracks of every satellite of both epochs exist from now on
    for sat in rover.satellites.iter().chain(&base.satellites) {
        track_for(tracks, sat.satellite, options);
    }
    for (_, track) in tracks.iter_mut() {
        track.snr_rover[0] = 0.0;
        track.snr_base[0] = 0.0;
        track.spp_valid = false;
        track.azel = None;
        track.code_residual[0] = None;
        track.phase_residual[0] = None;
    }
    for record in rover_records {
        let track = track_for(tracks, record.satellite, options);
        track.snr_rover[0] = record.snr[0].unwrap_or(0.0);
    }
    for record in &result.records {
        let track = track_for(tracks, record.satellite, options);
        if let Some((azimuth, elevation)) = record.azel {
            track.azel = Some([azimuth, elevation]);
        }
        if record.used {
            track.spp_valid = true;
            track.code_residual[0] = nonzero(record.residual);
        }
    }
    failure
}

/// The 3 by 3 block of the covariance of the states `first` to `first + 2`: the three
/// variances, then the elements `xy`, `yz` and `zx`. `P(i, j)` is row `i`, column `j` and the
/// matrix is not bit-symmetric, so each block names its elements. Position: `xy` is `(1,0)`,
/// `yz` is `(1,2)`, `zx` is `(2,0)`. Velocity: `xy` is `(4,3)`, `yz` is `(5,4)`, `zx` is
/// `(5,3)`. `yz` is the pair `(row, column)` in the block, `(1, 2)` for the position and
/// `(2, 1)` for the velocity.
fn covariance_block(states: &States, first: usize, yz: (usize, usize)) -> [[f64; 3]; 3] {
    block_of(
        |a, b| states.covariance(StateKey::Position(first + a), StateKey::Position(first + b)),
        yz,
    )
}

/// The block of [`covariance_block`] from its elements `p(row, column)`.
fn block_of(p: impl Fn(usize, usize) -> f64, yz: (usize, usize)) -> [[f64; 3]; 3] {
    let (xy, yz, zx) = (p(1, 0), p(yz.0, yz.1), p(2, 0));
    [[p(0, 0), xy, zx], [xy, p(1, 1), yz], [zx, yz, p(2, 2)]]
}

/// The relative positioning of one epoch, float branch. Gives the error of the step that
/// ended the epoch; the status of the solution is then not changed by the step (it stays as
/// the single point position left it), except where the float solution is written after a
/// failed iteration.
///
/// With [`RtkOptions::interpolate_base`] the residuals of the base change after their zero
/// differences and before the age test: see [`interpolate_base`]. The time difference `dt` is
/// the value that the interpolation returns, else the plain difference of the two times. It
/// is the age of the solution, and it is the time difference of the clock term of the
/// variance of the double differences.
fn relative_position(
    rtk: &mut Rtk,
    (rover, base): (&ObsEpoch, &ObsEpoch),
    obs: &[ObsRecord],
    rover_count: usize,
    base_position: &EcefPosition,
    nav: &Navigation,
) -> Result<(), Error> {
    let Rtk {
        options,
        states,
        tracks,
        solution,
        tt,
        events,
        double_differences: trace,
        baseline_residuals,
        base_epochs,
        ambiguity: ambiguity_state,
        attempts,
        mode,
        ..
    } = rtk;
    let options: &RtkOptions = options;
    let nf = state_frequencies(options);
    let (rover_records, base_records) = obs.split_at(rover_count);
    for (_, track) in tracks.iter_mut() {
        track.valid = [false; MAX_FREQUENCIES];
        track.snr_rover = [0.0; MAX_FREQUENCIES];
        track.snr_base = [0.0; MAX_FREQUENCIES];
    }
    // both epochs select the ephemeris with the time of the first rover observation
    let rover_states = satellite_states(rover, rover.time, nav, options.ephemeris);
    let base_states = satellite_states(base, rover.time, nav, options.ephemeris);
    let mut base_differences = match zero_difference(
        Receiver::Base,
        base_records,
        &base_states,
        base_position,
        options,
        nav,
    ) {
        Ok(differences) => differences,
        Err(error) => {
            events.push(RtkEvent::BasePositionError);
            return Err(error);
        }
    };
    let dt = if options.interpolate_base {
        // the base residuals change in place, before the age test and the satellite selection
        interpolate_base(
            base_epochs,
            &BaseInterpolation {
                rover_time: rover.time,
                base,
                base_records,
                base_position,
                options,
                nav,
            },
            &mut base_differences,
        )
    } else {
        rover.time - base.time
    };
    solution.age = dt as f32;
    if f64::from(solution.age).abs() > options.max_age {
        let age = f64::from(solution.age);
        events.push(RtkEvent::AgeOfDifferential { age });
        return Err(Error::AgeOfDifferential { age });
    }
    let pairs = common_satellites(
        rover_records,
        base_records,
        &base_differences,
        options.elevation_mask,
    );
    if pairs.is_empty() {
        events.push(RtkEvent::NoCommonSatellite);
        return Err(Error::NoCommonSatellites);
    }
    debug_assert!(
        pairs
            .iter()
            .all(|&(u, r)| rover_records[u].satellite == base_records[r].satellite),
        "a pair has two satellites"
    );
    let rover_index: Vec<usize> = pairs.iter().map(|&(u, _)| u).collect();
    let base_index: Vec<usize> = pairs.iter().map(|&(_, r)| rover_count + r).collect();
    let fixed_enough = ambiguity_state.fixed_epochs >= options.ambiguity.min_fixed_epochs;
    let fixed_glonass_bias = fixed_enough.then(|| {
        array::from_fn(|f| {
            let value = ambiguity_state.value(StateKey::GlonassBias(f));
            (
                value.unwrap_or(0.0),
                ambiguity_state.fixed_glonass_variance[f],
            )
        })
    });
    update_states(
        states,
        tracks,
        &TimeUpdate {
            tt: *tt,
            solution: &solution.rr,
            mode: *mode,
            base_position,
            obs,
            rover: &rover_index,
            base: &base_index,
            nav,
            options,
            fixed_glonass_bias,
        },
        events,
    );
    for &(u, r) in &pairs {
        let track = track_for(tracks, rover_records[u].satellite, options);
        for f in 0..nf {
            track.snr_rover[f] = rover_records[u].snr[f].unwrap_or(0.0);
            track.snr_base[f] = base_records[r].snr[f].unwrap_or(0.0);
        }
    }
    // The solution time: `solve` sets it before this function in both branches (the single
    // point position, or the observation time). The rover time is the fallback of an unset
    // time; it cannot be reached.
    let solution_time = solution.time.unwrap_or(rover.time);
    let mut xp = states.clone();
    // the integer search runs only after a float solution, so never in the `Dgps` mode
    let mut stat = Some(match *mode {
        RtkMode::Dgps => SolutionStatus::Dgps,
        _ => SolutionStatus::Float,
    });
    let mut failure = None;
    for iteration in 0..options.iterations {
        let rover_differences = match zero_difference(
            Receiver::Rover,
            rover_records,
            &rover_states,
            &EcefPosition::from_raw(position(&xp)),
            options,
            nav,
        ) {
            Ok(differences) => differences,
            Err(error) => {
                events.push(RtkEvent::RoverPositionError);
                failure = Some(error);
                stat = None;
                break;
            }
        };
        let dd = double_differences(
            &DoubleDifferenceInput {
                records: rover_records,
                base_records,
                rover: &rover_differences,
                base: &base_differences,
                pairs: &pairs,
                states: &xp,
                base_position,
                time: solution_time,
                dt,
                options,
                nav,
            },
            tracks,
            events,
            DoubleDifferencePass::Iteration(iteration),
        );
        trace.extend(dd.trace);
        baseline_residuals.extend(dd.baseline);
        // KD-RK12 of the module documentation of `rtklib2_core::rtk`: the row of the baseline
        // constraint is not a double difference
        let count = dd
            .rows
            .len()
            .saturating_sub(usize::from(dd.baseline.is_some()));
        if count < MIN_DOUBLE_DIFFERENCES {
            events.push(RtkEvent::TooFewDoubleDifferences { count });
            failure = Some(Error::TooFewDoubleDifferences { count });
            stat = None;
            break;
        }
        let r = double_difference_covariance(
            &dd.group_sizes,
            &dd.reference_variances,
            &dd.satellite_variances,
        );
        if let Err(error) = filter::update(&mut xp, &dd.rows, &r) {
            events.push(RtkEvent::FilterError);
            failure = Some(error);
            stat = None;
            break;
        }
    }
    // the zero differences again, with the updated position
    let post_fit = stat.and_then(|_| {
        zero_difference(
            Receiver::Rover,
            rover_records,
            &rover_states,
            &EcefPosition::from_raw(position(&xp)),
            options,
            nav,
        )
        .ok()
    });
    if let Some(rover_differences) = post_fit {
        let dd = double_differences(
            &DoubleDifferenceInput {
                records: rover_records,
                base_records,
                rover: &rover_differences,
                base: &base_differences,
                pairs: &pairs,
                states: &xp,
                base_position,
                time: solution_time,
                dt,
                options,
                nav,
            },
            tracks,
            events,
            DoubleDifferencePass::PostFit,
        );
        post_fit_test(&dd.trace, dd.baseline.as_ref(), events);
        trace.extend(dd.trace);
        baseline_residuals.extend(dd.baseline);
        // the post-fit test only adds events, so the status cannot become a failure here
        *states = xp;
        solution.ns = 0;
        for &(u, _) in &pairs {
            let track = track_for(tracks, rover_records[u].satellite, options);
            for f in 0..nf {
                if !track.valid[f] {
                    continue;
                }
                track.outage[f] = 0;
                if f == 0 {
                    solution.ns += 1;
                }
            }
        }
        if solution.ns < MIN_VALID_SATELLITES {
            stat = Some(SolutionStatus::Dgps);
        }
    }
    // the float solution, also when `stat` is `None`
    solution.rr[..POSITION_STATES].copy_from_slice(&position(states));
    solution.covariance = covariance_block(states, 0, POSITION_YZ);
    if options.dynamics {
        for (i, out) in solution.rr[VELOCITY_STATE..].iter_mut().enumerate() {
            *out = states.value(StateKey::Position(VELOCITY_STATE + i));
        }
        solution.velocity_covariance = covariance_block(states, VELOCITY_STATE, VELOCITY_YZ);
        solution.writer = VelocityWriter::Filter;
    }
    // the integer search, only after a float solution
    let mut fixed = None;
    if stat == Some(SolutionStatus::Float) {
        let common: Vec<Satellite> = pairs
            .iter()
            .map(|&(u, _)| rover_records[u].satellite)
            .collect();
        let resolution = ambiguity::resolve(&mut Search {
            options,
            states,
            tracks,
            satellites: &common,
            state: ambiguity_state,
            events,
            attempts,
        });
        solution.ratio = resolution.ratio;
        fixed = resolution.fixed;
    }
    // the residuals with the fixed values, then the fixed solution
    let fixed_pass = fixed.and_then(|fixed| {
        let float = replace_values(states, &ambiguity_state.fixed, &fixed.biases);
        let rover_differences = zero_difference(
            Receiver::Rover,
            rover_records,
            &rover_states,
            &EcefPosition::from_raw(position(states)),
            options,
            nav,
        )
        .ok();
        let done = rover_differences.map(|rover_differences| {
            let dd = double_differences(
                &DoubleDifferenceInput {
                    records: rover_records,
                    base_records,
                    rover: &rover_differences,
                    base: &base_differences,
                    pairs: &pairs,
                    states,
                    base_position,
                    time: solution_time,
                    dt,
                    options,
                    nav,
                },
                tracks,
                events,
                DoubleDifferencePass::Fixed,
            );
            post_fit_test(&dd.trace, dd.baseline.as_ref(), events);
            trace.extend(dd.trace);
            baseline_residuals.extend(dd.baseline);
        });
        for (key, value) in float {
            states.set_value(key, value);
        }
        done.map(|()| fixed)
    });
    ambiguity_state.count_epoch(fixed_pass.is_some());
    let fixed_epochs = ambiguity_state.fixed_epochs;
    let enough = fixed_pass.is_some() && fixed_epochs >= options.ambiguity.min_fixed_epochs;
    if let Some(fixed) = fixed_pass {
        // the fixed solution first: it reads the covariance of before the hold
        write_fixed(solution, states, ambiguity_state, &fixed, options.dynamics);
        stat = Some(SolutionStatus::Fix);
        if enough && options.ambiguity.mode == AmbiguityMode::FixAndHold {
            ambiguity::hold(
                options,
                states,
                tracks,
                &fixed.biases,
                ambiguity_state,
                events,
            );
        }
    }
    // a static start ends with enough fixed epochs in a row
    if enough && *mode == RtkMode::StaticStart {
        *mode = RtkMode::Kinematic;
        events.push(RtkEvent::StaticStartFinished { fixed_epochs });
    }
    // save the phases (KD-RK6 of the module documentation of `rtklib2_core::rtk`)
    save_phases(tracks, obs, options);
    for (_, track) in tracks.iter_mut() {
        for f in 0..nf {
            if track.slip[f] & LLI_SLIP != 0 {
                track.slip_count[f] = track.slip_count[f].wrapping_add(1);
            }
        }
        count_locks(track, nf, ambiguity_state.fixed_epochs);
    }
    if let Some(stat) = stat {
        solution.status = Some(stat);
    }
    failure.map_or(Ok(()), Err)
}

/// The lock counts of the first `frequencies` frequencies of a satellite after an epoch: a
/// negative count grows for a valid phase; a count of 0 or more grows only when the epoch is
/// fixed (`fixed_epochs` above 0) and the search used the satellite and frequency, held or
/// not.
fn count_locks(track: &mut SatTrack, frequencies: usize, fixed_epochs: u32) {
    for f in 0..frequencies {
        let used = fixed_epochs > 0 && track.fix[f] >= ambiguity::USED;
        if track.valid[f] && (track.lock[f] < 0 || used) {
            track.lock[f] = track.lock[f].saturating_add(1);
        }
    }
}

/// Writes the fixed biases and states into the float states and gives back the float
/// values; keys that are not held stay as they are.
fn replace_values(
    states: &mut States,
    fixed: &[(StateKey, f64)],
    biases: &[(StateKey, f64)],
) -> Vec<(StateKey, f64)> {
    let changes = fixed.iter().chain(biases);
    let float = changes
        .clone()
        .map(|&(key, _)| (key, states.value(key)))
        .collect();
    for &(key, value) in changes {
        states.set_value(key, value);
    }
    float
}

/// Writes the position, its covariance and, with dynamics, the velocity of the fixed states
/// into the solution.
fn write_fixed(
    solution: &mut SolutionCopy,
    states: &States,
    state: &ambiguity::AmbiguityState,
    fixed: &Fixed,
    dynamics: bool,
) {
    let value = |i: usize| state.value(StateKey::Position(i)).unwrap_or(0.0);
    let block = |first: usize, yz| {
        block_of(
            |a, b| {
                let (a, b) = (StateKey::Position(first + a), StateKey::Position(first + b));
                fixed.covariance(states, a, b)
            },
            yz,
        )
    };
    let count = if dynamics {
        solution.rr.len()
    } else {
        POSITION_STATES
    };
    for (i, out) in solution.rr.iter_mut().take(count).enumerate() {
        *out = value(i);
    }
    solution.covariance = block(0, POSITION_YZ);
    if dynamics {
        solution.velocity_covariance = block(VELOCITY_STATE, VELOCITY_YZ);
        solution.writer = VelocityWriter::Filter;
    }
}

/// The post-fit residual test: for each row whose squared residual is above the squared
/// threshold times the variance, the message "large residual". The variance is the variance
/// of the first satellite plus the one of the second. It never fails the epoch.
///
/// The rows are the double differences of `trace` in order, then the baseline length row of
/// `baseline` when there is one: it is the last row. Its diagonal element is the variance of
/// the reference (0.0) plus the variance of the row, and its event has no satellites, the
/// kind [`ResidualKind::BaselineLength`] and the frequency 0.
fn post_fit_test(
    trace: &[DoubleDifference],
    baseline: Option<&BaselineResidual>,
    events: &mut Vec<RtkEvent>,
) {
    let fact = POST_FIT_THRESHOLD * POST_FIT_THRESHOLD;
    for row in trace {
        let variance = row.reference_variance + row.satellite_variance;
        if row.residual * row.residual <= fact * variance {
            continue;
        }
        // The root of RTKLIB-EX tests `<=0.0`; `sqrt_or_zero` tests `<0.0`.
        // They differ only for -0.0 (sqrt gives -0.0, not 0.0). The variance is a sum of two
        // values of `measurement_variance`: squares times non-negative factors, so it is
        // never -0.0. A negative value and NaN give 0.0 in both rules.
        events.push(RtkEvent::LargeResidual {
            reference: Some(row.reference),
            satellite: Some(row.satellite),
            kind: row.kind,
            frequency: row.frequency,
            residual: row.residual,
            sigma: sqrt_or_zero(variance),
        });
    }
    if let Some(row) = baseline {
        // the reference variance is 0.0 and the row variance the square of the sigma: never
        // -0.0, as above
        let variance = BASELINE_REFERENCE_VARIANCE + row.variance;
        if row.residual * row.residual <= fact * variance {
            return; // false for NaN
        }
        events.push(RtkEvent::LargeResidual {
            reference: None,
            satellite: None,
            kind: ResidualKind::BaselineLength,
            frequency: 0,
            residual: row.residual,
            sigma: sqrt_or_zero(variance),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::obs::SignalObs;
    use crate::rtk::state::Tracks;
    use crate::signal::Code;

    // Expected values are worked out by hand from the rules of RTKLIB-EX (source read), with
    // exact binary numbers; a test of a known difference takes the rule of its label.

    fn sat(system: System, prn: u8) -> Satellite {
        Satellite::new(system, prn).unwrap()
    }

    fn record(satellite: Satellite, pseudorange: f64) -> SatObs {
        SatObs {
            satellite,
            signals: alloc::vec![SignalObs {
                source_slot: None,
                code: Code::L1C,
                pseudorange: Some(pseudorange),
                phase: None,
                doppler: None,
                snr: None,
                lli: 0,
                ..SignalObs::new(Code::L1C)
            }],
        }
    }

    fn epoch(time: Time, satellites: Vec<SatObs>) -> ObsEpoch {
        ObsEpoch {
            time,
            satellites,
            code_selection: None,
        }
    }

    fn start() -> Time {
        Time::from_gps_week(2000, 100.0).unwrap()
    }

    /// Options for GPS only. No integer search: the tests are about the float step.
    fn gps_only() -> RtkOptions {
        let mut options = RtkOptions {
            systems: alloc::vec![System::Gps],
            ..RtkOptions::default()
        };
        options.ambiguity.mode = AmbiguityMode::Off;
        options
    }

    /// A base position with a norm above half of the earth radius.
    const BASE: [f64; 3] = [4.0e6, 3.0e6, 3.0e6];

    fn empty_nav() -> Navigation {
        Navigation::new(Vec::new(), None)
    }

    /// The engine drops the records of other systems and sorts by satellite and drops the
    /// second of two records of a satellite. The records of the epoch: G07, E05, G03 (twice,
    /// with different pseudoranges).
    ///
    /// Source: the documentation of `Rtk` in `rtklib2_core::rtk` for the pair (RTKLIB-EX
    /// keeps one of the two records without a fixed rule; the engine keeps the first); the
    /// rest follows the RTKLIB-EX rule.
    #[test]
    fn prepare_drops_other_systems_sorts_and_keeps_the_first_of_a_pair() {
        let epoch = epoch(
            start(),
            alloc::vec![
                record(sat(System::Gps, 7), 1.0),
                record(sat(System::Galileo, 5), 2.0),
                record(sat(System::Gps, 3), 3.0),
                record(sat(System::Gps, 3), 4.0),
            ],
        );
        let prepared = prepare(&epoch, &[System::Gps], &[]);
        let kept: Vec<(Satellite, Option<f64>)> = prepared
            .satellites
            .iter()
            .map(|sat| (sat.satellite, sat.signals[0].pseudorange))
            .collect();
        assert_eq!(
            kept,
            alloc::vec![
                (sat(System::Gps, 3), Some(3.0)),
                (sat(System::Gps, 7), Some(1.0))
            ]
        );
        assert_eq!(prepared.time, epoch.time);
    }

    /// An excluded satellite leaves both epochs before the test for values that are not
    /// finite, so a NaN in its record does not refuse the epoch. Without the exclusion the
    /// same epochs are refused.
    #[test]
    fn an_excluded_satellite_with_a_nan_value_does_not_refuse_the_epoch() {
        let bad = sat(System::Gps, 3);
        let good = record(sat(System::Gps, 5), 2.0e7);
        let with_nan = epoch(start(), alloc::vec![record(bad, f64::NAN), good.clone()]);
        let clean = epoch(start(), alloc::vec![good]);
        let base_position = EcefPosition::from_raw(BASE);
        for (rover, base) in [(&with_nan, &clean), (&clean, &with_nan)] {
            let mut rtk = Rtk::new(gps_only()).unwrap();
            let result = rtk.solve(rover, base, &base_position, &empty_nav());
            assert_eq!(result, Err(Error::NotFinite));
            let mut options = gps_only();
            options.excluded_satellites = alloc::vec![bad];
            let mut rtk = Rtk::new(options).unwrap();
            let result = rtk.solve(rover, base, &base_position, &empty_nav());
            assert_ne!(result, Err(Error::NotFinite));
            assert!(!rtk.events().contains(&RtkEvent::NotFinite));
        }
    }

    /// An epoch without a record of the systems is skipped. The rover epoch
    /// has only a Galileo record and the systems are GPS: `Err(NoObservations)`, no event.
    /// A call before it left events: they are cleared (the clear is step 1).
    ///
    /// Source: known difference D15 of the documentation of `Rtk::solve` in
    /// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
    #[test]
    fn a_rover_epoch_without_records_of_the_systems_gives_no_observations() {
        let mut rtk = Rtk::new(gps_only()).unwrap();
        let gps_epoch = epoch(start(), alloc::vec![record(sat(System::Gps, 3), 2.0e7)]);
        let galileo_epoch = epoch(start(), alloc::vec![record(sat(System::Galileo, 5), 2.0e7)]);
        let nav = empty_nav();
        // a call that leaves events: the single point position fails, the base has no record
        let result = rtk.solve(
            &gps_epoch,
            &galileo_epoch,
            &EcefPosition::from_raw(BASE),
            &nav,
        );
        assert_eq!(result, Err(Error::NoBaseObservations));
        assert!(!rtk.events().is_empty());
        let result = rtk.solve(
            &galileo_epoch,
            &gps_epoch,
            &EcefPosition::from_raw(BASE),
            &nav,
        );
        assert_eq!(result, Err(Error::NoObservations));
        assert!(rtk.events().is_empty());
    }

    /// Known difference D15: a rover epoch with no record at all gives
    /// `Err(NoObservations)` and no event.
    ///
    /// Source: known difference D15 of the documentation of `solve` in `rtklib2_core::rtk`;
    /// the expected values follow the rule of rtklib2.
    #[test]
    fn a_rover_epoch_without_any_record_gives_no_observations() {
        let mut rtk = Rtk::new(gps_only()).unwrap();
        let empty = epoch(start(), Vec::new());
        let result = rtk.solve(&empty, &empty, &EcefPosition::from_raw(BASE), &empty_nav());
        assert_eq!(result, Err(Error::NoObservations));
        assert!(rtk.events().is_empty());
    }

    /// With dynamics a failed single point position does not end the call; a base epoch with
    /// no record of the systems gives the event and the error of an empty base epoch. The
    /// events are in the order of RTKLIB-EX: "point pos error", then "no base station
    /// observation data for rtk".
    #[test]
    fn an_empty_base_epoch_gives_no_base_observations() {
        let mut rtk = Rtk::new(gps_only()).unwrap();
        let rover = epoch(start(), alloc::vec![record(sat(System::Gps, 3), 2.0e7)]);
        let base = epoch(start(), alloc::vec![record(sat(System::Galileo, 5), 2.0e7)]);
        let result = rtk.solve(&rover, &base, &EcefPosition::from_raw(BASE), &empty_nav());
        assert_eq!(result, Err(Error::NoBaseObservations));
        let events = rtk.events();
        assert_eq!(events.len(), 2);
        assert!(matches!(events[0], RtkEvent::PointPositionFailed { .. }));
        assert_eq!(events[1], RtkEvent::NoBaseObservations);
    }

    /// Each off-diagonal element of the position and velocity blocks is read from the row and
    /// column (`P[i+j*nx]` is row i, column j). The matrix has `P(i, j) = 100 + 10 * i + j`,
    /// so `P(i, j) != P(j, i)`. Expected values from the index rule of RTKLIB-EX (source
    /// read), written by hand: position `xy` = P(1,0) = 110, `yz` = P(1,2) = 112, `zx` =
    /// P(2,0) = 120; velocity `xy` = P(4,3) = 143, `yz` = P(5,4) = 154, `zx` = P(5,3) = 153.
    #[test]
    fn the_covariance_blocks_read_the_elements_of_c() {
        let mut states = States::new();
        for i in 0..9 {
            let diagonal = 100.0 + 11.0 * i as f64;
            states.init(StateKey::Position(i), 1.0, diagonal);
        }
        for i in 0..9 {
            for j in (0..9).filter(|j| *j != i) {
                let value = 100.0 + 10.0 * i as f64 + j as f64;
                assert!(states.set_covariance(StateKey::Position(i), StateKey::Position(j), value));
            }
        }
        assert_eq!(
            covariance_block(&states, 0, POSITION_YZ),
            [
                [100.0, 110.0, 120.0],
                [110.0, 111.0, 112.0],
                [120.0, 112.0, 122.0]
            ]
        );
        assert_eq!(
            covariance_block(&states, VELOCITY_STATE, VELOCITY_YZ),
            [
                [133.0, 143.0, 153.0],
                [143.0, 144.0, 154.0],
                [153.0, 154.0, 155.0]
            ]
        );
    }

    /// The skip of the single point position leaves no RAIM exclusion of an earlier
    /// epoch in the result: `raim_excluded` is `None`, as after a failed single point position.
    ///
    /// Source: the documentation of `Rtk::solve` in `rtklib2_core::rtk` (`raim_excluded` is
    /// `None` when the single point position was skipped); RTKLIB-EX has no such field.
    #[test]
    fn a_skipped_single_point_position_clears_the_raim_exclusion() {
        let mut rtk = Rtk::new(gps_only()).unwrap();
        rtk.states.init(StateKey::Position(0), 1.0, -1.0);
        rtk.solution.raim_excluded = Some(sat(System::Gps, 7));
        let rover = epoch(start(), alloc::vec![record(sat(System::Gps, 3), 2.0e7)]);
        let base = epoch(start(), alloc::vec![record(sat(System::Galileo, 5), 2.0e7)]);
        let result = rtk.solve(&rover, &base, &EcefPosition::from_raw(BASE), &empty_nav());
        assert_eq!(result, Err(Error::NoBaseObservations));
        assert_eq!(rtk.solution.raim_excluded, None);
    }

    /// The single point position is skipped when the variance of position state 0 is
    /// negative; then there is no `PointPositionFailed` event and the solution time is the
    /// rover time. The input is that of the test of the empty base epoch (with "always" the
    /// event would be there). The NaN case of the skip test cannot be held after a call (known
    /// difference D20): see the test of the end check.
    ///
    /// Source: the RTKLIB-EX rule (source read).
    #[test]
    fn a_negative_position_variance_skips_the_single_point_position() {
        let mut rtk = Rtk::new(gps_only()).unwrap();
        rtk.states.init(StateKey::Position(0), 1.0, -1.0);
        let rover = epoch(start(), alloc::vec![record(sat(System::Gps, 3), 2.0e7)]);
        let base = epoch(start(), alloc::vec![record(sat(System::Galileo, 5), 2.0e7)]);
        let result = rtk.solve(&rover, &base, &EcefPosition::from_raw(BASE), &empty_nav());
        assert_eq!(result, Err(Error::NoBaseObservations));
        assert_eq!(rtk.events(), [RtkEvent::NoBaseObservations]);
        assert_eq!(rtk.solution.time, Some(rover.time));
    }

    /// Without dynamics a failed single point position ends the call with its
    /// error, before the test of the base records.
    #[test]
    fn without_dynamics_a_failed_single_point_position_ends_the_call() {
        let options = RtkOptions {
            dynamics: false,
            ..gps_only()
        };
        let mut rtk = Rtk::new(options).unwrap();
        let rover = epoch(start(), alloc::vec![record(sat(System::Gps, 3), 2.0e7)]);
        let base = epoch(start(), Vec::new());
        let result = rtk.solve(&rover, &base, &EcefPosition::from_raw(BASE), &empty_nav());
        assert_eq!(result, Err(Error::TooFewSatellites { used: 0 }));
        assert_eq!(rtk.events().len(), 1);
        assert!(matches!(
            rtk.events()[0],
            RtkEvent::PointPositionFailed { .. }
        ));
    }

    /// The age is stored as an `f32` and the stored value is tested. The base epoch is
    /// 0.005 s before the rover epoch; `max_age` is the `f64` value of the `f32` 0.005. The
    /// `f32` age equals it, so there is no age event (the call goes on and ends with "no
    /// common satellite"); the `f64` time difference is above it (the test asserts that, so
    /// that a test of the `f64` difference would fail here). With `max_age` 0.0049 the age
    /// event is the last event and the error has the `f32` value.
    #[test]
    fn the_age_test_uses_the_float_value_of_c() {
        let base = epoch(start(), alloc::vec![record(sat(System::Gps, 3), 2.0e7)]);
        let rover = epoch(
            start() + 0.005,
            alloc::vec![record(sat(System::Gps, 3), 2.0e7)],
        );
        let age = f64::from((rover.time - base.time) as f32);
        assert!((rover.time - base.time) > f64::from(0.005_f32));
        // the limit equals the `f32` age: no age error
        let options = RtkOptions {
            max_age: f64::from(0.005_f32),
            ..gps_only()
        };
        let mut rtk = Rtk::new(options).unwrap();
        let result = rtk.solve(&rover, &base, &EcefPosition::from_raw(BASE), &empty_nav());
        assert_eq!(result, Err(Error::NoCommonSatellites));
        assert_eq!(rtk.events().last(), Some(&RtkEvent::NoCommonSatellite));
        assert!(
            !rtk.events()
                .iter()
                .any(|event| matches!(event, RtkEvent::AgeOfDifferential { .. }))
        );
        // a smaller limit: the age error with the `f32` value
        let options = RtkOptions {
            max_age: 0.0049,
            ..gps_only()
        };
        let mut rtk = Rtk::new(options).unwrap();
        let result = rtk.solve(&rover, &base, &EcefPosition::from_raw(BASE), &empty_nav());
        assert_eq!(result, Err(Error::AgeOfDifferential { age }));
        assert_eq!(
            rtk.events().last(),
            Some(&RtkEvent::AgeOfDifferential { age })
        );
        assert_eq!(age, f64::from(0.005_f32));
    }

    /// Without dynamics a failed point position returns before the relative positioning, so
    /// the base epochs stay empty.
    ///
    /// Source: known difference KD-RK1 of the module documentation of `rtklib2_core::rtk` (a
    /// case where it gives the result of RTKLIB-EX); the expected values follow the RTKLIB-EX
    /// rule.
    #[test]
    fn a_skipped_relative_step_does_not_move_the_base_epochs() {
        let options = RtkOptions {
            dynamics: false,
            interpolate_base: true,
            ..gps_only()
        };
        let rover = epoch(start(), alloc::vec![record(sat(System::Gps, 3), 2.0e7)]);
        let base = epoch(start(), alloc::vec![record(sat(System::Gps, 3), 2.0e7)]);
        let mut rtk = Rtk::new(options).unwrap();
        let result = rtk.solve(&rover, &base, &EcefPosition::from_raw(BASE), &empty_nav());
        assert_eq!(result, Err(Error::TooFewSatellites { used: 0 }));
        assert!(rtk.base_epochs.latest.is_none());
        assert!(rtk.base_epochs.previous.is_none());
    }

    /// A call that ends before the interpolation (an empty base epoch; a base position that
    /// gives no zero differences) keeps the base epochs as they were: none, here.
    ///
    /// Source: known difference KD-RK1 of the module documentation of `rtklib2_core::rtk` (a
    /// case where it gives the result of RTKLIB-EX); the expected values follow the RTKLIB-EX
    /// rule.
    #[test]
    fn a_call_that_ends_before_the_interpolation_does_not_move_the_base_epochs() {
        let options = RtkOptions {
            interpolate_base: true,
            ..gps_only()
        };
        let mut rtk = Rtk::new(options).unwrap();
        let rover = epoch(start(), alloc::vec![record(sat(System::Gps, 3), 2.0e7)]);
        let base = epoch(start(), alloc::vec![record(sat(System::Gps, 3), 2.0e7)]);
        let empty = epoch(start(), Vec::new());
        let result = rtk.solve(&rover, &empty, &EcefPosition::from_raw(BASE), &empty_nav());
        assert_eq!(result, Err(Error::NoBaseObservations));
        assert!(rtk.base_epochs.latest.is_none());
        let result = rtk.solve(
            &rover,
            &base,
            &EcefPosition::from_raw([0.0; 3]),
            &empty_nav(),
        );
        assert_eq!(result, Err(Error::BasePositionUnknown));
        assert!(rtk.base_epochs.latest.is_none());
        assert!(rtk.base_epochs.previous.is_none());
    }

    /// The base interpolation with `interpolate_base` off and on. One satellite, an empty
    /// navigation, a valid base position, `max_age` 15. Call 1: rover at 0 s, base at +20 s,
    /// so `tt` is -20 and the age test fails in both modes. With the option the
    /// first call saves the base epoch; without it nothing is saved. Call 2: rover
    /// at +30 s, base at +50 s. Off: `dt` is -20 again and nothing is saved. On: `tt` is
    /// -20, `ttb` is 10, 10 is not above 30 and not equal to -20, the result is
    /// 10 and it is not above 15, so the call goes on to the common satellites and ends
    /// with no common satellite; the age of the solution is 10.
    ///
    /// Source: known difference KD-RK1 of the module documentation of `rtklib2_core::rtk` (a
    /// case where it gives the result of RTKLIB-EX); the expected values follow the RTKLIB-EX
    /// rule.
    #[test]
    fn the_option_decides_whether_the_base_epoch_is_kept_and_used() {
        for interpolate_base in [false, true] {
            let options = RtkOptions {
                max_age: 15.0,
                interpolate_base,
                ..gps_only()
            };
            let mut rtk = Rtk::new(options).unwrap();
            let records = || alloc::vec![record(sat(System::Gps, 3), 2.0e7)];
            let rover = epoch(start(), records());
            let base = epoch(start() + 20.0, records());
            let age = Err(Error::AgeOfDifferential { age: -20.0 });
            assert_eq!(
                rtk.solve(&rover, &base, &EcefPosition::from_raw(BASE), &empty_nav()),
                age
            );
            let latest = rtk
                .base_epochs
                .latest
                .as_ref()
                .map(|saved| saved.epoch.time);
            assert_eq!(latest, interpolate_base.then(|| start() + 20.0));
            let rover = epoch(start() + 30.0, records());
            let base = epoch(start() + 50.0, records());
            let result = rtk.solve(&rover, &base, &EcefPosition::from_raw(BASE), &empty_nav());
            if interpolate_base {
                assert_eq!(result, Err(Error::NoCommonSatellites));
                assert_eq!(f64::from(rtk.solution.age), 10.0);
            } else {
                assert_eq!(result, age);
                assert!(rtk.base_epochs.latest.is_none());
            }
        }
    }

    // ---- the post-fit test of the baseline row ----

    /// A double difference row for `post_fit_test`: the residual and the two variances.
    fn dd_row(residual: f64, reference_variance: f64, satellite_variance: f64) -> DoubleDifference {
        DoubleDifference {
            pass: DoubleDifferencePass::PostFit,
            reference: sat(System::Gps, 1),
            satellite: sat(System::Gps, 2),
            kind: ResidualKind::Phase,
            frequency: 0,
            residual,
            reference_variance,
            satellite_variance,
            lock: 0,
            bias: None,
            bias_variance: None,
        }
    }

    fn baseline_row(residual: f64, variance: f64) -> BaselineResidual {
        BaselineResidual {
            pass: DoubleDifferencePass::PostFit,
            residual,
            variance,
        }
    }

    /// The baseline row is the last row of `v`. `R` on its diagonal is 0.0 + 0.25.
    /// With `v` 2.5: 6.25 > 16 * 0.25 = 4, so the event comes, after the event of the double
    /// difference (residual 3.0, variances 0.25 and 0.0: 9 > 4), with no satellites, the kind
    /// `BaselineLength`, the frequency 0 and `sigma` 0.5. With `v` 2.0: 4 == 4, no event (the
    /// strict test); a negative residual of the same size is the same.
    #[test]
    fn the_baseline_row_is_the_last_row_of_the_post_fit_test() {
        let trace = [dd_row(3.0, 0.25, 0.0)];
        let mut events = Vec::new();
        post_fit_test(&trace, Some(&baseline_row(2.5, 0.25)), &mut events);
        assert_eq!(
            events,
            [
                RtkEvent::LargeResidual {
                    reference: Some(sat(System::Gps, 1)),
                    satellite: Some(sat(System::Gps, 2)),
                    kind: ResidualKind::Phase,
                    frequency: 0,
                    residual: 3.0,
                    sigma: 0.5,
                },
                RtkEvent::LargeResidual {
                    reference: None,
                    satellite: None,
                    kind: ResidualKind::BaselineLength,
                    frequency: 0,
                    residual: 2.5,
                    sigma: 0.5,
                },
            ]
        );
        for residual in [2.0, -2.0] {
            let mut events = Vec::new();
            post_fit_test(&[], Some(&baseline_row(residual, 0.25)), &mut events);
            assert!(events.is_empty(), "{residual}");
        }
        let mut events = Vec::new();
        post_fit_test(&trace[..0], None, &mut events);
        assert!(events.is_empty());
    }

    /// With NaN: the test `residual^2 <= fact * variance` is false for a NaN residual or a
    /// NaN variance, so the event comes, with `sigma` 0.0 for a NaN variance. No panic.
    #[test]
    fn a_nan_baseline_row_gives_the_event_as_c_does() {
        let mut events = Vec::new();
        post_fit_test(&[], Some(&baseline_row(f64::NAN, 0.25)), &mut events);
        post_fit_test(&[], Some(&baseline_row(1.0, f64::NAN)), &mut events);
        assert_eq!(events.len(), 2);
        assert!(matches!(
            events[1],
            RtkEvent::LargeResidual { sigma, .. } if sigma == 0.0
        ));
    }

    /// A static start returns to its static phase after more than 300 s without rover data,
    /// also when the time went back: the position is that of the single point solution,
    /// velocity and acceleration are 1E-6, the number of fixed epochs stays and so do the
    /// options. Exactly 300 s is no return.
    #[test]
    fn a_gap_above_300_s_returns_a_static_start_to_its_static_phase() {
        let options = RtkOptions {
            mode: RtkMode::StaticStart,
            ..gps_only()
        };
        for (tt, returns) in [(300.0, false), (300.001, true), (-300.001, true)] {
            let mut rtk = Rtk::new(options.clone()).unwrap();
            assert_eq!(rtk.mode(), RtkMode::StaticStart);
            (rtk.mode, rtk.tt) = (RtkMode::Kinematic, tt);
            rtk.ambiguity.fixed_epochs = 7;
            rtk.solution.rr = [4.0e6, 3.0e6, 3.0e6, 1.0, 2.0, 3.0];
            restart_static_start(&mut rtk);
            let states = rtk.states();
            assert_eq!(rtk.mode() == RtkMode::StaticStart, returns, "{tt}");
            assert_eq!(rtk.events().len(), usize::from(returns), "{tt}");
            let position = returns.then(|| EcefPosition::from_raw(BASE));
            assert_eq!(states.position, position, "{tt}");
            assert_eq!(states.velocity, returns.then_some([1e-6; 3]), "{tt}");
            assert_eq!(states.acceleration, returns.then_some([1e-6; 3]), "{tt}");
            assert_eq!(rtk.ambiguity.fixed_epochs, 7);
            assert_eq!(rtk.options(), &options);
        }
    }

    /// Without dynamics the return sets the position only; another mode has no return.
    #[test]
    fn a_gap_changes_only_a_static_start() {
        for (mode, returns) in [(RtkMode::StaticStart, true), (RtkMode::Kinematic, false)] {
            let options = RtkOptions {
                mode,
                dynamics: false,
                ..gps_only()
            };
            let mut rtk = Rtk::new(options).unwrap();
            rtk.tt = 301.0;
            rtk.solution.rr = [4.0e6, 3.0e6, 3.0e6, 1.0, 2.0, 3.0];
            restart_static_start(&mut rtk);
            assert_eq!(rtk.states().position.is_some(), returns, "{mode:?}");
            assert_eq!(rtk.states().velocity, None);
            assert_eq!(rtk.mode(), mode);
        }
    }

    /// A record with every measured value of the first frequency.
    fn full_record(satellite: Satellite) -> SatObs {
        let mut obs = record(satellite, 2.0e7);
        obs.signals[0].phase = Some(1.0e5);
        obs.signals[0].doppler = Some(100.0);
        obs.signals[0].snr = Some(40.0);
        obs
    }

    /// An engine after earlier calls: a position state, a time since the last epoch, a
    /// solution time and an event of the last call.
    fn used_engine(options: RtkOptions) -> Rtk {
        let mut rtk = Rtk::new(options).unwrap();
        rtk.states.init(StateKey::Position(0), 1.0, 900.0);
        rtk.tt = 30.0;
        rtk.solution.time = Some(start());
        rtk.events.push(RtkEvent::FilterError);
        rtk
    }

    /// Known difference D20: the call gave `NotFinite`, the events are `[NotFinite]`, there
    /// are no rows, and the engine is `before` with these events.
    #[track_caller]
    fn assert_refused(rtk: &Rtk, before: &Rtk, result: Result<Solution, Error>) {
        let mut expected = before.clone();
        expected.events = Vec::from([RtkEvent::NotFinite]);
        assert_eq!(result, Err(Error::NotFinite));
        assert_eq!(rtk.events(), [RtkEvent::NotFinite]);
        assert!(rtk.double_differences().is_empty());
        assert!(rtk.baseline_residuals().is_empty());
        assert_eq!(alloc::format!("{rtk:?}"), alloc::format!("{expected:?}"));
    }

    /// Known difference D20: a value that is not finite in a record of the systems, or in the
    /// base position, is refused before any step, and the engine stays as it was.
    ///
    /// Source: known difference D20 of the module documentation of
    /// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
    #[test]
    fn a_value_that_is_not_finite_is_refused_before_any_step() {
        type Change = fn(&mut ObsEpoch, &mut ObsEpoch, &mut [f64; 3]);
        let changes: [Change; 10] = [
            |r, _, _| r.satellites[0].signals[0].phase = Some(f64::NAN),
            |r, _, _| r.satellites[0].signals[0].pseudorange = Some(f64::INFINITY),
            |r, _, _| r.satellites[0].signals[0].doppler = Some(f64::NEG_INFINITY),
            |r, _, _| r.satellites[0].signals[0].doppler = Some(1e300),
            |r, _, _| r.satellites[0].signals[0].snr = Some(f64::NAN),
            |_, b, _| b.satellites[0].signals[0].phase = Some(f64::NEG_INFINITY),
            |_, b, _| b.satellites[0].signals[0].pseudorange = Some(f64::NAN),
            |_, _, p| p[1] = f64::NAN,
            |r, _, _| r.time = r.time + f64::NAN,
            |_, b, _| b.time = b.time + f64::INFINITY,
        ];
        for change in changes {
            let mut rtk = used_engine(gps_only());
            let before = rtk.clone();
            let mut rover = epoch(start(), alloc::vec![full_record(sat(System::Gps, 3))]);
            let mut base = rover.clone();
            let mut position = BASE;
            change(&mut rover, &mut base, &mut position);
            let result = rtk.solve(
                &rover,
                &base,
                &EcefPosition::from_raw(position),
                &empty_nav(),
            );
            assert_refused(&rtk, &before, result);
        }
    }

    /// A value that is not finite in a record of a system that is not in the options is not
    /// read: the engine drops that record first.
    ///
    /// Source: known difference D20 of the module documentation of `rtklib2_core::rtk` (a value
    /// that it does not refuse); the expected values follow the RTKLIB-EX rule.
    #[test]
    fn a_value_of_a_system_that_is_not_used_is_not_read() {
        let mut rtk = Rtk::new(gps_only()).unwrap();
        let mut galileo = full_record(sat(System::Galileo, 5));
        galileo.signals[0].phase = Some(f64::NAN);
        let rover = epoch(
            start(),
            alloc::vec![full_record(sat(System::Gps, 3)), galileo],
        );
        let result = rtk.solve(&rover, &rover, &EcefPosition::from_raw(BASE), &empty_nav());
        assert_ne!(result, Err(Error::NotFinite));
        assert!(!rtk.events().contains(&RtkEvent::NotFinite));
    }

    /// Options for GPS and Galileo. No integer search: the tests are about the float step.
    fn gps_and_galileo() -> RtkOptions {
        let mut options = RtkOptions {
            systems: Vec::from([System::Gps, System::Galileo]),
            ..RtkOptions::default()
        };
        options.ambiguity.mode = AmbiguityMode::Off;
        options
    }

    /// E05 with the values of `full_record`, the L1C pseudorange `l1c` in place of its own,
    /// and an L8Q signal with only the pseudorange `l8q`. 8Q is Galileo band 8, frequency
    /// index 4, which no record slot holds (the reference build has 4 frequency slots).
    fn e05_with_band_8(l1c: Option<f64>, l8q: f64) -> SatObs {
        let mut obs = full_record(sat(System::Galileo, 5));
        obs.signals[0].pseudorange = l1c;
        obs.signals.push(SignalObs {
            source_slot: None,
            code: Code::L8Q,
            pseudorange: Some(l8q),
            phase: None,
            doppler: None,
            snr: None,
            lli: 0,
            ..SignalObs::new(Code::L8Q)
        });
        obs
    }

    /// The satellite states read only the slots below the slot count, so the 8Q
    /// pseudorange of E05 (frequency index 4), which no record slot holds, is never read:
    /// with no L1C pseudorange E05 has no satellite state, and a value that is not finite
    /// there is not refused, in the rover or in the base (with the interpolation of the base,
    /// whose kept base epochs keep it).
    ///
    /// Source: known difference D20 of the module documentation of `rtklib2_core::rtk` (a value
    /// that it does not refuse); the expected values follow the RTKLIB-EX rule.
    #[test]
    fn a_pseudorange_of_frequency_index_4_is_not_read() {
        let options = RtkOptions {
            interpolate_base: true,
            ..gps_and_galileo()
        };
        let g03 = epoch(start(), Vec::from([full_record(sat(System::Gps, 3))]));
        for bad in [f64::NAN, f64::INFINITY] {
            let mut with_e05 = g03.clone();
            with_e05.satellites.push(e05_with_band_8(None, bad));
            for (rover, base) in [(&g03, &with_e05), (&with_e05, &g03)] {
                let mut rtk = used_engine(options.clone());
                let result = rtk.solve(rover, base, &EcefPosition::from_raw(BASE), &empty_nav());
                assert_ne!(result, Err(Error::NotFinite));
                assert!(!rtk.events().contains(&RtkEvent::NotFinite));
            }
        }
    }

    /// A pseudorange that no step reads is not checked: E05 has an L1C pseudorange, so its
    /// transmission time takes that one, and its 8Q pseudorange of NaN is not read.
    ///
    /// Source: known difference D20 of the module documentation of `rtklib2_core::rtk` (a value
    /// that it does not refuse); the expected values follow the RTKLIB-EX rule.
    #[test]
    fn a_pseudorange_that_no_step_reads_is_not_refused() {
        let mut rtk = Rtk::new(gps_and_galileo()).unwrap();
        let rover = epoch(
            start(),
            Vec::from([
                full_record(sat(System::Gps, 3)),
                e05_with_band_8(Some(2.0e7), f64::NAN),
            ]),
        );
        let result = rtk.solve(&rover, &rover, &EcefPosition::from_raw(BASE), &empty_nav());
        assert_ne!(result, Err(Error::NotFinite));
        assert!(!rtk.events().contains(&RtkEvent::NotFinite));
    }

    /// Known difference D20, end check: a state that is NaN at the end of the call gives
    /// `NotFinite`, and the engine is as before the call (without the refusal, the
    /// solution time would be set).
    ///
    /// Source: known difference D20 of the module documentation of
    /// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
    #[test]
    fn a_call_that_ends_with_a_value_that_is_not_finite_is_refused() {
        let mut rtk = Rtk::new(gps_only()).unwrap();
        rtk.states.init(StateKey::Position(0), 1.0, f64::NAN);
        let before = rtk.clone();
        let rover = epoch(start(), alloc::vec![record(sat(System::Gps, 3), 2.0e7)]);
        let base = epoch(start(), alloc::vec![record(sat(System::Galileo, 5), 2.0e7)]);
        let result = rtk.solve(&rover, &base, &EcefPosition::from_raw(BASE), &empty_nav());
        assert_refused(&rtk, &before, result);
        assert_eq!(rtk.solution.time, None);
    }

    /// Known difference D20: a fixed state that is NaN at the end of the call gives
    /// `NotFinite`, and the engine is as before the call.
    #[test]
    fn a_fixed_state_that_is_not_finite_is_refused() {
        let mut rtk = used_engine(gps_only());
        rtk.ambiguity.fixed_epochs = 3;
        rtk.ambiguity.fixed = alloc::vec![(StateKey::Position(0), f64::NAN)];
        let before = rtk.clone();
        let rover = epoch(start(), alloc::vec![record(sat(System::Gps, 3), 2.0e7)]);
        let base = epoch(start(), alloc::vec![record(sat(System::Galileo, 5), 2.0e7)]);
        let result = rtk.solve(&rover, &base, &EcefPosition::from_raw(BASE), &empty_nav());
        assert_refused(&rtk, &before, result);
    }

    /// A negative lock count grows for a valid phase. A count of 0 or more grows only in a
    /// fixed epoch and only for a satellite and frequency that the search used.
    #[test]
    fn a_lock_count_grows_only_for_a_used_pair_of_a_fixed_epoch() {
        let flags = [0, 1, ambiguity::USED, ambiguity::HELD];
        for (fixed_epochs, lock, valid, wanted) in [
            (1, 0, true, [0, 0, 1, 1]),
            (0, 0, true, [0, 0, 0, 0]),
            (0, -3, true, [-2, -2, -2, -2]),
            (1, 0, false, [0, 0, 0, 0]),
        ] {
            let mut tracks = Tracks::new();
            let track = tracks.track_mut(sat(System::Gps, 1), 4, 20, 0);
            track.fix = flags;
            track.lock = [lock; MAX_FREQUENCIES];
            track.valid = [valid; MAX_FREQUENCIES];
            count_locks(track, MAX_FREQUENCIES, fixed_epochs);
            assert_eq!(track.lock, wanted, "{fixed_epochs} {lock} {valid}");
        }
    }

    /// Known difference D20: the check of the solution copy reads every value.
    ///
    /// Source: known difference D20 of the module documentation of
    /// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
    #[test]
    fn the_solution_copy_check_reads_every_value() {
        let good = SolutionCopy::default();
        assert!(good.is_finite());
        let velocity = Velocity {
            ecef: [1.0, 2.0, 3.0],
            covariance: [[0.0; 3]; 3],
            clock_drift: Some(0.0),
        };
        let with_velocity = SolutionCopy {
            writer: VelocityWriter::SinglePoint(velocity),
            ..SolutionCopy::default()
        };
        assert!(with_velocity.is_finite());
        let bad = f64::NAN;
        let mut cases: Vec<SolutionCopy> = Vec::new();
        let mut copy = |change: &dyn Fn(&mut SolutionCopy)| {
            let mut value = good.clone();
            change(&mut value);
            cases.push(value);
        };
        copy(&|c| c.time = Some(start() + bad));
        copy(&|c| c.rr[5] = f64::INFINITY);
        copy(&|c| c.covariance[2][1] = bad);
        copy(&|c| c.velocity_covariance[0][0] = f64::INFINITY);
        copy(&|c| c.clock_bias = bad);
        copy(&|c| {
            c.time_offsets.push(TimeOffset {
                system: System::Galileo,
                offset: f64::INFINITY,
            })
        });
        copy(&|c| c.age = f32::NAN);
        copy(&|c| c.ratio = Some(f32::NAN));
        let single = |velocity: Velocity| SolutionCopy {
            writer: VelocityWriter::SinglePoint(velocity),
            ..SolutionCopy::default()
        };
        cases.push(single(Velocity {
            clock_drift: Some(bad),
            ..velocity
        }));
        cases.push(single(Velocity {
            ecef: [bad, 2.0, 3.0],
            ..velocity
        }));
        cases.push(single(Velocity {
            covariance: [[0.0, 0.0, 0.0], [0.0, 0.0, bad], [0.0, 0.0, 0.0]],
            ..velocity
        }));
        for case in cases {
            assert!(!case.is_finite(), "{case:?}");
        }
    }

    // Source: RTKLIB-EX (source read): its UBX and RTCM 3 decoders set the code of a slot
    // also when the slot has no pseudorange, and its RTK engine takes the phase frequency
    // from that code.
    #[test]
    fn decoder_record_keeps_phase_only_code_and_blank_phase_lli() {
        let mut epoch = epoch(start(), alloc::vec![record(sat(System::Gps, 5), 21.0e6)]);
        let mut selected = epoch.satellites[0].signals[0].clone();
        selected.source_slot = Some(0);
        selected.pseudorange = None;
        selected.phase = Some(11.0);
        selected.lli = 3;
        epoch.satellites[0].signals.push(selected);
        epoch.code_selection = Some(CodeSelection::decoder_slots());
        let record = &records(&epoch, Receiver::Rover)[0];
        assert_eq!(record.code[0], Some(Code::L1C));
        assert_eq!(record.pseudorange[0], None);
        assert_eq!(record.phase[0], Some(11.0));
        assert_eq!(record.lli[0], 3);
        epoch.satellites[0].signals[1].phase = None;
        let record = &records(&epoch, Receiver::Base)[0];
        assert_eq!(record.code[0], Some(Code::L1C));
        assert_eq!(record.phase[0], None);
        assert_eq!(record.lli[0], 3);
    }
}
