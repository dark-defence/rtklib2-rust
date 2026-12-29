// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The time interpolation of the base residuals, used by the RTK engine when
//! [`RtkOptions::interpolate_base`] is `true`.
//!
//! The caller pairs the epochs: the base epoch is the first one with a time after the rover
//! time minus 0.025 s, so it is less than 0.025 s before the rover epoch, or after it. In a
//! backward run it is the first one, from the end, with a time before the rover time plus
//! 0.025 s. [`interpolate_base`] keeps the base epochs of earlier calls and mixes the
//! residuals of the two base epochs linearly to the rover time.
//!
//! Kept from C:
//!
//! * The test of the age and the test of equal time differences are strict and exact
//!   (`|ttb| > 2 * max age` and `ttb == tt`). The exact compare is true only for the
//!   same base epoch, and it guards the division by `ttb - tt`.
//! * The satellite states of the saved records come from the ephemeris that is selected with
//!   the rover time, as for every base record, so one double difference uses
//!   one ephemeris set.
//! * A missing value on either side gives no value.
//! * When the function goes on to the interpolation, the value that it gives is the time
//!   difference of the saved epoch when its absolute value is smaller, else the one of the
//!   current epoch (also on a tie). It is the distance to the nearer base epoch, where
//!   the error of a linear interpolation is 0 (it is largest midway). Where the function
//!   returns earlier, it gives the one of the current epoch.
//!
//! Different from C:
//!
//! * KD-RK1 of the module documentation of `rtklib2_core::rtk`: two base epochs are kept.
//! * KD-RK2 of the module documentation of `rtklib2_core::rtk`: with the ionosphere-free
//!   combination the slip flags of both slots count.
//! * KD-RK3 of the module documentation of `rtklib2_core::rtk`: a slip clears the phase only.
//! * KD-RK4 of the module documentation of `rtklib2_core::rtk`: a satellite without a saved
//!   record has no residual.
//!
//! # Not a number
//!
//! A residual that is NaN is not "no value": it goes into the formula and gives NaN, as in C
//! (a compare with 0.0 is false for NaN). The two time differences are finite when the times
//! are. A NaN time gives a NaN time difference: the tests of the time difference and of the
//! age are false for NaN, so the function goes on as C does. A NaN base position gives NaN
//! residuals for the saved records that have a satellite state ([`zero_difference`] does not
//! test for it), and interpolated NaN residuals are NaN. No function here panics.

use super::residuals::{ZeroDifference, nonzero, zero_difference};
use super::slip::{DTTOL, LLI_SLIP, slot_flag, state_frequencies};
use super::state::ObsRecord;
use super::{Receiver, RtkOptions};
use crate::coord::EcefPosition;
use crate::ephemeris::Navigation;
use crate::obs::ObsEpoch;
use crate::time::Time;
use alloc::vec::Vec;

/// The factor of the maximum age: the saved base epoch is not used when its time difference
/// to the rover is above this many times [`RtkOptions::max_age`]. RTKLIB-EX value.
const BASE_AGE_FACTOR: f64 = 2.0;

/// A base epoch that [`interpolate_base`] keeps between the calls.
#[derive(Clone, Debug)]
pub(super) struct SavedBase {
    /// The epoch of the saved records: the time and the records in
    /// the form that the satellite states read.
    pub(super) epoch: ObsEpoch,
    /// The saved records.
    pub(super) records: Vec<ObsRecord>,
}

/// The two latest base epochs that [`interpolate_base`] got. C keeps one epoch; the second
/// one is known difference KD-RK1 of the module documentation of `rtklib2_core::rtk`.
#[derive(Clone, Debug, Default)]
pub(super) struct BaseEpochs {
    /// The last base epoch that a call got; `None` before the first call.
    pub(super) latest: Option<SavedBase>,
    /// The base epoch that came before `latest`; `None` until a second base epoch came.
    pub(super) previous: Option<SavedBase>,
}

/// The inputs of [`interpolate_base`] that it only reads.
pub(super) struct BaseInterpolation<'a> {
    /// The time of the first rover record.
    pub(super) rover_time: Time,
    /// The current base epoch.
    pub(super) base: &'a ObsEpoch,
    /// The records of the current base epoch.
    pub(super) base_records: &'a [ObsRecord],
    /// The base position.
    pub(super) base_position: &'a EcefPosition,
    /// The options: the maximum age, the frequencies, the models.
    pub(super) options: &'a RtkOptions,
    /// The navigation data.
    pub(super) nav: &'a Navigation,
}

/// Interpolates the base residuals to the rover time.
///
/// `base_differences` are the zero differences of the current base records;
/// they change in place. `bases` are the base epochs of the earlier calls.
/// The steps are:
///
/// 1. `tt` is the rover time minus the base time.
/// 2. The current base epoch becomes the latest one; a new latest epoch (another time) moves
///    the old one to the previous one (KD-RK1; C saves the epoch in step 3 only).
/// 3. When there is no previous epoch, or `|tt|` is below 0.025 s, nothing else changes, and
///    `tt` is the result.
/// 4. `ttb` is the rover time minus the time of the previous epoch. When `|ttb|` is
///    above twice the maximum age, or `ttb` equals `tt`, the result is `tt` and nothing
///    changes.
/// 5. The satellite states of the previous records are taken with the rover time, and
///    their residuals with the base position. When the residuals fail (a base
///    position that is not valid), the result is `tt` and nothing changes.
/// 6. For each current record, each slot of the phase and of the code becomes `(ttb*current -
///    tt*previous)/(ttb - tt)`, or no value when either residual is missing, or (phase only)
///    a slip flag is set in either record (see [`combine`]).
/// 7. The result is `ttb` when `|ttb| < |tt|`, else `tt`.
///
/// The result is the time difference that the caller uses as the age of the solution and in
/// the clock term of the variance. A NaN residual is not "no value" (see the module doc); the
/// other arguments cannot make the function panic.
pub(super) fn interpolate_base(
    bases: &mut BaseEpochs,
    input: &BaseInterpolation,
    base_differences: &mut [ZeroDifference],
) -> f64 {
    let tt = input.rover_time - input.base.time;
    let is_new = bases
        .latest
        .as_ref()
        .is_none_or(|latest| latest.epoch.time != input.base.time);
    if is_new {
        bases.previous = bases.latest.take();
        bases.latest = Some(SavedBase {
            epoch: input.base.clone(),
            records: input.base_records.to_vec(),
        });
    }
    let Some(previous) = bases.previous.as_ref() else {
        return tt;
    };
    if tt.abs() < DTTOL {
        return tt;
    }
    let ttb = input.rover_time - previous.epoch.time;
    if ttb.abs() > input.options.max_age * BASE_AGE_FACTOR || ttb == tt {
        return tt;
    }
    let states = super::relative::satellite_states(
        &previous.epoch,
        input.rover_time,
        input.nav,
        input.options.ephemeris,
    );
    let Ok(saved_differences) = zero_difference(
        Receiver::Base,
        &previous.records,
        &states,
        input.base_position,
        input.options,
        input.nav,
    ) else {
        return tt;
    };
    combine(
        input.base_records,
        base_differences,
        (&previous.records, &saved_differences),
        state_frequencies(input.options),
        (tt, ttb),
        input.options,
    );
    if ttb.abs() < tt.abs() { ttb } else { tt }
}

/// The loops that make the current residuals take the interpolated values.
///
/// `records` and `current` are the current base records and their zero differences;
/// `saved_records` and `saved` are the same for the saved epoch. `slots` is the number of
/// slots of the phase and of the code. For each current record, for each slot `f`
/// below `slots`: the phase gets the value of [`interpolate`], or no value when one of the two
/// is missing or the slip bit is set in either record ([`slipped`]). The code gets
/// the same value, or no value when one of the two is missing; a slip bit does not clear it
/// (KD-RK3). A record without a saved record of its satellite gets no value in each slot
/// below `slots` (KD-RK4). The slots from `slots` on do not change. `times` is `(tt, ttb)`:
/// the time differences of the rover to the current and to the saved epoch.
fn combine(
    records: &[ObsRecord],
    current: &mut [ZeroDifference],
    (saved_records, saved): (&[ObsRecord], &[ZeroDifference]),
    slots: usize,
    times: (f64, f64),
    options: &RtkOptions,
) {
    for (record, difference) in records.iter().zip(current.iter_mut()) {
        let found = saved_records
            .iter()
            .position(|saved_record| saved_record.satellite == record.satellite)
            .and_then(|j| Some((saved_records.get(j)?, saved.get(j)?)));
        let Some((saved_record, saved_difference)) = found else {
            for (phase, code) in difference
                .phase
                .iter_mut()
                .zip(difference.code.iter_mut())
                .take(slots)
            {
                *phase = None; // KD-RK4
                *code = None;
            }
            continue;
        };
        let values = difference
            .phase
            .iter_mut()
            .zip(difference.code.iter_mut())
            .zip(saved_difference.phase.iter().zip(&saved_difference.code))
            .enumerate()
            .take(slots);
        for (slot, ((phase, code), (saved_phase, saved_code))) in values {
            let slip = slipped(record, slot, options) || slipped(saved_record, slot, options);
            *phase = merge(*phase, *saved_phase, slip, times);
            *code = merge(*code, *saved_code, false, times);
        }
    }
}

/// The slip flag of a state slot of one record. RTKLIB-EX reads slot 0 only with the
/// ionosphere-free combination. Here the flag of the second slot of the combination counts
/// too (KD-RK2).
fn slipped(record: &ObsRecord, slot: usize, options: &RtkOptions) -> bool {
    slot_flag(options, record.satellite.system(), slot, LLI_SLIP, |slot| {
        record.lli[slot]
    })
}

/// One residual: no value when either value is missing or `slip` is set, else
/// the interpolated value; a result of exactly 0.0 is no value, as everywhere in the engine
/// ([`nonzero`]).
fn merge(current: Option<f64>, saved: Option<f64>, slip: bool, times: (f64, f64)) -> Option<f64> {
    match (current, saved) {
        (Some(current), Some(saved)) if !slip => nonzero(interpolate(current, saved, times)),
        _ => None,
    }
}

/// The interpolated residual: `(ttb*p - tt*q) / (ttb - tt)`, with `p` the current and `q` the
/// saved residual, `times` = `(tt, ttb)`. The operations are in the order of RTKLIB-EX. NaN
/// in any argument gives NaN; `ttb == tt` gives NaN or an infinity (the caller does not get
/// here with equal values).
fn interpolate(current: f64, saved: f64, (tt, ttb): (f64, f64)) -> f64 {
    (ttb * current - tt * saved) / (ttb - tt)
}

#[cfg(test)]
mod tests {
    use super::super::RtkIonosphere;
    use super::*;
    use crate::sat::{Satellite, System};
    use crate::signal::Code;

    // Expected values are worked out by hand from the rules of RTKLIB-EX (source read), with
    // exact binary numbers; a test of a known difference takes the rule of its label.

    fn g(prn: u8) -> Satellite {
        Satellite::new(System::Gps, prn).unwrap()
    }

    /// The rover time of the tests; `at(s)` is `s` seconds after it.
    fn at(seconds: f64) -> Time {
        Time::from_gps_week(2000, 100.0).unwrap() + seconds
    }

    /// A base position with a norm above half of the earth radius.
    const BASE: [f64; 3] = [4.0e6, 3.0e6, 3.0e6];

    fn record(satellite: Satellite, time: Time, lli: [u8; 4]) -> ObsRecord {
        ObsRecord {
            satellite,
            receiver: Receiver::Base,
            time,
            code: [Some(Code::L1C), Some(Code::L2W), None, None],
            phase: [None; 4],
            pseudorange: [None; 4],
            doppler: [None; 4],
            snr: [None; 4],
            pseudorange_std: [0.0; 4],
            phase_std: [0.0; 4],
            lli,
        }
    }

    fn epoch(time: Time) -> ObsEpoch {
        ObsEpoch {
            time,
            satellites: Vec::new(),
            code_selection: None,
        }
    }

    /// A zero difference with values in the slots 0 and 1 of the phase and of the code.
    fn difference(phase: [f64; 2], code: [f64; 2]) -> ZeroDifference {
        ZeroDifference {
            phase: [Some(phase[0]), Some(phase[1]), None, None],
            code: [Some(code[0]), Some(code[1]), None, None],
            ..ZeroDifference::default()
        }
    }

    // ---- interpolate_base ----

    /// One call of `interpolate_base` with the rover at `at(0.0)`, the current base epoch at
    /// `at(base)` (so `tt` is `-base`) and a saved epoch at `at(saved)` (so `ttb` is
    /// `-saved`), or none. The navigation is empty, so the satellite states of the saved
    /// records are `None` and every residual of the saved records is missing: a call that
    /// goes on to the interpolation sets the residuals of the base in the slots below the
    /// number of state frequencies of the options to `None`, and a call that returns before
    /// it does not.
    struct Call {
        base: f64,
        saved: Option<f64>,
        position: [f64; 3],
        options: RtkOptions,
        /// The current residuals of the base.
        current: ZeroDifference,
    }

    struct Outcome {
        result: f64,
        bases: BaseEpochs,
        residuals: ZeroDifference,
    }

    impl Call {
        /// The call of the tests: the current base at `base` s and the one of the earlier call
        /// at `saved` s after the rover time, a valid base position.
        fn new(base: f64, saved: Option<f64>) -> Call {
            Call {
                base,
                saved,
                position: BASE,
                options: RtkOptions::default(),
                current: difference([1.0, 3.0], [2.0, 4.0]),
            }
        }

        fn run(&self) -> Outcome {
            let base = epoch(at(self.base));
            let records = [record(g(1), at(self.base), [0; 4])];
            let nav = Navigation::new(Vec::new(), None);
            // the earlier call got the epoch at `saved`: it is the latest one; it is also put as
            // the previous one, which only a call at the same time reads
            let saved = self.saved.map(|offset| SavedBase {
                epoch: epoch(at(offset)),
                records: alloc::vec![record(g(1), at(offset), [0; 4])],
            });
            let mut bases = BaseEpochs {
                latest: saved.clone(),
                previous: saved,
            };
            let mut residuals = [self.current.clone()];
            let result = interpolate_base(
                &mut bases,
                &BaseInterpolation {
                    rover_time: at(0.0),
                    base: &base,
                    base_records: &records,
                    base_position: &EcefPosition::from_raw(self.position),
                    options: &self.options,
                    nav: &nav,
                },
                &mut residuals,
            );
            let [residuals] = residuals;
            Outcome {
                result,
                bases,
                residuals,
            }
        }
    }

    fn unchanged() -> ZeroDifference {
        difference([1.0, 3.0], [2.0, 4.0])
    }

    /// A zero difference with a value in each of the slots 0 to 2 of the phase and of the code.
    fn three_slots() -> ZeroDifference {
        ZeroDifference {
            phase: [Some(1.0), Some(2.0), Some(3.0), None],
            code: [Some(4.0), Some(5.0), Some(6.0), None],
            ..ZeroDifference::default()
        }
    }

    fn missing() -> ZeroDifference {
        ZeroDifference::default()
    }

    /// With nothing saved the current epoch is saved, the result is `tt` and the
    /// residuals do not change. The base is 30 s after the rover: `tt` is -30.
    #[test]
    fn the_first_call_saves_the_epoch_and_returns_tt() {
        let out = Call::new(30.0, None).run();
        assert_eq!(out.result, -30.0);
        let latest = out.bases.latest.expect("latest");
        assert_eq!(latest.epoch.time, at(30.0));
        assert_eq!(latest.records, [record(g(1), at(30.0), [0; 4])]);
        assert!(out.bases.previous.is_none());
        assert_eq!(out.residuals, unchanged());
    }

    /// `|tt| < 0.025` stops with `tt`: 0.02 stops, 0.025 goes on, so the residuals become
    /// missing (the saved residuals are). The current epoch is the latest one in both cases,
    /// the epoch before it is the previous one.
    #[test]
    fn a_base_within_the_tolerance_is_used_as_it_is() {
        let near = Call::new(0.02, Some(-20.0)).run();
        assert_eq!(near.result, -0.02);
        assert_eq!(near.bases.latest.expect("latest").epoch.time, at(0.02));
        assert_eq!(near.bases.previous.expect("previous").epoch.time, at(-20.0));
        assert_eq!(near.residuals, unchanged());
        let edge = Call::new(0.025, Some(-20.0)).run();
        assert_eq!(edge.bases.latest.expect("latest").epoch.time, at(0.025));
        assert_eq!(edge.bases.previous.expect("previous").epoch.time, at(-20.0));
        assert_eq!(edge.residuals, missing());
        assert_eq!(edge.result, -0.025);
    }

    /// The epochs of the rover grid 0, 30, 60, 90 s with the base epochs that the caller pairs
    /// (the first base epoch after the rover time minus 0.025 s): 15, 75, 75, 135 s. At the
    /// last call the epoch before the current one is the one at 75 s, `ttb` is 15 and `tt` is
    /// -45, so the result is 15. RTKLIB-EX keeps the epoch at 15 s (no base epoch is within
    /// 0.025 s of a rover epoch) and gives `ttb` 75 and `tt` -45: the result -45. All numbers
    /// are exact in `f64`. The residuals show that the repeated base epoch of call 3 moves
    /// nothing.
    ///
    /// Source: known difference KD-RK1 of the module documentation of
    /// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
    #[test]
    fn base_epochs_off_the_rover_grid_use_the_epoch_before() {
        let nav = Navigation::new(Vec::new(), None);
        let options = RtkOptions {
            max_age: 60.0,
            ..RtkOptions::default()
        };
        let mut bases = BaseEpochs::default();
        let mut results = Vec::new();
        let mut after = Vec::new();
        for (rover, base) in [(0.0, 15.0), (30.0, 75.0), (60.0, 75.0), (90.0, 135.0)] {
            let epoch = epoch(at(base));
            let records = [record(g(1), at(base), [0; 4])];
            let mut residuals = [difference([1.0, 3.0], [2.0, 4.0])];
            let result = interpolate_base(
                &mut bases,
                &BaseInterpolation {
                    rover_time: at(rover),
                    base: &epoch,
                    base_records: &records,
                    base_position: &EcefPosition::from_raw(BASE),
                    options: &options,
                    nav: &nav,
                },
                &mut residuals,
            );
            results.push(result);
            let [residuals] = residuals;
            after.push(residuals);
        }
        // call 1: no epoch before, tt -15; call 2: tt -45, ttb 15; call 3: the same base
        // epoch, tt -15 and ttb 45; call 4: tt -45, ttb 15
        assert_eq!(results, [-15.0, 15.0, -15.0, 15.0]);
        // call 1 returns before the interpolation; calls 2 to 4 go on with the epoch before,
        // whose residuals are missing, so the residuals become missing; call 3 repeats the
        // base epoch at 75 s and keeps the epoch at 15 s as the one before
        assert_eq!(after, [unchanged(), missing(), missing(), missing()]);
        assert_eq!(bases.previous.expect("previous").epoch.time, at(75.0));
        assert_eq!(bases.latest.expect("latest").epoch.time, at(135.0));
    }

    /// A saved epoch with `|ttb|` above twice the maximum age (30 s) gives `tt` and
    /// no change; with `|ttb|` equal to 60 s the function goes on (the strict `>`).
    #[test]
    fn a_saved_epoch_that_is_too_old_is_not_used() {
        let old = Call::new(30.0, Some(-61.0)).run();
        assert_eq!(old.result, -30.0);
        assert_eq!(old.residuals, unchanged());
        assert_eq!(old.bases.previous.expect("previous").epoch.time, at(-61.0));
        let edge = Call::new(30.0, Some(-60.0)).run();
        assert_eq!(edge.residuals, missing());
        assert_eq!(edge.result, -30.0);
    }

    /// `ttb == tt` gives `tt` and no change. A saved epoch at the time of the
    /// current one has the same time difference. The engine never keeps an epoch before the
    /// current one at the same time (a repeated base epoch moves nothing), so the call builds
    /// that state to test the guard of the division.
    #[test]
    fn equal_time_differences_give_tt_and_no_change() {
        let out = Call::new(30.0, Some(30.0)).run();
        assert_eq!(out.result, -30.0);
        assert_eq!(out.residuals, unchanged());
        // The compare is exact: a saved epoch 1e-6 s later has another difference, so the
        // call goes on and the residuals become missing (the saved ones are).
        let near = Call::new(30.0, Some(30.0 + 1e-6)).run();
        assert_eq!(near.residuals, missing());
        assert_eq!(near.result, -30.0);
    }

    /// When the residuals of the saved records fail (the base position is the
    /// origin) the result is `tt` and nothing changes; the same call with a valid base
    /// position goes on, and its result is `ttb` (20 against 30).
    #[test]
    fn a_failed_residual_of_the_saved_records_gives_tt() {
        let failing = Call {
            position: [0.0; 3],
            ..Call::new(30.0, Some(-20.0))
        };
        let out = failing.run();
        assert_eq!(out.result, -30.0);
        assert_eq!(out.residuals, unchanged());
        let valid = Call::new(30.0, Some(-20.0)).run();
        assert_eq!(valid.result, 20.0);
        assert_eq!(valid.residuals, missing());
    }

    /// The result is `ttb` when `|ttb| < |tt|` (`tt` -40, `ttb` 20 gives 20); `tt`
    /// when `|ttb|` is larger (`tt` -20, `ttb` 40 gives -20); `tt` on a tie (`tt` -30, `ttb`
    /// 30 gives -30). The previous epoch is kept in all three.
    #[test]
    fn the_result_is_the_smaller_time_difference_and_tt_on_a_tie() {
        assert_eq!(Call::new(40.0, Some(-20.0)).run().result, 20.0);
        assert_eq!(Call::new(20.0, Some(-40.0)).run().result, -20.0);
        let tie = Call::new(30.0, Some(-30.0)).run();
        assert_eq!(tie.result, -30.0);
        assert_eq!(tie.bases.previous.expect("previous").epoch.time, at(-30.0));
    }

    /// The number of slots is the number of state frequencies, so with 3 frequencies the
    /// slots 0 to 2 of the phase and of the code become missing (the saved residuals are
    /// missing), and slot 3 stays. The result is `ttb` (20 against 30). With the
    /// ionosphere-free combination it is 1: only slot 0 changes, slot 1 keeps its value.
    #[test]
    fn the_number_of_slots_comes_from_the_options() {
        let three = Call {
            options: RtkOptions {
                frequencies: 3,
                ..RtkOptions::default()
            },
            current: three_slots(),
            ..Call::new(30.0, Some(-20.0))
        };
        let out = three.run();
        assert_eq!(out.result, 20.0);
        assert_eq!(out.residuals.phase, [None; 4]);
        assert_eq!(out.residuals.code, [None; 4]);
        let free = Call {
            options: RtkOptions {
                ionosphere: RtkIonosphere::IonoFree,
                ..RtkOptions::default()
            },
            ..Call::new(30.0, Some(-20.0))
        };
        let out = free.run();
        assert_eq!(out.residuals.phase, [None, Some(3.0), None, None]);
        assert_eq!(out.residuals.code, [None, Some(4.0), None, None]);
    }

    /// A NaN base position does not panic. `zero_difference` does not test for NaN, and here
    /// no satellite state exists, so the saved residuals are missing and the call goes on as
    /// one with a valid position.
    ///
    /// Source: the documented behaviour of this crate (no panic on a NaN input).
    #[test]
    fn a_nan_base_position_does_not_panic() {
        let call = Call {
            position: [f64::NAN; 3],
            ..Call::new(30.0, Some(-20.0))
        };
        let out = call.run();
        assert!(out.result.is_finite());
    }

    /// A NaN time of the base epoch gives a NaN `tt`. The tests of the time difference and of
    /// the age are false for NaN, so the call goes on as C does; it does not panic, and the
    /// result is NaN (`|ttb| < |tt|` is false, so it is `tt`). The saved residuals are missing
    /// (no satellite state), so the residuals of the base become missing.
    ///
    /// Source: the documented behaviour of this crate (no panic on a NaN input).
    #[test]
    fn a_nan_base_time_does_not_panic() {
        let out = Call::new(f64::NAN, Some(-20.0)).run();
        assert!(out.result.is_nan());
        assert_eq!(out.residuals, missing());
    }

    // ---- combine ----

    fn times() -> (f64, f64) {
        (-30.0, 30.0)
    }

    fn one(phase: [f64; 2], code: [f64; 2]) -> Vec<ZeroDifference> {
        alloc::vec![difference(phase, code)]
    }

    fn records_of(satellites: &[u8], lli: [u8; 4]) -> Vec<ObsRecord> {
        let time = at(0.0);
        satellites
            .iter()
            .map(|&prn| record(g(prn), time, lli))
            .collect()
    }

    /// Runs `combine` for one satellite with the given `lli` of the current and the saved
    /// record and the given slots; the current values are (1, 10) phase and (2, 20) code, the
    /// saved ones (3, 30) and (4, 40).
    fn combined(lli: [u8; 4], saved_lli: [u8; 4], slots: usize) -> ZeroDifference {
        combined_with(lli, saved_lli, slots, &RtkOptions::default())
    }

    fn combined_with(
        lli: [u8; 4],
        saved_lli: [u8; 4],
        slots: usize,
        options: &RtkOptions,
    ) -> ZeroDifference {
        let records = records_of(&[1], lli);
        let saved_records = records_of(&[1], saved_lli);
        let mut current = one([1.0, 10.0], [2.0, 20.0]);
        let saved = one([3.0, 30.0], [4.0, 40.0]);
        combine(
            &records,
            &mut current,
            (&saved_records, &saved),
            slots,
            times(),
            options,
        );
        current.remove(0)
    }

    /// `(ttb*p - tt*q)/(ttb - tt)`. With `tt` -30, `ttb` 30, `p` 1, `q` 3 the value is
    /// (30 + 90)/60 = 2; with `tt` -10, `ttb` 20, `p` 4, `q` 1 it is (80 + 10)/30 = 3. All
    /// numbers are exact in `f64`. Both slots and both kinds are interpolated.
    #[test]
    fn the_formula_is_the_c_formula() {
        assert_eq!(interpolate(1.0, 3.0, (-30.0, 30.0)), 2.0);
        assert_eq!(interpolate(4.0, 1.0, (-10.0, 20.0)), 3.0);
        let out = combined([0; 4], [0; 4], 2);
        // phase slot 0: (30*1 + 30*3)/60 = 2, slot 1: (300 + 900)/60 = 20
        // code slot 0: (60 + 120)/60 = 3, slot 1: (600 + 1200)/60 = 30
        assert_eq!(out.phase, [Some(2.0), Some(20.0), None, None]);
        assert_eq!(out.code, [Some(3.0), Some(30.0), None, None]);
    }

    /// A slip bit in `lli[1]` of the current record gives no phase in slot 1;
    /// slot 0 is interpolated. The code of slot 1 is interpolated too (the flag belongs to the
    /// phase, KD-RK3). The half-cycle bit (2) is not a slip. The values are exact: slot 1 code
    /// is (30*20 + 30*40)/60 = 30.
    ///
    /// Source: known difference KD-RK3 of the module documentation of
    /// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
    #[test]
    fn a_slip_of_the_current_record_clears_the_phase_only() {
        let out = combined([0, LLI_SLIP, 0, 0], [0; 4], 2);
        assert_eq!(out.phase, [Some(2.0), None, None, None]);
        assert_eq!(out.code, [Some(3.0), Some(30.0), None, None]);
        let half_cycle = combined([0, 2, 0, 0], [0; 4], 2);
        assert_eq!(half_cycle.phase, [Some(2.0), Some(20.0), None, None]);
        assert_eq!(half_cycle.code, [Some(3.0), Some(30.0), None, None]);
    }

    /// The same for a slip bit of the saved record in slot 0: no phase, the code is
    /// (30*2 + 30*4)/60 = 3.
    ///
    /// Source: known difference KD-RK3 of the module documentation of
    /// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
    #[test]
    fn a_slip_of_the_saved_record_clears_the_phase_only() {
        let out = combined([0; 4], [LLI_SLIP, 0, 0, 0], 2);
        assert_eq!(out.phase, [None, Some(20.0), None, None]);
        assert_eq!(out.code, [Some(3.0), Some(30.0), None, None]);
    }

    /// With the ionosphere-free combination (one slot, GPS, 2 frequencies, so the second slot
    /// is 1): a slip bit in slot 1 of the saved record clears the phase of slot 0 (KD-RK2);
    /// the code of slot 0 is interpolated; a flag in slot 2 is not read; with no flag both
    /// are interpolated.
    ///
    /// Source: known difference KD-RK2 of the module documentation of
    /// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
    #[test]
    fn with_the_combination_the_flags_of_both_slots_count() {
        let options = RtkOptions {
            ionosphere: RtkIonosphere::IonoFree,
            frequencies: 2,
            ..RtkOptions::default()
        };
        let saved_slip = combined_with([0; 4], [0, LLI_SLIP, 0, 0], 1, &options);
        assert_eq!(saved_slip.phase, [None, Some(10.0), None, None]);
        assert_eq!(saved_slip.code, [Some(3.0), Some(20.0), None, None]);
        let current_slip = combined_with([0, LLI_SLIP, 0, 0], [0; 4], 1, &options);
        assert_eq!(current_slip.phase, [None, Some(10.0), None, None]);
        let first_slip = combined_with([LLI_SLIP, 0, 0, 0], [0; 4], 1, &options);
        assert_eq!(first_slip.phase, [None, Some(10.0), None, None]);
        let other_slot = combined_with([0, 0, LLI_SLIP, 0], [0; 4], 1, &options);
        assert_eq!(other_slot.phase, [Some(2.0), Some(10.0), None, None]);
        let no_flag = combined_with([0; 4], [0; 4], 1, &options);
        assert_eq!(no_flag.phase, [Some(2.0), Some(10.0), None, None]);
        assert_eq!(no_flag.code, [Some(3.0), Some(20.0), None, None]);
    }

    /// The second slot of the combination comes from the system of the record. With 3
    /// frequencies it is slot 2 for GPS and slot 1 for GLONASS. A slip bit in `lli[1]` of the
    /// saved record: GPS keeps the phase of slot 0, which is (30*1 + 30*3)/60 = 2; GLONASS
    /// has no phase.
    ///
    /// Source: known difference KD-RK2 of the module documentation of
    /// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
    #[test]
    fn the_second_slot_of_the_combination_comes_from_the_system() {
        let options = RtkOptions {
            ionosphere: RtkIonosphere::IonoFree,
            frequencies: 3,
            ..RtkOptions::default()
        };
        let slip = [0, LLI_SLIP, 0, 0];
        for (system, phase) in [(System::Gps, Some(2.0)), (System::Glonass, None)] {
            let satellite = Satellite::new(system, 1).unwrap();
            let mut records = records_of(&[1], [0; 4]);
            let mut saved_records = records_of(&[1], slip);
            records[0].satellite = satellite;
            saved_records[0].satellite = satellite;
            let mut current = one([1.0, 10.0], [2.0, 20.0]);
            let saved = one([3.0, 30.0], [4.0, 40.0]);
            let pair = (saved_records.as_slice(), saved.as_slice());
            combine(&records, &mut current, pair, 1, times(), &options);
            assert_eq!(current[0].phase[0], phase, "{system:?}");
        }
    }

    /// A missing value on either side gives no value, for each kind (the current phase,
    /// the saved code, the saved phase and the current code), each in a slot of its own.
    #[test]
    fn a_missing_value_on_either_side_gives_none() {
        let records = records_of(&[1], [0; 4]);
        let saved_records = records_of(&[1], [0; 4]);
        let mut current = alloc::vec![ZeroDifference {
            phase: [None, Some(10.0), Some(5.0), None],
            code: [Some(2.0), Some(20.0), None, None],
            ..ZeroDifference::default()
        }];
        let saved = alloc::vec![ZeroDifference {
            phase: [Some(3.0), Some(30.0), None, None],
            code: [Some(4.0), None, Some(7.0), None],
            ..ZeroDifference::default()
        }];
        combine(
            &records,
            &mut current,
            (&saved_records, &saved),
            3,
            times(),
            &RtkOptions::default(),
        );
        // slot 0: the current phase is missing; slot 1: the saved code is missing; slot 2: the
        // saved phase and the current code are missing
        assert_eq!(current[0].phase, [None, Some(20.0), None, None]);
        assert_eq!(current[0].code, [Some(3.0), None, None, None]);
    }

    /// A result of exactly 0.0 is no value. With `tt` -1, `ttb` 1, `p`
    /// 1 and `q` -1 the value is (1 - 1)/2 = 0.
    #[test]
    fn a_zero_result_is_none() {
        assert_eq!(merge(Some(1.0), Some(-1.0), false, (-1.0, 1.0)), None);
        assert_eq!(merge(Some(1.0), Some(-3.0), false, (-1.0, 1.0)), Some(-1.0));
    }

    /// A current record without a saved record of its satellite has no residual in the slots
    /// below the slot count (KD-RK4); the slots from the count on keep their values. The
    /// saved record is found by its satellite, not by its place. The current records are G01
    /// and G02, the saved ones G02 and G03.
    ///
    /// Source: known difference KD-RK4 of the module documentation of
    /// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
    #[test]
    fn a_satellite_without_a_saved_record_has_no_residual() {
        let records = records_of(&[1, 2], [0; 4]);
        let saved_records = records_of(&[2, 3], [0; 4]);
        let mut current = alloc::vec![
            ZeroDifference {
                phase: [Some(1.0), Some(10.0), Some(5.0), Some(6.0)],
                code: [Some(2.0), Some(20.0), Some(7.0), Some(8.0)],
                ..ZeroDifference::default()
            },
            difference([1.0, 10.0], [2.0, 20.0])
        ];
        let saved = alloc::vec![
            difference([3.0, 30.0], [4.0, 40.0]),
            difference([500.0, 500.0], [500.0, 500.0])
        ];
        let options = RtkOptions::default();
        combine(
            &records,
            &mut current,
            (&saved_records, &saved),
            2,
            times(),
            &options,
        );
        assert_eq!(current[0].phase, [None, None, Some(5.0), Some(6.0)]);
        assert_eq!(current[0].code, [None, None, Some(7.0), Some(8.0)]);
        assert_eq!(current[1].phase, [Some(2.0), Some(20.0), None, None]);
        assert_eq!(current[1].code, [Some(3.0), Some(30.0), None, None]);
    }

    /// A NaN residual is not "no value". A NaN current or saved residual
    /// gives NaN, a NaN time difference gives NaN, and none of them panics.
    ///
    /// Source: the documented behaviour of this crate (no panic on a NaN input).
    #[test]
    fn a_nan_residual_gives_nan() {
        let nan = f64::NAN;
        let records = records_of(&[1], [0; 4]);
        let mut current = alloc::vec![difference([nan, 10.0], [2.0, nan])];
        let saved = alloc::vec![difference([3.0, nan], [nan, 40.0])];
        combine(
            &records,
            &mut current,
            (&records, &saved),
            2,
            times(),
            &RtkOptions::default(),
        );
        for value in [
            current[0].phase[0],
            current[0].phase[1],
            current[0].code[0],
            current[0].code[1],
        ] {
            assert!(value.is_some_and(f64::is_nan), "{value:?}");
        }
        assert!(interpolate(1.0, 3.0, (nan, 30.0)).is_nan());
        assert!(interpolate(1.0, 3.0, (-30.0, nan)).is_nan());
        assert!(merge(Some(1.0), Some(3.0), false, (nan, nan)).is_some_and(f64::is_nan));
    }

    /// The slots from `slots` on do not change, also when the saved values and
    /// the flags would change them. With 2 slots of 4 the slots 2 and 3 keep their values.
    #[test]
    fn the_slots_from_the_slot_count_on_do_not_change() {
        let records = records_of(&[1], [0, 0, LLI_SLIP, 0]);
        let mut current = alloc::vec![ZeroDifference {
            phase: [Some(1.0), Some(10.0), Some(5.0), Some(6.0)],
            code: [Some(2.0), Some(20.0), Some(7.0), Some(8.0)],
            ..ZeroDifference::default()
        }];
        let saved = alloc::vec![ZeroDifference {
            phase: [Some(3.0), Some(30.0), Some(50.0), None],
            code: [Some(4.0), Some(40.0), None, Some(80.0)],
            ..ZeroDifference::default()
        }];
        combine(
            &records,
            &mut current,
            (&records, &saved),
            2,
            times(),
            &RtkOptions::default(),
        );
        assert_eq!(
            current[0].phase,
            [Some(2.0), Some(20.0), Some(5.0), Some(6.0)]
        );
        assert_eq!(
            current[0].code,
            [Some(3.0), Some(30.0), Some(7.0), Some(8.0)]
        );
    }
}
