// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The four cycle slip detectors of the RTK engine. C: `detslp_code`, `detslp_ll`,
//! `detslp_gf` and `detslp_dop`, `src/rtkpos.c:655-803`.
//!
//! A detector sets the bit `LLI_SLIP` in `SatTrack::slip` and pushes an [`RtkEvent`]. The
//! saved loss of lock indicator (LLI) of the last epoch is kept in the high bits of
//! `slip`, as C does: the rover in the bits 7-6, the base in the bits 5-4. C `getbitu` and
//! `setbitu` count from the most significant bit (`src/rtkcmn.c:848-877`), so the position
//! 0 of length 2 is the bits 7-6 and the position 2 of length 2 is the bits 5-4. The two
//! low bits are `LLI_SLIP` and `LLI_HALFC`; `udbias` clears them with `&=0xFC` and leaves
//! the saved bits (`src/rtkpos.c:815`).
//!
//! # Known differences from C
//!
//! D14: the port reads only the bits 0 and 1 of the LLI of a record (`LLI&3`). C uses the
//! whole LLI byte of a decoder, which can have `LLI_BOCTRK` (0x04), `LLI_HALFA` (0x40) and
//! `LLI_HALFS` (0x80) (`src/rtklib.h:530-532`), in these places of `detslp_ll`: the skip
//! test `obs[i].LLI[f]==0` (`src/rtkpos.c:684`), the value printed in the messages (696
//! and 711), `slip=obs[i].LLI[f]` (698) and the OR into `slip[f]` (719). So C puts a bit
//! 0x40 or 0x80 of a rover or base record into the saved rover LLI at the bits 7-6, and only
//! by this OR. `setbitu` (715-716) writes only the low 2 bits of its data
//! (`src/rtkcmn.c:869-876`), so these two lines save `LLI&3`; the bits 0x40 and 0x80 enter
//! the saved rover field only by the OR of 719. The line 698 is the branch of a forward run
//! (`tt>=0.0`, 693); in a backward run (700) `slip` is `LLI`, the saved 2-bit value (705),
//! so the bits 0x40 and 0x80 enter the saved rover field only in a forward run. RINEX input
//! is equal: the C reader keeps only the bits 0 and 1 (`src/rinex.c:834`).
//!
//! A threshold of the option that is `Some(0.0)` turns the test off, as the C value 0 does
//! (`thresslip==0`, `src/rtkpos.c:733`; `thresdop<=0`, `src/rtkpos.c:762`).
//!
//! Besides the detectors, the module owns the slot helpers that the residuals and the bias
//! update share: `NF`, `seliflc`, `sdobs`, `sat2freq`, the coefficients of the
//! ionosphere-free combination and the length of one of its cycles; the factors and the start
//! variance of the bias options (`bias_scale`, `bias_noise_scale`, `bias_start_variance`); the
//! slots that the slip tests read; and the save of the phases at the end of an epoch (C
//! `relpos`, `src/rtkpos.c:2214-2218`).

use super::state::{MAX_FREQUENCIES, ObsRecord, SatTrack, Tracks};
use super::{Receiver, RtkEvent, RtkIonosphere, RtkOptions};
use crate::consts::CLIGHT;
use crate::ephemeris::Navigation;
use crate::math::sqrt;
use crate::sat::{Satellite, System};
use alloc::vec::Vec;

/// Tolerance of a time difference (s). C: `DTTOL`, `src/rtklib.h:260`.
pub(super) const DTTOL: f64 = 0.025;
/// LLI bit: cycle slip. C: `LLI_SLIP`, `src/rtklib.h:528`.
pub(super) const LLI_SLIP: u8 = 0x01;
/// LLI bit: half cycle not resolved. C: `LLI_HALFC`, `src/rtklib.h:529`.
pub(super) const LLI_HALFC: u8 = 0x02;
/// The bits of the LLI that the port reads (known difference D14).
const LLI_READ_MASK: u8 = LLI_SLIP | LLI_HALFC;
/// Shift of the saved LLI of the rover in `slip`: C `getbitu(slip,0,2)`, the bits 7-6
/// (`src/rtkpos.c:689`, `715`).
const SAVED_LLI_SHIFT_ROVER: u32 = 6;
/// Shift of the saved LLI of the base in `slip`: C `getbitu(slip,2,2)`, the bits 5-4
/// (`src/rtkpos.c:690`, `716`).
const SAVED_LLI_SHIFT_BASE: u32 = 4;
/// An outlier of the Doppler test has `|dopdif|` of at least this factor times the
/// threshold; it does not enter the mean. C: `3*thresdop`, `src/rtkpos.c:780`.
const DOPPLER_OUTLIER_FACTOR: f64 = 3.0;

/// The number of frequency slots in the states with the ionosphere-free combination. C: the
/// value 1 of `NF(opt)`, `src/rtkpos.c:79`.
const IONO_FREE_STATE_FREQUENCIES: usize = 1;
/// The second slot of the ionosphere-free combination with 2 frequencies and for GLONASS. C:
/// `seliflc`, `src/rtkcmn.c:3768`.
const SECOND_SLOT: usize = 1;
/// The second slot of the ionosphere-free combination in the other cases (L1/L5). C:
/// `seliflc`, `src/rtkcmn.c:3767-3768`.
const THIRD_SLOT: usize = 2;
/// The number of frequencies for which `seliflc` takes the second slot. C: `optnf==2`,
/// `src/rtkcmn.c:3768`.
const DUAL_FREQUENCIES: usize = 2;

/// The number of frequency slots in use: C `opt.nf`, at most `NFREQ`. [`slip_slots`] and
/// [`iono_free_slot`] use it as C does. The C places of `NF(opt)` (`src/rtkpos.c:79`, for
/// example 409, 809, 966, 1029 and 1221) use [`state_frequencies`].
pub(super) fn used_frequencies(options: &RtkOptions) -> usize {
    options.frequencies.min(MAX_FREQUENCIES)
}

/// The number of frequencies of the states and the residuals: C `NF(opt)`,
/// `src/rtkpos.c:79`. It is 1 with the ionosphere-free combination, else
/// [`used_frequencies`].
pub(super) fn state_frequencies(options: &RtkOptions) -> usize {
    if options.ionosphere == RtkIonosphere::IonoFree {
        IONO_FREE_STATE_FREQUENCIES
    } else {
        used_frequencies(options)
    }
}

/// The second slot of the ionosphere-free combination. C: `seliflc`, `src/rtkcmn.c:3768`
/// (`frequencies` is C `opt.nf`): slot 1 with 2 frequencies and for GLONASS, else slot 2,
/// also with 1 frequency.
pub(super) fn iono_free_slot(frequencies: usize, system: System) -> usize {
    if frequencies == DUAL_FREQUENCIES || system == System::Glonass {
        SECOND_SLOT
    } else {
        THIRD_SLOT
    }
}

/// Whether a bit of `mask` is set in the flags of the slot `slot`, or with the ionosphere-free
/// combination in the flags of its second slot ([`iono_free_slot`]). `flags` gives the flags
/// of a slot. C reads the second slot too in `udbias` (`src/rtkpos.c:865-868`), but only the
/// slot at 1263, 1393-1394 and 1494-1495: known differences KD-RK7, KD-RK9 and KD-RK2 of the
/// module documentation of `rtklib2_core::rtk`.
pub(super) fn slot_flag(
    options: &RtkOptions,
    system: System,
    slot: usize,
    mask: u8,
    flags: impl Fn(usize) -> u8,
) -> bool {
    let second = (options.ionosphere == RtkIonosphere::IonoFree)
        .then(|| iono_free_slot(used_frequencies(options), system));
    [Some(slot), second]
        .into_iter()
        .flatten()
        .any(|slot| flags(slot) & mask != 0)
}

/// The slots that the slip tests read for a satellite of `system`, in ascending order: the
/// used frequencies (C `opt.nf`; the loops of `src/rtkpos.c:659`, 682, 734-737, 769 and 815),
/// and with the ionosphere-free combination also its second slot ([`iono_free_slot`]). With
/// one frequency that slot is not below the used ones, and C never tests it. Known difference
/// KD-RK5 of the module documentation of `rtklib2_core::rtk`.
pub(super) fn slip_slots(
    options: &RtkOptions,
    system: System,
) -> impl Iterator<Item = usize> + use<> {
    let used = used_frequencies(options);
    let second = (options.ionosphere == RtkIonosphere::IonoFree)
        .then(|| iono_free_slot(used, system))
        .filter(|slot| *slot >= used);
    (0..used).chain(second)
}

/// Saves the phase and its time of every record in the slots that the slip tests read. C:
/// `src/rtkpos.c:2214-2218`, which saves the slots below `NF(opt)`, only slot 0 with the
/// ionosphere-free combination. The port saves [`slip_slots`], so the Doppler test and the
/// time skip of the loss of lock test also work on the second slot. Known difference KD-RK6
/// of the module documentation of `rtklib2_core::rtk`.
pub(super) fn save_phases(tracks: &mut Tracks, obs: &[ObsRecord], options: &RtkOptions) {
    for record in obs {
        let track = track_for(tracks, record.satellite, options);
        let receiver = receiver_index(record.receiver);
        for f in slip_slots(options, record.satellite.system()) {
            if let Some(phase) = record.phase[f].filter(|phase| *phase != 0.0) {
                track.phase_time[receiver][f] = Some(record.time);
                track.phase[receiver][f] = phase;
            }
        }
    }
}

/// The coefficients of the ionosphere-free combination of two slots and the frequencies
/// that make them. C: `zdres_sat`, `src/rtkpos.c:968-989`, and `udbias`, `891-905`; C writes
/// the formulas twice.
#[derive(Clone, Copy, Debug)]
pub(super) struct IonoFreeCombination {
    slot: usize,
    c1: f64,
    c2: f64,
    freq1: f64,
    freq2: f64,
}

impl IonoFreeCombination {
    /// The coefficients of the slot 0 and of `slot` with the frequencies `freq1` and `freq2`
    /// (Hz). C: `C1` and `C2`, `src/rtkpos.c:978-979` and `901-902`.
    ///
    /// Equal frequencies give coefficients that are not finite (a division by 0.0, as in C);
    /// the function does not panic. [`Self::for_record`] passes the carrier frequencies of two
    /// different slots, which are finite, above 0.0 and not equal.
    pub(super) fn new(slot: usize, freq1: f64, freq2: f64) -> Self {
        let c1 = freq1 * freq1 / (freq1 * freq1 - freq2 * freq2); // 978, 901
        let c2 = -(freq2 * freq2) / (freq1 * freq1 - freq2 * freq2); // 979, 902
        Self {
            slot,
            c1,
            c2,
            freq1,
            freq2,
        }
    }

    /// The combination of a record: the slots 0 and `seliflc` with the frequencies of their
    /// codes. `None` when a slot has no frequency (C 0.0: `freq1==0.0||freq2==0.0`,
    /// `src/rtkpos.c:973`, and `freq1<=0.0||freq2<=0.0`, 899).
    pub(super) fn for_record(
        record: &ObsRecord,
        options: &RtkOptions,
        nav: &Navigation,
    ) -> Option<Self> {
        let slot = iono_free_slot(used_frequencies(options), record.satellite.system());
        let freq1 = slot_frequency(record, 0, nav)?; // 969, 897
        let freq2 = slot_frequency(record, slot, nav)?; // 971, 898
        Some(Self::new(slot, freq1, freq2))
    }

    /// The second slot of the combination. C: `f2`.
    pub(super) fn slot(&self) -> usize {
        self.slot
    }

    /// The factor of the variance of the measurement of one satellite: `C1*C1+C2*C2`, the
    /// variance of the combination of two measurements with equal independent variance. C
    /// multiplies by 9 for every satellite (`src/rtkpos.c:445`): known difference KD-RK11 of
    /// the module documentation of `rtklib2_core::rtk`.
    pub(super) fn variance_factor(&self) -> f64 {
        self.c1 * self.c1 + self.c2 * self.c2
    }

    /// The length of one cycle of the combination (m): the standard deviation of the
    /// combination of one cycle of error on each carrier, independent, `sqrt((C1*lambda1)^2 +
    /// (C2*lambda2)^2)` with `lambda = CLIGHT/freq`. C has no such value: it uses the bias
    /// options as m with the combination (`src/rtkpos.c:862`, 920). Known difference KD-RK16 of
    /// the module documentation of `rtklib2_core::rtk`.
    pub(super) fn cycle_length(&self) -> f64 {
        let first = self.c1 * CLIGHT / self.freq1;
        let second = self.c2 * CLIGHT / self.freq2;
        sqrt(first * first + second * second)
    }

    /// The combination of two values in m: `C1*a+C2*b`. C: `src/rtkpos.c:980`, `986` and the
    /// second sum of `904`.
    pub(super) fn combine(&self, a: f64, b: f64) -> f64 {
        self.c1 * a + self.c2 * b
    }

    /// The combination of two phases in cycles, as m: `C1*a*CLIGHT/freq1+C2*b*CLIGHT/freq2`.
    /// C: `src/rtkpos.c:983` and the first sum of `904`.
    pub(super) fn combine_cycles(&self, a: f64, b: f64) -> f64 {
        self.c1 * a * CLIGHT / self.freq1 + self.c2 * b * CLIGHT / self.freq2
    }
}

/// The factor of the bias option `bias_std` for the satellite of `record`: the options are in
/// cycles, and the bias state is in cycles, or in m with the ionosphere-free combination,
/// where the factor is [`IonoFreeCombination::cycle_length`] of the record; else 1.0 (the C
/// numbers). The callers of [`bias_start_variance`], the start of a bias and the new bias
/// test, have a record with a combination (C 899 and 919; `pair_row` returns before the test
/// without one). The noise uses [`bias_noise_scale`]. Known difference KD-RK16 of the module
/// documentation of `rtklib2_core::rtk`.
pub(super) fn bias_scale(record: &ObsRecord, options: &RtkOptions, nav: &Navigation) -> f64 {
    combination_cycle_length(record, options, nav).unwrap_or(1.0)
}

/// The factor of the bias option `bias_noise` for the satellite of `track` in a call of
/// `update_biases`, with its rover record `record`: when the record has a combination, its
/// [`IonoFreeCombination::cycle_length`], which the track keeps (`SatTrack::cycle_length`);
/// else the length that the track kept from the last record with one; else 1.0, the C
/// number: without the ionosphere-free combination, and for a satellite that has had no
/// combination, which holds no bias (a bias starts only with one, C 899 and 919). Only this
/// function writes `SatTrack::cycle_length`. Known difference KD-RK16 of the module
/// documentation of `rtklib2_core::rtk`.
pub(super) fn bias_noise_scale(
    track: &mut SatTrack,
    record: &ObsRecord,
    options: &RtkOptions,
    nav: &Navigation,
) -> f64 {
    if let Some(length) = combination_cycle_length(record, options, nav) {
        track.cycle_length = Some(length);
    }
    track.cycle_length.unwrap_or(1.0)
}

/// The length of one cycle of the combination of `record` with the ionosphere-free
/// combination ([`IonoFreeCombination::cycle_length`]); `None` in another mode and for a
/// record without a combination.
fn combination_cycle_length(
    record: &ObsRecord,
    options: &RtkOptions,
    nav: &Navigation,
) -> Option<f64> {
    if options.ionosphere != RtkIonosphere::IonoFree {
        return None;
    }
    IonoFreeCombination::for_record(record, options, nav)
        .map(|combination| combination.cycle_length())
}

/// The start variance of the bias of the satellite of `record`: the square of `bias_std` times
/// [`bias_scale`]. The new bias test of the double differences compares a variance with this
/// value, as C does with `SQR(std[0])` (`src/rtkpos.c:920`, 1370-1371), so both places call
/// this function. Without the combination it is `bias_std * bias_std`, the C bits.
pub(super) fn bias_start_variance(
    record: &ObsRecord,
    options: &RtkOptions,
    nav: &Navigation,
) -> f64 {
    let std = options.bias_std * bias_scale(record, options, nav);
    std * std
}

/// The track of a satellite, made with the C counters of a new satellite when it is missing
/// ([`Tracks::track_mut`]). The outage counters run over the slots of the states (C 840-844,
/// `NF`).
pub(super) fn track_for<'a>(
    tracks: &'a mut Tracks,
    satellite: Satellite,
    options: &RtkOptions,
) -> &'a mut SatTrack {
    tracks.track_mut(
        satellite,
        state_frequencies(options),
        options.max_outage,
        options.min_lock,
    )
}

/// The index of a receiver in the arrays of [`SatTrack`]: C `rcv-1`.
pub(super) fn receiver_index(receiver: Receiver) -> usize {
    match receiver {
        Receiver::Rover => 0,
        Receiver::Base => 1,
    }
}

/// The shift of the saved LLI of a receiver in `slip`.
fn saved_lli_shift(receiver: Receiver) -> u32 {
    match receiver {
        Receiver::Rover => SAVED_LLI_SHIFT_ROVER,
        Receiver::Base => SAVED_LLI_SHIFT_BASE,
    }
}

/// The saved LLI of a receiver (2 bits). C: `getbitu(slip,0,2)` or `getbitu(slip,2,2)`,
/// `src/rtkpos.c:689-690`.
pub(super) fn saved_lli(slip: u8, receiver: Receiver) -> u8 {
    (slip >> saved_lli_shift(receiver)) & LLI_READ_MASK
}

/// Writes the LLI of a receiver into its 2 bits of `slip` and keeps the other bits. C:
/// `setbitu(slip,0,2,LLI)` or `setbitu(slip,2,2,LLI)`, `src/rtkpos.c:715-716`; `setbitu`
/// writes the low 2 bits of its data (`src/rtkcmn.c:869-876`).
pub(super) fn save_lli(slip: &mut u8, receiver: Receiver, lli: u8) {
    let shift = saved_lli_shift(receiver);
    *slip = (*slip & !(LLI_READ_MASK << shift)) | ((lli & LLI_READ_MASK) << shift);
}

/// Difference of two observations of the rover and the base; 0.0 when one is 0.0 or
/// missing. C: `sdobs`, `src/rtkpos.c:382-387` (rover minus base).
pub(super) fn single_difference(rover: Option<f64>, base: Option<f64>) -> f64 {
    let pi = rover.unwrap_or(0.0);
    let pj = base.unwrap_or(0.0);
    if pi == 0.0 || pj == 0.0 { 0.0 } else { pi - pj }
}

/// The carrier frequency (Hz) of the code of a slot of a record; `None` is the C value 0.0.
/// C: `sat2freq`, `src/rtkcmn.c:766-785`.
pub(super) fn slot_frequency(record: &ObsRecord, slot: usize, nav: &Navigation) -> Option<f64> {
    record.code[slot]?.carrier_frequency(
        record.satellite.system(),
        nav.glonass_channel(record.satellite),
    )
}

/// Detects a slip by a change of the code of a signal. C: `detslp_code`,
/// `src/rtkpos.c:655-673`. The first code of a slot is stored and gives no slip. It tests the
/// slots of [`slip_slots`]: with the ionosphere-free combination also its second slot (KD-RK5
/// of the module documentation of `rtklib2_core::rtk`).
pub(super) fn detect_code_change(
    track: &mut SatTrack,
    record: &ObsRecord,
    options: &RtkOptions,
    events: &mut Vec<RtkEvent>,
) {
    let rcv = receiver_index(record.receiver);
    for f in slip_slots(options, record.satellite.system()) {
        let Some(code) = record.code[f] else { continue }; // 660-661
        let ccode = track.code[f][rcv];
        if ccode != Some(code) {
            track.code[f][rcv] = Some(code);
            // 665-666: no slip and no message at the first code
            if let Some(from) = ccode {
                track.slip[f] |= LLI_SLIP;
                events.push(RtkEvent::SlipCodeChange {
                    satellite: record.satellite,
                    receiver: record.receiver,
                    frequency: f,
                    from,
                    to: code,
                });
            }
        }
    }
}

/// Detects a slip by the loss of lock indicator. C: `detslp_ll`, `src/rtkpos.c:675-722`.
/// `tt` is the time step of the epoch (C `rtk->tt`, 693): forward with `tt>=0`. It reads the
/// slots of [`slip_slots`]: with the ionosphere-free combination also its second slot (KD-RK5
/// of the module documentation of `rtklib2_core::rtk`).
pub(super) fn detect_loss_of_lock(
    track: &mut SatTrack,
    record: &ObsRecord,
    tt: f64,
    options: &RtkOptions,
    events: &mut Vec<RtkEvent>,
) {
    let receiver = record.receiver;
    let rcv = receiver_index(receiver);
    for f in slip_slots(options, record.satellite.system()) {
        let lli = record.lli[f] & LLI_READ_MASK; // known difference D14
        let no_phase = record.phase[f].unwrap_or(0.0) == 0.0;
        let same_time = track.phase_time[rcv][f].is_some_and(|pt| (record.time - pt).abs() < DTTOL);
        if (no_phase && lli == 0) || same_time {
            continue; // 684-687
        }
        // restore the previous LLI, 689-690
        let previous = saved_lli(track.slip[f], receiver);
        // detect a slip by the flag in the LLI, 693-706
        let mut slip;
        if tt >= 0.0 {
            if lli & LLI_SLIP != 0 {
                events.push(RtkEvent::SlipLossOfLock {
                    satellite: record.satellite,
                    receiver,
                    frequency: f,
                    lli,
                    backward: false,
                });
            }
            slip = lli;
        } else {
            if previous & LLI_SLIP != 0 {
                events.push(RtkEvent::SlipLossOfLock {
                    satellite: record.satellite,
                    receiver,
                    frequency: f,
                    lli: previous,
                    backward: true,
                });
            }
            slip = previous;
        }
        // detect a slip by the change of the half cycle flag, 707-713
        if (previous & LLI_HALFC != 0) != (lli & LLI_HALFC != 0) {
            events.push(RtkEvent::SlipHalfCycle {
                satellite: record.satellite,
                receiver,
                frequency: f,
                previous,
                current: lli,
            });
            slip |= LLI_SLIP;
        }
        // save the current LLI, 715-716
        save_lli(&mut track.slip[f], receiver, lli);
        // save the slip and the half cycle valid flag, 719-720
        track.slip[f] |= slip;
        track.half[f] = lli & LLI_HALFC == 0;
    }
}

/// The single difference of the geometry-free combination of the phase of the slot 0 and
/// the slot `k`, in m; 0.0 when a part is missing. C: `gfobs`, `src/rtkpos.c:389-399`.
fn geometry_free(rover: &ObsRecord, base: &ObsRecord, k: usize, nav: &Navigation) -> f64 {
    let l1 = single_difference(rover.phase[0], base.phase[0]);
    let l2 = single_difference(rover.phase[k], base.phase[k]);
    match (slot_frequency(rover, 0, nav), slot_frequency(rover, k, nav)) {
        (Some(freq1), Some(freq2)) if l1 != 0.0 && l2 != 0.0 => {
            // the C order: (L1*CLIGHT)/freq1 - (L2*CLIGHT)/freq2 (398)
            l1 * CLIGHT / freq1 - l2 * CLIGHT / freq2
        }
        _ => 0.0,
    }
}

/// Detects a slip by a jump of the geometry-free phase. C: `detslp_gf`,
/// `src/rtkpos.c:724-751`. The test is off without `slip_threshold_gf` or with 0. It pairs
/// the slot 0 with each other slot of [`slip_slots`]: with the ionosphere-free combination
/// also its second slot (KD-RK5 of the module documentation of `rtklib2_core::rtk`).
pub(super) fn detect_geometry_free(
    track: &mut SatTrack,
    rover: &ObsRecord,
    base: &ObsRecord,
    nav: &Navigation,
    options: &RtkOptions,
    events: &mut Vec<RtkEvent>,
) {
    let Some(threshold) = options.slip_threshold_gf.filter(|t| *t != 0.0) else {
        return; // 733
    };
    let system = rover.satellite.system();
    // 734-735: a slip is already set
    if slip_slots(options, system).any(|f| track.slip[f] & LLI_SLIP != 0) {
        return;
    }
    for k in slip_slots(options, system).filter(|k| *k > 0) {
        // 739: the single difference of the geometry-free phase
        let gf1 = geometry_free(rover, base, k, nav);
        if gf1 == 0.0 {
            continue;
        }
        // 741-742: the stored value is replaced
        let gf0 = core::mem::replace(&mut track.gf[k - 1], gf1);
        if gf0 != 0.0 && (gf1 - gf0).abs() > threshold {
            track.slip[0] |= LLI_SLIP;
            track.slip[k] |= LLI_SLIP;
            events.push(RtkEvent::SlipGeometryFree {
                satellite: rover.satellite,
                frequency: k,
                jump: gf0 - gf1,
            });
        }
    }
}

/// Detects a slip by the difference of the Doppler and the phase rate. C: `detslp_dop`,
/// `src/rtkpos.c:753-803`, for the records `obs[index[i]]` of one receiver. The test is off
/// without `slip_threshold_doppler` or with a value of 0 or less (762). It tests the slots of
/// [`slip_slots`]: with the ionosphere-free combination also its second slot (KD-RK5 of the
/// module documentation of `rtklib2_core::rtk`).
pub(super) fn detect_doppler(
    tracks: &mut Tracks,
    obs: &[ObsRecord],
    index: &[usize],
    options: &RtkOptions,
    events: &mut Vec<RtkEvent>,
) {
    let Some(threshold) = options.slip_threshold_doppler.filter(|t| *t > 0.0) else {
        return;
    };
    // dopdif and tt of C, declared at 759 and set to 0 at 770; a value 0.0 is "no value"
    let mut dopdif = alloc::vec![[0.0_f64; MAX_FREQUENCIES]; index.len()];
    let mut interval = alloc::vec![[0.0_f64; MAX_FREQUENCIES]; index.len()];
    let mut mean_dop = 0.0;
    let mut ndop = 0_u32;
    // the Doppler differences of all satellites and frequencies, 766-784
    for ((&ii, dif), tts) in index.iter().zip(&mut dopdif).zip(&mut interval) {
        let record = &obs[ii];
        let rcv = receiver_index(record.receiver);
        let Some(track) = tracks.get(record.satellite) else {
            continue; // no saved phase: C `ph` is 0.0
        };
        for f in slip_slots(options, record.satellite.system()) {
            let doppler = record.doppler[f].map_or(0.0, f64::from); // C `float`
            let phase = record.phase[f].unwrap_or(0.0);
            let saved_phase = track.phase[rcv][f];
            if phase == 0.0 || doppler == 0.0 || saved_phase == 0.0 {
                continue; // 771
            }
            // a saved phase has its time: C `pt`
            let Some(saved_time) = track.phase_time[rcv][f] else {
                continue;
            };
            tts[f] = record.time - saved_time;
            if tts[f].abs() < DTTOL {
                continue; // 772
            }
            // 775-777: the C order, (L-ph)/tt - (-D)
            let dph = (phase - saved_phase) / tts[f];
            let dpt = -doppler;
            dif[f] = dph - dpt;
            // 780-783: an outlier does not enter the mean
            if dif[f].abs() < DOPPLER_OUTLIER_FACTOR * threshold {
                mean_dop += dif[f];
                ndop += 1;
            }
        }
    }
    // 787-788: no mean
    if ndop == 0 {
        return;
    }
    mean_dop /= f64::from(ndop);
    // 791-802: a slip when the difference without the mean is above the threshold
    for ((&ii, dif), tts) in index.iter().zip(&dopdif).zip(&interval) {
        let record = &obs[ii];
        let track = track_for(tracks, record.satellite, options);
        for f in slip_slots(options, record.satellite.system()) {
            let d = dif[f];
            if d == 0.0 {
                continue; // 795
            }
            if (d - mean_dop).abs() > threshold {
                track.slip[f] |= LLI_SLIP;
                events.push(RtkEvent::SlipDoppler {
                    satellite: record.satellite,
                    receiver: record.receiver,
                    frequency: f,
                    difference: d - mean_dop,
                    offset: mean_dop,
                    interval: tts[f],
                });
            }
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
