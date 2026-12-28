// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Single point positioning (SPP) with the pseudoranges of all satellite systems.
//!
//! The engine follows the single point positioning of RTKLIB-EX. It always uses what the
//! default options of `rnx2rtkp` select: the first frequency pseudorange, the broadcast
//! ionosphere model, the Saastamoinen troposphere model and the broadcast ephemeris. The
//! values of the ionosphere model are those of GPS or those of QZSS
//! ([`SppOptions::ionosphere`]). Which systems are used is the option
//! [`SppOptions::systems`]. The weight of a pseudorange follows the error terms of the
//! options ([`SppOptions::phase_error`]), also the signal strength term
//! ([`SppOptions::snr_error`]) and the receiver error term
//! ([`SppOptions::receiver_error`]), both off by default. An SNR mask
//! ([`SppOptions::snr_mask`]) and lists of excluded and included satellites
//! ([`SppOptions::excluded_satellites`], [`SppOptions::included_satellites`]) select the
//! satellites, all off by default. Code bias files are not supported. Explicit SBAS
//! selection uses type 9 satellite positions, without SBAS corrections.
//!
//! The states are the receiver position and clock values in m. RTKLIB-EX estimates nine
//! states: the position, the clock of GPS and SBAS, and one clock offset for each of
//! GLONASS, Galileo, BeiDou, NavIC and QZSS. A group of systems that has no used satellite
//! is tied by a constraint row that touches no other state. This engine solves only the
//! position and the clock values of the groups that have a used satellite: the same least
//! squares problem without the constraint rows. The clock of a system other than GPS and
//! SBAS is the clock of GPS plus the time offset of the system
//! ([`Solution::time_offsets`]).
//!
//! The group delay of a satellite is the one of the first record of the satellite in
//! the navigation data, as in RTKLIB-EX; an SBAS satellite has none (see
//! [`SatState::group_delay`](crate::ephemeris::SatState::group_delay)).
//!
//! The pseudorange of a satellite is the one of the code selection of the epoch
//! ([`ObsEpoch::code_selection`]); an epoch without a selection takes the best code of the
//! first frequency ([`SatObs::pseudorange`]).
//!
//! After a valid position the engine estimates the receiver velocity and the clock drift
//! from the Doppler measurements ([`Solution::velocity`]).
//!
//! Known differences from C: K10 (the covariances of the position and of the velocity are
//! kept as `f64`, see [`Solution::covariance`] and [`Velocity::covariance`]), K11 (the
//! reduced system in place of the nine states, and the four states of the velocity; a value
//! of the inverse that is not finite is an error, where C goes on; the last bits can differ
//! there), K13 (two records of one satellite side by side in a RAIM trial, also for the
//! velocity, see [`Spp::solve`]), K14 (the satellite velocity is a difference over 1 ms,
//! see [`Spp::solve`]) and D5 (no velocity where C prints 0, see [`Solution::velocity`]).
//! The other differences are named at the items: [`Spp::solve`] and [`dops`]. A successful
//! Single and Float walkthrough is in [`crate::rtk`].
//!
//! NavIC follows the rules of RTKLIB-EX for the group delay, the variance and the exclusion
//! of a satellite. The checks against the output of the C program have no NavIC satellite:
//! the stored runs leave NavIC out.
//!
//! [`dops`]: crate::geometry::dops
//!
//! [`ObsEpoch::code_selection`]: crate::obs::ObsEpoch::code_selection
//! [`SatObs::pseudorange`]: crate::obs::SatObs::pseudorange
//!
//! ```
//! use rtklib2_core::ephemeris::Navigation;
//! use rtklib2_core::obs::ObsEpoch;
//! use rtklib2_core::spp::{Spp, SppOptions};
//! use rtklib2_core::time::{CalendarFields, Time};
//! use rtklib2_core::Error;
//!
//! // One solver for one run: it keeps the last position as the start of the next epoch.
//! let mut spp = Spp::new(SppOptions::default());
//! let nav = Navigation::new(Vec::new(), None);
//! let epoch = ObsEpoch {
//!     time: Time::from_calendar(CalendarFields::from_raw([2005.0, 4.0, 2.0, 0.0, 0.0, 0.0]))?,
//!     satellites: Vec::new(),
//!     code_selection: None,
//! };
//! assert_eq!(spp.solve(&epoch, &nav), Err(Error::NoObservations));
//! # Ok::<(), Error>(())
//! ```

mod least_squares;
mod options;
mod position;
mod pseudorange;
mod raim;
mod snr;
mod solution;
mod velocity;
use crate::atmos::Klobuchar;
use crate::ephemeris::{Navigation, SatState};
use crate::error::Error;
use crate::obs::{ObsEpoch, SatObs};
use crate::sat::{Satellite, System};
use crate::signal::Code;
use crate::time::Time;
use alloc::vec::Vec;
pub use options::{SppIonosphere, SppOptions};
pub(crate) use pseudorange::{error_factor, is_excluded};
pub use snr::SnrMask;
pub(crate) use snr::power_term as snr_power_term;
pub use solution::{EnuDeviations, Solution, SolutionStatus, TimeOffset, Velocity};

/// Number of states of the RTKLIB-EX least squares problem: the position, the clock of GPS
/// and SBAS and five clock offsets of other systems. The state array has this layout: 0 to 2
/// position, 3 the clock of group 0, `3 + g` the clock of group `g`.
const NX: usize = 9;

/// Number of clock groups: GPS with SBAS, GLONASS, Galileo, BeiDou, NavIC and QZSS.
const CLOCK_GROUPS: usize = NX - 3;

/// Number of position states.
const POSITION_STATES: usize = 3;

/// The systems of the clock groups 1 to 5: GLONASS, Galileo, BeiDou, NavIC, QZSS.
const OFFSET_SYSTEMS: [System; CLOCK_GROUPS - 1] = [
    System::Glonass,
    System::Galileo,
    System::BeiDou,
    System::Navic,
    System::Qzss,
];

/// Maximum number of iterations. RTKLIB-EX value.
const MAX_ITERATIONS: usize = 10;

/// A single point positioning engine. It keeps the position of the last converged
/// epoch, which is the start of the next epoch.
///
/// Use one value for one run over the epochs in time order. The value holds no
/// global state; two values can run in two threads.
///
/// ```
/// use rtklib2_core::spp::{Spp, SppOptions};
///
/// let spp = Spp::new(SppOptions::default());
/// let _copy = spp.clone();
/// ```
#[derive(Clone, Debug)]
pub struct Spp {
    options: SppOptions,
    position: [f64; 3],
}

/// One record of an epoch, with the satellite state and the first frequency observation.
struct SatData {
    satellite: Satellite,
    /// `None`: no pseudorange or no ephemeris; the satellite is skipped.
    state: Option<SatState>,
    /// Code and pseudorange of the first frequency.
    observation: Option<(Code, f64)>,
    /// The channel of a GLONASS satellite.
    channel: Option<i32>,
    /// The Doppler (Hz) of the first frequency, as stored,
    /// from [`SatObs::doppler`](crate::obs::SatObs::doppler).
    doppler: Option<f64>,
    /// Signal strength (dB-Hz) of the first frequency as a 32-bit value, from
    /// [`SatObs::snr`](crate::obs::SatObs::snr); 0.0 when the record has none.
    snr: f32,
    /// Pseudorange standard deviation (m) of the first frequency as a 32-bit value, from
    /// [`SatObs::pseudorange_std`](crate::obs::SatObs::pseudorange_std); 0.0 when the
    /// record has none.
    pseudorange_std: f32,
}

/// One row of the least squares problem, from [`rescode_with_looks`].
///
/// [`rescode_with_looks`]: pseudorange::rescode_with_looks
struct Row {
    /// Residual (m).
    v: f64,
    /// Design matrix row with the columns of the state array: the column 3 is 1.0 for every
    /// row; the column of the group of the row is 1.0 too, when the group is not GPS and
    /// SBAS.
    h: [f64; NX],
    /// Variance of the residual (m2).
    var: f64,
    /// The clock group of the satellite, see [`clock_group`](pseudorange::clock_group).
    group: usize,
    /// The index of the record in the list of the records.
    record: usize,
}

/// A used record of the last iteration: its index in the list of the records and its look
/// angles (azimuth, elevation, rad).
#[derive(Clone, Copy)]
struct UsedRecord {
    record: usize,
    azel: (f64, f64),
}

/// What RTKLIB-EX keeps after an estimate, also a failed one: the solution, the look angles,
/// the used flags and the residuals.
#[derive(Default)]
struct Kept {
    /// The solution that is written at convergence, before the validation.
    estimate: Option<Solution>,
    /// The look angles of the last residual pass, one for each record.
    looks: Vec<Option<(f64, f64)>>,
    /// The used records of the last residual pass with their residuals.
    rows: Vec<(usize, f64)>,
}

/// One record of an epoch as [`Spp::solve_with_satellites`] gives it.
///
/// Known difference K13: when a kept RAIM trial has two records of one satellite side by
/// side, RTKLIB-EX never writes the slot of the second one in the residual pass, and still
/// copies that slot: the angles hold 0 or the value of an earlier trial; the used flag and
/// the residual hold the value of an earlier trial or memory that was never set. Here that
/// record has no angles, is not used and has no residual, and so does the second record of
/// such a pair when no trial is kept.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct SppSatellite {
    /// The satellite.
    pub satellite: Satellite,
    /// Azimuth (rad). `None` when the record did not reach the elevation step of the last
    /// iteration. After a kept RAIM trial the dropped record has the value that it had
    /// before that trial.
    pub azimuth: Option<f64>,
    /// Elevation (rad), also below the mask; `None` as for the azimuth.
    pub elevation: Option<f64>,
    /// The record is used in the last iteration.
    pub used: bool,
    /// The pseudorange residual (m) of a used record; `None` when the record is not used.
    pub residual: Option<f64>,
    /// Signal strength (dB-Hz) of the first frequency, in single precision as RTKLIB-EX
    /// holds it; `None` when the record has none.
    pub snr: Option<f64>,
}

/// What the RTK engine reads from the SPP of its rover: the solution, the look angles, the
/// used flags and the residuals.
pub(crate) struct SppForRtk {
    /// What [`Spp::solve`] returns for the same epoch and start.
    pub result: Result<Solution, Error>,
    /// The time that RTKLIB-EX leaves in its solution: the observation time, or the time of
    /// the converged estimate that it keeps. For an epoch without records RTKLIB-EX returns
    /// early and keeps the old time; here it is `epoch.time` (known difference D15 of
    /// `rtklib2_core::rtk`, the empty rover epoch).
    pub time: Time,
    /// The converged estimate that RTKLIB-EX keeps, also when its validation failed: the
    /// first estimate or a kept RAIM trial. `None` when none converged. The status is
    /// `Single` and the velocity `None`. `raim_excluded` is `None` here also after a kept
    /// RAIM trial; `result` has it.
    pub estimate: Option<Solution>,
    /// One entry for each record of the systems of the options, in the input order.
    pub records: Vec<RecordForRtk>,
}

/// The look angles, the use and the residual of one record, see [`SppForRtk`].
///
/// Known difference K13: when a kept RAIM trial has two records of one satellite side by
/// side, RTKLIB-EX never writes the slot of the second one in the residual pass, and still
/// copies that slot: the angles hold 0 or the value of an earlier trial; the used flag and
/// the residual hold the value of an earlier trial or memory that was never set. Here that
/// record gives `None`, `false` and 0.0, and so does the second record of such a pair when
/// no trial is kept.
pub(crate) struct RecordForRtk {
    pub satellite: Satellite,
    /// The look angles: set when the record reached the elevation step in the last
    /// iteration of the estimate that RTKLIB-EX keeps (also below the mask); `None` is 0 in
    /// RTKLIB-EX. After a kept RAIM trial the record that the trial drops keeps the value it
    /// had before that trial: the one of the first estimate, or of an earlier kept trial (a
    /// later kept trial replaces the earlier one).
    pub azel: Option<(f64, f64)>,
    /// The record is used in the last iteration.
    pub used: bool,
    /// The residual of a used record, else 0.0.
    pub residual: f64,
    /// Signal strength (dB-Hz), 0.0 when the record has none.
    pub snr: f32,
}

/// Square.
fn sqr(x: f64) -> f64 {
    x * x
}

/// The carrier frequency (Hz) of the code of a record: a GLONASS satellite takes the channel
/// of its first record (see [`SatData::channel`]); `None` means no frequency. The rule is
/// [`Code::carrier_frequency`].
fn carrier_frequency(sat: &SatData, code: Code) -> Option<f64> {
    code.carrier_frequency(sat.satellite.system(), sat.channel)
}

impl Spp {
    /// Makes an engine. The start position is (0, 0, 0).
    pub fn new(options: SppOptions) -> Spp {
        Spp {
            options,
            position: [0.0; 3],
        }
    }

    /// Computes the position of one epoch from the first frequency pseudoranges of the
    /// satellites of [`SppOptions::systems`].
    ///
    /// Records of other systems and of [`SppOptions::excluded_satellites`] are dropped
    /// first, also before the rule for duplicated records. The satellite states come from
    /// [`Navigation::satellite_state_from`] with the source of
    /// [`SppOptions::ephemeris`], at the observation time with the transmission
    /// pseudorange.
    ///
    /// The pseudorange of a satellite and its code are those of the slot 0, and the
    /// transmission time uses the first slot that has a value: with a code selection of the
    /// epoch ([`ObsEpoch::code_selection`], decoder slots or a RINEX header) the selected
    /// code of the first frequency ([`SatObs::pseudorange`]) and
    /// [`SatObs::transmission_pseudorange`]; a satellite whose selected code has no value
    /// is not used, even when another code of the frequency has one. Without a selection
    /// (older RINEX files or explicit caller choice) the best code of the first frequency
    /// is used (see [`CodeSelection`]).
    ///
    /// The first solve of the epoch starts at the engine position (0 at the start; the
    /// position of the last converged solve, also of one with a bad geometry, or of the last
    /// accepted RAIM trial). The clock values start at 0 in each call and are kept over the
    /// iterations. It ends with the update below 1e-4 m, after at most 10 iterations. At
    /// convergence the engine position is set before the geometry is checked, so a solution
    /// with a bad geometry still moves the start of the next epoch.
    ///
    /// RAIM ([`SppOptions::raim`]) runs only when the first solve fails with any error and
    /// the epoch has 6 or more records that are not dropped (see above). The records without
    /// a satellite state count; the number 6 changes no result, because a trial has one
    /// record less and needs 5 used satellites. Trial `i` solves again without the record
    /// `i` (one record, not one satellite), in the order of the records, with the same
    /// satellite states and clock values 0. The first trial starts at (0, 0, 0), and each
    /// later trial at the position of the last trial that converged, also one that was then
    /// rejected for its geometry or its number of satellites. A trial that fails with an
    /// error is skipped. A trial with fewer than 5 used satellites is skipped. Of the other
    /// trials, the one with the smallest rms of the residuals is kept: the rms is the root
    /// of the mean of the squares of the residuals after the clock values, without weights,
    /// of the used records of the last iteration of the trial, and it must not be above the
    /// best so far (100 m at the start), so an equal rms of a later trial wins (for two
    /// records of one satellite side by side see K13 below). A trial with as many used
    /// satellites as states has residuals of about 0 and wins over every other trial. The
    /// solution of the kept trial is returned with [`Solution::raim_excluded`] set, and the
    /// engine position is the position of that trial. When no trial is kept, the error of
    /// the first solve is returned and the engine position stays as the first solve left
    /// it. A solve that succeeds at first does not run RAIM, so with a valid first solution
    /// RAIM changes nothing, also when the residuals are large.
    ///
    /// The velocity ([`Solution::velocity`]) is estimated after a valid position, also
    /// after a kept RAIM trial, from the Doppler of the used records of that solution: four
    /// states, the velocity and the clock drift, by least squares with the standard
    /// deviation [`SppOptions::doppler_error`] for each Doppler. The Doppler of a record is
    /// [`SatObs::doppler`] of the first frequency index, and its frequency is the one of
    /// the code of the pseudorange. After a kept trial the records and look angles are
    /// those of the trial, mapped back to the list of the records.
    ///
    /// Each iteration estimates the position, the clock of GPS and SBAS when a satellite of
    /// one of them is used, and the clock value of each other group that has a used
    /// satellite. The residual of a satellite takes the clock of GPS and SBAS and the value
    /// of its group. When no GPS or SBAS satellite is used in any iteration, the clock of
    /// GPS is not estimated: `clock_bias` is 0.0, the time of the solution is the
    /// observation time, and each value of [`Solution::time_offsets`] is the whole receiver
    /// clock bias of its system.
    ///
    /// Errors: [`Error::NoObservations`] when every record of the epoch is dropped (see
    /// above); [`Error::TooFewSatellites`] when an iteration has fewer used satellites than 3
    /// plus the number of groups with a used satellite (in RTKLIB-EX the constraint rows
    /// count); [`Error::SingularMatrix`]; [`Error::NotConverged`]; [`Error::BadGeometry`]
    /// when the GDOP of the used satellites is not above 0 or is above 30.
    ///
    /// The group delay of a satellite is the one of `SatState::group_delay` (the first
    /// record); see the module text for the rules of each system. The ionosphere model is
    /// the one of GPS for every system, with the values that [`SppOptions::ionosphere`]
    /// selects, scaled by the frequency of the code (the GLONASS channel is the one of the
    /// first record). NavIC is not checked against the output of the C program.
    ///
    /// Differences from C, besides K10 and K11 (K13 is the last bullet; K14 is the one before):
    ///
    /// * D6: C reads only the first 96 observations (also in the velocity estimate); this
    ///   function has no limit.
    /// * The chi-square test only writes a warning in RTKLIB-EX and is not implemented.
    /// * The normal matrix is inverted as in RTKLIB-EX, but with the reduced system
    ///   of the states (K11); the last bits can differ there. A normal matrix or an inverse
    ///   with a value that is not finite gives [`Error::SingularMatrix`]; C goes on.
    /// * D5: [`Solution::velocity`] is `None` where C has no velocity result (fewer than 4
    ///   rows, a failed least squares, no convergence). C prints a velocity 0 and the
    ///   standard deviations of the velocity covariance that C still holds: the one of the
    ///   last epoch with a velocity, or 0 after a kept RAIM trial.
    /// * K14: the satellite velocity and clock drift are the difference of two states 1 ms
    ///   apart, as in C. A difference in the last bits of a satellite position is divided
    ///   by that 1 ms in the velocity, so the receiver velocity can differ from C by more
    ///   than the last bits. The reference test compares it within one print step of the
    ///   `.pos` file.
    /// * K13: in a RAIM trial with two records of one satellite side by side, RTKLIB-EX also
    ///   reads the slot of the second record for the number of used satellites, the rms, the
    ///   GDOP and the velocity. The residual pass does not write that slot, so the used flag
    ///   and the residual hold the values of an earlier trial or were never set, and the look
    ///   angles hold zero or the values of an earlier trial. This function uses only the rows
    ///   of the trial.
    ///
    /// The satellites are taken in the order of `epoch.satellites`. RTKLIB-EX sorts the
    /// observations by time and satellite and removes duplicates before the solution; the
    /// RINEX reader of `rtklib2-formats` gives epochs in that order. Of two records of one
    /// satellite RTKLIB-EX keeps one without a fixed rule, and the reader keeps the first
    /// (known difference K19 of the module documentation of
    /// `rtklib2_formats::rinex::read_obs`). The duplicate rule of the solution only sees
    /// records that stand side by side.
    ///
    /// Input that is not finite (NaN or infinity in a pseudorange or an ephemeris value)
    /// never panics and never gives a value that is not finite: the epoch gives an error,
    /// or with [`SppOptions::raim`] the solution of a trial without that record
    /// ([`Solution::raim_excluded`]). RTKLIB-EX puts such a pseudorange or satellite clock
    /// into the time of transmission and converts it to an integer there, which has no
    /// defined result (known difference D20 of the module documentation of
    /// `rtklib2_core::rtk`). The start of the next epoch moves only at convergence, which
    /// needs a finite step. A Doppler that is not finite does not change the position. In
    /// a record that the velocity uses (see [`Solution::velocity`]) it gives `velocity`
    /// `None`.
    ///
    /// [`ObsEpoch::code_selection`]: crate::obs::ObsEpoch::code_selection
    /// [`SatObs::pseudorange`]: crate::obs::SatObs::pseudorange
    /// [`SatObs::doppler`]: crate::obs::SatObs::doppler
    /// [`SatObs::transmission_pseudorange`]: crate::obs::SatObs::transmission_pseudorange
    /// [`CodeSelection`]: crate::obs::CodeSelection
    pub fn solve(&mut self, epoch: &ObsEpoch, nav: &Navigation) -> Result<Solution, Error> {
        let sats = self.records(epoch, nav);
        if sats.is_empty() {
            return Err(Error::NoObservations);
        }
        let klobuchar = self.ionosphere_values(nav);
        self.solve_records(epoch.time, sats, klobuchar)
    }

    /// [`Spp::solve`], and the records of the epoch with their look angles, use, residual
    /// and signal strength.
    ///
    /// The solution and the change of the engine position are those of [`Spp::solve`]. The
    /// list has one entry for each record of the systems of the options, without the
    /// excluded satellites, in the order of `epoch.satellites`. The number of used entries
    /// is [`Solution::satellites`].
    ///
    /// Errors: those of [`Spp::solve`]; there is no list then.
    ///
    /// ```
    /// use rtklib2_core::ephemeris::Navigation;
    /// use rtklib2_core::obs::ObsEpoch;
    /// use rtklib2_core::spp::{Spp, SppOptions};
    /// use rtklib2_core::time::Time;
    /// use rtklib2_core::Error;
    ///
    /// let mut spp = Spp::new(SppOptions::default());
    /// let nav = Navigation::new(Vec::new(), None);
    /// let epoch = ObsEpoch {
    ///     time: Time::from_gps_week(1316, 0.0)?,
    ///     satellites: Vec::new(),
    ///     code_selection: None,
    /// };
    /// assert_eq!(spp.solve_with_satellites(&epoch, &nav), Err(Error::NoObservations));
    /// # Ok::<(), Error>(())
    /// ```
    pub fn solve_with_satellites(
        &mut self,
        epoch: &ObsEpoch,
        nav: &Navigation,
    ) -> Result<(Solution, Vec<SppSatellite>), Error> {
        let detail = self.solve_for_rtk(self.position, epoch, nav);
        let solution = detail.result?;
        let satellites = detail
            .records
            .into_iter()
            .map(|record| SppSatellite {
                satellite: record.satellite,
                azimuth: record.azel.map(|(azimuth, _)| azimuth),
                elevation: record.azel.map(|(_, elevation)| elevation),
                used: record.used,
                residual: record.used.then_some(record.residual),
                snr: (record.snr > 0.0).then(|| f64::from(record.snr)),
            })
            .collect();
        Ok((solution, satellites))
    }

    /// The Klobuchar values of the store that [`SppOptions::ionosphere`] selects.
    fn ionosphere_values<'a>(&self, nav: &'a Navigation) -> Option<&'a Klobuchar> {
        match self.options.ionosphere {
            SppIonosphere::Broadcast => nav.klobuchar(),
            // eight values of 0 are no values, as for a missing message
            SppIonosphere::BroadcastQzss => {
                nav.qzss_klobuchar().filter(|values| values.has_values())
            }
        }
    }

    /// Satellites whose states this epoch requests, in observation order.
    ///
    /// Includes only enabled systems, without the excluded satellites
    /// ([`SppOptions::excluded_satellites`]), with a transmission pseudorange from the epoch's
    /// code selection. A range in another usable primary slot still requests a state.
    /// Missing ranges keep their ordinary solve behavior but request no state.
    /// Use with [`LiveNavigation::set_epoch`](crate::ephemeris::LiveNavigation::set_epoch)
    /// before a live solve. This iterator allocates nothing.
    pub fn state_satellites<'a>(
        &'a self,
        epoch: &'a ObsEpoch,
    ) -> impl Iterator<Item = Satellite> + 'a {
        self.enabled_observations(epoch)
            .filter_map(|(obs, range)| range.map(|_| obs.satellite))
    }

    fn enabled_observations<'a>(
        &'a self,
        epoch: &'a ObsEpoch,
    ) -> impl Iterator<Item = (&'a SatObs, Option<f64>)> + 'a {
        let systems = &self.options.systems;
        let excluded = &self.options.excluded_satellites;
        let selection = epoch.code_selection.as_ref();
        epoch
            .satellites
            .iter()
            .filter(move |obs| {
                systems.contains(&obs.satellite.system()) && !excluded.contains(&obs.satellite)
            })
            .map(move |obs| (obs, obs.transmission_pseudorange(selection)))
    }

    /// The records of the systems of the options, without the excluded satellites, with the
    /// satellite state and the first frequency observation, in the order of the epoch.
    fn records(&self, epoch: &ObsEpoch, nav: &Navigation) -> Vec<SatData> {
        let selection = epoch.code_selection.as_ref();
        let mut sats = Vec::new();
        for (obs, range) in self.enabled_observations(epoch) {
            let state = range.and_then(|pr| {
                let time = epoch.time;
                nav.satellite_state_from(self.options.ephemeris, obs.satellite, time, time, pr)
            });
            sats.push(SatData {
                satellite: obs.satellite,
                state,
                observation: obs.pseudorange(0, selection),
                channel: nav.glonass_channel(obs.satellite),
                doppler: obs.doppler(0, selection).map(|(_, doppler)| doppler),
                snr: obs.snr(0, selection).map_or(0.0, |(_, snr)| snr as f32),
                pseudorange_std: obs
                    .pseudorange_std(0, selection)
                    .map_or(0.0, |(_, std)| std as f32),
            });
        }
        sats
    }

    /// [`Spp::solve`] for the RTK engine and [`Spp::solve_with_satellites`]: it sets the
    /// start position, runs the same solve and also gives what RTKLIB-EX keeps for the
    /// solution (see [`SppForRtk`]). An epoch without records of the systems gives
    /// [`Error::NoObservations`] and no records.
    pub(crate) fn solve_for_rtk(
        &mut self,
        start: [f64; 3],
        epoch: &ObsEpoch,
        nav: &Navigation,
    ) -> SppForRtk {
        self.position = start;
        let sats = self.records(epoch, nav);
        if sats.is_empty() {
            return Self::for_rtk(
                epoch.time,
                &sats,
                Err(Error::NoObservations),
                Kept::default(),
            );
        }
        let klobuchar = self.ionosphere_values(nav);
        self.solve_detail(epoch.time, sats, klobuchar)
    }

    /// [`Spp::solve_kept`] with the data that RTKLIB-EX keeps, for [`Spp::solve_for_rtk`] (see
    /// [`SppForRtk`]).
    fn solve_detail(
        &mut self,
        time: Time,
        mut sats: Vec<SatData>,
        klobuchar: Option<&Klobuchar>,
    ) -> SppForRtk {
        let mut kept = Kept::default();
        let result = self.solve_kept(time, &mut sats, klobuchar, Some(&mut kept));
        Self::for_rtk(time, &sats, result, kept)
    }

    /// The first solve of an epoch and, when it fails and [`SppOptions::raim`] is set, the
    /// RAIM trials; see [`Spp::solve`]. `sats` are the records of the epoch in the order of
    /// the observations.
    fn solve_records(
        &mut self,
        time: Time,
        mut sats: Vec<SatData>,
        klobuchar: Option<&Klobuchar>,
    ) -> Result<Solution, Error> {
        self.solve_kept(time, &mut sats, klobuchar, None)
    }

    /// Joins the result and the kept data to the output of [`Spp::solve_for_rtk`].
    fn for_rtk(
        time: Time,
        sats: &[SatData],
        result: Result<Solution, Error>,
        kept: Kept,
    ) -> SppForRtk {
        let records = sats
            .iter()
            .zip(&kept.looks)
            .enumerate()
            .map(|(i, (sat, &azel))| {
                let row = kept.rows.iter().find(|(record, _)| *record == i);
                RecordForRtk {
                    satellite: sat.satellite,
                    azel,
                    used: row.is_some(),
                    residual: row.map_or(0.0, |&(_, residual)| residual),
                    snr: sat.snr,
                }
            });
        SppForRtk {
            result,
            time: kept
                .estimate
                .as_ref()
                .map_or(time, |solution| solution.time),
            records: records.collect(),
            estimate: kept.estimate,
        }
    }
}

#[cfg(test)]
mod tests;
