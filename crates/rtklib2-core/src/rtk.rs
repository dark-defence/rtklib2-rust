// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Relative positioning (RTK) with a rover and a base station: the options, the public
//! types, and the building blocks of the float engine.
//!
//! This module ports the float path of the C functions `rtkpos` and `relpos`
//! (`src/rtkpos.c:2346` and `1977`), without ambiguity resolution: the rover and base
//! observations give zero-difference residuals (`zdres`), double differences (`ddres`), a time
//! update of the states (`udstate`, with the cycle slip detection `detslp_*`) and a Kalman
//! filter measurement update (`filter`, `src/rtkcmn.c:1479`). The C chain of one epoch is
//! `rtkpos`, then `pntpos` for the rover (not when the variance of the first position state is
//! negative or NaN, `src/rtkpos.c:2373`), then `relpos` with `udstate`, the iterations of
//! `zdres`, `ddres` and `filter`, the post-fit `ddres` and `valpos`. A solution is a float
//! solution (`Float` or `Dgps` of [`crate::spp::SolutionStatus`]); with
//! [`RtkOptions::output_single`] it can be a single point solution when `relpos` ends early or
//! its iteration fails (`src/rtkpos.c:2096-2099`, `2231`).
//!
//! This module holds the engine [`Rtk`] and the types that the engine and its callers
//! share: [`RtkOptions`], [`RtkEvent`] (the C messages `errmsg` of `src/rtkpos.c:366`), the
//! status views [`SatelliteStatus`], [`FrequencyStatus`] and [`RtkStates`] (the C status
//! lines of `rtkoutstat`, `src/rtkpos.c:217-323`) and the rows [`DoubleDifference`] with
//! their pass [`DoubleDifferencePass`] (the C trace lines of `ddres`,
//! `src/rtkpos.c:1418-1420`) and the baseline length rows [`BaselineResidual`] (the C trace
//! line of `constbl`, 1153). The engine is built from crate-private modules, one for each
//! part of the C code:
//!
//! * `state`: the store of the states (C `rtk->x`, `rtk->P`), the satellite tracks (C
//!   `rtk->ssat`) and the observation records;
//! * `atmosphere`: the estimated troposphere and ionosphere: the time update of their
//!   states, the delay of a satellite and the terms of the double differences (C `udtrop`,
//!   `prectrop`, `udion`, `ionmapf`, `ddres`);
//! * `filter`: the measurement update of the states (C `filter`);
//! * `residuals`: the zero-difference residuals, the common satellites, the double
//!   differences and the baseline length row (C `zdres`, `selsat`, `ddres`, `constbl`);
//! * `interpolation`: the time interpolation of the base residuals (C `intpres`);
//! * `slip`: the cycle slip detectors (C `detslp_*`), the save of the phases (C `relpos`,
//!   `src/rtkpos.c:2214-2218`) and the slot helpers that the residuals and the bias update
//!   share (C `NF`, `seliflc`, `sdobs`, `sat2freq`, the ionosphere-free coefficients);
//! * `update`: the time update of the states (C `udstate`);
//! * `relative`: one epoch (C `rtkpos` and `relpos`) with the solution that C keeps between
//!   the epochs.
//!
//! # Memory
//!
//! The store keeps only the states in use, with a dense covariance of these states; C keeps
//! a dense matrix of all possible states (425 x 425 values, 1.44 MB, for two frequencies with
//! dynamics). With `n` states in use and `m` double differences, the measurement update
//! (`filter::update`) makes each of its buffers with the capacity of its length and frees
//! each buffer when its last reader is done. The count below is from the code, not a
//! measured value; the unit test `rtk::filter::tests::the_buffers_have_the_exact_capacity`
//! checks that a buffer has the capacity of its length. The buffers alive at the same time
//! are, in `f64` values:
//!
//! * `P`, `H`, `F`, `x`, `Q` and its inverse (at the inversion): `n^2 + 2nm + 2m^2 + n`;
//! * `P`, `H`, `F`, the inverse, `K` and `x` (after `K`): `n^2 + 3nm + m^2 + n`;
//! * `P`, `H`, `K`, the new `x` and `I - K H'`: `2n^2 + 2nm + n`;
//! * `P`, `I - K H'`, the new `P` and the new `x`: `3n^2 + n`.
//!
//! These buffers take `8 * max` of these four numbers in bytes. The count leaves out: the
//! store, the satellite tracks, the two base epochs that the interpolation keeps, the rows
//! that [`Rtk::double_differences`] and [`Rtk::baseline_residuals`] keep (one row for each
//! double difference or baseline row of each pass of the last call), the caller's rows and
//! `R`, the list of the keys, the work memory of the inversion inside `geometry::invert` (the
//! copy of `Q` and the inverse, each `m x m`, and the pivot and scale lists of `m` values),
//! and the overhead of the allocator. Each call also keeps a copy of the engine from the input
//! test to its end, to give back the state of a refused call (D20): one more store, the
//! tracks, the solution and the two saved base epochs. GPS only with 10 satellites, L1 and
//! L2, with dynamics (n = 29, m = 36): the first number is the largest, 5550 values, 44400
//! bytes. 40 satellites of four systems (n = 89, m = 144): the first is again the largest,
//! 75114 values, 600912 bytes.
//!
//! # Known differences from C
//!
//! K11: the inverse of the measurement update is C `matinv`; `geometry::invert_finite` gives
//! `None` (an error) for an inverse with a value that is not finite, where C goes on.
//! D12: events have no length limit (C `MAXERRMSG`, `src/rtklib.h:290`).
//!
//! D14: only the bits 0 and 1 of the LLI are read. C puts the bits 0x40 and 0x80 of a decoder
//! into the saved rover LLI by the OR of line 719 (`src/rtkpos.c`), and only in a forward run
//! (693, 698). RINEX input is equal, because the C reader keeps only the bits 0 and 1
//! (`src/rinex.c:834`). The full text is in the source file `rtk/slip.rs`.
//!
//! D19: for a GLONASS satellite with no ephemeris record, C takes the channel from an observation
//! header line `GLONASS SLOT / FRQ #` that lists the satellite (`src/rtkcmn.c:780-782`,
//! `src/rinex.c:490-497`). The port keeps no such table, so a G1 or G2 code of that satellite has
//! no frequency. With broadcast ephemeris the satellite has no position and no residual
//! (`src/rtkpos.c:1053`). With an elevation mask of 0 or below it is still a common satellite (base
//! elevation 0, lines 1996 and 475); then C adds a phase bias state for it (918-920), and from the
//! next epoch on that state is part of the offset that `udbias` adds to every phase bias of the
//! frequency (906-915). Without the ionosphere-free combination, in a double difference of two
//! GLONASS satellites with different channels the offset does not cancel (1320), so the float
//! position and the events (C 747, 851) can differ. With it the biases are in m and a common
//! offset cancels in the double difference (1327): the float position is the same except in the
//! last bits, but the bias values and the events (C 747, 851) can differ.
//!
//! D20: a value that is not finite (NaN or infinity) is refused. A pseudorange, phase,
//! Doppler or SNR of a record of the systems, a record time or a base position that is not
//! finite gives [`Error::NotFinite`] before any step. A call that ends with a value that is not
//! finite in the states, their covariance, the satellite tracks, the solution or the time
//! since the last epoch gives [`Error::NotFinite`] in place of its result, and the engine
//! goes back to the state of before the call. C tests no value: a NaN phase gives a NaN bias
//! in `udbias`, the offset of `src/rtkpos.c:906-916` adds it to every phase bias of the
//! frequency, `filter` (`src/rtkcmn.c:1479-1503`) and the copy of `src/rtkpos.c:2124-2125`
//! store NaN states, C prints a solution line with NaN values, and `pntpos` of the next epoch
//! starts from that position (`src/pntpos.c:413`) and fails. On data where every value is
//! finite the results are those of C. A refused value can also be one that C does not keep,
//! for example a Doppler: C `estvel` then gives no velocity (`src/pntpos.c:608-630`) and the
//! slip test by Doppler skips it (`src/rtkpos.c:780`, `796`), so C writes its usual solution line.
//!
//! KD-RK1: with the time interpolation of the base (`interpolate_base` option), the engine
//! keeps the last two base epochs that it got and interpolates between the current one and the
//! one before it. C replaces its saved base epoch only when a base epoch is less than 0.025 s
//! from a rover epoch (`src/rtkpos.c:1457-1461`), so with base epochs off the rover time grid
//! it interpolates against an ever older epoch. The results are those of C when the
//! interpolation gets each base epoch at least once with a rover epoch less than 0.025 s from
//! it (base epochs on the rover grid); a rover epoch at the time of a base epoch that is
//! missing, or that ends before the relative step, can give other results.
//!
//! KD-RK2: with the time interpolation and the ionosphere-free combination, a slip flag on slot
//! 0 or on the second slot of the combination, in the current or the saved base record, clears
//! the interpolated phase. C reads only the flag of slot 0 (`LLI[k%nf]` with `nf` 1,
//! `src/rtkpos.c:1494-1495`).
//!
//! KD-RK3: with the time interpolation, a slip flag clears only the phase; the code is still
//! interpolated. C clears both (`src/rtkpos.c:1494-1496`). The flag belongs to the phase: the C
//! RINEX reader takes it only from a phase field (`src/rinex.c:920-921`).
//!
//! KD-RK4: with the time interpolation, when the base residuals are interpolated, a base
//! satellite with no record in the epoch before has no residual in the current epoch. C keeps
//! its residual at the base time (`src/rtkpos.c:1486-1488`) while the other residuals move to
//! the rover time and the age is that of the interpolation; for a value missing on one side C
//! gives no value (1494).
//!
//! KD-RK5: with the ionosphere-free combination, the slip tests (code change, loss of lock,
//! geometry-free, Doppler) and the clear of the slip flags also cover the second slot of the
//! combination. C covers only the used frequencies (`src/rtkpos.c:815`, 659, 682, 734-737,
//! 769); with one frequency the second slot is slot 2, or slot 1 for GLONASS
//! (`src/rtkcmn.c:3768`), so C never finds a slip on it.
//!
//! KD-RK6: with the ionosphere-free combination, the phase and its time are saved for every
//! slot that the slip tests read. C saves only slot 0 (`src/rtkpos.c:1986`, 2214-2218): its
//! Doppler test never runs on the second slot (771), and a loss-of-lock flag of the second
//! slot of a base epoch that pairs with several rover epochs is read again at each of them
//! (685).
//!
//! KD-RK7: with the ionosphere-free combination, a satellite counts as slipped for the choice
//! of the reference satellite when a slip flag is set on slot 0 or on the second slot of the
//! combination. C reads only slot 0 (`src/rtkpos.c:1263`), but resets the bias on a slip of
//! either slot (865-868).
//!
//! KD-RK8: the reference satellite of a group is the highest valid satellite without a slip;
//! only when every valid satellite has a slip is it the highest valid one. In C a satellite
//! with a slip stays the reference when it is the first valid one and no later satellite
//! without a slip is as high (`src/rtkpos.c:1262-1264`), against its own comment "skip sat
//! with slip unless no other valid sat". While the outlier test keeps the same rows, the float
//! solution does not depend on the reference; the residuals, the outlier test and the
//! post-fit test of each row, and the last digits of a deviation can.
//!
//! KD-RK9: with the ionosphere-free combination, the half-cycle variance (0.01 m2) is added
//! when the half-cycle flag is set on slot 0 or on the second slot of the combination. C
//! reads only slot 0 (`src/rtkpos.c:1393-1394`).
//!
//! KD-RK10: the half-cycle variance is also added for a flag of the base record, once for
//! each receiver with the flag. C reads only the rover record (`src/rtkpos.c:1393-1394`).
//!
//! KD-RK11: with the ionosphere-free combination, the variance of each satellite of a row (C
//! `Ri`, `Rj`) is multiplied by C1^2+C2^2 of the two frequencies of that satellite, the
//! variance factor of a combination of two measurements with equal independent variance:
//! 8.870 for GPS L1/L2, 6.699 for L1/L5 and E1/E5a, 8.752 for GLONASS G1/G2 (every channel:
//! G1/G2 is 9/7). C multiplies by 9 for every pair (`src/rtkpos.c:445`). For the stored run
//! with the combination see KD-RK16.
//!
//! KD-RK12: the test "fewer than 4 rows" counts only the double-difference rows, not the row of
//! the baseline length constraint. C counts that row (`src/rtkpos.c:1431-1432`, 2096), so with
//! the constraint and 3 double differences it gives a solution.
//!
//! KD-RK13: with the baseline length constraint, a rover position state equal to the base
//! position gives no constraint row. C divides by the length 0 (`src/rtkpos.c:1132`,
//! 1146-1148) and makes coefficients that are NaN; the engine would then refuse the epoch
//! (D20).
//!
//! KD-RK14: with one frequency and the estimated ionosphere, the ionosphere state of a
//! satellite starts again after an outage of more than 120 epochs on slot 0. C needs the outage
//! counters of slots 0 and 1 above 120 (`src/rtkpos.c:581-583`); with one frequency the counter
//! of slot 1 does not grow (840-844), so C never starts the state again.
//!
//! KD-RK15: with the position states at the base position (a baseline length of 0) no
//! ionosphere state starts; it starts with the start variance once the length is above 0. C
//! starts it with variance 0 and no noise (`src/rtkpos.c:590`, 596); the filter leaves out a
//! state with variance 0 (`src/rtkcmn.c:1486`), and when the length grows the state gets only
//! the noise of each epoch, never the start variance (588).
//!
//! KD-RK16: the options `bias_std` and `bias_noise` are in cycles in every mode. With the
//! ionosphere-free combination the bias state is in m, and the engine multiplies the options
//! by the length of one cycle of the combination of the satellite, sqrt((C1 lambda1)^2 +
//! (C2 lambda2)^2) (0.614 m for GPS L1/L2); the test for a new bias uses the same start
//! variance. In a call where the rover record of a satellite has no combination (a slot of the
//! combination without a code or a frequency), the noise uses the length of the last record of
//! that satellite that had one; a satellite that has had none yet holds no bias, and its noise
//! is the C number. C uses the numbers as m with the combination (`src/rtkpos.c:862`, 920,
//! 1370-1371). In the stored run with the combination (GPS L1/L2), with KD-RK11 and this
//! difference together, each position axis differs from C by at most 0.094 m (north, first
//! epoch; 0.032 m east, 0.037 m up) and by at most 0.4 mm at the last epoch, and the
//! deviations differ by at most 0.74 m. The numbers are the same in a debug and a release
//! build.

use crate::ephemeris::Navigation;
use crate::error::Error;
use crate::obs::ObsEpoch;
use crate::sat::{Satellite, System};
use crate::signal::Code;
use crate::spp::{Solution, Spp, SppOptions};
use alloc::vec::Vec;
use core::array;
use residuals::nonzero;
use slip::{LLI_HALFC, LLI_SLIP, state_frequencies};
use state::StateKey;

mod atmosphere;

mod state;

mod filter;

mod interpolation;

mod relative;

mod residuals;

mod slip;
mod update;

const DEFAULT_FREQUENCIES: usize = 2; // C: `nf`, `src/rtkcmn.c:206`
const DEFAULT_MAX_OUTAGE: u32 = 20; // C: `maxout`, `src/rtkcmn.c:209`
const DEFAULT_MIN_LOCK: i32 = 0; // C: `minlock`, `src/rtkcmn.c:209`
const DEFAULT_MAX_AGE: f64 = 30.0; // C: `maxtdif`, `src/rtkcmn.c:220`
const DEFAULT_SLIP_THRESHOLD_GF: f64 = 0.05; // C: `thresslip`, `src/rtkcmn.c:219`
const DEFAULT_MAX_INNOVATION_PHASE: f64 = 5.0; // C: `maxinno[0]`, `src/rtkcmn.c:221`
const DEFAULT_MAX_INNOVATION_CODE: f64 = 30.0; // C: `maxinno[1]`, `src/rtkcmn.c:221`
const DEFAULT_ITERATIONS: u32 = 1; // C: `niter`, `src/rtkcmn.c:211`
const DEFAULT_ERROR_RATIO: f64 = 300.0; // C: `eratio[]`, `src/rtkcmn.c:213`
const DEFAULT_PHASE_ERROR: f64 = 0.003; // C: `err[1]`, `src/rtkcmn.c:214`
const DEFAULT_PHASE_ERROR_ELEVATION: f64 = 0.003; // C: `err[2]`, `src/rtkcmn.c:214`
const DEFAULT_PHASE_ERROR_BASELINE: f64 = 0.0; // C: `err[3]`, `src/rtkcmn.c:214`
const DEFAULT_SNR_MAX: f64 = 52.0; // C: `err[5]`, `src/rtkcmn.c:214`
const DEFAULT_SNR_ERROR: f64 = 0.0; // C: `err[6]`, `src/rtkcmn.c:214`
const DEFAULT_CLOCK_STABILITY: f64 = 5e-12; // C: `sclkstab`, `src/rtkcmn.c:217`
const DEFAULT_BIAS_STD: f64 = 30.0; // C: `std[0]`, `src/rtkcmn.c:215`
const DEFAULT_IONOSPHERE_STD: f64 = 0.03; // C: `std[1]`, `src/rtkcmn.c:215`
const DEFAULT_TROPOSPHERE_STD: f64 = 0.3; // C: `std[2]`, `src/rtkcmn.c:215`
const DEFAULT_BIAS_NOISE: f64 = 1e-4; // C: `prn[0]`, `src/rtkcmn.c:216`
const DEFAULT_IONOSPHERE_NOISE: f64 = 1e-3; // C: `prn[1]`, `src/rtkcmn.c:216`
const DEFAULT_TROPOSPHERE_NOISE: f64 = 1e-4; // C: `prn[2]`, `src/rtkcmn.c:216`
const DEFAULT_ACCELERATION_NOISE_HORIZONTAL: f64 = 1e-1; // C: `prn[3]`, `src/rtkcmn.c:216`
const DEFAULT_ACCELERATION_NOISE_VERTICAL: f64 = 1e-2; // C: `prn[4]`, `src/rtkcmn.c:216`
const DEFAULT_ACCELERATION_VARIANCE_LIMIT: f64 = 0.25; // C: `thresar[1]`, `src/rtkcmn.c:218`

/// The RTK engine: one rover and one base station, float solution (C `rtkpos` and `relpos`,
/// `src/rtkpos.c:2346` and `1977`, without ambiguity resolution), forward in time.
///
/// Make it with [`Rtk::new`] and call [`Rtk::solve`] once for each rover epoch, in time order. The
/// engine keeps the filter states, the satellite tracks, the last solution and, with
/// [`RtkOptions::interpolate_base`], the two latest base epochs (C `intpres_nb` and
/// `intpres_obsb`, which keep one epoch) between the calls. The crate `rtklib2-formats` reads
/// the observation and navigation files; this crate does no input or output.
///
/// In this version the engine takes the Saastamoinen model or the estimated troposphere
/// (zenith wet delay, with or without gradients), the estimated ionosphere (one state for
/// each satellite), the ionosphere-free combination, the baseline length constraint and the
/// time interpolation of the base residuals.
///
/// ```
/// use rtklib2_core::Error;
/// use rtklib2_core::ephemeris::Navigation;
/// use rtklib2_core::obs::ObsEpoch;
/// use rtklib2_core::rtk::{Rtk, RtkOptions};
/// use rtklib2_core::time::Time;
///
/// let mut rtk = Rtk::new(RtkOptions::default())?;
/// let time = Time::from_gps_week(1316, 518_400.0)?;
/// // an epoch without records: no solution
/// let epoch = ObsEpoch { time, satellites: Vec::new(), code_selection: None };
/// let nav = Navigation::new(Vec::new(), None);
/// let base_position = [-3_978_242.4348, 3_382_841.1715, 3_649_902.7667];
/// assert_eq!(
///     rtk.solve(&epoch, &epoch, &base_position, &nav),
///     Err(Error::NoObservations)
/// );
/// # Ok::<(), Error>(())
/// ```
///
/// # Known differences from C
///
/// A rover epoch without a record of the systems gives [`Error::NoObservations`] and changes
/// no state of the engine (known difference D15): the satellites and the states stay; the
/// events, the double differences and the baseline rows of the call are empty. C `procpos`
/// skips such an epoch (`src/postpos.c:461`).
/// C `qsort` is not stable, so of two records of one satellite in an epoch C keeps one without
/// a fixed rule (`sortobs`, `src/rtkcmn.c:3110-3136`); the engine keeps the first.
#[derive(Clone, Debug)]
pub struct Rtk {
    options: RtkOptions,
    /// The single point position of the rover (C `pntpos`, called by `rtkpos`).
    spp: Spp,
    /// The states (C `rtk->x`, `rtk->P`).
    states: state::States,
    /// The satellite tracks (C `rtk->ssat`).
    tracks: state::Tracks,
    /// The fields of C `rtk->sol` that the float engine writes.
    solution: relative::SolutionCopy,
    /// The time since the last epoch (s) (C `rtk->tt`, 0 at the start).
    tt: f64,
    /// The events of the last call.
    events: Vec<RtkEvent>,
    /// The double differences of every pass of the last call.
    double_differences: Vec<DoubleDifference>,
    /// The baseline length rows of every pass of the last call.
    baseline_residuals: Vec<BaselineResidual>,
    /// The base epochs that the interpolation keeps: the latest and the one before it (C
    /// `rtk->intpres_obsb` and `intpres_nb`, `src/rtklib.h:1243-1245`, keeps one epoch; the
    /// second one is KD-RK1 of the module documentation).
    base_epochs: interpolation::BaseEpochs,
}

impl Rtk {
    /// Makes an engine. C: `rtkinit`, `src/rtkpos.c:2241-2273`.
    ///
    /// Gives [`Error::InvalidOptions`] when an option is not valid (the number of frequencies is
    /// not 1 to 4, the number of iterations is 0, a number is not finite or is negative where
    /// it must not be). The ionosphere options [`RtkIonosphere::Estimate`] and
    /// [`RtkIonosphere::IonoFree`], the troposphere options [`RtkTroposphere::Estimate`] and
    /// [`RtkTroposphere::EstimateGradient`], the baseline length constraint
    /// ([`RtkOptions::baseline`]) and the base interpolation ([`RtkOptions::interpolate_base`])
    /// are accepted.
    pub fn new(options: RtkOptions) -> Result<Rtk, Error> {
        options.validate()?;
        let spp = Spp::new(SppOptions {
            elevation_mask: options.elevation_mask,
            systems: options.systems.clone(),
            raim: options.raim,
        });
        Ok(Rtk {
            options,
            spp,
            states: state::States::new(),
            tracks: state::Tracks::new(),
            solution: relative::SolutionCopy::default(),
            tt: 0.0,
            events: Vec::new(),
            double_differences: Vec::new(),
            baseline_residuals: Vec::new(),
            base_epochs: interpolation::BaseEpochs::default(),
        })
    }

    /// Solves one epoch. C: `rtkpos` with `relpos`, `src/rtkpos.c:2346` and `1977`.
    ///
    /// `rover` and `base` are the observations of the two receivers, `base_position` is the
    /// ECEF position of the base station (m, C `rtk->rb`, `src/rtkpos.c:2360-2363`). The base
    /// epoch is the one that the caller paired with the rover epoch (the closest base epoch
    /// in time: C `inputobs`, `src/postpos.c:285-296`); the engine does not pair. With
    /// [`RtkOptions::interpolate_base`] C pairs the rover epoch with the first base epoch
    /// whose time is later than the rover time minus 0.025 s (`src/postpos.c:276-283`); the age
    /// of the solution is then the value of the interpolation (see there). Records of
    /// systems that are not in [`RtkOptions::systems`] are dropped first, as C `rnx2rtkp`
    /// does (`src/postpos.c:457-461`).
    ///
    /// The call gives `Ok` exactly when C writes a solution line: the status is not "none"
    /// (except for D20). The status is [`SolutionStatus::Float`], or [`SolutionStatus::Dgps`]
    /// when fewer than 4 satellites have a valid phase. With [`RtkOptions::output_single`] it
    /// can also be [`SolutionStatus::Single`]: C then keeps the status of the single point
    /// position when the relative step ends early or its iteration fails
    /// (`src/rtkpos.c:2096-2099`, 2231, 2402-2404); on these paths, when the single point
    /// position was skipped, the status is the one that an earlier call left. The values of
    /// the solution depend on how far the call came:
    ///
    /// * The relative step reached the float solution (`src/rtkpos.c:2192-2209`, also after
    ///   a failed iteration, 2079-2109): `position` and `covariance` are those of the states
    ///   of the filter (after the time update, and after the measurement update only when
    ///   every iteration and the post-fit residuals of the rover succeeded, 2115 and
    ///   2124-2125); with dynamics `velocity` is the filter velocity (without a clock
    ///   drift).
    /// * The relative step ended before it (no base record, 2413; base position error, 2016;
    ///   age error, 2032; no common satellite, 2039): they are the values of the single point
    ///   position of this call, or the values that an earlier call left (which can be the
    ///   filter's) when the single point position failed or was skipped. There is no `Ok`
    ///   without `output_single` on these paths and after a failed iteration.
    ///
    /// `age` is the time difference of rover and base in s (with [`RtkOptions::interpolate_base`]
    /// the value that the interpolation gives) as a 32-bit value (the C `float`) from the age
    /// test on (2030, also after an age error); before it, it is 0.0 after a
    /// converged single point position (`src/pntpos.c:456`), else the value of an earlier
    /// call. `satellites` is the C `ns`: the count of the post-fit step (2128-2133); when
    /// there was no post-fit step (an early end, a failed iteration, or post-fit residuals
    /// of the rover that failed, 2115) the count that the single point position of this
    /// call left, or that of an earlier call when that step failed or was skipped. `ratio`
    /// is `None` (there is no ambiguity resolution). `velocity` is the last one written: by
    /// the filter (2203), by the single point position (`src/pntpos.c:693-695`), or `None`
    /// after the zero velocity of a position without a velocity. `time` is the C `sol.time`:
    /// the observation time minus the clock bias when the single point position of this call
    /// converged, the observation time when it did not (`src/pntpos.c:441` and `663`) or was
    /// skipped (`src/rtkpos.c:2382`). `clock_bias` and `time_offsets` are those of the last single
    /// point position that converged, in this call or an earlier one (C `dtr`,
    /// `src/pntpos.c:442-448`). `raim_excluded` is `None` when the single point position of
    /// this call did not run RAIM, failed, or was skipped.
    ///
    /// Else the call gives `Err` with the error of the step that ended the epoch, in this
    /// order of the C code: the error of the single point position (without dynamics, C
    /// returns at once), [`Error::NoBaseObservations`] (the base epoch has no record),
    /// [`Error::BasePositionUnknown`], [`Error::AgeOfDifferential`] (the age is above
    /// [`RtkOptions::max_age`]), [`Error::NoCommonSatellites`], [`Error::RoverPositionUnknown`],
    /// [`Error::TooFewDoubleDifferences`] and [`Error::SingularMatrix`] (the measurement
    /// update failed). A rover epoch without a record of the systems gives
    /// [`Error::NoObservations`] and changes no state of the engine: the satellites and the
    /// states stay, and the events, the double differences and the baseline rows of the call
    /// are empty (known difference D15 of this engine). A value that is not finite (NaN or
    /// infinity) in a record of the systems (pseudorange, phase, Doppler, SNR, time) or in
    /// `base_position` gives [`Error::NotFinite`] before any step. A call that would end with a
    /// value that is not finite in the states, the satellite tracks, the solution or the time
    /// since the last epoch gives [`Error::NotFinite`] in place of its result. In both cases the
    /// engine keeps the state of before the call, the events are [`RtkEvent::NotFinite`] alone,
    /// and there is no double difference and no baseline row (known difference D20).
    /// [`Rtk::events`] lists what happened in the call, also after an `Err`.
    ///
    /// The static start of C (`src/rtkpos.c:2386-2394`) is not ported.
    ///
    /// The views [`Rtk::satellites`], [`Rtk::states`], [`Rtk::double_differences`] and
    /// [`Rtk::baseline_residuals`] show the state after the call.
    ///
    /// [`SolutionStatus::Float`]: crate::spp::SolutionStatus::Float
    /// [`SolutionStatus::Dgps`]: crate::spp::SolutionStatus::Dgps
    /// [`SolutionStatus::Single`]: crate::spp::SolutionStatus::Single
    pub fn solve(
        &mut self,
        rover: &ObsEpoch,
        base: &ObsEpoch,
        base_position: &[f64; 3],
        nav: &Navigation,
    ) -> Result<Solution, Error> {
        relative::solve(self, rover, base, base_position, nav)
    }

    /// The events of the last call of [`Rtk::solve`], in the order of the C code. The list is
    /// cleared at the start of each call.
    pub fn events(&self) -> &[RtkEvent] {
        &self.events
    }

    /// The options of the engine.
    pub fn options(&self) -> &RtkOptions {
        &self.options
    }

    /// The satellites that the engine has seen, after the last call of [`Rtk::solve`]. C:
    /// `rtk->ssat`, the `$SAT` lines of `rtkoutstat` (`src/rtkpos.c:306-317`).
    ///
    /// There is one entry for each satellite that a call wrote a value of, in the order of
    /// [`Satellite`] (the order of the C satellite numbers). C prints only the entries with
    /// [`SatelliteStatus::spp_valid`] (`src/rtkpos.c:308`); this list has all of them. Each
    /// entry has one status for each frequency in use: [`RtkOptions::frequencies`], or 1 with
    /// the ionosphere-free combination (C `NF`, `src/rtkpos.c:79`, used at 225 and 229).
    /// The ionosphere is the value of the state of the satellite, `None` when it is 0.0 or the
    /// state is not held (C prints `x[II]`, `$ION`, `src/rtkpos.c:282`).
    pub fn satellites(&self) -> Vec<SatelliteStatus> {
        let count = state_frequencies(&self.options);
        self.tracks
            .iter()
            .map(|(&satellite, track)| {
                let frequencies = (0..count)
                    .map(|f| {
                        let bias = StateKey::Bias(f, satellite);
                        FrequencyStatus {
                            code_residual: track.code_residual[f],
                            phase_residual: track.phase_residual[f],
                            valid: track.valid[f],
                            snr_rover: nonzero(f64::from(track.snr_rover[f])),
                            slip: track.slip[f] & (LLI_SLIP | LLI_HALFC), // 315
                            lock: track.lock[f],
                            outage: track.outage[f],
                            slip_count: track.slip_count[f],
                            reject_count: track.reject_count[f],
                            bias: nonzero(self.states.value(bias)), // 316
                            bias_variance: nonzero(self.states.variance(bias)), // 317
                        }
                    })
                    .collect();
                SatelliteStatus {
                    satellite,
                    spp_valid: track.spp_valid,
                    azimuth: track.azel.map(|azel| azel[0]),
                    elevation: track.azel.map(|azel| azel[1]),
                    frequencies,
                    // $ION 282: `x[II]`
                    ionosphere: nonzero(self.states.value(StateKey::Ionosphere(satellite))),
                }
            })
            .collect()
    }

    /// The position, velocity, acceleration and troposphere states after the last call of
    /// [`Rtk::solve`]. C: `rtk->x`, the `$POS` and `$VELACC` lines of `rtkoutstat`
    /// (`src/rtkpos.c:239`, `249-265`).
    ///
    /// Each block is `Some` when its first state is held: the position after the first time
    /// update (C 498), the velocity and the acceleration with dynamics (C 500-501). The
    /// troposphere of a receiver is `Some` when its zenith wet delay state is held (C `udtrop`
    /// starts it at 611-612, `$TROP` of `rtkoutstat` prints it at 286-293): the zenith wet
    /// delay and the two gradients (0.0 for a gradient that is not held).
    pub fn states(&self) -> RtkStates {
        let block = |first: usize| {
            self.states
                .contains(StateKey::Position(first))
                .then(|| array::from_fn(|i| self.states.value(StateKey::Position(first + i))))
        };
        RtkStates {
            position: block(0),
            velocity: block(3),
            acceleration: block(6),
            troposphere: [Receiver::Rover, Receiver::Base].map(|receiver| {
                let value = |k: usize| self.states.value(StateKey::Troposphere(receiver, k));
                self.states
                    .contains(StateKey::Troposphere(receiver, 0))
                    .then(|| [value(0), value(1), value(2)])
            }),
        }
    }

    /// The double differences of every pass of the last call of [`Rtk::solve`]: the passes
    /// of the iteration loop, then the pass after the update (C `ddres`, `src/rtkpos.c:2096`
    /// and `2118`). The rows of a pass that ended the call are kept. The list is cleared at
    /// the start of each call.
    pub fn double_differences(&self) -> &[DoubleDifference] {
        &self.double_differences
    }

    /// The baseline length rows of every pass of the last call of [`Rtk::solve`], in the order
    /// of the passes (C `constbl`, `src/rtkpos.c:1118-1156`, and its trace line 1153). Empty
    /// without [`RtkOptions::baseline`], with a length of 0, and after a call that did not
    /// reach the double differences. A pass whose position states equal the base position has
    /// no row (KD-RK13).
    pub fn baseline_residuals(&self) -> &[BaselineResidual] {
        &self.baseline_residuals
    }
}

/// The pass of `ddres` that made a double difference.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoubleDifferencePass {
    /// A pass of the iteration loop, the index from 0 (C `i`, `src/rtkpos.c:2065`, the call at
    /// 2096).
    Iteration(u32),
    /// The pass after the measurement update (C 2118).
    PostFit,
}

/// One double difference as C prints it in the trace (`src/rtkpos.c:1418-1420`).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct DoubleDifference {
    /// The pass of `ddres` that made it.
    pub pass: DoubleDifferencePass,
    /// The reference satellite. C: `sat[i]`.
    pub reference: Satellite,
    /// The other satellite. C: `sat[j]`.
    pub satellite: Satellite,
    /// Phase (C `L`) or code (C `P`); never [`ResidualKind::BaselineLength`].
    pub kind: ResidualKind,
    /// The frequency index from 0. C: `frq` (printed from 1). It is always 0 with
    /// [`RtkIonosphere::IonoFree`].
    pub frequency: usize,
    /// The double difference residual (m). C: `v[nv]`.
    pub residual: f64,
    /// The variance of the reference satellite (m^2). C: `Ri[nv]`.
    pub reference_variance: f64,
    /// The variance of the other satellite (m^2). C: `Rj[nv]`.
    pub satellite_variance: f64,
    /// The lock count of the other satellite. C: `ssat[sat[j]-1].lock[frq]`.
    pub lock: i32,
    /// The phase bias state of the other satellite, in cycles (m with `IonoFree`). C: `xjj`;
    /// `None` where C has 0.
    pub bias: Option<f64>,
    /// The variance of that state, in cycles^2 (m^2 with `IonoFree`). C: `Pjj`; `None` where C
    /// has 0.
    pub bias_variance: Option<f64>,
}

/// The baseline length row of one pass of `ddres`, as C `constbl` makes it
/// (`src/rtkpos.c:1118-1156`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BaselineResidual {
    /// The pass of `ddres` that made it.
    pub pass: DoubleDifferencePass,
    /// The length of the options minus the length of the baseline from the position states
    /// of the pass (m). C: `v[index]`, line 1146.
    pub residual: f64,
    /// The square of the sigma of the options (m^2). C: `Rj[index]`, line 1151. The part of
    /// the reference is 0 (C `Ri`, 1150), so this is also the diagonal element of `R`
    /// (`ddcov`, 1112).
    pub variance: f64,
}

/// The kind of the solution. C: `pos1-posmode`, `PMODE_KINEMA` and `PMODE_STATIC`
/// (`src/rtklib.h`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RtkMode {
    /// The rover moves. C: `PMODE_KINEMA`, the default (`src/rtkcmn.c:205`).
    Kinematic,
    /// The rover stands still: the position state is set once and is not changed by the
    /// time update (C `udpos`, `src/rtkpos.c:505`). C: `PMODE_STATIC`.
    Static,
}

/// How the ionosphere is treated. C: `pos1-ionoopt`.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RtkIonosphere {
    /// No ionosphere state. C: `IONOOPT_OFF` and `IONOOPT_BRDC` give the same RTK result;
    /// `IONOOPT_BRDC` is the default (`src/rtkcmn.c:210`).
    Off,
    /// The ionosphere-free linear combination. C: `IONOOPT_IFLC` (option text `dual-freq`).
    ///
    /// The combination uses slot 0 and a second slot: slot 1 with 2 frequencies and for
    /// GLONASS, else slot 2 (C `seliflc`). The states and the residuals have one frequency
    /// (C `NF`) and the phase biases are in m. [`Rtk::satellites`] gives one
    /// [`FrequencyStatus`] for each satellite and every [`DoubleDifference`] has the
    /// frequency 0. The measurement variance is C1^2+C2^2 times that of slot 0, for the two
    /// frequencies of the satellite (KD-RK11; C multiplies by 9, 445). The cycle
    /// slip detectors look at every used slot and at the second slot of the combination
    /// (KD-RK5), and a slip of the second slot resets the bias (C 865-868). A slip flag of
    /// the second slot also counts for the choice of the reference satellite (KD-RK7), and a
    /// half-cycle flag of it for the phase variance (KD-RK9). The bias options `bias_std` and
    /// `bias_noise` stay in cycles; the engine multiplies them by the length of one cycle of
    /// the combination of the satellite (KD-RK16).
    IonoFree,
    /// One ionosphere delay state for each satellite. C: `IONOOPT_EST`.
    Estimate,
}

/// How the troposphere is treated. C: `pos1-tropopt`.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RtkTroposphere {
    /// The Saastamoinen model only. C: `TROPOPT_OFF` and `TROPOPT_SAAS` give the same RTK
    /// result (`src/rtkpos.c:1063-1065`); `TROPOPT_SAAS` is the default (`src/rtkcmn.c:210`).
    Model,
    /// A zenith wet delay state for the rover and one for the base. C: `TROPOPT_EST`.
    Estimate,
    /// A zenith wet delay and two gradient states for the rover and for the base. C:
    /// `TROPOPT_ESTG`.
    EstimateGradient,
}

/// The baseline length constraint. C: `pos2-baselen` and `pos2-basesig`, `baseline[0..1]`
/// (`src/options.c:122-123`, `src/rtkpos.c:1118-1156`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BaselineConstraint {
    /// Known length of the baseline (m). C: `baseline[0]`.
    pub length: f64,
    /// Standard deviation of the length (m). C: `baseline[1]`.
    pub sigma: f64,
}

impl BaselineConstraint {
    /// Makes a constraint of `length` (m) with the standard deviation `sigma` (m).
    pub fn new(length: f64, sigma: f64) -> BaselineConstraint {
        BaselineConstraint { length, sigma }
    }
}

/// The receiver of an observation: the rover (the moving receiver) or the base station.
/// C: the receiver number `rcv` of `obsd_t` (1 rover, 2 base, `src/rtklib.h:588-603`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Receiver {
    /// The rover.
    Rover,
    /// The base station.
    Base,
}

/// The kind of a residual. C: the type bits of `vflg` (`src/rtkpos.c:1962-1964`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResidualKind {
    /// A carrier phase double difference (C type 0, text "L").
    Phase,
    /// A pseudorange double difference (C type 1, text "P").
    Code,
    /// The baseline length constraint (C type 3, text "C"). It is the kind of the row of
    /// [`Rtk::baseline_residuals`] in a [`RtkEvent::LargeResidual`].
    BaselineLength,
}

/// The options of the RTK engine. The defaults are the C defaults of `rnx2rtkp`
/// (`prcopt_default`, `src/rtkcmn.c:204-226`).
///
/// Each field names its C option key (`src/options.c`) and the line of its default in
/// `src/rtkcmn.c` (`prcopt_default`).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct RtkOptions {
    /// Kinematic or static.
    /// C: option `pos1-posmode` (`src/options.c:68`), default kinematic (`src/rtkcmn.c:205`).
    pub mode: RtkMode,
    /// Number of frequencies, 1 to 4.
    /// C: option `pos1-frequency` (`src/options.c:69`), default 2 (`src/rtkcmn.c:206`).
    pub frequencies: usize,
    /// The systems used. The default is the one of [`SppOptions::systems`].
    /// C: option `pos1-navsys` (`src/options.c:90`), default GPS, GLONASS, Galileo, BeiDou
    /// (`src/rtkcmn.c:206`).
    pub systems: Vec<System>,
    /// Elevation mask (rad; the C option is in degrees). The default is the one of
    /// [`SppOptions::elevation_mask`].
    /// C: option `pos1-elmask` (`src/options.c:71`), default 15 degrees (`src/rtkcmn.c:207`).
    pub elevation_mask: f64,
    /// Estimate velocity and acceleration of the rover.
    /// C: option `pos1-dynamics` (`src/options.c:78`), default on (`src/rtkcmn.c:210`).
    pub dynamics: bool,
    /// The ionosphere. C off and broadcast model (the default) are both `Off`.
    /// C: option `pos1-ionoopt` (`src/options.c:80`), default broadcast model (`src/rtkcmn.c:210`).
    pub ionosphere: RtkIonosphere,
    /// The troposphere. C off and Saastamoinen (the default) are both `Model`.
    /// C: option `pos1-tropopt` (`src/options.c:81`), default Saastamoinen (`src/rtkcmn.c:210`).
    pub troposphere: RtkTroposphere,
    /// RAIM of the single point position of the rover.
    /// C: option `pos1-posopt5` (`posopt[4]`, `src/options.c:87`), default off (not set in
    /// `prcopt_default`, `src/rtkcmn.c:204-226`).
    pub raim: bool,
    /// Epochs without a satellite before its phase bias is reset (C `maxout`).
    /// C: option `pos2-aroutcnt` (`src/options.c:113`), default 20 (`src/rtkcmn.c:209`).
    pub max_outage: u32,
    /// Lock count of a new or reset phase bias is the negative of this (C `minlock`).
    /// C: option `pos2-arlockcnt` (`src/options.c:105`), default 0 (`src/rtkcmn.c:209`).
    pub min_lock: i32,
    /// Largest age of the base observations (s) (C `maxtdiff`).
    /// C: option `pos2-maxage` (`src/options.c:114`), default 30 (`src/rtkcmn.c:220`).
    pub max_age: f64,
    /// Threshold of the geometry-free phase jump (m). `None` turns the test off (the C value
    /// 0). `Some(0.0)` turns it off too (C `if (rtk->opt.thresslip==0) return;`,
    /// `src/rtkpos.c:733`), and `validate` accepts it.
    /// C: option `pos2-slipthres` (`src/options.c:116`), default 0.05 (`src/rtkcmn.c:219`).
    pub slip_threshold_gf: Option<f64>,
    /// Threshold of the Doppler slip test (cycles/s, Hz: C `detslp_dop` compares a phase
    /// rate with a Doppler, `src/rtkpos.c:775-796`; the "m" of `src/options.c:117` is a label).
    /// `None` turns the test off (the C value 0). `Some(0.0)` turns it off too (C
    /// `if (rtk->opt.thresdop<=0) return;`, `src/rtkpos.c:762`), and `validate` accepts it.
    /// C: option `pos2-dopthres` (`src/options.c:117`), default off (0) (`src/rtkcmn.c:219`).
    pub slip_threshold_doppler: Option<f64>,
    /// Innovation limit of a phase double difference (m) (C `maxinno[0]`).
    /// C: option `pos2-rejphase` (`src/options.c:119`), default 5 (`src/rtkcmn.c:221`).
    pub max_innovation_phase: f64,
    /// Innovation limit of a code double difference (m) (C `maxinno[1]`).
    /// C: option `pos2-rejcode` (`src/options.c:120`), default 30 (`src/rtkcmn.c:221`).
    pub max_innovation_code: f64,
    /// Number of filter iterations, at least 1.
    /// C: option `pos2-niter` (`src/options.c:121`), default 1 (`src/rtkcmn.c:211`).
    pub iterations: u32,
    /// Give the single point solution when the relative solution fails.
    /// C: option `out-outsingle` (`src/options.c:134`), default off (not set in `prcopt_default`,
    /// `src/rtkcmn.c:204-226`).
    pub output_single: bool,
    /// Interpolate the base residuals to the rover time (C `intpref`): the engine keeps the
    /// last two base epochs that it got and mixes the residuals of the current one and the one
    /// before it linearly (C `intpres`, `src/rtkpos.c:1450-1503`, called at 2022-2024; C keeps
    /// one epoch, KD-RK1 of the module documentation). The caller pairs the epochs as C does
    /// with this option (see [`Rtk::solve`]). The first base epoch, or a base epoch less than
    /// 0.025 s from the rover time, is used as it is (1457-1461). Else the epoch before it is
    /// used while its time difference is not above twice [`RtkOptions::max_age`] (1468); a
    /// missing value on either side gives no value for the slot (1494), a slip flag clears only
    /// the phase (KD-RK2, KD-RK3), and a satellite with no record in the epoch before has no
    /// residual (KD-RK4). When the epoch before is used, the age of the solution is its time
    /// difference when the absolute value is smaller, else the one of the current epoch (1502);
    /// in the other cases it is the one of the current epoch. C: option `misc-timeinterp`
    /// (`src/options.c:184`), default off (`src/rtkcmn.c:211`).
    pub interpolate_base: bool,
    /// The baseline length constraint, length (m) and standard deviation (m). `None` is C 0.
    /// A length of 0 makes no constraint (`baseline[0]>0.0`, `src/rtkpos.c:1431`); a longer
    /// one adds a row to each pass of the double differences (see [`Rtk::baseline_residuals`]),
    /// except a pass whose position states equal the base position (KD-RK13). The row does not
    /// count for the least number of double differences (KD-RK12). C: options `pos2-baselen`
    /// and `pos2-basesig` (`src/options.c:122-123`), default none (0) (`src/rtkcmn.c:222`).
    pub baseline: Option<BaselineConstraint>,
    /// Code to phase error ratio of each frequency (C `eratio`); the keys are `stats-eratio1`,
    /// `-eratio2`, `-eratio5`, `-eratio6` (lines 142 to 145).
    /// C: option `stats-eratio1` (`src/options.c:142`), default 300 each (`src/rtkcmn.c:213`).
    pub error_ratio: [f64; 4],
    /// Phase error, constant part (m) (C `err[1]`).
    /// C: option `stats-errphase` (`src/options.c:146`), default 0.003 (`src/rtkcmn.c:214`).
    pub phase_error: f64,
    /// Phase error, elevation part (m) (C `err[2]`).
    /// C: option `stats-errphaseel` (`src/options.c:147`), default 0.003 (`src/rtkcmn.c:214`).
    pub phase_error_elevation: f64,
    /// Phase error, baseline part (m per 10 km) (C `err[3]`).
    /// C: option `stats-errphasebl` (`src/options.c:148`), default 0 (`src/rtkcmn.c:214`).
    pub phase_error_baseline: f64,
    /// SNR (dB-Hz) at and above which the SNR term of the variance has its smallest value, the
    /// factor 1 for each receiver (C `err[5]`, `varerr`, `src/rtkpos.c:437-438`).
    /// C: option `stats-snrmax` (`src/options.c:150`), default 52 (`src/rtkcmn.c:214`).
    pub snr_max: f64,
    /// Factor of the SNR error term (m) (C `err[6]`).
    /// C: option `stats-errsnr` (`src/options.c:151`), default 0 (`src/rtkcmn.c:214`).
    pub snr_error: f64,
    /// Stability of the satellite clock (s/s) (C `sclkstab`).
    /// C: option `stats-clkstab` (`src/options.c:162`), default 5e-12 (`src/rtkcmn.c:217`).
    pub clock_stability: f64,
    /// Initial standard deviation of a phase bias, in cycles in every mode. With `IonoFree` the
    /// bias state is in m, and the engine multiplies this value by the length of one cycle of
    /// the combination of the satellite (KD-RK16). C uses the number as m with `IonoFree`
    /// (`std[0]`, `src/rtkpos.c:920`; the bias unit is in `889` and `904`).
    /// C: option `stats-stdbias` (`src/options.c:153`), default 30 (`src/rtkcmn.c:215`).
    pub bias_std: f64,
    /// Initial standard deviation of an ionosphere delay per 10 km of baseline length (m) (C
    /// `std[1]*bl/1E4`, `src/rtkpos.c:590`).
    /// C: option `stats-stdiono` (`src/options.c:154`), default 0.03 (`src/rtkcmn.c:215`).
    pub ionosphere_std: f64,
    /// Initial standard deviation of a troposphere delay (m) (C `std[2]`).
    /// C: option `stats-stdtrop` (`src/options.c:155`), default 0.3 (`src/rtkcmn.c:215`).
    pub troposphere_std: f64,
    /// Process noise of a phase bias (cycles per square root of s in every mode): the variance
    /// grows by its square times the time step. With `IonoFree` the bias state is in m, and the
    /// engine multiplies this value by the length of one cycle of the combination of the
    /// satellite (KD-RK16); in a call where the record of the satellite has no combination, by
    /// the length of its last record that had one. C uses the number as m with `IonoFree` (C
    /// `prn[0]`, `src/rtkpos.c:862`; the same number is used in every mode, only the unit
    /// differs, and the value of this option is always given in cycles by the user).
    /// C: option `stats-prnbias` (`src/options.c:158`), default 1e-4 (`src/rtkcmn.c:216`).
    pub bias_noise: f64,
    /// Process noise of an ionosphere delay (m per square root of s per 10 km of baseline
    /// length): the variance grows by `(noise * bl/1E4 * cos(elevation))^2` times the time
    /// step (C `prn[1]`, `src/rtkpos.c:596`). The elevation is the one of the rover, as in C;
    /// the one of the base differs from it by at most about the baseline length over the earth
    /// radius plus the baseline length over the satellite range (6.9e-4 rad at 3.3 km).
    /// C: option `stats-prniono` (`src/options.c:159`), default 1e-3 (`src/rtkcmn.c:216`).
    pub ionosphere_noise: f64,
    /// Process noise of a troposphere delay (m per square root of s): the variance grows by its
    /// square times the time step (C `prn[2]`, `src/rtkpos.c:619`). C also uses it for the two
    /// gradients, as `(0.3 * noise)^2` times the time step (`src/rtkpos.c:623`).
    /// C: option `stats-prntrop` (`src/options.c:160`), default 1e-4 (`src/rtkcmn.c:216`).
    pub troposphere_noise: f64,
    /// Horizontal acceleration noise ((m/s^2) per square root of s): the variance of the
    /// acceleration grows by its square times the time step (C `prn[3]`, `src/rtkpos.c:561`).
    /// C: option `stats-prnaccelh` (`src/options.c:156`), default 0.1 (`src/rtkcmn.c:216`).
    pub acceleration_noise_horizontal: f64,
    /// Vertical acceleration noise ((m/s^2) per square root of s), as above (C `prn[4]`,
    /// `src/rtkpos.c:562`).
    /// C: option `stats-prnaccelv` (`src/options.c:157`), default 0.01 (`src/rtkcmn.c:216`).
    pub acceleration_noise_vertical: f64,
    /// Position variance below which the time update has the acceleration term (m^2) (C
    /// `thresar[1]`; the test is `src/rtkpos.c:537`).
    /// C: option `pos2-arthres1` (`src/options.c:99`), default 0.25 (`src/rtkcmn.c:218`).
    pub acceleration_variance_limit: f64,
}

impl Default for RtkOptions {
    /// The C defaults (`prcopt_default`, `src/rtkcmn.c:204-226`). The systems, the
    /// elevation mask and `raim` come from [`SppOptions::default`].
    fn default() -> RtkOptions {
        let spp = SppOptions::default();
        RtkOptions {
            mode: RtkMode::Kinematic,
            frequencies: DEFAULT_FREQUENCIES,
            systems: spp.systems,
            elevation_mask: spp.elevation_mask,
            dynamics: true,
            ionosphere: RtkIonosphere::Off,
            troposphere: RtkTroposphere::Model,
            raim: spp.raim,
            max_outage: DEFAULT_MAX_OUTAGE,
            min_lock: DEFAULT_MIN_LOCK,
            max_age: DEFAULT_MAX_AGE,
            slip_threshold_gf: Some(DEFAULT_SLIP_THRESHOLD_GF),
            slip_threshold_doppler: None,
            max_innovation_phase: DEFAULT_MAX_INNOVATION_PHASE,
            max_innovation_code: DEFAULT_MAX_INNOVATION_CODE,
            iterations: DEFAULT_ITERATIONS,
            output_single: false,
            interpolate_base: false,
            baseline: None,
            error_ratio: [DEFAULT_ERROR_RATIO; 4],
            phase_error: DEFAULT_PHASE_ERROR,
            phase_error_elevation: DEFAULT_PHASE_ERROR_ELEVATION,
            phase_error_baseline: DEFAULT_PHASE_ERROR_BASELINE,
            snr_max: DEFAULT_SNR_MAX,
            snr_error: DEFAULT_SNR_ERROR,
            clock_stability: DEFAULT_CLOCK_STABILITY,
            bias_std: DEFAULT_BIAS_STD,
            ionosphere_std: DEFAULT_IONOSPHERE_STD,
            troposphere_std: DEFAULT_TROPOSPHERE_STD,
            bias_noise: DEFAULT_BIAS_NOISE,
            ionosphere_noise: DEFAULT_IONOSPHERE_NOISE,
            troposphere_noise: DEFAULT_TROPOSPHERE_NOISE,
            acceleration_noise_horizontal: DEFAULT_ACCELERATION_NOISE_HORIZONTAL,
            acceleration_noise_vertical: DEFAULT_ACCELERATION_NOISE_VERTICAL,
            acceleration_variance_limit: DEFAULT_ACCELERATION_VARIANCE_LIMIT,
        }
    }
}

impl RtkOptions {
    /// Checks the options. C does not check them.
    ///
    /// Gives [`Error::InvalidOptions`] when `frequencies` is not 1 to 4, `iterations` is 0,
    /// a number is not finite, or a standard deviation, noise, ratio, limit or threshold is
    /// below 0.
    ///
    /// Three fields may be negative: `elevation_mask` (rad, a mask below the horizon is
    /// valid), `snr_max` (dB-Hz, only its difference to the SNR is used, `src/rtkpos.c:437`)
    /// and `min_lock` (the lock count of a new bias is `-min_lock`, `src/rtkpos.c:856`).
    /// A value of 0 passes for the ratios and standard deviations; what a ratio of 0 does
    /// is the rule of C `varerr` (`src/rtkpos.c:401-447`).
    pub(crate) fn validate(&self) -> Result<(), Error> {
        let frequencies_ok = (1..=state::MAX_FREQUENCIES).contains(&self.frequencies);
        #[rustfmt::skip]
        let mut non_negative = alloc::vec![
            self.max_age, self.max_innovation_phase, self.max_innovation_code,
            self.phase_error, self.phase_error_elevation, self.phase_error_baseline,
            self.snr_error, self.clock_stability, self.bias_std, self.ionosphere_std,
            self.troposphere_std, self.bias_noise, self.ionosphere_noise,
            self.troposphere_noise, self.acceleration_noise_horizontal,
            self.acceleration_noise_vertical, self.acceleration_variance_limit,
        ];
        non_negative.extend(self.error_ratio);
        non_negative.extend(self.slip_threshold_gf);
        non_negative.extend(self.slip_threshold_doppler);
        if let Some(baseline) = &self.baseline {
            non_negative.extend([baseline.length, baseline.sigma]);
        }
        let finite_ok = self.elevation_mask.is_finite() && self.snr_max.is_finite();
        let non_negative_ok = non_negative.iter().all(|v| v.is_finite() && *v >= 0.0);
        if frequencies_ok && self.iterations > 0 && finite_ok && non_negative_ok {
            Ok(())
        } else {
            Err(Error::InvalidOptions)
        }
    }
}

/// A message of the RTK engine: one variant for each C message of `errmsg` (and the two
/// `trace` lines that the status comparison needs, and [`RtkEvent::NotFinite`], which C does
/// not have). Frequency indexes start at 0, C prints them from 1 in most messages. The events
/// of a call are in the order of the C code.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum RtkEvent {
    /// The single point position of the rover failed. C: "point pos error", `src/rtkpos.c:2375`.
    PointPositionFailed {
        /// The error of the single point position.
        error: Error,
    },
    /// The code of a signal changed (a slip). C: "slip detected, code change", `src/rtkpos.c:668`.
    SlipCodeChange {
        /// The satellite (C `sat`).
        satellite: Satellite,
        /// The receiver (C `rcv`).
        receiver: Receiver,
        /// Frequency index from 0 (C `F=%d` prints `f`, also from 0, line 668-669).
        frequency: usize,
        /// The code before (C `ccode`).
        from: Code,
        /// The code now (C `code`).
        to: Code,
    },
    /// The loss of lock indicator reports a slip. C: "slip detected forward" and "backward",
    /// `src/rtkpos.c:695` and `702`.
    SlipLossOfLock {
        /// The satellite (C `sat`).
        satellite: Satellite,
        /// The receiver (C `rcv`).
        receiver: Receiver,
        /// Frequency index from 0 (C prints `f+1`, lines 695-696 and 702-703).
        frequency: usize,
        /// The indicator bits (C `LLI`): of the observation going forward (`obs[i].LLI[f]`,
        /// 696), the saved ones backward (`LLI`, 703).
        lli: u8,
        /// The time step was negative (backward run).
        backward: bool,
    },
    /// The half-cycle flag changed. C: "slip detected half-cyc", `src/rtkpos.c:710`.
    SlipHalfCycle {
        /// The satellite (C `sat`).
        satellite: Satellite,
        /// The receiver (C `rcv`).
        receiver: Receiver,
        /// Frequency index from 0 (C prints `f+1`, line 711).
        frequency: usize,
        /// The saved indicator bits of the epoch before (C `LLI`, first `%x`, line 711).
        previous: u8,
        /// The indicator bits now (C `obs[i].LLI[f]`, second `%x`, line 711).
        current: u8,
    },
    /// The geometry-free phase jumped. C: "slip detected GF jump", `src/rtkpos.c:747`.
    SlipGeometryFree {
        /// The satellite (C `sat`).
        satellite: Satellite,
        /// Index `k` of the second frequency, from 0 (C prints `L%d` with `k+1`, line 748).
        frequency: usize,
        /// Previous minus current geometry-free phase (m) (C `dGF=gf0-gf1`, line 748).
        jump: f64,
    },
    /// The Doppler test found a slip. C: "slip detected doppler", `src/rtkpos.c:798`.
    SlipDoppler {
        /// The satellite (C `sat`).
        satellite: Satellite,
        /// The receiver (C `rcv`).
        receiver: Receiver,
        /// Frequency index from 0 (C prints `dL%d` with `f+1`, line 799).
        frequency: usize,
        /// Doppler difference minus the mean (cycles/s) (C `dL`, `dopdif-mean_dop`, 799).
        difference: f64,
        /// The mean Doppler difference (cycles/s) (C `off`, `mean_dop`, 799).
        offset: f64,
        /// Time since the saved phase (s) (C `tt`, 799).
        interval: f64,
    },
    /// A double difference was rejected. C: "outlier rejected", `src/rtkpos.c:1378`.
    OutlierRejected {
        /// The reference satellite (C `sat[i]`, line 1379).
        reference: Satellite,
        /// The other satellite (C `sat[j]`, line 1379).
        satellite: Satellite,
        /// Phase (C `L`) or code (C `P`), line 1379.
        kind: ResidualKind,
        /// Frequency index from 0 (C prints `frq+1`, line 1379).
        frequency: usize,
        /// The double difference residual (m) (C `v[nv]`, line 1379).
        residual: f64,
    },
    /// A residual after the update is large. C: "large residual", `src/rtkpos.c:1965`.
    LargeResidual {
        /// The reference satellite (C `sat1`); `None` for the baseline constraint.
        reference: Option<Satellite>,
        /// The other satellite (C `sat2`); `None` for the baseline constraint.
        satellite: Option<Satellite>,
        /// Phase (C `L`), code (C `P`) or the baseline constraint (C `C`), line 1964.
        kind: ResidualKind,
        /// Frequency index from 0 (C prints `freq+1`, line 1966).
        frequency: usize,
        /// The residual (m) (C `v[i]`, line 1966).
        residual: f64,
        /// The standard deviation of the residual (m) (C `sig`, `SQRT(R[i+i*nv])`, 1966).
        sigma: f64,
    },
    /// The base position is not known. C: "initial base station position error",
    /// `src/rtkpos.c:2016`.
    BasePositionError,
    /// The base observations are too old. C: "age of differential error", `src/rtkpos.c:2032`.
    AgeOfDifferential {
        /// Time difference between rover and base (s); with [`RtkOptions::interpolate_base`] the
        /// value that the interpolation gives.
        age: f64,
    },
    /// No satellite is in common. C: "no common satellite", `src/rtkpos.c:2039`.
    NoCommonSatellite,
    /// The rover position is not known. C: "rover initial position error", `src/rtkpos.c:2080`.
    RoverPositionError,
    /// Fewer than 4 double differences, without the row of the baseline length constraint
    /// (KD-RK12). C: "not enough double-differenced residual", `src/rtkpos.c:2097`.
    TooFewDoubleDifferences {
        /// Number of double differences (C `nv` also counts the baseline length row).
        count: usize,
    },
    /// The filter update failed. C: "filter error", `src/rtkpos.c:2107`.
    FilterError,
    /// The base has no observations. C: "no base station observation data for rtk",
    /// `src/rtkpos.c:2413`.
    NoBaseObservations,
    /// The position states were set again because their variance is too large. C: "reset rtk
    /// position due to large variance", `src/rtkpos.c:521`.
    PositionReset {
        /// Mean variance of the three position states (m^2) (C `var`).
        variance: f64,
    },
    /// A phase bias was reset after an outage. C: "udbias : obs outage counter overflow",
    /// `src/rtkpos.c:851`.
    OutageReset {
        /// The satellite (C `i`, the satellite number).
        satellite: Satellite,
        /// Frequency index from 0 (C prints `k+1`, line 852).
        frequency: usize,
        /// The outage counter (C `outc[k]`, 852), which C sets to 0 afterwards.
        count: u32,
    },
    /// A value of the input or of the result of the call is not finite (NaN or infinity): the
    /// call gives [`Error::NotFinite`] and the engine keeps the state of before the call (D20).
    /// C has no such message.
    NotFinite,
}

/// The state of one frequency of a satellite. C: the fields of `ssat_t`
/// (`src/rtklib.h:1191-1214`) and the `$SAT` line of `rtkoutstat` (`src/rtkpos.c:312`).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct FrequencyStatus {
    /// Code residual (m), C `resp` (`$SAT`, `src/rtkpos.c:314`); `None` where C has 0.
    pub code_residual: Option<f64>,
    /// Phase residual (m), C `resc` (`$SAT`, `src/rtkpos.c:314`); `None` where C has 0.
    pub phase_residual: Option<f64>,
    /// The satellite was used in the last update. C: `vsat` (`$SAT`, `src/rtkpos.c:314`).
    pub valid: bool,
    /// SNR of the rover (dB-Hz). C: `snr_rover` (`$SAT`, `src/rtkpos.c:314`, printed with `%.0f`);
    /// `None` where C has 0.
    pub snr_rover: Option<f64>,
    /// The slip flags of the epoch, C `slip & (LLI_SLIP|LLI_HALFC)` (`$SAT`,
    /// `src/rtkpos.c:315`): bit 0 a cycle slip, bit 1 a half cycle that is not resolved.
    pub slip: u8,
    /// Lock count of the phase. C: `lock` (`$SAT`, `src/rtkpos.c:315`).
    pub lock: i32,
    /// Epochs without observation. C: `outc` (`$SAT`, `src/rtkpos.c:315`).
    pub outage: u32,
    /// Number of cycle slips. C: `slipc` (`$SAT`, `src/rtkpos.c:316`).
    pub slip_count: u32,
    /// Number of rejected double differences. C: `rejc` (`$SAT`, `src/rtkpos.c:316`).
    pub reject_count: u32,
    /// Phase bias state. C: `x[IB]` (`$SAT`, `src/rtkpos.c:316`); `None` where C prints 0.
    /// In cycles; in m with `IonoFree` (`src/rtkpos.c:889` and `904`).
    pub bias: Option<f64>,
    /// Variance of the phase bias, in cycles^2 (m^2 with `IonoFree`). C: `P[IB,IB]` (`$SAT`,
    /// `src/rtkpos.c:317`); `None` where C prints 0.
    pub bias_variance: Option<f64>,
}

/// The state of a satellite. C: the fields of `ssat_t` (`src/rtklib.h:1191-1214`) and the
/// `$SAT` and `$ION` lines of `rtkoutstat` (`src/rtkpos.c:273-284` and `306-319`).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct SatelliteStatus {
    /// The satellite.
    pub satellite: Satellite,
    /// The satellite was used by the single point position. C: `vs`.
    pub spp_valid: bool,
    /// Azimuth (rad). C: `azel[0]` (`$SAT` `src/rtkpos.c:313`, `$ION` `src/rtkpos.c:281`); `None`
    /// when unknown.
    pub azimuth: Option<f64>,
    /// Elevation (rad). C: `azel[1]` (`$SAT` `src/rtkpos.c:313`, `$ION` `src/rtkpos.c:281`); `None`
    /// when unknown.
    pub elevation: Option<f64>,
    /// One entry for each frequency of the states: [`RtkOptions::frequencies`], or 1 with
    /// [`RtkIonosphere::IonoFree`] (C `NF`, see [`Rtk::satellites`]).
    pub frequencies: Vec<FrequencyStatus>,
    /// Vertical ionosphere delay state (m, at the frequency L1). C maps it to each satellite
    /// with `ionmapf` (`src/rtkpos.c:1243`) and scales it by `(FREQL1/freq)^2`
    /// (`src/rtkpos.c:1296`). C: `x[II]` (`$ION`, `src/rtkpos.c:282`); `None` without the state.
    pub ionosphere: Option<f64>,
}

/// The position, velocity, acceleration and troposphere states. C: the `$POS`, `$VELACC`
/// and `$TROP` lines of `rtkoutstat` (`src/rtkpos.c:239`, `249-265` and `286-293`).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct RtkStates {
    /// Position (ECEF, m). C: `x[0..2]` (`$POS`, `src/rtkpos.c:240`); `None` before the first
    /// update.
    pub position: Option<[f64; 3]>,
    /// Velocity (ECEF, m/s). C: `x[3..5]` (`$VELACC`, `src/rtkpos.c:251`); `None` without dynamics.
    pub velocity: Option<[f64; 3]>,
    /// Acceleration (ECEF, m/s^2). C: `x[6..8]` (`$VELACC`, `src/rtkpos.c:252`); `None` without
    /// dynamics.
    pub acceleration: Option<[f64; 3]>,
    /// Troposphere states of the rover and of the base, in this order: the zenith wet delay
    /// (m), then the two gradients (north, east; C states `Gn` and `Ge`, the comment of
    /// `src/rtkpos.c:1170`, stored in `x[i+1]` and `x[i+2]`, line 1174; they have no unit, and
    /// `grad_n` and `grad_e` of lines 1172-1173 are their coefficients). C: `x[IT]` to `x[IT+2]`;
    /// `$TROP` prints only the zenith wet delay (`src/rtkpos.c:291`), so the gradients have no
    /// `rtkoutstat` source. With `Estimate` the gradients are not states and the view gives 0.0
    /// for them, as C has `NT` 2 then (`src/rtkpos.c:82`) and `prectrop` takes no gradient term
    /// (`src/rtkpos.c:1178`). `None` without the state.
    pub troposphere: [Option<[f64; 3]>; 2],
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::f64::consts::PI;

    /// Every default is the C value, with the C line of `prcopt_default` at the
    /// reference commit.
    #[test]
    fn default_options_equal_the_c_defaults() {
        let o = RtkOptions::default();
        assert_eq!(o.mode, RtkMode::Kinematic); // 205 PMODE_KINEMA
        assert_eq!(o.frequencies, 2); // 206 nf
        // 206 navsys GPS|GLO|GAL|CMP: the order has no meaning
        assert_eq!(o.systems.len(), 4);
        for system in [
            System::Gps,
            System::Glonass,
            System::Galileo,
            System::BeiDou,
        ] {
            assert!(o.systems.contains(&system));
        }
        assert_eq!(o.elevation_mask, 15.0 * (PI / 180.0)); // 207 15.0*D2R
        assert!(o.dynamics); // 210 dynamics 1
        assert_eq!(o.ionosphere, RtkIonosphere::Off); // 210 ionoopt 1 (brdc)
        assert_eq!(o.troposphere, RtkTroposphere::Model); // 210 tropopt 1 (saas)
        assert!(!o.raim); // posopt[4] is not set
        assert_eq!(o.max_outage, 20); // 209 maxout
        assert_eq!(o.min_lock, 0); // 209 minlock
        assert_eq!(o.max_age, 30.0); // 220 maxtdif
        assert_eq!(o.slip_threshold_gf, Some(0.05)); // 219 thresslip
        assert_eq!(o.slip_threshold_doppler, None); // 219 thresdop 0
        assert_eq!(o.max_innovation_phase, 5.0); // 221 maxinno[0]
        assert_eq!(o.max_innovation_code, 30.0); // 221 maxinno[1]
        assert_eq!(o.iterations, 1); // 211 niter
        assert!(!o.output_single); // outsingle is not set
        assert!(!o.interpolate_base); // 211 intpref 0
        assert_eq!(o.baseline, None); // 222 baseline 0
        assert_eq!(o.error_ratio, [300.0; 4]); // 213 eratio
        assert_eq!(o.phase_error, 0.003); // 214 err[1]
        assert_eq!(o.phase_error_elevation, 0.003); // 214 err[2]
        assert_eq!(o.phase_error_baseline, 0.0); // 214 err[3]
        assert_eq!(o.snr_max, 52.0); // 214 err[5]
        assert_eq!(o.snr_error, 0.0); // 214 err[6]
        assert_eq!(o.clock_stability, 5e-12); // 217 sclkstab
        assert_eq!(o.bias_std, 30.0); // 215 std[0]
        assert_eq!(o.ionosphere_std, 0.03); // 215 std[1]
        assert_eq!(o.troposphere_std, 0.3); // 215 std[2]
        assert_eq!(o.bias_noise, 1e-4); // 216 prn[0]
        assert_eq!(o.ionosphere_noise, 1e-3); // 216 prn[1]
        assert_eq!(o.troposphere_noise, 1e-4); // 216 prn[2]
        assert_eq!(o.acceleration_noise_horizontal, 1e-1); // 216 prn[3]
        assert_eq!(o.acceleration_noise_vertical, 1e-2); // 216 prn[4]
        assert_eq!(o.acceleration_variance_limit, 0.25); // 218 thresar[1]
    }

    /// The default is accepted.
    #[test]
    fn validate_accepts_the_default() {
        assert_eq!(RtkOptions::default().validate(), Ok(()));
        let edge = RtkOptions {
            frequencies: 4,
            baseline: Some(BaselineConstraint::new(10.0, 0.0)),
            slip_threshold_doppler: Some(0.0),
            elevation_mask: -0.1,
            ..RtkOptions::default()
        };
        assert_eq!(edge.validate(), Ok(()));
    }

    fn rejects(change: impl FnOnce(&mut RtkOptions)) {
        let mut o = RtkOptions::default();
        change(&mut o);
        assert_eq!(o.validate(), Err(Error::InvalidOptions));
    }

    /// Zero frequencies.
    #[test]
    fn validate_rejects_zero_frequencies() {
        rejects(|o| o.frequencies = 0);
    }

    /// Five frequencies.
    #[test]
    fn validate_rejects_five_frequencies() {
        rejects(|o| o.frequencies = 5);
    }

    /// Zero iterations.
    #[test]
    fn validate_rejects_zero_iterations() {
        rejects(|o| o.iterations = 0);
    }

    /// A nan elevation mask.
    #[test]
    fn validate_rejects_a_nan_elevation_mask() {
        rejects(|o| o.elevation_mask = f64::NAN);
    }

    /// An infinite snr max.
    #[test]
    fn validate_rejects_an_infinite_snr_max() {
        rejects(|o| o.snr_max = f64::INFINITY);
    }

    /// A nan max age.
    #[test]
    fn validate_rejects_a_nan_max_age() {
        rejects(|o| o.max_age = f64::NAN);
    }

    /// An infinite bias std.
    #[test]
    fn validate_rejects_an_infinite_bias_std() {
        rejects(|o| o.bias_std = f64::INFINITY);
    }

    /// A nan error ratio.
    #[test]
    fn validate_rejects_a_nan_error_ratio() {
        rejects(|o| o.error_ratio[3] = f64::NAN);
    }

    /// A nan gf threshold.
    #[test]
    fn validate_rejects_a_nan_gf_threshold() {
        rejects(|o| o.slip_threshold_gf = Some(f64::NAN));
    }

    /// An infinite baseline length.
    #[test]
    fn validate_rejects_an_infinite_baseline_length() {
        rejects(|o| o.baseline = Some(BaselineConstraint::new(f64::INFINITY, 1.0)));
    }

    /// A negative bias std.
    #[test]
    fn validate_rejects_a_negative_bias_std() {
        rejects(|o| o.bias_std = -1.0);
    }

    /// A negative ionosphere std.
    #[test]
    fn validate_rejects_a_negative_ionosphere_std() {
        rejects(|o| o.ionosphere_std = -1.0);
    }

    /// A negative troposphere std.
    #[test]
    fn validate_rejects_a_negative_troposphere_std() {
        rejects(|o| o.troposphere_std = -1.0);
    }

    /// A negative bias noise.
    #[test]
    fn validate_rejects_a_negative_bias_noise() {
        rejects(|o| o.bias_noise = -1e-4);
    }

    /// A negative ionosphere noise.
    #[test]
    fn validate_rejects_a_negative_ionosphere_noise() {
        rejects(|o| o.ionosphere_noise = -1e-4);
    }

    /// A negative troposphere noise.
    #[test]
    fn validate_rejects_a_negative_troposphere_noise() {
        rejects(|o| o.troposphere_noise = -1e-4);
    }

    /// A negative horizontal acceleration noise.
    #[test]
    fn validate_rejects_a_negative_horizontal_acceleration_noise() {
        rejects(|o| o.acceleration_noise_horizontal = -0.1);
    }

    /// A negative vertical acceleration noise.
    #[test]
    fn validate_rejects_a_negative_vertical_acceleration_noise() {
        rejects(|o| o.acceleration_noise_vertical = -0.1);
    }

    /// A negative error ratio.
    #[test]
    fn validate_rejects_a_negative_error_ratio() {
        rejects(|o| o.error_ratio[2] = -300.0);
    }

    /// A negative acceleration variance limit.
    #[test]
    fn validate_rejects_a_negative_acceleration_variance_limit() {
        rejects(|o| o.acceleration_variance_limit = -0.25);
    }

    /// A negative max age.
    #[test]
    fn validate_rejects_a_negative_max_age() {
        rejects(|o| o.max_age = -30.0);
    }

    /// A negative phase innovation limit.
    #[test]
    fn validate_rejects_a_negative_phase_innovation_limit() {
        rejects(|o| o.max_innovation_phase = -5.0);
    }

    /// A negative code innovation limit.
    #[test]
    fn validate_rejects_a_negative_code_innovation_limit() {
        rejects(|o| o.max_innovation_code = -30.0);
    }

    /// A negative phase error.
    #[test]
    fn validate_rejects_a_negative_phase_error() {
        rejects(|o| o.phase_error = -0.003);
    }

    /// A negative phase error elevation.
    #[test]
    fn validate_rejects_a_negative_phase_error_elevation() {
        rejects(|o| o.phase_error_elevation = -0.003);
    }

    /// A negative phase error baseline.
    #[test]
    fn validate_rejects_a_negative_phase_error_baseline() {
        rejects(|o| o.phase_error_baseline = -1.0);
    }

    /// A negative snr error.
    #[test]
    fn validate_rejects_a_negative_snr_error() {
        rejects(|o| o.snr_error = -1.0);
    }

    /// A negative clock stability.
    #[test]
    fn validate_rejects_a_negative_clock_stability() {
        rejects(|o| o.clock_stability = -5e-12);
    }

    /// A negative gf threshold.
    #[test]
    fn validate_rejects_a_negative_gf_threshold() {
        rejects(|o| o.slip_threshold_gf = Some(-0.05));
    }

    /// A negative doppler threshold.
    #[test]
    fn validate_rejects_a_negative_doppler_threshold() {
        rejects(|o| o.slip_threshold_doppler = Some(-1.0));
    }

    /// A negative baseline length.
    #[test]
    fn validate_rejects_a_negative_baseline_length() {
        rejects(|o| o.baseline = Some(BaselineConstraint::new(-1.0, 1.0)));
    }

    /// A negative baseline sigma.
    #[test]
    fn validate_rejects_a_negative_baseline_sigma() {
        rejects(|o| o.baseline = Some(BaselineConstraint::new(1.0, -1.0)));
    }

    /// A negative infinity in a field that may be negative.
    #[test]
    fn validate_rejects_a_negative_infinite_elevation_mask() {
        rejects(|o| o.elevation_mask = f64::NEG_INFINITY);
    }

    /// A negative error ratio of the first frequency.
    #[test]
    fn validate_rejects_a_negative_error_ratio_of_the_first_frequency() {
        rejects(|o| o.error_ratio[0] = -300.0);
    }

    /// `Rtk::new` takes the default options and, each one alone, the baseline constraint and
    /// the base interpolation; the new view of a fresh engine is empty. It still rejects an
    /// invalid option (`validate` runs first).
    #[test]
    fn new_accepts_the_baseline_constraint_and_the_base_interpolation() {
        assert!(Rtk::new(RtkOptions::default()).is_ok());
        let accepted = |change: &dyn Fn(&mut RtkOptions)| {
            let mut options = RtkOptions::default();
            change(&mut options);
            assert!(Rtk::new(options).is_ok());
        };
        accepted(&|o| o.baseline = Some(BaselineConstraint::new(10.0, 0.1)));
        accepted(&|o| o.interpolate_base = true);
        let options = RtkOptions {
            baseline: Some(BaselineConstraint::new(10.0, 0.1)),
            interpolate_base: true,
            ..RtkOptions::default()
        };
        assert!(Rtk::new(options).unwrap().baseline_residuals().is_empty());
        let invalid = RtkOptions {
            frequencies: 0,
            ..RtkOptions::default()
        };
        assert_eq!(Rtk::new(invalid).unwrap_err(), Error::InvalidOptions);
    }

    /// `Rtk::new` takes the ionosphere-free combination with 1, 2 and 3 frequencies (C
    /// `rtkinit` takes every `ionoopt`).
    #[test]
    fn new_accepts_the_ionosphere_free_combination() {
        for frequencies in 1..=3 {
            let options = RtkOptions {
                frequencies,
                ionosphere: RtkIonosphere::IonoFree,
                ..RtkOptions::default()
            };
            assert!(Rtk::new(options).is_ok(), "{frequencies}");
        }
    }

    /// `Rtk::new` takes both estimated troposphere options. C `rtkinit`
    /// (`src/rtkpos.c:2241-2273`) takes every `tropopt`.
    #[test]
    fn new_accepts_the_estimated_troposphere() {
        for troposphere in [RtkTroposphere::Estimate, RtkTroposphere::EstimateGradient] {
            let options = RtkOptions {
                troposphere,
                ..RtkOptions::default()
            };
            assert!(Rtk::new(options).is_ok(), "{troposphere:?}");
        }
    }

    /// `Rtk::new` takes the estimated ionosphere. C `rtkinit`
    /// (`src/rtkpos.c:2241-2273`) takes every `ionoopt`.
    #[test]
    fn new_accepts_the_estimated_ionosphere() {
        let options = RtkOptions {
            ionosphere: RtkIonosphere::Estimate,
            ..RtkOptions::default()
        };
        assert!(Rtk::new(options).is_ok());
    }

    /// `Rtk::options` gives the options of `new`.
    #[test]
    fn options_gives_the_options_of_new() {
        let options = RtkOptions {
            dynamics: false,
            ..RtkOptions::default()
        };
        let rtk = Rtk::new(options.clone()).unwrap();
        assert_eq!(rtk.options(), &options);
        assert!(rtk.events().is_empty());
    }

    fn gps(prn: u8) -> Satellite {
        Satellite::new(System::Gps, prn).unwrap()
    }

    /// C 282: `satellites()` gives the state `Ionosphere` of a satellite as `Some`; a state
    /// set to 0.0 with `set_zero` and a track without the state give `None`.
    #[test]
    fn satellites_gives_the_ionosphere_state() {
        let mut rtk = Rtk::new(RtkOptions::default()).unwrap();
        let (outage, lock) = (rtk.options.max_outage, rtk.options.min_lock);
        let (g05, g06, g07) = (gps(5), gps(6), gps(7));
        for satellite in [g05, g06, g07] {
            rtk.tracks.track_mut(satellite, 1, outage, lock);
        }
        rtk.states.init(StateKey::Ionosphere(g05), 0.00390625, 0.25);
        rtk.states.init(StateKey::Ionosphere(g06), 0.5, 0.25);
        rtk.states.set_zero(StateKey::Ionosphere(g06));
        let views = rtk.satellites();
        let values: Vec<Option<f64>> = views.iter().map(|v| v.ionosphere).collect();
        assert_eq!(values, [Some(0.00390625), None, None]);
    }

    /// `satellites()`: each field is the one that C `$SAT` prints (`src/rtkpos.c:306-317`): the
    /// order of the satellites, the angles as `Some` only when known, the slip bits
    /// `slip & (LLI_SLIP|LLI_HALFC)` (315), `None` for a zero SNR, a zero bias and a zero bias
    /// variance, and a bias of 0 (`set_zero`) that keeps its variance (`bias` `None`,
    /// `bias_variance` `Some`).
    #[test]
    fn satellites_maps_each_track_as_c_prints_it() {
        let mut rtk = Rtk::new(RtkOptions {
            frequencies: 2,
            ..RtkOptions::default()
        })
        .unwrap();
        let (outage, lock) = (rtk.options.max_outage, rtk.options.min_lock);
        let (g05, g20) = (gps(5), gps(20));
        rtk.tracks.track_mut(g20, 2, outage, lock);
        let track = rtk.tracks.track_mut(g05, 2, outage, lock);
        track.spp_valid = true;
        track.azel = Some([1.0, 0.5]);
        track.slip = [0b1100_0011, 0b0000_0010, 0, 0];
        track.snr_rover = [0.0, 45.25, 0.0, 0.0];
        track.code_residual[0] = Some(0.5);
        track.lock[0] = -3;
        track.outage[1] = 7;
        track.slip_count[0] = 2;
        track.reject_count[1] = 1;
        rtk.states.init(StateKey::Bias(0, g05), 1.5, 0.25);
        rtk.states.init(StateKey::Bias(1, g05), 2.0, 4.0);
        rtk.states.set_zero(StateKey::Bias(1, g05));

        let views = rtk.satellites();
        let order: Vec<Satellite> = views.iter().map(|v| v.satellite).collect();
        assert_eq!(order, [g05, g20]);
        assert!(views.iter().all(|v| v.frequencies.len() == 2));
        assert!(views.iter().all(|v| v.ionosphere.is_none()));
        let a = &views[0];
        assert!(a.spp_valid);
        assert_eq!((a.azimuth, a.elevation), (Some(1.0), Some(0.5)));
        let (f0, f1) = (&a.frequencies[0], &a.frequencies[1]);
        assert_eq!((f0.slip, f1.slip), (3, 2));
        assert_eq!((f0.snr_rover, f1.snr_rover), (None, Some(45.25)));
        assert_eq!((f0.bias, f1.bias), (Some(1.5), None));
        assert_eq!(
            (f0.bias_variance, f1.bias_variance),
            (Some(0.25), Some(4.0))
        );
        assert_eq!(f0.code_residual, Some(0.5));
        assert_eq!(f0.phase_residual, None);
        assert_eq!((f0.lock, f1.lock), (-3, 0));
        assert_eq!((f0.outage, f1.outage), (0, 7));
        assert_eq!((f0.slip_count, f1.slip_count), (2, 0));
        assert_eq!((f0.reject_count, f1.reject_count), (0, 1));
        assert!(!f0.valid && !f1.valid);
        let b = &views[1];
        assert!(!b.spp_valid);
        assert_eq!((b.azimuth, b.elevation), (None, None));
        assert!(
            b.frequencies
                .iter()
                .all(|f| f.bias.is_none() && f.bias_variance.is_none())
        );
    }

    /// C 225-229: with the ionosphere-free combination each satellite has one
    /// `FrequencyStatus`, the one of slot 0 with the bias state of slot 0 (in m); without it
    /// each satellite has one for every used frequency.
    #[test]
    fn satellites_has_one_frequency_with_the_ionosphere_free_combination() {
        for (ionosphere, count) in [(RtkIonosphere::IonoFree, 1), (RtkIonosphere::Off, 2)] {
            let mut rtk = Rtk::new(RtkOptions {
                frequencies: 2,
                ionosphere,
                ..RtkOptions::default()
            })
            .unwrap();
            let (outage, lock) = (rtk.options.max_outage, rtk.options.min_lock);
            let g05 = gps(5);
            rtk.tracks.track_mut(g05, 2, outage, lock);
            rtk.states.init(StateKey::Bias(0, g05), 1734651.875, 900.0);
            rtk.states.init(StateKey::Bias(1, g05), 2.5, 4.0);
            let views = rtk.satellites();
            assert_eq!(views[0].frequencies.len(), count, "{ionosphere:?}");
            assert_eq!(views[0].frequencies[0].bias, Some(1734651.875));
            assert_eq!(views[0].frequencies[0].bias_variance, Some(900.0));
        }
    }

    /// A new engine has empty views; the position block is `Some` after `init` of the three
    /// position states and the other blocks stay `None`.
    #[test]
    fn a_new_engine_has_empty_views() {
        let mut rtk = Rtk::new(RtkOptions::default()).unwrap();
        assert!(rtk.satellites().is_empty());
        assert!(rtk.double_differences().is_empty());
        let empty = RtkStates {
            position: None,
            velocity: None,
            acceleration: None,
            troposphere: [None, None],
        };
        assert_eq!(rtk.states(), empty);
        for (i, value) in [1.0, 2.0, 3.0].into_iter().enumerate() {
            rtk.states.init(StateKey::Position(i), value, 1.0);
        }
        let states = rtk.states();
        assert_eq!(states.position, Some([1.0, 2.0, 3.0]));
        assert_eq!(
            (states.velocity, states.acceleration, states.troposphere),
            (None, None, [None, None])
        );
    }

    /// The troposphere of a receiver is `Some([x0, x1, x2])` when its zenith wet delay state
    /// is held (C `$TROP`, `src/rtkpos.c:286-293`, the keys of `udtrop` 611-616), and `None`
    /// otherwise; a gradient that is not held is 0.0.
    #[test]
    fn states_view_gives_the_troposphere_states() {
        let mut rtk = Rtk::new(RtkOptions::default()).unwrap();
        assert_eq!(rtk.states().troposphere, [None, None]);
        // a gradient without the zenith wet delay does not make the view
        rtk.states
            .init(StateKey::Troposphere(Receiver::Base, 1), 0.5, 1.0);
        assert_eq!(rtk.states().troposphere, [None, None]);
        rtk.states
            .init(StateKey::Troposphere(Receiver::Rover, 0), 0.125, 1.0);
        assert_eq!(rtk.states().troposphere, [Some([0.125, 0.0, 0.0]), None]);
        // all six keys, with different values: the order is zenith, north, east
        for (receiver, base) in [(Receiver::Rover, 0.25), (Receiver::Base, 0.75)] {
            for (k, value) in [base, base + 0.0625, base + 0.125].into_iter().enumerate() {
                rtk.states
                    .init(StateKey::Troposphere(receiver, k), value, 1.0);
            }
        }
        assert_eq!(
            rtk.states().troposphere,
            [Some([0.25, 0.3125, 0.375]), Some([0.75, 0.8125, 0.875])]
        );
    }
}
