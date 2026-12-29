// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Relative positioning (RTK) with a rover and a base station: the options, the public
//! types, and the building blocks of the engine.
//!
//! This module is the RTK engine: the rover and base observations give zero-difference
//! residuals, double differences, a time update of the states (with the cycle slip
//! detection) and a Kalman filter measurement update. One epoch is: the single point
//! position of the rover (not when the variance of the first position state is negative or
//! NaN), the time update, the iterations of residuals, double differences and filter, then
//! the post-fit double differences and the position validation. A solution is a float
//! solution (`Float` or `Dgps` of [`crate::spp::SolutionStatus`]); with
//! [`RtkOptions::output_single`] it can be a single point solution when the relative step
//! ends early or its iteration fails.
//!
//! With [`RtkOptions::ambiguity`] on, as it is by default, a float epoch is followed by a
//! search for the integers of the double-differenced phase biases, in each epoch on its own:
//! a search that passes the ratio test gives a `Fix` solution. The search can leave one
//! satellite out in turn and can be repeated without new satellites. BeiDou satellites are
//! searched only when [`AmbiguityOptions::beidou`] is on, as in RTKLIB-EX it is off by
//! default. With [`AmbiguityMode::Instantaneous`] the phase biases start new in each epoch,
//! and with [`RtkMode::StaticStart`] the rover is static until enough epochs are fixed.
//! With [`AmbiguityMode::FixAndHold`] the integers of the fixed epochs are held for the later
//! epochs. A fixed solution is not proof that the integers are right.
//!
//! The default is [`AmbiguityMode::FixAndHold`] with [`GlonassAmbiguity::FixAndHold`], as in
//! RTKLIB-EX. So the status of a solution is `Fix` in the fixed epochs, and code that takes
//! only `Float` solutions must take `Fix` ones too. To switch the search off, set
//! `options.ambiguity.mode` to [`AmbiguityMode::Off`].
//!
//! With [`RtkMode::Dgps`] only the codes are used: no phase bias state and no integer search,
//! and each solution of the relative step is `Dgps`. With [`RtkMode::Fixed`] the rover
//! position is known and given ([`RtkOptions::rover_position`]): the solutions check the data
//! against that place. The moving base (a base that moves) is not part of the engine.
//!
//! This module holds the engine [`Rtk`] and the types that the engine and its callers
//! share: [`RtkOptions`], [`RtkEvent`] (the messages of the engine), the status views
//! [`SatelliteStatus`], [`FrequencyStatus`] and [`RtkStates`] and the rows
//! [`DoubleDifference`] with their pass [`DoubleDifferencePass`] and the baseline length
//! rows [`BaselineResidual`]. The engine is built from crate-private modules, one for each
//! part:
//!
//! * `state`: the store of the states, the satellite tracks and the observation records;
//! * `atmosphere`: the estimated troposphere and ionosphere: the time update of their
//!   states, the delay of a satellite and the terms of the double differences;
//! * `filter`: the measurement update of the states;
//! * `residuals`: the zero-difference residuals, the common satellites, the double
//!   differences and the baseline length row;
//! * `interpolation`: the time interpolation of the base residuals;
//! * `ambiguity`: the integer search;
//! * `slip`: the cycle slip detectors, the save of the phases and the slot helpers that the
//!   residuals and the bias update share;
//! * `update`: the time update of the states;
//! * `relative`: one epoch with the solution that is kept between the epochs.
//!
//! # Single and Float from measurements
//!
//! Made-up circular GPS orbits at GPST week 2300, second 0. Input ranges were calculated from
//! circular orbit geometry with light travel and first-order Earth rotation, a 120 m receiver
//! clock and a simple 3/sin(elevation) m atmosphere, using ECEF +X as local up for both
//! receivers. Base and rover antenna positions share one ECEF frame, at [6378137, 0, 0] and
//! [6378137, 10, 5] m. This example shows API use. Position accuracy needs separate
//! validation. Phases use GPS L1 cycles with made-up constant ambiguities. Both solvers use
//! public constructors.
//!
//! ```
//! use rtklib2_core::coord::EcefPosition;
//! use rtklib2_core::ephemeris::{Ephemeris, GroupDelay, Navigation};
//! use rtklib2_core::obs::{ObsEpoch, SatObs, SignalObs};
//! use rtklib2_core::rtk::{AmbiguityMode, DoubleDifferencePass, ResidualKind, Rtk, RtkOptions};
//! use rtklib2_core::sat::{Satellite, System};
//! use rtklib2_core::signal::Code;
//! use rtklib2_core::spp::{SolutionStatus, Spp, SppOptions};
//! use rtklib2_core::time::Time;
//!
//! let time = Time::from_gps_week(2300, 0.0)?;
//! // Ascending node (rad), mean anomaly (rad), base range (m), rover range (m).
//! let inputs = [
//!     (0.0, -1.0, 23729004.071619, 23729013.123425),
//!     (0.0, 1.0, 23728865.363996, 23728856.312326),
//!     (-0.9, -0.5, 25100746.988286, 25100758.100586),
//!     (-0.9, 0.5, 22193453.682535, 22193457.568590),
//!     (0.9, -0.5, 22193441.582558, 22193437.696777),
//!     (0.9, 0.5, 25100636.637409, 25100625.525183),
//!     (0.0, 0.0, 20181986.000304, 20181986.000431),
//!     (0.5, 0.0, 21184611.715012, 21184605.704349),
//! ];
//! let mut records = Vec::new();
//! let mut base = ObsEpoch { time, satellites: Vec::new(), code_selection: None };
//! let mut rover = base.clone();
//! let wavelength = 299_792_458.0 / 1_575_420_000.0; // GPS L1, m/cycle
//! for (index, (node, anomaly, base_range, rover_range)) in inputs.into_iter().enumerate() {
//!     let satellite = Satellite::new(System::Gps, (index + 1) as u8)?;
//!     records.push(Ephemeris {
//!         satellite, iode: 1, iodc: 1, sva: 0, svh: 0, week: 2300, code: 0, flag: 0,
//!         toe: time, toc: time, ttr: time, a: 26_560_000.0, e: 0.0, i0: 1.0,
//!         omg0: node, omg: 0.0, m0: anomaly, deln: 0.0, omgd: 0.0, idot: 0.0,
//!         crc: 0.0, crs: 0.0, cuc: 0.0, cus: 0.0, cic: 0.0, cis: 0.0,
//!         toes: 0.0, fit: 0.0, f0: 0.0, f1: 0.0, f2: 0.0,
//!         group_delay: GroupDelay::Tgd(0.0),
//!     });
//!     for (epoch, range) in [(&mut base, base_range), (&mut rover, rover_range)] {
//!         epoch.satellites.push(SatObs { satellite, signals: vec![SignalObs {
//!             pseudorange: Some(range),
//!             phase: Some(range / wavelength + 100.0 + index as f64),
//!             snr: Some(45.0),
//!             ..SignalObs::new(Code::L1C)
//!         }] });
//!     }
//! }
//! let nav = Navigation::new(records, None);
//! let single = Spp::new(SppOptions::default()).solve(&rover, &nav)?;
//! assert_eq!(single.status, SolutionStatus::Single);
//! assert!(single.position.as_array().iter().all(|v| v.is_finite()));
//!
//! let mut options = RtkOptions::default();
//! options.frequencies = 1; // One L1 signal; keep default masks and residual limits.
//! options.ambiguity.mode = AmbiguityMode::Off; // No integer search: a float solution.
//! assert!(!options.output_single);
//! let mut rtk = Rtk::new(options)?;
//! let base_position = EcefPosition::from_raw([6_378_137.0, 0.0, 0.0]);
//! let relative = rtk.solve(&rover, &base, &base_position, &nav)?;
//! assert_eq!(relative.status, SolutionStatus::Float);
//! assert_eq!(relative.age, Some(0.0));
//! assert!(relative.position.as_array().iter().all(|v| v.is_finite()));
//! for kind in [ResidualKind::Phase, ResidualKind::Code] {
//!     assert!(rtk.double_differences().iter().any(|row|
//!         matches!(row.pass, DoubleDifferencePass::Iteration(_)) && row.kind == kind));
//!     assert!(rtk.double_differences().iter().any(|row|
//!         row.pass == DoubleDifferencePass::PostFit && row.kind == kind));
//! }
//! # Ok::<(), rtklib2_core::Error>(())
//! ```
//!
//! # Memory
//!
//! The store keeps only the states in use, with a dense covariance of these states; RTKLIB-EX
//! keeps a dense matrix of all possible states (425 x 425 values, 1.44 MB, for two
//! frequencies with dynamics). With `n` states in use and `m` double differences, the
//! measurement update (`filter::update`) makes each of its buffers with the capacity of its
//! length and frees each buffer when its last reader is done. The count below is from the
//! code, not a measured value; the unit test
//! `rtk::filter::tests::the_buffers_have_the_exact_capacity` checks that a buffer has the
//! capacity of its length. The buffers alive at the same time are, in `f64` values:
//!
//! * `P`, `H`, `F`, `Q` and `x` (`F = P H` is solved into the gain `K` in its own buffer):
//!   `n^2 + 2nm + m^2 + n`;
//! * `P`, `H`, `K`, the new `x` and `B = I - K H'`: `2n^2 + 2nm + n`;
//! * `P`, `K`, the new `x`, `B` and `A = B P`: `3n^2 + nm + n`;
//! * `K`, the new `x`, `B`, `A` and `G = K R`: `2n^2 + 2nm + n`.
//!
//! The new `P` is written into the store, so it has no buffer here.
//!
//! These buffers take `8 * max` of these four numbers in bytes. The count leaves out: the
//! store, the satellite tracks, the two base epochs that the interpolation keeps, the rows
//! that [`Rtk::double_differences`] and [`Rtk::baseline_residuals`] keep (one row for each
//! double difference or baseline row of each pass of the last call), the caller's rows and
//! `R`, the list of the keys, and the overhead of the allocator. Each call also keeps a copy
//! of the engine from the input test to its end, to give back the state of a refused call
//! (D20): one more store, the tracks, the solution and the two saved base epochs. GPS only
//! with 10 satellites, L1 and L2, with dynamics (n = 29, m = 36): the first number is the
//! largest, 4254 values, 34032 bytes. 40 satellites of four systems (n = 89, m = 144): the
//! first is again the largest, 54378 values, 435024 bytes.
//!
//! The integer search adds, with `p` satellite pairs and `k` states before the phase biases:
//! the covariance of the pairs and its inverse (`p x p` each), some more `p x p` matrices
//! inside [`crate::lambda`], two `k x p` matrices of the fixed solution (also held while the
//! rows of the fixed pass are made, and while a second search of the epoch runs), and those
//! rows. It keeps the `k` fixed states and the pairs of each search of the last call. This
//! too is counted from the code, not measured. A hold adds one measurement update with at
//! most `p` rows.
//!
//! # Known differences from C
//!
//! D15, D19, D20 and KD-RK18 below also hold for [`Ppp`](crate::ppp::Ppp), which has no
//! base station and no double differences.
//!
//! K11: a matrix inverse with a value that is not finite (least squares of the single point
//! position, integer search) is refused, and so is a gain of the measurement update with
//! such a value; RTKLIB-EX goes on with such values.
//!
//! K15: options that are not valid are refused. [`Rtk::new`] gives [`Error::InvalidOptions`]
//! when the number of frequencies is not 1 to 4, the number of iterations is 0, a number is not
//! finite, or a standard deviation, noise, ratio, factor, limit or threshold is below 0. The
//! engine of RTKLIB-EX does not check its options. With more frequencies than its build holds
//! (4 in the build of the stored C output), it reads and writes past the end of its arrays,
//! which has no defined result. The checks change nothing for options that pass them. The
//! same rule holds for the levels of an SNR mask of the single point solution:
//! [`SnrMask::try_new`](crate::spp::SnrMask::try_new) gives that error for a level that is
//! not finite.
//!
//! D12: events have no length limit (C cuts error and warning messages at 4096 bytes).
//!
//! D14: only the bits 0 and 1 of the LLI are read. C puts the bits 0x40 and 0x80 of a decoder
//! into the saved rover LLI by an OR, and only in a forward run. RINEX input is equal,
//! because the C reader keeps only the bits 0 and 1. The full text is in the source file
//! `rtk/slip.rs`.
//!
//! D19: for a GLONASS satellite with no ephemeris record, C takes the channel from an observation
//! header line `GLONASS SLOT / FRQ #` that lists the satellite. The port keeps no such table,
//! so a G1 or G2 code of that satellite has no frequency. With broadcast ephemeris the
//! satellite has no position and no residual. With an elevation mask of 0 or below it is still
//! a common satellite (base elevation 0); then C adds a phase bias state for it, and from the
//! next epoch on that state is part of the offset that the bias update adds to every phase
//! bias of the frequency. Without the ionosphere-free combination, in a double difference of
//! two GLONASS satellites with different channels the offset does not cancel, so the float
//! position and the events can differ. With it the biases are in m and a common offset cancels
//! in the double difference: the float position is the same except in the last bits, but the
//! bias values and the events can differ.
//!
//! D20: a value that is not finite (NaN or infinity) is refused. A pseudorange, phase,
//! Doppler, SNR or standard deviation of a record of the systems (not of an excluded
//! satellite), a record time or a base position that is not finite gives
//! [`Error::NotFinite`] before any step. A call that ends with a value that is not finite in
//! the states, their covariance, the satellite tracks, the solution or the time since the
//! last epoch gives [`Error::NotFinite`] in place of its result, and the engine goes back to
//! the state of before the call. C tests no value: a NaN phase gives a NaN bias in the bias
//! update, whose offset adds it to every phase bias of the frequency, the filter and the
//! copy of the states store NaN states, C prints a solution line with NaN values, and the
//! single point solution of the next epoch starts from that position and fails. On data
//! where every value is finite this guard adds no difference. The other known differences
//! below still apply. A refused value can also be one that C does not keep. For example, the
//! velocity solution of C gives no velocity for a nonfinite Doppler, and the Doppler slip
//! test skips a NaN Doppler. C can then write its usual solution line.
//!
//! KD-RK1: with the time interpolation of the base (`interpolate_base` option), the engine
//! keeps the last two base epochs that it got and interpolates between the current one and the
//! one before it. RTKLIB-EX replaces its saved base epoch only when a base epoch is less than
//! 0.025 s from a rover epoch, so with base epochs off the rover time grid
//! it interpolates against an ever older epoch. The results are those of RTKLIB-EX when the
//! interpolation gets each base epoch at least once with a rover epoch less than 0.025 s from
//! it (base epochs on the rover grid); a rover epoch at the time of a base epoch that is
//! missing, or that ends before the relative step, can give other results.
//!
//! KD-RK2: with the time interpolation and the ionosphere-free combination, a slip flag on slot
//! 0 or on the second slot of the combination, in the current or the saved base record, clears
//! the interpolated phase. RTKLIB-EX reads only the flag of slot 0.
//!
//! KD-RK3: with the time interpolation, a slip flag clears only the phase; the code is still
//! interpolated. RTKLIB-EX clears both. The flag belongs to the phase: the RINEX readers of
//! both libraries take it only from a phase field.
//!
//! KD-RK4: with the time interpolation, when the base residuals are interpolated, a base
//! satellite with no record in the epoch before has no residual in the current epoch.
//! RTKLIB-EX keeps its residual at the base time while the other residuals move to
//! the rover time and the age is that of the interpolation; for a value missing on one side
//! it gives no value.
//!
//! KD-RK5: with the ionosphere-free combination, the slip tests (code change, loss of lock,
//! geometry-free, Doppler) and the clear of the slip flags also cover the second slot of the
//! combination. RTKLIB-EX covers only the used frequencies; with one frequency the second slot
//! is slot 2, or slot 1 for GLONASS, so RTKLIB-EX never finds a slip on it.
//!
//! KD-RK6: with the ionosphere-free combination, the phase and its time are saved for every
//! slot that the slip tests read. RTKLIB-EX saves only slot 0: its Doppler test never runs on
//! the second slot, and a loss-of-lock flag of the second slot of a base epoch that pairs
//! with several rover epochs is read again at each of them.
//!
//! KD-RK7: with the ionosphere-free combination, a satellite counts as slipped for the choice
//! of the reference satellite when a slip flag is set on slot 0 or on the second slot of the
//! combination. RTKLIB-EX reads only slot 0, but resets the bias on a slip of either slot.
//!
//! KD-RK8: the reference satellite of a group is the highest valid satellite without a slip;
//! only when every valid satellite has a slip is it the highest valid one. In RTKLIB-EX a
//! satellite with a slip stays the reference when it is the first valid one and no later
//! satellite without a slip is as high, against its own comment "skip sat with slip unless
//! no other valid sat". While the outlier test keeps the same rows, the float
//! solution does not depend on the reference; the residuals, the outlier test and the
//! post-fit test of each row, and the last digits of a deviation can.
//!
//! The effect can be far larger. A reference with a slip has a bias that just started again,
//! and RTKLIB-EX then takes a ten times wider outlier limit for every row of its group, so it
//! keeps rows that rtklib2 rejects. After a loss of signal the two solutions can then differ
//! by metres. Measured with the default options on a public recording of a receiver that
//! drives in a city (50 minutes, one epoch each second; see
//! `testdata/reference/commands.txt`, section 58): of 2999 lines, 932 differ by more than
//! 1 cm and 278 by more than 1 m, at most 75 m; the status differs in 81 lines; 739 lines
//! are fixed in rtklib2 and 702 in RTKLIB-EX. No true track is known, so this does not say
//! which one is nearer.
//!
//! KD-RK9: with the ionosphere-free combination, the half-cycle variance (0.01 m2) is added
//! when the half-cycle flag is set on slot 0 or on the second slot of the combination.
//! RTKLIB-EX reads only slot 0.
//!
//! KD-RK10: the half-cycle variance is also added for a flag of the base record, once for
//! each receiver with the flag. RTKLIB-EX reads only the rover record.
//!
//! KD-RK11: with the ionosphere-free combination, the variance of each satellite of a row is
//! multiplied by C1^2+C2^2 of the two frequencies of that satellite, the variance factor of a
//! combination of two measurements with equal independent variance: 8.870 for GPS L1/L2,
//! 6.699 for L1/L5 and E1/E5a, 8.752 for GLONASS G1/G2 (every channel: G1/G2 is 9/7).
//! RTKLIB-EX multiplies by 9 for every pair. For the stored run with the combination see
//! KD-RK16.
//!
//! KD-RK12: the test "fewer than 4 rows" counts only the double-difference rows, not the row
//! of the baseline length constraint. RTKLIB-EX counts that row, so with the constraint and 3
//! double differences it gives a solution.
//!
//! KD-RK13: with the baseline length constraint, a rover position state equal to the base
//! position gives no constraint row. RTKLIB-EX divides by the length 0 and makes coefficients
//! that are NaN; the engine would then refuse the epoch (D20).
//!
//! KD-RK14: with one frequency and the estimated ionosphere, the ionosphere state of a
//! satellite starts again after an outage of more than 120 epochs on slot 0. RTKLIB-EX needs the
//! outage counters of slots 0 and 1 above 120; with one frequency the counter
//! of slot 1 does not grow, so RTKLIB-EX never starts the state again.
//!
//! KD-RK15: with the position states at the base position (a baseline length of 0) no
//! ionosphere state starts; it starts with the start variance once the length is above 0.
//! RTKLIB-EX starts it with variance 0 and no noise; the filter leaves out a state with
//! variance 0, and when the length grows the state gets only the noise of each epoch, never
//! the start variance.
//!
//! KD-RK16: the options `bias_std` and `bias_noise` are in cycles in every mode. With the
//! ionosphere-free combination the bias state is in m, and the engine multiplies the options
//! by the length of one cycle of the combination of the satellite, sqrt((C1 lambda1)^2 + (C2
//! lambda2)^2) (0.614 m for GPS L1/L2); the test for a new bias uses the same start variance.
//! In a call where the rover record of a satellite has no combination (a slot of the
//! combination without a code or a frequency), the noise uses the length of the last record
//! of that satellite that had one; a satellite that has had none yet holds no bias, and its
//! noise is the RTKLIB-EX number. RTKLIB-EX uses the numbers as m with the combination. In
//! the stored run with the combination (GPS L1/L2), with KD-RK11 and this difference
//! together, each position axis differs from RTKLIB-EX by at most 0.094 m (north, first
//! epoch; 0.032 m east, 0.037 m up) and by at most 0.4 mm at the last epoch, and the
//! deviations differ by at most 0.74 m. The numbers are the same in a debug and a release
//! build.
//!
//! KD-RK17: with the ionosphere-free combination no integer search runs, whatever
//! [`RtkOptions::ambiguity`] says: a run that asks for both stays float, with no ratio, no
//! search and no event. RTKLIB-EX searches integers in the biases of the combination, which
//! are in m and not in cycles, and marks epochs as fixed that can be far from the position.
//!
//! KD-RK18: the covariance after a measurement update is
//! `(I - K H') P (I - K H')' + K R K'`, with the gain from the factors `L D L'` of
//! `H' P H + R`. RTKLIB-EX computes `(I - K H') P` with a matrix inverse. With dynamics on
//! and 15 s or more between the epochs that form can lose every digit: variances become zero
//! or negative, and later positions can be wrong by kilometres. The deviations can differ
//! from 10 s between the epochs on, seldom from 5 s on. Without dynamics the deviations
//! differ by at most 0.006 m in the stored runs. An update whose `H' P H + R` is not
//! positive definite is refused with an error; RTKLIB-EX goes on.
//!
//! KD-RK19: with [`GlonassAmbiguity::FixAndHold`] a hold moves fractions of GLONASS phase
//! biases into channel biases on the first two frequencies only. A third frequency has one
//! carrier for all satellites, and no residual uses its channel bias. RTKLIB-EX moves a part
//! of the fraction there too and never adds it back, so the phase bias drifts by that part
//! at each hold. Not seen in data.
//!
//! KD-RK20: with [`GlonassAmbiguity::AutoCalibration`] the frequency difference of a pair is
//! divided by the channel step of its own frequency, for phase and code alike: 0.5625 MHz on
//! the first and 0.4375 MHz on the second. RTKLIB-EX divides the code rows of the first
//! frequency by the step of the second, so their bias is 9/7 of the right one. In the stored
//! run with auto calibration the positions move by at most 0.002 m, all before the first fix.
//! In the mode [`RtkMode::Dgps`] all rows are code rows, and every line of the stored run
//! moves, by at most 0.0128 m.

use crate::antenna::ReceiverAntenna;
use crate::coord::EcefPosition;
use crate::ephemeris::EphemerisSource;
use crate::ephemeris::Navigation;
use crate::error::Error;
use crate::obs::ObsEpoch;
use crate::sat::{Satellite, System};
use crate::signal::Code;
use crate::spp::{SnrMask, Solution, Spp, SppIonosphere, SppOptions};
use crate::tides::{OceanLoading, TideOptions};
use crate::time::Time;
use alloc::vec::Vec;
use core::array;
use residuals::nonzero;
use slip::{LLI_HALFC, LLI_SLIP, state_frequencies};
use state::StateKey;

mod ambiguity;
pub use ambiguity::{
    AmbiguityAttempt, AmbiguityMode, AmbiguityOptions, AmbiguityOutcome, AmbiguityPair,
    AmbiguityUse, GlonassAmbiguity,
};

mod atmosphere;

pub(crate) mod state;
pub(crate) use state::MAX_FREQUENCIES;

pub(crate) mod filter;

mod interpolation;

pub(crate) mod relative;

pub(crate) mod residuals;

pub(crate) mod slip;
mod update;

// RTKLIB-EX defaults of the options.
const DEFAULT_FREQUENCIES: usize = 2;
const DEFAULT_MAX_OUTAGE: u32 = 20;
const DEFAULT_MIN_LOCK: i32 = 0;
const DEFAULT_MAX_AGE: f64 = 30.0;
const DEFAULT_SLIP_THRESHOLD_GF: f64 = 0.05;
const DEFAULT_MAX_INNOVATION_PHASE: f64 = 5.0;
const DEFAULT_MAX_INNOVATION_CODE: f64 = 30.0;
const DEFAULT_ITERATIONS: u32 = 1;
const DEFAULT_PHASE_ERROR_BASELINE: f64 = 0.0;
const DEFAULT_CLOCK_STABILITY: f64 = 5e-12;
const DEFAULT_BIAS_STD: f64 = 30.0;
const DEFAULT_IONOSPHERE_STD: f64 = 0.03;
const DEFAULT_TROPOSPHERE_STD: f64 = 0.3;
const DEFAULT_BIAS_NOISE: f64 = 1e-4;
const DEFAULT_IONOSPHERE_NOISE: f64 = 1e-3;
const DEFAULT_TROPOSPHERE_NOISE: f64 = 1e-4;
const DEFAULT_ACCELERATION_NOISE_HORIZONTAL: f64 = 1e-1;
const DEFAULT_ACCELERATION_NOISE_VERTICAL: f64 = 1e-2;
const DEFAULT_POSITION_VARIANCE_LIMIT: f64 = 0.25;

/// The RTK engine: one rover and one base station. The solution is float,
/// or fixed when [`RtkOptions::ambiguity`] is on (the default) and the integer search passes.
///
/// Make it with [`Rtk::new`] and call [`Rtk::solve`] once for each rover epoch, in time
/// order or from the last epoch to the first. The engine keeps the filter states, the
/// satellite tracks, the last solution and, with [`RtkOptions::interpolate_base`], the two
/// latest base epochs (RTKLIB-EX keeps one epoch, known difference KD-RK1) between the
/// calls. The crate `rtklib2-formats` reads the observation and navigation files; this
/// crate does no input or output.
///
/// In this version the engine takes the Saastamoinen model or the estimated troposphere
/// (zenith wet delay, with or without gradients), the estimated ionosphere (one state for
/// each satellite), the ionosphere-free combination, the baseline length constraint and the
/// time interpolation of the base residuals.
///
/// ```
/// use rtklib2_core::Error;
/// use rtklib2_core::coord::EcefPosition;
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
/// let base_position = EcefPosition::from_raw([-3_978_242.4348, 3_382_841.1715, 3_649_902.7667]);
/// assert_eq!(
///     rtk.solve(&epoch, &epoch, &base_position, &nav),
///     Err(Error::NoObservations)
/// );
/// # Ok::<(), Error>(())
/// ```
///
/// # Known differences from C
///
/// A rover epoch without a record of the systems (excluded satellites do not count) gives
/// [`Error::NoObservations`] and changes no state of the engine (known difference D15): the
/// satellites and the states stay; the events, the double differences and the baseline rows of
/// the call are empty. C skips such an epoch. Of two records of one satellite in an epoch,
/// RTKLIB-EX keeps one without a fixed rule; the engine keeps the first (known difference K19
/// of the module documentation of `rtklib2_formats::rinex::read_obs`).
#[derive(Clone, Debug)]
pub struct Rtk {
    options: RtkOptions,
    /// The mode in use: that of the options, or kinematic after a static start.
    mode: RtkMode,
    /// The single point position of the rover.
    spp: Spp,
    /// The states.
    states: state::States,
    /// The satellite tracks.
    tracks: state::Tracks,
    /// The fields of the solution that the engine writes.
    solution: relative::SolutionCopy,
    /// The time since the last epoch (s), 0 at the start.
    tt: f64,
    /// The events of the last call.
    events: Vec<RtkEvent>,
    /// The double differences of every pass of the last call.
    double_differences: Vec<DoubleDifference>,
    /// The baseline length rows of every pass of the last call.
    baseline_residuals: Vec<BaselineResidual>,
    /// The base epochs that the interpolation keeps: the latest and the one before it
    /// (RTKLIB-EX keeps one epoch; the second one is KD-RK1 of the module documentation).
    base_epochs: interpolation::BaseEpochs,
    /// What the integer search keeps between the epochs.
    ambiguity: ambiguity::AmbiguityState,
    /// The searches of the last call.
    attempts: Vec<AmbiguityAttempt>,
    /// The time of [`Rtk::processed_time`].
    processed: Option<Time>,
}

impl Rtk {
    /// Makes an engine.
    ///
    /// Gives [`Error::InvalidOptions`] when an option is not valid (the number of frequencies is
    /// not 1 to 4, the number of iterations is 0, a number is not finite or is negative where
    /// it must not be). Gives [`Error::RoverPositionUnknown`] in the mode [`RtkMode::Fixed`]
    /// when [`RtkOptions::rover_position`] is `None` or three zeros. The ionosphere options
    /// [`RtkIonosphere::Estimate`] and [`RtkIonosphere::IonoFree`], the troposphere options
    /// [`RtkTroposphere::Estimate`] and [`RtkTroposphere::EstimateGradient`], the baseline
    /// length constraint ([`RtkOptions::baseline`]) and the base interpolation
    /// ([`RtkOptions::interpolate_base`]) are accepted.
    pub fn new(options: RtkOptions) -> Result<Rtk, Error> {
        options.validate()?;
        // three zeros are a position that is not set
        let known = |p: EcefPosition| p.as_array().iter().any(|v| *v != 0.0);
        if options.mode == RtkMode::Fixed && !options.rover_position.is_some_and(known) {
            return Err(Error::RoverPositionUnknown);
        }
        let spp = Spp::new(options.single_point_options());
        let mode = options.mode;
        Ok(Rtk {
            options,
            mode,
            spp,
            states: state::States::new(),
            tracks: state::Tracks::new(),
            solution: relative::SolutionCopy::default(),
            tt: 0.0,
            events: Vec::new(),
            double_differences: Vec::new(),
            baseline_residuals: Vec::new(),
            base_epochs: interpolation::BaseEpochs::default(),
            ambiguity: ambiguity::AmbiguityState::default(),
            attempts: Vec::new(),
            processed: None,
        })
    }

    /// Solves one epoch.
    ///
    /// `rover` and `base` are the observations of the two receivers, `base_position` is the
    /// ECEF position of the base station (m). The base epoch is the one that the caller
    /// paired with the rover epoch (the closest base epoch in time, as `rnx2rtkp` pairs
    /// them); the engine does not pair. With [`RtkOptions::interpolate_base`] `rnx2rtkp`
    /// pairs the rover epoch with the first base epoch whose time is later than the rover
    /// time minus 0.025 s; the age of the solution is then the value of the interpolation
    /// (see there). Records of systems that are not in [`RtkOptions::systems`] and of
    /// [`RtkOptions::excluded_satellites`] are dropped first, as `rnx2rtkp` does.
    ///
    /// Returns `Ok` with [`SolutionStatus::Float`], with [`SolutionStatus::Fix`] when the
    /// integer search passes (see [`RtkOptions::ambiguity`]), or [`SolutionStatus::Dgps`]
    /// when fewer than 4 satellites have a valid phase and always in the mode
    /// [`RtkMode::Dgps`]. The [always-on differences] can change success or failure relative
    /// to RTKLIB-EX. With [`RtkOptions::output_single`] it can also be
    /// [`SolutionStatus::Single`]: RTKLIB-EX then keeps the status of the single point
    /// position when the relative step ends early or its iteration fails; on these paths,
    /// when the single point position was skipped, the status is the one that an earlier
    /// call left. The values of the solution depend on how far the call came:
    ///
    /// * The relative step reached the float solution (also after
    ///   a failed iteration): `position` and `covariance` are those of the states
    ///   of the filter (after the time update, and after the measurement update only when
    ///   every iteration and the post-fit residuals of the rover succeeded); with dynamics
    ///   `velocity` is the filter velocity (without a clock drift). With `Fix` these are the
    ///   values with the fixed integers, which the filter does not keep.
    /// * The relative step ended before it (no base record, base position error, age error,
    ///   no common satellite): they are the values of the single point position of this call,
    ///   or the values that an earlier call left (which can be the filter's) when the single
    ///   point position failed or was skipped. There is no `Ok` without `output_single` on
    ///   these paths and after a failed iteration.
    ///
    /// `age` is the time difference of rover and base in s (with
    /// [`RtkOptions::interpolate_base`] the value that the interpolation gives) as a 32-bit
    /// value from the age test on (also after an age error); before it, it is 0.0 after a
    /// converged single point position, else the value of an earlier call. `satellites` is
    /// the count of the post-fit step; when there was no post-fit step (an early end, a
    /// failed iteration, or post-fit residuals of the rover that failed) the count that the
    /// single point position of this call left, or that of an earlier call when that step
    /// failed or was skipped. `ratio` is that of the last search of this call when its
    /// ratio test ran, fixed or not, at most 999.9; `None` when the search is off,
    /// skipped, had too few pairs or failed. After a call that ended before the search
    /// and skipped the single point position, it is the value of an earlier call.
    /// `velocity` is the last one written: by the filter, by the single point position,
    /// or `None` after the zero velocity of a position without a velocity. `time` is the
    /// observation time minus the clock bias when the single point position of this call
    /// converged, the observation time when it did not or was skipped. `clock_bias` and
    /// `time_offsets` are those of the last single point position that converged, in this
    /// call or an earlier one. `raim_excluded` is `None` when the single point position
    /// of this call did not run RAIM, failed, or was skipped.
    ///
    /// Else the call gives `Err` with the error of the step that ended the epoch, in the
    /// order of the steps: the error of the single point position (without dynamics, the call
    /// returns at once), [`Error::NoBaseObservations`] (the base epoch has no record),
    /// [`Error::BasePositionUnknown`], [`Error::AgeOfDifferential`] (the magnitude of the
    /// signed age, after storage as `f32`, is strictly above [`RtkOptions::max_age`], so a
    /// base epoch before or after the rover can fail), [`Error::NoCommonSatellites`],
    /// [`Error::RoverPositionUnknown`], [`Error::TooFewDoubleDifferences`] and
    /// [`Error::SingularMatrix`] (the measurement update failed). A rover epoch without a
    /// record of the systems (excluded satellites do not count) gives
    /// [`Error::NoObservations`] and changes no state of the engine: the satellites and the
    /// states stay, and the events, the double differences and the baseline rows of the call
    /// are empty (known difference D15 of this engine). A value that is not finite (NaN or
    /// infinity) in a record of the systems (not of an excluded satellite; pseudorange,
    /// phase, Doppler, SNR, standard deviation, time) or in `base_position` gives
    /// [`Error::NotFinite`] before any step. A call that would end with a value that is not
    /// finite in the states, the satellite tracks, the solution or the time since the last
    /// epoch gives [`Error::NotFinite`] in place of its result. In both cases the engine
    /// keeps the state of before the call, the events are [`RtkEvent::NotFinite`] alone, and
    /// there is no double difference and no baseline row (known difference D20).
    /// [`Rtk::events`] lists what happened in the call, also after an `Err`.
    ///
    /// The views [`Rtk::satellites`], [`Rtk::states`], [`Rtk::double_differences`] and
    /// [`Rtk::baseline_residuals`] show the state after the call.
    ///
    /// Caller supplies compatible position frames and epochs.
    /// Geodetic coordinates cannot replace the ECEF base position.
    ///
    /// ```compile_fail,E0308
    /// use rtklib2_core::{coord::Geodetic, ephemeris::Navigation, obs::ObsEpoch, rtk::Rtk};
    /// fn call(rtk: &mut Rtk, epoch: &ObsEpoch, base: &Geodetic, nav: &Navigation) {
    ///     let _ = rtk.solve(epoch, epoch, base, nav);
    /// }
    /// ```
    ///
    /// [always-on differences]: crate::rtk#known-differences-from-c
    /// [`SolutionStatus::Float`]: crate::spp::SolutionStatus::Float
    /// [`SolutionStatus::Dgps`]: crate::spp::SolutionStatus::Dgps
    /// [`SolutionStatus::Fix`]: crate::spp::SolutionStatus::Fix
    /// [`SolutionStatus::Single`]: crate::spp::SolutionStatus::Single
    pub fn solve(
        &mut self,
        rover: &ObsEpoch,
        base: &ObsEpoch,
        base_position: &EcefPosition,
        nav: &Navigation,
    ) -> Result<Solution, Error> {
        relative::solve(self, rover, base, base_position, nav)
    }

    /// The time (GPST) of the epoch of the last call of [`Rtk::solve`], when the call went
    /// on to the relative step: also when that step then ended with an error or gave no
    /// solution. It is the rover time, less the receiver clock error when this call computed
    /// a single point position that converged.
    ///
    /// `None` before the first call, and when the last call ended earlier: the rover epoch
    /// has no record of the systems, there is no single point position and no dynamics, or
    /// a value is not finite.
    pub fn processed_time(&self) -> Option<Time> {
        self.processed
    }

    /// The events of the last call of [`Rtk::solve`], in the order of the processing. The list is
    /// cleared at the start of each call.
    pub fn events(&self) -> &[RtkEvent] {
        &self.events
    }

    /// The options of the engine, as given to [`Rtk::new`].
    pub fn options(&self) -> &RtkOptions {
        &self.options
    }

    /// The mode in use after the last call of [`Rtk::solve`]. It is the mode of the options,
    /// except with [`RtkMode::StaticStart`]: [`RtkMode::Kinematic`] once the static phase
    /// is over.
    pub fn mode(&self) -> RtkMode {
        self.mode
    }

    /// The satellites that the engine has seen, after the last call of [`Rtk::solve`].
    ///
    /// There is one entry for each satellite that a call wrote a value of, in the order of
    /// [`Satellite`]. RTKLIB-EX prints only the entries with [`SatelliteStatus::spp_valid`]
    /// in its solution status; this list has all of them. Each entry has one status for each
    /// frequency in use: [`RtkOptions::frequencies`], or 1 with the ionosphere-free
    /// combination. The ionosphere is the value of the state of the satellite, `None` when it
    /// is 0.0 or the state is not held.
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
                            slip: track.slip[f] & (LLI_SLIP | LLI_HALFC),
                            lock: track.lock[f],
                            channel_bias: nonzero(track.channel_bias[f]),
                            ambiguity: AmbiguityUse::from_flag(track.fix[f]),
                            outage: track.outage[f],
                            slip_count: track.slip_count[f],
                            reject_count: track.reject_count[f],
                            bias: nonzero(self.states.value(bias)),
                            bias_variance: nonzero(self.states.variance(bias)),
                        }
                    })
                    .collect();
                SatelliteStatus {
                    satellite,
                    spp_valid: track.spp_valid,
                    azimuth: track.azel.map(|azel| azel[0]),
                    elevation: track.azel.map(|azel| azel[1]),
                    frequencies,
                    ionosphere: nonzero(self.states.value(StateKey::Ionosphere(satellite))),
                    fixed_ionosphere: self
                        .ambiguity
                        .value(StateKey::Ionosphere(satellite))
                        .and_then(nonzero),
                }
            })
            .collect()
    }

    /// The position, velocity, acceleration and troposphere states after the last call of
    /// [`Rtk::solve`].
    ///
    /// Each block is `Some` when its first state is held: the position after the first time
    /// update, the velocity and the acceleration with dynamics. The troposphere of a receiver
    /// is `Some` when its zenith wet delay state is held: the zenith wet delay and the two
    /// gradients (0.0 for a gradient that is not held).
    pub fn states(&self) -> RtkStates {
        rtk_states(|key| self.states.contains(key).then(|| self.states.value(key)))
    }

    /// The states with the fixed integers: those of the last search that passed the ratio
    /// test, also in the float epochs after it. `None` before the first one. The blocks are
    /// those of [`Rtk::states`]. When the covariance of that search could not be inverted,
    /// these are its float values, as in RTKLIB-EX.
    pub fn fixed_states(&self) -> Option<RtkStates> {
        (!self.ambiguity.fixed.is_empty()).then(|| rtk_states(|key| self.ambiguity.value(key)))
    }

    /// The integer searches of the last call of [`Rtk::solve`], in their order. Empty when
    /// no search ran.
    pub fn ambiguity_attempts(&self) -> &[AmbiguityAttempt] {
        &self.attempts
    }

    /// The double differences of every pass of the last call of [`Rtk::solve`]: the passes
    /// of the iteration loop, then the pass after the update, then the pass with the fixed
    /// states ([`DoubleDifferencePass::Fixed`]) when the integer search gave a fix. The rows
    /// of a pass that ended the call are kept. The list is cleared at the start of each
    /// call.
    pub fn double_differences(&self) -> &[DoubleDifference] {
        &self.double_differences
    }

    /// The baseline length rows of every pass of the last call of [`Rtk::solve`], in the order
    /// of the passes. Empty without [`RtkOptions::baseline`], with a length of 0, and after a
    /// call that did not reach the double differences. A pass whose position states equal the
    /// base position has no row (KD-RK13).
    pub fn baseline_residuals(&self) -> &[BaselineResidual] {
        &self.baseline_residuals
    }
}

/// The blocks of [`RtkStates`] from a lookup of the held states.
fn rtk_states(held: impl Fn(StateKey) -> Option<f64>) -> RtkStates {
    let value = |key: StateKey| held(key).unwrap_or(0.0);
    let block = |first: usize| {
        held(StateKey::Position(first))
            .map(|_| array::from_fn(|i| value(StateKey::Position(first + i))))
    };
    RtkStates {
        position: block(0).map(EcefPosition::from_raw),
        velocity: block(3),
        acceleration: block(6),
        troposphere: [Receiver::Rover, Receiver::Base].map(|receiver| {
            held(StateKey::Troposphere(receiver, 0))
                .map(|_| array::from_fn(|k| value(StateKey::Troposphere(receiver, k))))
        }),
        glonass_bias: array::from_fn(|f| held(StateKey::GlonassBias(f))),
    }
}

/// The pass of the double difference computation that made a double difference.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoubleDifferencePass {
    /// A pass of the iteration loop, the index from 0.
    Iteration(u32),
    /// The pass after the measurement update.
    PostFit,
    /// The pass with the fixed states, after an integer search that passed.
    Fixed,
}

/// One double difference, as the engine writes it to its trace.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct DoubleDifference {
    /// The pass that made it.
    pub pass: DoubleDifferencePass,
    /// The reference satellite.
    pub reference: Satellite,
    /// The other satellite.
    pub satellite: Satellite,
    /// Phase or code; never [`ResidualKind::BaselineLength`].
    pub kind: ResidualKind,
    /// The frequency index from 0. It is always 0 with [`RtkIonosphere::IonoFree`].
    pub frequency: usize,
    /// The double difference residual (m).
    pub residual: f64,
    /// The variance of the reference satellite (m^2).
    pub reference_variance: f64,
    /// The variance of the other satellite (m^2).
    pub satellite_variance: f64,
    /// The lock count of the other satellite.
    pub lock: i32,
    /// The phase bias state of the other satellite, in cycles (m with `IonoFree`); `None` when
    /// it is 0.
    pub bias: Option<f64>,
    /// The variance of that state, in cycles^2 (m^2 with `IonoFree`); `None` when it is 0.
    pub bias_variance: Option<f64>,
}

/// The baseline length row of one pass of the double differences.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BaselineResidual {
    /// The pass that made it.
    pub pass: DoubleDifferencePass,
    /// The length of the options minus the length of the baseline from the position states
    /// of the pass (m).
    pub residual: f64,
    /// The square of the sigma of the options (m^2). The part of the reference is 0, so this
    /// is also the diagonal element of the covariance of the rows.
    pub variance: f64,
}

/// The kind of the solution (RTKLIB-EX option `pos1-posmode`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RtkMode {
    /// The rover moves. This is the default.
    Kinematic,
    /// The rover stands still: the position state is set once and is not changed by the
    /// time update.
    Static,
    /// The rover stands still at the start of the run. The position is treated as with
    /// [`RtkMode::Static`] until [`AmbiguityOptions::min_fixed_epochs`] epochs in a row are
    /// fixed; from then on the rover is kinematic. Without a fix (the search off, or the
    /// ionosphere-free combination) it stays static.
    ///
    /// More than 300 s without rover data lead back to the static phase: the position starts
    /// again from the single point position, with dynamics the velocity and acceleration
    /// too. The number of fixed epochs in a row is not set to 0 then, so a first epoch
    /// after the gap that is fixed at once can end the static phase in that epoch, as in
    /// RTKLIB-EX. [`Rtk::mode`] gives the phase.
    StaticStart,
    /// The rover moves, as with [`RtkMode::Kinematic`], but only the codes are used: there
    /// is no phase row, no phase bias state and no integer search. A solution is `Dgps`
    /// (with [`RtkOptions::output_single`] it can be `Single`), never `Float` or `Fix`. The
    /// slip, lock and outage counts stay 0.
    Dgps,
    /// The rover position is known: at each epoch the position states are set to
    /// [`RtkOptions::rover_position`], and no velocity or acceleration is estimated, also
    /// with dynamics. The rest is as with [`RtkMode::Kinematic`]: phase biases, integer
    /// search and hold run, and a solution can be `Fix`. A solution shows the given
    /// position (a `Fix` one up to the fixed states), so the mode is a check of the data
    /// against a known place, not a way to find a position.
    Fixed,
}

/// How the ionosphere is treated (RTKLIB-EX option `pos1-ionoopt`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RtkIonosphere {
    /// No ionosphere state. RTKLIB-EX gives the same RTK result for "off" and for the
    /// broadcast model, which is its default.
    Off,
    /// The ionosphere-free linear combination (RTKLIB-EX option text `dual-freq`). The
    /// integer search does not run with it, so the solution stays float (KD-RK17).
    ///
    /// The combination uses slot 0 and a second slot: slot 1 with 2 frequencies and for
    /// GLONASS, else slot 2. The states and the residuals have one frequency and the phase
    /// biases are in m. [`Rtk::satellites`] gives one [`FrequencyStatus`] for each satellite
    /// and every [`DoubleDifference`] has the frequency 0. The measurement variance is
    /// C1^2+C2^2 times that of slot 0, for the two frequencies of the satellite (KD-RK11).
    /// The cycle slip detectors look at every used slot and at the second slot of the
    /// combination (KD-RK5), and a slip of the second slot resets the bias. A slip flag of
    /// the second slot also counts for the choice of the reference satellite (KD-RK7), and a
    /// half-cycle flag of it for the phase variance (KD-RK9). The bias options `bias_std` and
    /// `bias_noise` stay in cycles; the engine multiplies them by the length of one cycle of
    /// the combination of the satellite (KD-RK16).
    IonoFree,
    /// One ionosphere delay state for each satellite.
    Estimate,
}

/// How the troposphere is treated (RTKLIB-EX option `pos1-tropopt`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RtkTroposphere {
    /// The Saastamoinen model only. RTKLIB-EX gives the same RTK result for "off" and for
    /// this model, which is its default.
    Model,
    /// A zenith wet delay state for the rover and one for the base.
    Estimate,
    /// A zenith wet delay and two gradient states for the rover and for the base.
    EstimateGradient,
}

/// The baseline length constraint (RTKLIB-EX options `pos2-baselen` and `pos2-basesig`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BaselineConstraint {
    /// Known length of the baseline (m).
    pub length: f64,
    /// Standard deviation of the length (m).
    pub sigma: f64,
}

impl BaselineConstraint {
    /// Makes a constraint of `length` (m) with the standard deviation `sigma` (m).
    pub fn new(length: f64, sigma: f64) -> BaselineConstraint {
        BaselineConstraint { length, sigma }
    }
}

/// The receiver of an observation: the rover (the moving receiver) or the base station.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Receiver {
    /// The rover.
    Rover,
    /// The base station.
    Base,
}

/// The kind of a residual.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResidualKind {
    /// A carrier phase double difference.
    Phase,
    /// A pseudorange double difference.
    Code,
    /// The baseline length constraint. It is the kind of the row of
    /// [`Rtk::baseline_residuals`] in a [`RtkEvent::LargeResidual`].
    BaselineLength,
}

/// The options of the RTK engine. The defaults are the RTKLIB-EX defaults.
///
/// Each field names its RTKLIB-EX option key and its default.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct RtkOptions {
    /// The kind of the solution. RTKLIB-EX option `pos1-posmode`, default kinematic.
    pub mode: RtkMode,
    /// The known position of the rover (ECEF, m). Only [`RtkMode::Fixed`] uses it; the other
    /// modes ignore it, but each mode refuses a value that is not finite. RTKLIB-EX options
    /// `ant1-pos1` to `ant1-pos3`, default none.
    pub rover_position: Option<EcefPosition>,
    /// Number of frequencies, 1 to 4.
    /// RTKLIB-EX option `pos1-frequency`, default 2.
    pub frequencies: usize,
    /// The systems used. The default is the one of [`SppOptions::systems`].
    /// RTKLIB-EX option `pos1-navsys`, default GPS, GLONASS, Galileo, BeiDou.
    pub systems: Vec<System>,
    /// Elevation mask (rad; the RTKLIB-EX option is in degrees). The default is the one of
    /// [`SppOptions::elevation_mask`].
    /// RTKLIB-EX option `pos1-elmask`, default 15 degrees.
    pub elevation_mask: f64,
    /// Estimate velocity and acceleration of the rover.
    /// RTKLIB-EX option `pos1-dynamics`, default on.
    pub dynamics: bool,
    /// The ionosphere. RTKLIB-EX "off" and the broadcast model (the default) are both `Off`.
    /// RTKLIB-EX option `pos1-ionoopt`.
    pub ionosphere: RtkIonosphere,
    /// The troposphere. RTKLIB-EX "off" and Saastamoinen (the default) are both `Model`.
    /// RTKLIB-EX option `pos1-tropopt`.
    pub troposphere: RtkTroposphere,
    /// RAIM of the single point position of the rover.
    /// RTKLIB-EX option `pos1-posopt5`, default off.
    pub raim: bool,
    /// Epochs without a satellite before its phase bias is reset.
    /// RTKLIB-EX option `pos2-aroutcnt`, default 20.
    pub max_outage: u32,
    /// Lock count of a new or reset phase bias is the negative of this.
    /// RTKLIB-EX option `pos2-arlockcnt`, default 0.
    pub min_lock: i32,
    /// Largest allowed magnitude of the signed age of differential (s). The
    /// rover time minus the base time, or the value from [`RtkOptions::interpolate_base`], is
    /// stored as `f32` before its magnitude is compared with this limit. Only a value strictly
    /// above the limit fails, so equality passes and either sign can fail.
    /// RTKLIB-EX option `pos2-maxage`, default 30.
    pub max_age: f64,
    /// Threshold of the geometry-free phase jump (m). `None` turns the test off (the
    /// RTKLIB-EX value 0). `Some(0.0)` turns it off too, and `validate` accepts it.
    /// RTKLIB-EX option `pos2-slipthres`, default 0.05.
    pub slip_threshold_gf: Option<f64>,
    /// Threshold of the Doppler slip test (cycles/s, Hz: the test compares a phase rate with
    /// a Doppler; the "m" in the RTKLIB-EX option text is a label). `None` turns the test off
    /// (the RTKLIB-EX value 0). `Some(0.0)` turns it off too, and `validate` accepts it.
    /// RTKLIB-EX option `pos2-dopthres`, default off (0).
    pub slip_threshold_doppler: Option<f64>,
    /// Innovation limit of a phase double difference (m).
    /// RTKLIB-EX option `pos2-rejphase`, default 5.
    pub max_innovation_phase: f64,
    /// Innovation limit of a code double difference (m).
    /// RTKLIB-EX option `pos2-rejcode`, default 30.
    pub max_innovation_code: f64,
    /// Number of filter iterations, at least 1.
    /// RTKLIB-EX option `pos2-niter`, default 1.
    pub iterations: u32,
    /// Give the single point solution when the relative solution fails.
    /// RTKLIB-EX option `out-outsingle`, default off.
    pub output_single: bool,
    /// Interpolate the base residuals to the rover time. The engine keeps the last two base
    /// epochs that it got and mixes the residuals of the current one and the one before it
    /// linearly (RTKLIB-EX keeps one epoch, KD-RK1 of the module documentation). The caller
    /// pairs the epochs as RTKLIB-EX does with this option (see [`Rtk::solve`]). The first
    /// base epoch, or a base epoch less than 0.025 s from the rover time, is used as it is.
    /// Else the epoch before it is used while the magnitude of its time difference is not
    /// above twice [`RtkOptions::max_age`] and its time difference is not equal to that of
    /// the current epoch. A missing value on either side gives no value for the slot, a slip
    /// flag clears only the phase (KD-RK2, KD-RK3), and a satellite with no record in the
    /// epoch before has no residual (KD-RK4). When that epoch is used, the solution age is
    /// its signed time difference if its magnitude is smaller. Otherwise the current epoch's
    /// time difference is used, including equal magnitudes. If interpolation returns earlier,
    /// it also uses the current epoch's time difference. RTKLIB-EX option `misc-timeinterp`,
    /// default off.
    pub interpolate_base: bool,
    /// The baseline length constraint, length (m) and standard deviation (m). `None` is the
    /// RTKLIB-EX value 0. A length of 0 makes no constraint; a longer one adds a row to each
    /// pass of the double differences (see [`Rtk::baseline_residuals`]), except a pass whose
    /// position states equal the base position (KD-RK13). The row does not count for the
    /// least number of double differences (KD-RK12). RTKLIB-EX options `pos2-baselen` and
    /// `pos2-basesig`, default none (0).
    pub baseline: Option<BaselineConstraint>,
    /// Code to phase error ratio of each frequency; the keys are `stats-eratio1`, `-eratio2`,
    /// `-eratio5`, `-eratio6`. RTKLIB-EX option `stats-eratio1`, default 300 each. The
    /// first value also weights the single point position of the rover
    /// ([`SppOptions::error_ratio`]).
    pub error_ratio: [f64; 4],
    /// Phase error, constant part (m). RTKLIB-EX option `stats-errphase`, default 0.003.
    /// The single point position of the rover uses it too ([`SppOptions::phase_error`]).
    pub phase_error: f64,
    /// Phase error, elevation part (m). RTKLIB-EX option `stats-errphaseel`, default 0.003.
    /// The single point position of the rover uses it too
    /// ([`SppOptions::phase_error_elevation`]).
    pub phase_error_elevation: f64,
    /// Phase error, baseline part (m per 10 km).
    /// RTKLIB-EX option `stats-errphasebl`, default 0.
    pub phase_error_baseline: f64,
    /// SNR (dB-Hz) at and above which the SNR term of the variance has its smallest value,
    /// the factor 1 for each receiver. RTKLIB-EX option `stats-snrmax`, default 52. The
    /// single point position of the rover uses it too ([`SppOptions::snr_max`]).
    pub snr_max: f64,
    /// Factor of the SNR error term (m). RTKLIB-EX option `stats-errsnr`, default 0. The
    /// single point position of the rover uses it too ([`SppOptions::snr_error`]).
    pub snr_error: f64,
    /// SNR mask, one table for the rover and the base: the levels (dB-Hz) of
    /// RTKLIB-EX options `pos1-snrmask_L1` to `pos1-snrmask_L6`. Default: all 0, which
    /// rejects nothing. It acts for a receiver whose switch is on
    /// ([`RtkOptions::snr_mask_rover`], [`RtkOptions::snr_mask_base`]).
    ///
    /// A frequency of a record whose signal strength is below the level of its elevation
    /// gives no phase and no code residual; the other frequencies stay. A record without
    /// a signal strength counts as 0 dB-Hz. With the ionosphere-free combination a
    /// masked first or second slot of the combination removes the record. The single
    /// point position of the rover uses the levels of the first frequency
    /// ([`SppOptions::snr_mask`]).
    pub snr_mask: SnrMask,
    /// Apply [`RtkOptions::snr_mask`] to the rover.
    /// RTKLIB-EX option `pos1-snrmask_r`, default off.
    pub snr_mask_rover: bool,
    /// Apply [`RtkOptions::snr_mask`] to the base.
    /// RTKLIB-EX option `pos1-snrmask_b`, default off.
    pub snr_mask_base: bool,
    /// Satellites that are not used, for the rover and the base, RTKLIB-EX option
    /// `pos1-exclsats` (ids without `+`). Default: empty.
    ///
    /// Their records leave both epochs before every other test, so a bad value in them
    /// cannot refuse the epoch. A satellite that is also in
    /// [`RtkOptions::included_satellites`] is excluded. The single point position of the
    /// rover uses the list too ([`SppOptions::excluded_satellites`]).
    pub excluded_satellites: Vec<Satellite>,
    /// Satellites that are used also when their health or the variance of their
    /// ephemeris would exclude them, RTKLIB-EX option `pos1-exclsats` (ids with `+`).
    /// Default: empty.
    ///
    /// Only these two tests are skipped. The elevation mask, the SNR mask and a missing
    /// ephemeris still remove the satellite, and a satellite of a system that is not in
    /// [`RtkOptions::systems`] is not used. The single point position of the rover uses
    /// the list too ([`SppOptions::included_satellites`]).
    pub included_satellites: Vec<Satellite>,
    /// Factor of the receiver error term (no unit), RTKLIB-EX option `stats-errrcv`.
    /// Default: 0, which turns the term off.
    ///
    /// Above 0, the variance of a code measurement gets `(receiver_error *
    /// pseudorange_std)^2` and the variance of a phase measurement
    /// `(receiver_error * phase_std * 0.2)^2`, with the deviations
    /// ([`SignalObs::pseudorange_std`] in m, [`SignalObs::phase_std`] in cycles, as
    /// 32-bit values, 0 when missing) of the frequency of the record of the rover, as
    /// RTKLIB-EX. The record of the base is not read. The term is added before the
    /// ionosphere-free factor. The single point position of the rover uses the factor too
    /// ([`SppOptions::receiver_error`]).
    ///
    /// Ordinary RINEX files hold a signal strength indicator in the column after a
    /// value, and the RINEX reader, as RTKLIB-EX does, reads it as a deviation. Turn the
    /// term on only for data whose deviations are real.
    ///
    /// [`SignalObs::pseudorange_std`]: crate::obs::SignalObs::pseudorange_std
    /// [`SignalObs::phase_std`]: crate::obs::SignalObs::phase_std
    pub receiver_error: f64,
    /// Standard deviation of one Doppler measurement (Hz), RTKLIB-EX option
    /// `stats-errdoppler`, default 1. It goes to the single point position of the rover
    /// ([`SppOptions::doppler_error`], which says how it weights the velocity); the relative
    /// step does not read it. With dynamics the velocity of that position starts the filter,
    /// and its deviations are not used there. Without dynamics
    /// [`Solution::velocity`](crate::spp::Solution::velocity) is the velocity of the single
    /// point position. A value that is not finite is refused.
    pub doppler_error: f64,
    /// Stability of the satellite clock (s/s).
    /// RTKLIB-EX option `stats-clkstab`, default 5e-12.
    pub clock_stability: f64,
    /// Initial standard deviation of a phase bias, in cycles in every mode. With `IonoFree`
    /// the bias state is in m, and the engine multiplies this value by the length of one
    /// cycle of the combination of the satellite (KD-RK16). RTKLIB-EX option `stats-stdbias`,
    /// default 30.
    pub bias_std: f64,
    /// Initial standard deviation of an ionosphere delay per 10 km of baseline length (m).
    /// RTKLIB-EX option `stats-stdiono`, default 0.03.
    pub ionosphere_std: f64,
    /// Initial standard deviation of a troposphere delay (m).
    /// RTKLIB-EX option `stats-stdtrop`, default 0.3.
    pub troposphere_std: f64,
    /// Process noise of a phase bias (cycles per square root of s in every mode): the
    /// variance grows by its square times the time step. With `IonoFree` the bias state is in
    /// m, and the engine multiplies this value by the length of one cycle of the combination
    /// of the satellite (KD-RK16); in a call where the record of the satellite has no
    /// combination, by the length of its last record that had one. RTKLIB-EX option
    /// `stats-prnbias`, default 1e-4.
    pub bias_noise: f64,
    /// Process noise of an ionosphere delay (m per square root of s per 10 km of baseline
    /// length): the variance grows by `(noise * bl/1E4 * cos(elevation))^2` times the time
    /// step. The elevation is the one of the rover; the one of the base differs from it by at
    /// most about the baseline length over the earth radius plus the baseline length over the
    /// satellite range (6.9e-4 rad at 3.3 km). RTKLIB-EX option `stats-prniono`, default
    /// 1e-3.
    pub ionosphere_noise: f64,
    /// Process noise of a troposphere delay (m per square root of s): the variance grows by
    /// its square times the time step. It is also used for the two gradients, as
    /// `(0.3 * noise)^2` times the time step. RTKLIB-EX option `stats-prntrop`, default 1e-4.
    pub troposphere_noise: f64,
    /// Horizontal acceleration noise ((m/s^2) per square root of s): the variance of the
    /// acceleration grows by its square times the time step. RTKLIB-EX option
    /// `stats-prnaccelh`, default 0.1.
    pub acceleration_noise_horizontal: f64,
    /// Vertical acceleration noise ((m/s^2) per square root of s), as above.
    /// RTKLIB-EX option `stats-prnaccelv`, default 0.01.
    pub acceleration_noise_vertical: f64,
    /// Position variance (m^2) that limits two steps: the time update has the acceleration
    /// term only below it, and the integer search runs only up to it (the mean of the three
    /// variances). RTKLIB-EX option `pos2-arthres1`, default 0.25.
    pub position_variance_limit: f64,
    /// The integer ambiguity resolution. By default the integers are searched and held
    /// ([`AmbiguityMode::FixAndHold`]); [`AmbiguityMode::Off`] keeps the solutions float.
    pub ambiguity: AmbiguityOptions,
    /// Antenna of the rover: the delta from the station mark and the phase centers. The
    /// default has no correction. RTKLIB-EX options `ant1-anttype`, `ant1-antdele`,
    /// `-antdeln`, `-antdelu`; the reader of antenna files is in the crate
    /// `rtklib2-formats` (module `antex`).
    ///
    /// With a delta, the solution is the position of the mark, and so must be the base
    /// position. The single point position of the rover has no antenna term: it is the
    /// position of the antenna phase center, as in the lines of `out-outsingle`. A
    /// frequency slot with no phase center gets the delta only. One phase center per
    /// slot serves all systems, with no values that depend on the azimuth.
    pub antenna_rover: ReceiverAntenna,
    /// Antenna of the base, as [`RtkOptions::antenna_rover`]. RTKLIB-EX options
    /// `ant2-anttype` and `ant2-antdele`, `-antdeln`, `-antdelu`.
    pub antenna_base: ReceiverAntenna,
    /// Apply the phase center variation of both antennas. RTKLIB-EX option
    /// `pos1-posopt2`, default off. The offsets and the deltas do not depend on it.
    pub antenna_variation: bool,
    /// The tides that move rover and base. The residuals of a receiver take its position
    /// plus the displacement of the time of its observations; the positions of the
    /// solution and of the base stay those of the mark without tides. Default: none.
    /// RTKLIB-EX options `pos1-tidecorr` and `file-eopfile`.
    pub tides: TideOptions,
    /// Ocean tide loading of the rover, for [`TideOptions::ocean`]. `None`: no ocean part
    /// for the rover. RTKLIB-EX option `file-blqfile`.
    pub ocean_loading_rover: Option<OceanLoading>,
    /// Ocean tide loading of the base, as [`RtkOptions::ocean_loading_rover`].
    pub ocean_loading_base: Option<OceanLoading>,
    /// Where the satellite positions and clocks of the rover and the base come from,
    /// RTKLIB-EX option `pos1-sateph`. Default: [`EphemerisSource::Broadcast`]. The single
    /// point position of the rover takes it too ([`SppOptions::ephemeris`], which says
    /// what [`EphemerisSource::Precise`] and the sources with corrections need). Rover and
    /// base take the same store of corrections.
    pub ephemeris: EphemerisSource,
}

impl Default for RtkOptions {
    /// The RTKLIB-EX defaults. The systems, the elevation mask, `raim`, the error ratio,
    /// the phase error terms, the SNR values, the satellite lists, the receiver error
    /// factor and the Doppler error come from [`SppOptions::default`].
    fn default() -> RtkOptions {
        let spp = SppOptions::default();
        RtkOptions {
            mode: RtkMode::Kinematic,
            rover_position: None,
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
            error_ratio: [spp.error_ratio; 4],
            phase_error: spp.phase_error,
            phase_error_elevation: spp.phase_error_elevation,
            phase_error_baseline: DEFAULT_PHASE_ERROR_BASELINE,
            snr_max: spp.snr_max,
            snr_error: spp.snr_error,
            snr_mask: SnrMask::default(),
            snr_mask_rover: false,
            snr_mask_base: false,
            excluded_satellites: spp.excluded_satellites,
            included_satellites: spp.included_satellites,
            receiver_error: spp.receiver_error,
            doppler_error: spp.doppler_error,
            clock_stability: DEFAULT_CLOCK_STABILITY,
            bias_std: DEFAULT_BIAS_STD,
            ionosphere_std: DEFAULT_IONOSPHERE_STD,
            troposphere_std: DEFAULT_TROPOSPHERE_STD,
            bias_noise: DEFAULT_BIAS_NOISE,
            ionosphere_noise: DEFAULT_IONOSPHERE_NOISE,
            troposphere_noise: DEFAULT_TROPOSPHERE_NOISE,
            acceleration_noise_horizontal: DEFAULT_ACCELERATION_NOISE_HORIZONTAL,
            acceleration_noise_vertical: DEFAULT_ACCELERATION_NOISE_VERTICAL,
            position_variance_limit: DEFAULT_POSITION_VARIANCE_LIMIT,
            ambiguity: AmbiguityOptions::default(),
            antenna_rover: ReceiverAntenna::default(),
            antenna_base: ReceiverAntenna::default(),
            antenna_variation: false,
            tides: TideOptions::default(),
            ocean_loading_rover: None,
            ocean_loading_base: None,
            ephemeris: spp.ephemeris,
        }
    }
}

impl RtkOptions {
    /// The options of the single point positions of a run with these options. [`Rtk`]
    /// computes the position of the rover with them, and a caller that needs single point
    /// positions of another receiver of the same run (see
    /// [`mean_position`](crate::post::mean_position)) takes them too.
    pub fn single_point_options(&self) -> SppOptions {
        // Every field is named: a new field of the single point options then does not
        // get its default without a decision here.
        SppOptions {
            elevation_mask: self.elevation_mask,
            systems: self.systems.clone(),
            raim: self.raim,
            phase_error: self.phase_error,
            phase_error_elevation: self.phase_error_elevation,
            error_ratio: self.error_ratio[0],
            snr_max: self.snr_max,
            snr_error: self.snr_error,
            // the single point position has the mask of the rover
            snr_mask: self.snr_mask_rover.then(|| self.snr_mask.clone()),
            excluded_satellites: self.excluded_satellites.clone(),
            included_satellites: self.included_satellites.clone(),
            receiver_error: self.receiver_error,
            doppler_error: self.doppler_error,
            // the single point positions of a relative run take the values of GPS, as in
            // RTKLIB-EX
            ionosphere: SppIonosphere::Broadcast,
            ephemeris: self.ephemeris,
        }
    }

    /// Checks the options. Known difference K15 of the module documentation: RTKLIB-EX does
    /// not check them.
    ///
    /// Gives [`Error::InvalidOptions`] when `frequencies` is not 1 to 4, `iterations` is 0,
    /// a number is not finite, a phase center has a slot above 3, or a standard deviation,
    /// noise, ratio, factor, limit or threshold is below 0.
    ///
    /// Seven fields may be negative: `elevation_mask` and the two masks of [`AmbiguityOptions`]
    /// (rad, a mask below the horizon is valid), `glonass_bias` of [`AmbiguityOptions`] (a start
    /// value), `snr_max` (dB-Hz, only its difference to the SNR is used), `min_lock` (the lock
    /// count of a new bias is `-min_lock`) and `doppler_error` (0 or below gives each range rate
    /// one deviation, see [`SppOptions::doppler_error`]). A value of 0 passes for the ratios,
    /// factors and standard deviations.
    pub(crate) fn validate(&self) -> Result<(), Error> {
        let frequencies_ok = (1..=state::MAX_FREQUENCIES).contains(&self.frequencies);
        #[rustfmt::skip]
        let mut non_negative = alloc::vec![
            self.max_age, self.max_innovation_phase, self.max_innovation_code,
            self.phase_error, self.phase_error_elevation, self.phase_error_baseline,
            self.snr_error, self.clock_stability, self.bias_std, self.ionosphere_std,
            self.troposphere_std, self.bias_noise, self.ionosphere_noise,
            self.troposphere_noise, self.acceleration_noise_horizontal,
            self.acceleration_noise_vertical, self.position_variance_limit,
            self.receiver_error, self.ambiguity.ratio_threshold,
            self.ambiguity.ratio_threshold_min, self.ambiguity.ratio_threshold_max,
            self.ambiguity.hold_variance,
            self.ambiguity.hold_gain,
            self.ambiguity.glonass_bias_variance,
            self.ambiguity.glonass_bias_noise,
        ];
        non_negative.extend(self.error_ratio);
        non_negative.extend(self.slip_threshold_gf);
        non_negative.extend(self.slip_threshold_doppler);
        if let Some(baseline) = &self.baseline {
            non_negative.extend([baseline.length, baseline.sigma]);
        }
        let finite_ok = self.elevation_mask.is_finite()
            && self.snr_max.is_finite()
            && self.doppler_error.is_finite()
            && self.ambiguity.elevation_mask.is_finite()
            && self.ambiguity.hold_elevation_mask.is_finite()
            && self.ambiguity.glonass_bias.is_finite()
            && self
                .rover_position
                .is_none_or(|p| p.as_array().iter().all(|v| v.is_finite()))
            && antenna_is_valid(&self.antenna_rover)
            && antenna_is_valid(&self.antenna_base)
            && loading_is_valid(self.ocean_loading_rover.as_ref())
            && loading_is_valid(self.ocean_loading_base.as_ref());
        let non_negative_ok = non_negative.iter().all(|v| v.is_finite() && *v >= 0.0);
        if frequencies_ok && self.iterations > 0 && finite_ok && non_negative_ok {
            Ok(())
        } else {
            Err(Error::InvalidOptions)
        }
    }
}

/// Whether every number of the ocean loading values is finite.
pub(crate) fn loading_is_valid(loading: Option<&OceanLoading>) -> bool {
    loading.is_none_or(|loading| {
        loading
            .amplitudes_m
            .iter()
            .chain(&loading.phases_deg)
            .flatten()
            .all(|value| value.is_finite())
    })
}

/// Whether every number of an antenna is finite and every slot exists.
pub(crate) fn antenna_is_valid(antenna: &ReceiverAntenna) -> bool {
    let finite = |values: &[f64]| values.iter().all(|value| value.is_finite());
    finite(antenna.delta.as_array())
        && antenna.phase_centers.iter().all(|center| {
            center.slot < state::MAX_FREQUENCIES
                && finite(center.offset.as_array())
                && finite(&center.variation)
        })
}

/// A message of the RTK engine: the messages of the RTK engine of RTKLIB-EX and some of its
/// trace lines, and events that RTKLIB-EX does not report, as [`RtkEvent::AmbiguitiesHeld`]
/// and [`RtkEvent::NotFinite`] (known difference D20). Frequency indexes start at 0;
/// RTKLIB-EX prints them from 1 in most messages. The events of a call are in the order of
/// the processing.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum RtkEvent {
    /// The single point position of the rover failed (message "point pos error").
    PointPositionFailed {
        /// The error of the single point position.
        error: Error,
    },
    /// The code of a signal changed (a slip; message "slip detected, code change").
    SlipCodeChange {
        /// The satellite.
        satellite: Satellite,
        /// The receiver.
        receiver: Receiver,
        /// Frequency index from 0.
        frequency: usize,
        /// The code before.
        from: Code,
        /// The code now.
        to: Code,
    },
    /// The loss of lock indicator reports a slip (messages "slip detected forward" and
    /// "backward").
    SlipLossOfLock {
        /// The satellite.
        satellite: Satellite,
        /// The receiver.
        receiver: Receiver,
        /// Frequency index from 0.
        frequency: usize,
        /// The indicator bits: of the observation going forward, the saved ones backward.
        lli: u8,
        /// The time step was negative (backward run).
        backward: bool,
    },
    /// The half-cycle flag changed (message "slip detected half-cyc").
    SlipHalfCycle {
        /// The satellite.
        satellite: Satellite,
        /// The receiver.
        receiver: Receiver,
        /// Frequency index from 0.
        frequency: usize,
        /// The saved indicator bits of the epoch before.
        previous: u8,
        /// The indicator bits now.
        current: u8,
    },
    /// The geometry-free phase jumped (message "slip detected GF jump").
    SlipGeometryFree {
        /// The satellite.
        satellite: Satellite,
        /// Index of the second frequency, from 0.
        frequency: usize,
        /// Previous minus current geometry-free phase (m).
        jump: f64,
    },
    /// The Doppler test found a slip (message "slip detected doppler").
    SlipDoppler {
        /// The satellite.
        satellite: Satellite,
        /// The receiver.
        receiver: Receiver,
        /// Frequency index from 0.
        frequency: usize,
        /// Doppler difference minus the mean (cycles/s).
        difference: f64,
        /// The mean Doppler difference (cycles/s).
        offset: f64,
        /// Time since the saved phase (s).
        interval: f64,
    },
    /// A double difference was rejected (message "outlier rejected").
    OutlierRejected {
        /// The reference satellite.
        reference: Satellite,
        /// The other satellite.
        satellite: Satellite,
        /// Phase or code.
        kind: ResidualKind,
        /// Frequency index from 0.
        frequency: usize,
        /// The double difference residual (m).
        residual: f64,
    },
    /// A residual after the update is large (message "large residual").
    LargeResidual {
        /// The reference satellite; `None` for the baseline constraint.
        reference: Option<Satellite>,
        /// The other satellite; `None` for the baseline constraint.
        satellite: Option<Satellite>,
        /// Phase, code or the baseline constraint.
        kind: ResidualKind,
        /// Frequency index from 0.
        frequency: usize,
        /// The residual (m).
        residual: f64,
        /// The standard deviation of the residual (m).
        sigma: f64,
    },
    /// The base position is not known (message "initial base station position error").
    BasePositionError,
    /// The magnitude of the signed age is strictly above [`RtkOptions::max_age`]. A base
    /// epoch before or after the rover can cause this event (message "age of differential
    /// error").
    AgeOfDifferential {
        /// Signed rover time minus base time (s), or the value from
        /// [`RtkOptions::interpolate_base`], stored as `f32` then widened to `f64`.
        age: f64,
    },
    /// No satellite is in common (message "no common satellite").
    NoCommonSatellite,
    /// The rover position is not known (message "rover initial position error").
    RoverPositionError,
    /// Fewer than 4 double differences, without the row of the baseline length constraint
    /// (KD-RK12; message "not enough double-differenced residual").
    TooFewDoubleDifferences {
        /// Number of double differences, without the baseline length row.
        count: usize,
    },
    /// A filter update failed (message "filter error"). When it is the measurement update, the
    /// epoch has no RTK solution. When it is the hold of [`AmbiguityMode::FixAndHold`], the
    /// solution of the epoch stays `Fix`.
    FilterError,
    /// The base has no observations (message "no base station observation data for rtk").
    NoBaseObservations,
    /// The position states were set again because their variance is too large (message "reset
    /// rtk position due to large variance").
    PositionReset {
        /// Mean variance of the three position states (m^2).
        variance: f64,
    },
    /// A phase bias was reset after an outage (message "udbias : obs outage counter
    /// overflow").
    OutageReset {
        /// The satellite.
        satellite: Satellite,
        /// Frequency index from 0.
        frequency: usize,
        /// The outage counter, which is set to 0 afterwards.
        count: u32,
    },
    /// A value of the input or of the result of the call is not finite (NaN or infinity): the
    /// call gives [`Error::NotFinite`] and the engine keeps the state of before the call (D20).
    /// RTKLIB-EX has no such message.
    NotFinite,
    /// No integer search in this epoch: the position variance is above
    /// [`RtkOptions::position_variance_limit`], or the ratio threshold is below 1.
    AmbiguitySearchSkipped {
        /// Mean variance of the three position states (m^2).
        position_variance: f64,
    },
    /// Fewer pairs than the integer search needs (message "not enough valid
    /// double-differences").
    TooFewAmbiguities {
        /// Number of pairs.
        count: usize,
    },
    /// The ratio test failed (message "ambiguity validation failed").
    AmbiguityValidationFailed {
        /// Number of pairs.
        pairs: usize,
        /// The ratio, see [`AmbiguityAttempt::ratio`].
        ratio: f64,
        /// The threshold.
        threshold: f64,
    },
    /// One satellite is left out of the integer search, in turn
    /// ([`AmbiguityOptions::min_drop_pairs`]).
    AmbiguityExcluded {
        /// The satellite.
        satellite: Satellite,
    },
    /// The left-out satellite has its lock counts back.
    AmbiguityRestored {
        /// The satellite.
        satellite: Satellite,
    },
    /// A new satellite and frequency waits before it takes part in the search again
    /// ([`AmbiguityOptions::filter_new_satellites`]).
    AmbiguityDelayed {
        /// The satellite.
        satellite: Satellite,
        /// The frequency index from 0.
        frequency: usize,
    },
    /// The integer least squares step failed (message "lambda error"), or the covariance of
    /// the pairs cannot be inverted. The epoch stays float.
    AmbiguitySearchFailed {
        /// The error.
        error: Error,
    },
    /// The hold of [`AmbiguityMode::FixAndHold`] updated the filter with the integers of
    /// this epoch.
    AmbiguitiesHeld {
        /// Number of pairs.
        count: usize,
    },
    /// The hold had fewer pairs than [`AmbiguityOptions::min_hold_pairs`] and did not change
    /// the filter (message "not enough sats to hold ambiguity").
    TooFewToHold {
        /// Number of pairs.
        count: usize,
    },
    /// The static phase of [`RtkMode::StaticStart`] is over: the rover is kinematic from the
    /// next epoch on (message "Fix and hold complete: switch to kinematic mode").
    StaticStartFinished {
        /// The number of fixed epochs in a row.
        fixed_epochs: u32,
    },
    /// More than 300 s passed without rover data, so a run with [`RtkMode::StaticStart`]
    /// starts its static phase again (message "No data for > 5 min: switch back to static
    /// mode").
    StaticStartAgain {
        /// The time since the last epoch (s), negative when the time went back.
        gap: f64,
    },
}

/// The state of one frequency of a satellite.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct FrequencyStatus {
    /// Code residual (m); `None` when it is 0.
    pub code_residual: Option<f64>,
    /// Phase residual (m); `None` when it is 0.
    pub phase_residual: Option<f64>,
    /// The satellite was used in the last update.
    pub valid: bool,
    /// SNR of the rover (dB-Hz); `None` when it is 0.
    pub snr_rover: Option<f64>,
    /// The slip flags of the epoch: bit 0 a cycle slip, bit 1 a half cycle that is not
    /// resolved.
    pub slip: u8,
    /// Lock count of the phase. A negative count keeps the satellite out of the integer
    /// search; it counts up in each epoch with a valid phase. A count of 0 or more counts up
    /// when the satellite is used in a fixed epoch.
    pub lock: i32,
    /// What the last integer search did with this satellite and frequency. It stays until
    /// the next search, also over epochs without one.
    pub ambiguity: AmbiguityUse,
    /// Epochs without observation.
    pub outage: u32,
    /// Number of cycle slips.
    pub slip_count: u32,
    /// Number of rejected double differences.
    pub reject_count: u32,
    /// Phase bias state; `None` when it is 0. In cycles; in m with `IonoFree`.
    pub bias: Option<f64>,
    /// Variance of the phase bias, in cycles^2 (m^2 with `IonoFree`); `None` when it is 0.
    pub bias_variance: Option<f64>,
    /// The bias of the channel of this satellite (cycles) that the holds of
    /// [`GlonassAmbiguity::FixAndHold`] learned; the residuals of phase and code use it for a
    /// pair of GLONASS satellites on the first two frequencies and for an SBAS satellite
    /// against GPS. `None` when it is 0, so also without that mode. A cycle slip or two
    /// rejected double differences set that of an SBAS satellite to 0 and keep that of a
    /// GLONASS satellite.
    pub channel_bias: Option<f64>,
}

/// The state of a satellite.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct SatelliteStatus {
    /// The satellite.
    pub satellite: Satellite,
    /// The satellite was used by the single point position.
    pub spp_valid: bool,
    /// Azimuth (rad); `None` when unknown.
    pub azimuth: Option<f64>,
    /// Elevation (rad); `None` when unknown.
    pub elevation: Option<f64>,
    /// One entry for each frequency of the states: [`RtkOptions::frequencies`], or 1 with
    /// [`RtkIonosphere::IonoFree`] (see [`Rtk::satellites`]).
    pub frequencies: Vec<FrequencyStatus>,
    /// Vertical ionosphere delay state (m, at the frequency L1); `None` without the state.
    /// The engine maps it to each satellite with the ionosphere mapping function and scales
    /// it by `(FREQL1/freq)^2`.
    pub ionosphere: Option<f64>,
    /// That state with the fixed integers, as in [`Rtk::fixed_states`]; `None` without it.
    pub fixed_ionosphere: Option<f64>,
}

/// The position, velocity, acceleration and troposphere states.
///
/// An ECEF vector cannot replace the optional position.
///
/// ```compile_fail,E0308
/// use rtklib2_core::{coord::EcefVector, rtk::RtkStates};
/// fn replace(states: &mut RtkStates, vector: EcefVector) {
///     states.position = Some(vector);
/// }
/// ```
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct RtkStates {
    /// Position (ECEF, m); `None` before the first update.
    pub position: Option<EcefPosition>,
    /// Velocity (ECEF, m/s); `None` without dynamics and in the mode [`RtkMode::Fixed`].
    pub velocity: Option<[f64; 3]>,
    /// Acceleration (ECEF, m/s^2); `None` without dynamics and in the mode
    /// [`RtkMode::Fixed`].
    pub acceleration: Option<[f64; 3]>,
    /// Troposphere states of the rover and of the base, in this order: the zenith wet delay
    /// (m), then the two gradients (north, east; they have no unit). With `Estimate` the
    /// gradients are not states and the view gives 0.0 for them. `None` without the state.
    pub troposphere: [Option<[f64; 3]>; 2],
    /// The receiver bias between the GLONASS channels of the first two frequencies (m for each
    /// step of the channel number), estimated with [`GlonassAmbiguity::AutoCalibration`].
    /// `None` without the state.
    pub glonass_bias: [Option<f64>; 2],
}

#[cfg(test)]
mod tests;
