// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! One epoch of the RTK engine. C: `rtkpos` (`src/rtkpos.c:2346-2457`) and `relpos`
//! (`src/rtkpos.c:1977-2234`), float solution only, forward run.
//!
//! The functions here work on the private parts of [`Rtk`]. The order of the steps is the C
//! order. The solution that C keeps in `rtk->sol` between the epochs is a private copy of
//! the fields that the float engine writes ([`SolutionCopy`]): the single point position
//! writes some of them, `relpos` writes the others, and a later epoch reads what an earlier
//! one left (for example the start position of the single point position and the time
//! difference `tt`).
//!
//! The time interpolation of the base residuals (`intpres`, 2022-2024, module `interpolation`)
//! is ported. The baseline length constraint (`constbl`) is a row of each pass of the double
//! differences, and its post-fit test is in [`post_fit_test`].
//!
//! Not ported here: the static start (`src/rtkpos.c:2386-2394`) and the ambiguity resolution
//! (2139-2191, the fields `nfix` and `fix` stay 0), the status output (`outsolstat`), the
//! moving base and the single and PPP modes (`src/rtkpos.c:2397-2410` and `2417-2449`).

use super::filter;
use super::interpolation::{BaseInterpolation, interpolate_base};
use super::residuals::{
    BASELINE_REFERENCE_VARIANCE, DoubleDifferenceInput, common_satellites,
    double_difference_covariance, double_differences, nonzero, zero_difference,
};
use super::slip::{LLI_SLIP, save_phases, state_frequencies, track_for};
use super::state::{MAX_FREQUENCIES, ObsRecord, StateKey, States};
use super::update::{POSITION_STATES, TimeUpdate, position, update_states};
use super::{
    BaselineResidual, DoubleDifference, DoubleDifferencePass, Receiver, ResidualKind, Rtk,
    RtkEvent, RtkOptions,
};
use crate::coord::EcefPosition;
use crate::ephemeris::{Navigation, SatState};
use crate::error::Error;
use crate::geometry::sqrt_or_zero;
use crate::obs::{CodeSelection, ObsEpoch, SatObs};
use crate::sat::{Satellite, System};
use crate::spp::{Solution, SolutionStatus, TimeOffset, Velocity};
use crate::time::Time;
use alloc::vec::Vec;
use core::array;

/// The threshold of the post-fit residual test (`valpos`, called with 4.0). C:
/// `src/rtkpos.c:2121`.
const POST_FIT_THRESHOLD: f64 = 4.0;
/// The single point position is skipped when the variance of the first position state is
/// not 0.0 and not above this value (a negative variance, or NaN, or between 0.0 and the
/// value). C: `STD_PREC_VAR_THRESH`, `src/rtkpos.c:54`; the test is in 2373.
const STD_PREC_VAR_THRESH: f64 = 0.0;
/// The least number of double differences of an iteration. C: `nv<4`, `src/rtkpos.c:2096`,
/// where `nv` also counts the baseline length row (KD-RK12 of the module documentation of
/// `rtklib2_core::rtk`).
const MIN_DOUBLE_DIFFERENCES: usize = 4;
/// The least number of satellites with a valid phase for a `Float` solution; below it the
/// status is `Dgps`. C: `rtk->sol.ns<4`, `src/rtkpos.c:2135`.
const MIN_VALID_SATELLITES: usize = 4;
/// The index of the first velocity state: C `x[3..5]`, `src/rtkpos.c:2203`.
const VELOCITY_STATE: usize = POSITION_STATES;
/// The element `yz` of the position block: `P[1+2*nx]`, `src/rtkpos.c:2198`.
const POSITION_YZ: (usize, usize) = (1, 2);
/// The element `yz` of the velocity block: `P[5+4*nx]`, `src/rtkpos.c:2207`.
const VELOCITY_YZ: (usize, usize) = (2, 1);

/// Which code wrote `rr[3..5]` of the C solution last. C writes it in three places: `estpos`
/// (zeros, `src/pntpos.c:450`), `estvel` (`src/pntpos.c:621`) and `relpos` (the filter
/// velocity, `src/rtkpos.c:2203`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum VelocityWriter {
    /// Nothing wrote it yet: C holds 0 from `rtkinit`; there is no velocity.
    #[default]
    Nothing,
    /// `estpos` wrote zeros: there is no velocity.
    Zero,
    /// `estvel` wrote this velocity.
    SinglePoint(Velocity),
    /// `relpos` wrote the filter velocity and its covariance.
    Filter,
}

/// The fields of the C solution `rtk->sol` (`sol_t`, `src/rtklib.h:921-940`) that the float
/// engine writes or reads. `None` for `time` is the C time 0 of `rtkinit`
/// (`src/rtkpos.c:2241-2273`), and `None` for `status` is `SOLQ_NONE`. The covariances are
/// `f64` (known difference K10 of `rtklib2_core::spp`); C stores `float`. The age is `f32` as in C
/// (`src/rtklib.h:934`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct SolutionCopy {
    /// C `time`.
    time: Option<Time>,
    /// C `rr[0..5]`: the position and the velocity (ECEF).
    rr: [f64; 6],
    /// C `qr`: the position covariance.
    covariance: [[f64; 3]; 3],
    /// C `qv`: the velocity covariance.
    velocity_covariance: [[f64; 3]; 3],
    /// Which code wrote `rr[3..5]` and `qv` last.
    writer: VelocityWriter,
    /// C `dtr[0]`.
    clock_bias: f64,
    /// C `dtr[1..5]`.
    time_offsets: Vec<TimeOffset>,
    /// C `ns`.
    ns: usize,
    /// C `age`, a `float`.
    age: f32,
    /// C `stat`.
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
    }

    /// The solution that C prints: `Some` exactly when the status is not `SOLQ_NONE` (C
    /// `outsols` writes nothing for it, `src/solution.c:1745`, `src/postpos.c:467-480`).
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
            position: [self.rr[0], self.rr[1], self.rr[2]],
            covariance: self.covariance,
            clock_bias: self.clock_bias,
            time_offsets: self.time_offsets.clone(),
            status,
            satellites: self.ns,
            age: Some(f64::from(self.age)),
            ratio: None,
            raim_excluded: self.raim_excluded,
            velocity,
        })
    }
}

/// A copy of the epoch for the engine: the records of the systems of `systems` only, sorted
/// by satellite, one record for each satellite. C: `procpos` drops the records of other
/// systems (`src/postpos.c:457-460`) and `sortobs` sorts by time, receiver and satellite and
/// drops a record that equals the one before in these three (`src/rtkcmn.c:3110-3136`).
/// C `qsort` is not stable, so C keeps one of two records of a satellite without a fixed
/// rule; the port keeps the first (the sort is stable).
fn prepare(epoch: &ObsEpoch, systems: &[System]) -> ObsEpoch {
    let mut satellites: Vec<SatObs> = epoch
        .satellites
        .iter()
        .filter(|sat| systems.contains(&sat.satellite.system()))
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

/// The records of an epoch in the C slot layout (C `obsd_t`, `src/rtklib.h:588-603`). The
/// decoder code comes from its source record, independently of pseudorange presence
/// (`src/rcv/ublox.c:534-541`, `src/rtcm3.c:2248-2270`). RINEX/header and explicit best
/// mode keep code-from-pseudorange semantics (`decode_obsdata`, `src/rinex.c:916-917`).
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
            lli: array::from_fn(|f| sat.lli(f, selection)),
        })
        .collect()
}

/// The satellite states of the records of an epoch. C: `satposs`, `src/ephemeris.c:781`; the
/// record of the ephemeris is chosen with `selection_time`, the time of the first rover
/// observation (`src/ephemeris.c:818` and `825`), the transmission time comes from the first
/// pseudorange of the record (797-804).
pub(super) fn satellite_states(
    epoch: &ObsEpoch,
    selection_time: Time,
    nav: &Navigation,
) -> Vec<Option<SatState>> {
    let selection = epoch.code_selection.as_ref();
    epoch
        .satellites
        .iter()
        .map(|sat| {
            sat.transmission_pseudorange(selection)
                .and_then(|pseudorange| {
                    nav.satellite_state_at(sat.satellite, selection_time, epoch.time, pseudorange)
                })
        })
        .collect()
}

// The record check reads every pseudorange slot below `MAX_FREQUENCIES`, and the transmission
// pseudorange is one of the slots below `CodeSelection::FREQUENCY_INDEXES`, so the first must
// not be smaller than the second (C has one `NFREQ` for both).
const _: () = assert!(MAX_FREQUENCIES >= CodeSelection::FREQUENCY_INDEXES);

/// One epoch. C: `rtkpos`, `src/rtkpos.c:2346-2457`. See [`Rtk::solve`] for the rules of the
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
    // `procpos` and `sortobs`; an epoch without records is skipped (known difference D15,
    // `src/postpos.c:461`)
    let rover = prepare(rover, &rtk.options.systems);
    if rover.satellites.is_empty() {
        return Err(Error::NoObservations);
    }
    let base = prepare(base, &rtk.options.systems);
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
        && rtk.tt.is_finite()
}

/// The steps of one epoch after the input test of [`solve`] (C `rtkpos` from line 2369).
fn solve_epoch(
    rtk: &mut Rtk,
    (rover, base): (&ObsEpoch, &ObsEpoch),
    obs: &[ObsRecord],
    rover_count: usize,
    base_position: &EcefPosition,
    nav: &Navigation,
) -> Result<Solution, Error> {
    let previous = rtk.solution.time; // 2369
    // 2373: the position is skipped when the variance of the first position state is neither
    // 0.0 nor above the threshold (negative or NaN); the time is the observation time (2382).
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
        }); // 2375
        if !rtk.options.dynamics {
            return Err(error.clone()); // 2377-2380
        }
    }
    if let (Some(previous), Some(time)) = (previous, rtk.solution.time) {
        rtk.tt = time - previous; // 2383
    }
    // The static start (2386-2394) is not ported. With `RtkMode::Static` the time update of
    // the position keeps the position (`update_position`).
    if !rtk.options.output_single {
        rtk.solution.status = None; // 2402-2404
    }
    if base.satellites.is_empty() {
        rtk.events.push(RtkEvent::NoBaseObservations); // 2413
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
    // C prints a line exactly when the status is not `SOLQ_NONE` (`src/postpos.c:467-480`).
    // The status is `None` only after a failed step: `relpos` sets it when it ends well, and
    // the other paths that end without the call of `relpos` have an error.
    match (rtk.solution.to_solution(), failure) {
        (Some(solution), _) => Ok(solution),
        (None, Some(error)) => Err(error),
        (None, None) => {
            debug_assert!(false, "no solution and no failed step");
            Err(Error::NoObservations)
        }
    }
}

/// The single point position of the rover (C `pntpos`, `src/rtkpos.c:2374`,
/// `src/pntpos.c:646-715`), and the writes that C makes into `rtk->sol` and `rtk->ssat`.
/// Gives the error of the position, `None` when it is valid.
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
    solution.status = None; // 657
    solution.time = Some(result.time); // 663 and 441
    if let Some(estimate) = &result.estimate {
        // `estpos` at convergence, also when `valsol` rejects it (440-456)
        solution.rr = [
            estimate.position[0],
            estimate.position[1],
            estimate.position[2],
            0.0,
            0.0,
            0.0,
        ];
        solution.covariance = estimate.covariance;
        solution.clock_bias = estimate.clock_bias;
        solution.time_offsets = estimate.time_offsets.clone();
        solution.ns = estimate.satellites;
        solution.age = 0.0;
        solution.writer = VelocityWriter::Zero;
    }
    let mut failure = None;
    match &result.result {
        Ok(single) => {
            solution.status = Some(SolutionStatus::Single); // 459-460
            solution.raim_excluded = single.raim_excluded;
            if let Some(velocity) = single.velocity {
                // `estvel`, 693-695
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
        track.snr_rover[0] = 0.0; // 671-672
        track.snr_base[0] = 0.0;
        track.spp_valid = false; // 701-703
        track.azel = None;
        track.code_residual[0] = None;
        track.phase_residual[0] = None;
    }
    for record in rover_records {
        let track = track_for(tracks, record.satellite, options);
        track.snr_rover[0] = record.snr[0].unwrap_or(0.0); // 674-675
    }
    for record in &result.records {
        let track = track_for(tracks, record.satellite, options);
        if let Some((azimuth, elevation)) = record.azel {
            track.azel = Some([azimuth, elevation]); // 706-707
        }
        if record.used {
            track.spp_valid = true; // 709
            track.code_residual[0] = nonzero(record.residual); // 710
        }
    }
    failure
}

/// The 3 by 3 block of the covariance of the states `first` to `first + 2`, in the order of
/// C `qr` and `qv`: the three variances, then the elements `xy`, `yz` and `zx`. `P(i, j)` is
/// row `i`, column `j` (C `P[i+j*nx]`) and the matrix is not bit-symmetric, so each block
/// names its elements. Position (`src/rtkpos.c:2195-2199`): `xy` is `P[1]` = `(1,0)`, `yz`
/// is `P[1+2*nx]` = `(1,2)` (line 2198), `zx` is `P[2]` = `(2,0)`. Velocity (2204-2208):
/// `xy` is `P[4+3*nx]` = `(4,3)`, `yz` is `P[5+4*nx]` = `(5,4)` (line 2207), `zx` is
/// `P[5+3*nx]` = `(5,3)`. `yz` is the pair `(row, column)` in the block, `(1, 2)` for the
/// position and `(2, 1)` for the velocity.
fn covariance_block(states: &States, first: usize, yz: (usize, usize)) -> [[f64; 3]; 3] {
    let p = |a: usize, b: usize| {
        states.covariance(StateKey::Position(first + a), StateKey::Position(first + b))
    };
    let (xy, yz, zx) = (p(1, 0), p(yz.0, yz.1), p(2, 0));
    [[p(0, 0), xy, zx], [xy, p(1, 1), yz], [zx, yz, p(2, 2)]]
}

/// The relative positioning of one epoch. C: `relpos`, `src/rtkpos.c:1977-2234`, float
/// branch. Gives the error of the step that ended the epoch; the status of the solution is
/// then not changed by the step (it stays as the single point position left it), except
/// where C writes the float solution after a failed iteration (2192-2231).
///
/// With [`RtkOptions::interpolate_base`] the residuals of the base change after their
/// `zdres` and before the age test: see [`interpolate_base`] (C `intpres`, 2022-2024). The
/// time difference `dt` is the value that `intpres` returns, else the plain difference of the
/// two times (2025). It is the age of the solution (2030, with the test of 2031), and it is
/// the time difference of the clock term of the variance (`varerr` of `ddres`, 1384-1391).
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
        ..
    } = rtk;
    let options: &RtkOptions = options;
    let nf = state_frequencies(options); // C nf of relpos, 1986: NF(opt)
    let (rover_records, base_records) = obs.split_at(rover_count);
    for (_, track) in tracks.iter_mut() {
        track.valid = [false; MAX_FREQUENCIES]; // 2003
        track.snr_rover = [0.0; MAX_FREQUENCIES]; // 2004
        track.snr_base = [0.0; MAX_FREQUENCIES]; // 2005
    }
    // 2009: both epochs select the ephemeris with the time of the first rover observation
    let rover_states = satellite_states(rover, rover.time, nav);
    let base_states = satellite_states(base, rover.time, nav);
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
            events.push(RtkEvent::BasePositionError); // 2016
            return Err(error);
        }
    };
    let dt = if options.interpolate_base {
        // 2022-2024: the base residuals change in place, before the age test and `selsat`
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
        rover.time - base.time // 2025
    };
    solution.age = dt as f32; // 2030
    if f64::from(solution.age).abs() > options.max_age {
        let age = f64::from(solution.age);
        events.push(RtkEvent::AgeOfDifferential { age }); // 2032
        return Err(Error::AgeOfDifferential { age });
    }
    let pairs = common_satellites(
        rover_records,
        base_records,
        &base_differences,
        options.elevation_mask,
    );
    if pairs.is_empty() {
        events.push(RtkEvent::NoCommonSatellite); // 2039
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
    update_states(
        states,
        tracks,
        &TimeUpdate {
            tt: *tt,
            solution: &solution.rr,
            base_position,
            obs,
            rover: &rover_index,
            base: &base_index,
            nav,
            options,
        },
        events,
    ); // 2046
    for &(u, r) in &pairs {
        let track = track_for(tracks, rover_records[u].satellite, options);
        for f in 0..nf {
            track.snr_rover[f] = rover_records[u].snr[f].unwrap_or(0.0); // 2052
            track.snr_base[f] = base_records[r].snr[f].unwrap_or(0.0); // 2053
        }
    }
    // C `rtk->sol.time`: `solve` sets it before this function in both branches (the single
    // point position, `src/pntpos.c:441` and `663`, or the observation time,
    // `src/rtkpos.c:2382`). The rover time is the fallback of an unset time; it cannot be
    // reached.
    let solution_time = solution.time.unwrap_or(rover.time);
    let mut xp = states.clone(); // 2057-2059
    let mut stat = Some(SolutionStatus::Float); // 1985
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
                events.push(RtkEvent::RoverPositionError); // 2080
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
            events.push(RtkEvent::TooFewDoubleDifferences { count }); // 2097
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
            events.push(RtkEvent::FilterError); // 2107
            failure = Some(error);
            stat = None;
            break;
        }
    }
    // 2115: the zero differences again, with the updated position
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
        ); // 2118
        post_fit_test(&dd.trace, dd.baseline.as_ref(), events); // 2121
        trace.extend(dd.trace);
        baseline_residuals.extend(dd.baseline);
        // `valpos` always gives 1, so the line 2137 (`stat=SOLQ_NONE`) can not be reached
        *states = xp; // 2124-2125
        solution.ns = 0; // 2128
        for &(u, _) in &pairs {
            let track = track_for(tracks, rover_records[u].satellite, options);
            for f in 0..nf {
                if !track.valid[f] {
                    continue; // 2130
                }
                track.outage[f] = 0; // 2131
                if f == 0 {
                    solution.ns += 1; // 2132
                }
            }
        }
        if solution.ns < MIN_VALID_SATELLITES {
            stat = Some(SolutionStatus::Dgps); // 2135
        }
    }
    // the float solution, also when `stat` is `None` (2192-2209)
    solution.rr[..POSITION_STATES].copy_from_slice(&position(states)); // 2194
    solution.covariance = covariance_block(states, 0, POSITION_YZ);
    if options.dynamics {
        for (i, out) in solution.rr[VELOCITY_STATE..].iter_mut().enumerate() {
            *out = states.value(StateKey::Position(VELOCITY_STATE + i)); // 2203
        }
        solution.velocity_covariance = covariance_block(states, VELOCITY_STATE, VELOCITY_YZ);
        solution.writer = VelocityWriter::Filter;
    }
    // 2214-2218: save the phases (KD-RK6 of the module documentation of `rtklib2_core::rtk`)
    save_phases(tracks, obs, options);
    // 2219-2227
    for (_, track) in tracks.iter_mut() {
        for f in 0..nf {
            if track.slip[f] & LLI_SLIP != 0 {
                track.slip_count[f] = track.slip_count[f].wrapping_add(1); // 2222
            }
            if track.valid[f] && track.lock[f] < 0 {
                track.lock[f] += 1; // 2224-2226, `nfix` is 0
            }
        }
    }
    if let Some(stat) = stat {
        solution.status = Some(stat); // 2231
    }
    failure.map_or(Ok(()), Err)
}

/// The post-fit residual test. C: `valpos`, `src/rtkpos.c:1948-1969`: for each row with
/// `v*v > thres*thres * R[i+i*nv]`, the message "large residual". `R` on the diagonal is the
/// variance of the first satellite plus the one of the second (`ddcov`, 1112). It always
/// gives 1.
///
/// The rows are the double differences of `trace` in order, then the baseline length row of
/// `baseline` when there is one: it is the last row of C `v` (1431-1433). Its diagonal element
/// is the variance of the reference (0.0) plus the variance of the row, and its event has no
/// satellites, the kind [`ResidualKind::BaselineLength`] and the frequency 0 (C prints it as
/// "sat= 0- 0 C1", 1960-1966).
fn post_fit_test(
    trace: &[DoubleDifference],
    baseline: Option<&BaselineResidual>,
    events: &mut Vec<RtkEvent>,
) {
    let fact = POST_FIT_THRESHOLD * POST_FIT_THRESHOLD; // 1951
    for row in trace {
        let variance = row.reference_variance + row.satellite_variance;
        if row.residual * row.residual <= fact * variance {
            continue; // 1959
        }
        // `SQRT` of `src/rtkpos.c:61` is `<=0.0`; `sqrt_or_zero` is `<0.0` (`src/rtkcmn.c:3640`).
        // They differ only for -0.0 (sqrt gives -0.0, not 0.0). The variance is a sum of two
        // values of `measurement_variance`: squares times non-negative factors, so it is
        // never -0.0. A negative value and NaN give 0.0 in both rules.
        events.push(RtkEvent::LargeResidual {
            reference: Some(row.reference),
            satellite: Some(row.satellite),
            kind: row.kind,
            frequency: row.frequency,
            residual: row.residual,
            sigma: sqrt_or_zero(variance), // 1965-1966
        });
    }
    if let Some(row) = baseline {
        // `Ri` 0.0 (1150) and `Rj` the square of the sigma (1151): never -0.0, as above
        let variance = BASELINE_REFERENCE_VARIANCE + row.variance; // 1112
        if row.residual * row.residual <= fact * variance {
            return; // 1959, false for NaN
        }
        events.push(RtkEvent::LargeResidual {
            reference: None,
            satellite: None,
            kind: ResidualKind::BaselineLength,
            frequency: 0,
            residual: row.residual,
            sigma: sqrt_or_zero(variance), // 1965-1966
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::obs::SignalObs;
    use crate::signal::Code;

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

    /// Options for GPS only.
    fn gps_only() -> RtkOptions {
        RtkOptions {
            systems: alloc::vec![System::Gps],
            ..RtkOptions::default()
        }
    }

    /// A base position with a norm above half of the earth radius.
    const BASE: [f64; 3] = [4.0e6, 3.0e6, 3.0e6];

    fn empty_nav() -> Navigation {
        Navigation::new(Vec::new(), None)
    }

    /// `procpos` drops the records of other systems (`src/postpos.c:457-460`), `sortobs`
    /// sorts by satellite and drops the second of two records of a satellite (3118-3128).
    /// The records of the epoch: G07, E05, G03 (twice, with different pseudoranges).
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
        let prepared = prepare(&epoch, &[System::Gps]);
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

    /// 461 (`procpos`): an epoch without a record of the systems is skipped. The rover epoch
    /// has only a Galileo record and the systems are GPS: `Err(NoObservations)`, no event.
    /// A call before it left events: they are cleared (the clear is step 1).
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
    #[test]
    fn a_rover_epoch_without_any_record_gives_no_observations() {
        let mut rtk = Rtk::new(gps_only()).unwrap();
        let empty = epoch(start(), Vec::new());
        let result = rtk.solve(&empty, &empty, &EcefPosition::from_raw(BASE), &empty_nav());
        assert_eq!(result, Err(Error::NoObservations));
        assert!(rtk.events().is_empty());
    }

    /// 2373-2380 and 2412-2416: with dynamics a failed single point position does not end the
    /// call; a base epoch with no record of the systems gives the event and the error of
    /// `nr==0`. The events are in the C order: "point pos error", then "no base station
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

    /// `src/rtkpos.c:2194-2208`: each off-diagonal element of the position and velocity blocks
    /// is read from the row and column of C (`P[i+j*nx]` is row i, column j). The matrix has
    /// `P(i, j) = 100 + 10 * i + j`, so `P(i, j) != P(j, i)`. Expected values from the C index
    /// rule, written by hand: position `xy` = P(1,0) = 110, `yz` = P(1,2) = 112, `zx` = P(2,0)
    /// = 120; velocity `xy` = P(4,3) = 143, `yz` = P(5,4) = 154, `zx` = P(5,3) = 153.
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

    /// The skip of the single point position (2373-2382) leaves no RAIM exclusion of an earlier
    /// epoch in the result: `raim_excluded` is `None`, as after a failed single point position.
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

    /// 2373 and 2382: the single point position is skipped when the variance of position
    /// state 0 is negative; then there is no `PointPositionFailed` event and the solution
    /// time is the rover time. The input is that of the test of the empty base epoch (with
    /// "always" the event would be there). The NaN case of line 2373 cannot be held after a
    /// call (known difference D20): see the test of the end check.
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

    /// 2377-2380: without dynamics a failed single point position ends the call with its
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

    /// 2030-2031: C stores the age in a `float` and tests the stored value. The base epoch is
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

    /// C 2377-2380: without dynamics a failed point position returns before `relpos`, so
    /// the base epochs stay empty.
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

    /// C 2412-2416 and 2014-2020: a call that ends before the interpolation (an empty base
    /// epoch; a base position that gives no zero differences) keeps the base epochs as they
    /// were: none, here.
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

    /// C 2022-2025 with `misc-timeinterp` off and on. One satellite, an empty navigation, a
    /// valid base position, `max_age` 15. Call 1: rover at 0 s, base at +20 s, so `tt` is -20
    /// (1453 or 2025) and the age test fails (2031-2032) in both modes. With the option the
    /// first call saves the base epoch (1457-1461); without it nothing is saved. Call 2: rover
    /// at +30 s, base at +50 s. Off: `dt` is -20 again (2025) and nothing is saved. On: `tt` is
    /// -20, `ttb` is 10 (1466), 10 is not above 30 and not equal to -20 (1468), the result is
    /// 10 (1502) and it is not above 15, so the call goes on to the common satellites and ends
    /// with no common satellite (2039); the age of the solution is 10.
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

    /// C 1958-1966: the baseline row is the last row of `v`. `R` on its diagonal is 0.0 + 0.25.
    /// With `v` 2.5: 6.25 > 16 * 0.25 = 4, so the event comes, after the event of the double
    /// difference (residual 3.0, variances 0.25 and 0.0: 9 > 4), with no satellites, the kind
    /// `BaselineLength`, the frequency 0 and `sigma` 0.5. With `v` 2.0: 4 == 4, no event (the
    /// strict test of 1959); a negative residual of the same size is the same.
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

    /// C 1959 with NaN: `v*v<=fact*R` is false for a NaN residual or a NaN variance, so the
    /// event comes, with `sigma` 0.0 for a NaN variance (`SQRT`, `src/rtkpos.c:61`). No panic.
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
    /// read: `procpos` drops that record first (`src/postpos.c:457-460`).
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

    /// Options for GPS and Galileo.
    fn gps_and_galileo() -> RtkOptions {
        RtkOptions {
            systems: Vec::from([System::Gps, System::Galileo]),
            ..RtkOptions::default()
        }
    }

    /// E05 with the values of `full_record`, the L1C pseudorange `l1c` in place of its own,
    /// and an L8Q signal with only the pseudorange `l8q`. 8Q is Galileo band 8, frequency
    /// index 4, which no record slot holds (C `NFREQ` is 4 in the reference build).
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
        });
        obs
    }

    /// C `satposs` reads only the slots below `NFREQ` (`src/ephemeris.c:797`), so the 8Q
    /// pseudorange of E05 (frequency index 4), which no record slot holds, is never read:
    /// with no L1C pseudorange E05 has no satellite state, and a value that is not finite
    /// there is not refused, in the rover or in the base (with the interpolation of the base,
    /// whose kept base epochs keep it).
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
    /// `NotFinite`, and the engine is as before the call (without the refusal, line 2382
    /// would set the solution time).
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

    /// Known difference D20: the check of the solution copy reads every value.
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

    // Source-derived: UBX/RTCM write code independently of P; RTK reads that code for
    // phase frequency (ublox.c:534-541, rtcm3.c:2248-2270, rtkpos.c:990-1000).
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
