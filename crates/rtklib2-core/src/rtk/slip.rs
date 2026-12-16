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
pub(super) mod tests {
    use super::*;
    use crate::consts::{FREQL1, FREQL2, FREQL5};
    use crate::sat::{Satellite, System};
    use crate::signal::Code;
    use crate::time::Time;

    // Expected values are worked out from the C formulas of `src/rtkpos.c` at the reference
    // commit; the lines are named at each test.

    fn gps(prn: u8) -> Satellite {
        Satellite::new(System::Gps, prn).unwrap()
    }

    fn at(tow: f64) -> Time {
        Time::from_gps_week(2000, tow).unwrap()
    }

    fn record(prn: u8, receiver: Receiver, tow: f64) -> ObsRecord {
        ObsRecord {
            satellite: gps(prn),
            receiver,
            time: at(tow),
            code: [None; MAX_FREQUENCIES],
            phase: [None; MAX_FREQUENCIES],
            pseudorange: [None; MAX_FREQUENCIES],
            doppler: [None; MAX_FREQUENCIES],
            snr: [None; MAX_FREQUENCIES],
            lli: [0; MAX_FREQUENCIES],
        }
    }

    fn new_tracks() -> Tracks {
        Tracks::new()
    }

    fn track_of(tracks: &mut Tracks, prn: u8) -> &mut SatTrack {
        tracks.track_mut(gps(prn), 2, 20, 0)
    }

    /// 668-669: the first code of a slot is stored without a slip or a message; a code that
    /// differs from the stored one gives a slip on that slot and one event; the rover and
    /// the base have their own stored codes (`code[f][rcv-1]`).
    #[test]
    fn a_code_change_gives_a_slip_and_the_first_code_gives_none() {
        let options = RtkOptions::default();
        let mut tracks = new_tracks();
        let track = track_of(&mut tracks, 5);
        let mut events = Vec::new();
        let mut rover = record(5, Receiver::Rover, 100.0);
        rover.code[1] = Some(Code::L2W);
        detect_code_change(track, &rover, &options, &mut events);
        assert_eq!(track.code[1][0], Some(Code::L2W));
        assert_eq!(track.code[1][1], None);
        assert_eq!((track.slip, events.len()), ([0; 4], 0));
        // the same code again: nothing
        detect_code_change(track, &rover, &options, &mut events);
        assert_eq!((track.slip, events.len()), ([0; 4], 0));
        // the base has its own first code: nothing
        let mut base = record(5, Receiver::Base, 100.0);
        base.code[1] = Some(Code::L2C);
        detect_code_change(track, &base, &options, &mut events);
        assert_eq!((track.slip, events.len()), ([0; 4], 0));
        // a new code of the rover
        rover.code[1] = Some(Code::L2C);
        detect_code_change(track, &rover, &options, &mut events);
        assert_eq!(track.slip, [0, LLI_SLIP, 0, 0]);
        assert_eq!(track.code[1][0], Some(Code::L2C));
        assert_eq!(
            events,
            [RtkEvent::SlipCodeChange {
                satellite: gps(5),
                receiver: Receiver::Rover,
                frequency: 1,
                from: Code::L2W,
                to: Code::L2C,
            }]
        );
    }

    /// 660-661: a slot without a code is skipped, also when the stored code is set.
    #[test]
    fn a_slot_without_a_code_is_skipped() {
        let options = RtkOptions::default();
        let mut tracks = new_tracks();
        let track = track_of(&mut tracks, 5);
        track.code[0][0] = Some(Code::L1C);
        let mut events = Vec::new();
        detect_code_change(
            track,
            &record(5, Receiver::Rover, 1.0),
            &options,
            &mut events,
        );
        assert_eq!(
            (track.code[0][0], track.slip, events.len()),
            (Some(Code::L1C), [0; 4], 0)
        );
    }

    /// 693-699, 715-720: forward (`tt>=0`) the LLI 1 of the observation gives an event and
    /// `slip=LLI`; the rover LLI is saved in the bits 7-6 (`getbitu(...,0,2)`), the base
    /// LLI in the bits 5-4 (`getbitu(...,2,2)`); `half` is valid without `LLI_HALFC`.
    #[test]
    fn a_forward_lli_slip_is_saved_in_the_high_bits() {
        let options = RtkOptions::default();
        let mut tracks = new_tracks();
        let track = track_of(&mut tracks, 7);
        let mut events = Vec::new();
        let mut rover = record(7, Receiver::Rover, 100.0);
        rover.phase[0] = Some(1000.5);
        rover.lli[0] = 1;
        detect_loss_of_lock(track, &rover, 30.0, &options, &mut events);
        // 0x41: slip bit 0 and the saved LLI 1 at bit 6
        assert_eq!(track.slip, [0x41, 0, 0, 0]);
        assert!(track.half[0]);
        assert_eq!(
            events,
            [RtkEvent::SlipLossOfLock {
                satellite: gps(7),
                receiver: Receiver::Rover,
                frequency: 0,
                lli: 1,
                backward: false,
            }]
        );
        let mut base = record(7, Receiver::Base, 100.0);
        base.phase[0] = Some(900.5);
        base.lli[0] = 1;
        detect_loss_of_lock(track, &base, 30.0, &options, &mut events);
        // the base LLI 1 is at bit 4; the rover bit 6 stays
        assert_eq!(track.slip[0], 0x41 | 0x10);
        assert_eq!(events.len(), 2);
    }

    /// 813-816, 689-690: `&=0xFC` clears only the bits 0-1; the saved LLI of the rover (bits
    /// 7-6) and of the base (bits 5-4) stay and are read back as the previous LLI.
    #[test]
    fn the_saved_lli_survives_the_clearing_of_the_slip_bits() {
        let mut slip = 0;
        save_lli(&mut slip, Receiver::Rover, 3);
        save_lli(&mut slip, Receiver::Base, 2);
        slip |= LLI_SLIP | LLI_HALFC;
        assert_eq!(slip, 0xC0 | 0x20 | 0x03);
        slip &= 0xFC;
        assert_eq!(slip, 0xE0);
        assert_eq!(saved_lli(slip, Receiver::Rover), 3);
        assert_eq!(saved_lli(slip, Receiver::Base), 2);
        // `setbitu` writes only its own two bits and replaces the old ones
        save_lli(&mut slip, Receiver::Rover, 1);
        assert_eq!(slip, 0x40 | 0x20);
        // only the low 2 bits of the data are written (`src/rtkcmn.c:869-876`)
        save_lli(&mut slip, Receiver::Base, 0xFD);
        assert_eq!(slip, 0x40 | 0x10);
    }

    /// 700-706 and 719: backward (`tt<0`) the previous (saved) LLI decides: an event with
    /// the saved LLI and `slip=LLI`; the observed LLI is saved instead.
    #[test]
    fn a_backward_run_uses_the_saved_lli() {
        let options = RtkOptions::default();
        let mut tracks = new_tracks();
        let track = track_of(&mut tracks, 7);
        track.slip[0] = 0x40; // the rover LLI 1 was saved
        let mut rover = record(7, Receiver::Rover, 100.0);
        rover.phase[0] = Some(1000.5);
        rover.lli[0] = 0; // no flag now: a forward run would give no slip
        let mut events = Vec::new();
        detect_loss_of_lock(track, &rover, -30.0, &options, &mut events);
        // the saved bits are replaced by the observed 0; `slip=LLI=1` is added
        assert_eq!(track.slip[0], 0x01);
        assert_eq!(
            events,
            [RtkEvent::SlipLossOfLock {
                satellite: gps(7),
                receiver: Receiver::Rover,
                frequency: 0,
                lli: 1,
                backward: true,
            }]
        );
        // `tt=0` is forward (693: `tt>=0.0`)
        let mut tracks = new_tracks();
        let track = track_of(&mut tracks, 7);
        track.slip[0] = 0x40;
        let mut events = Vec::new();
        detect_loss_of_lock(track, &rover, 0.0, &options, &mut events);
        assert_eq!((track.slip[0], events.len()), (0x00, 0));
    }

    /// 707-713: a change of bit 1 between the saved and the observed LLI gives
    /// `SlipHalfCycle` and `LLI_SLIP`, in both directions; `half` follows 720.
    #[test]
    fn a_change_of_the_half_cycle_bit_gives_a_slip() {
        let options = RtkOptions::default();
        let mut tracks = new_tracks();
        let track = track_of(&mut tracks, 9);
        let mut rover = record(9, Receiver::Rover, 100.0);
        rover.phase[0] = Some(1000.5);
        rover.lli[0] = 2;
        let mut events = Vec::new();
        detect_loss_of_lock(track, &rover, 30.0, &options, &mut events);
        // slip=LLI=2, then |1; the saved LLI 2 is at the bits 7-6 (0x80)
        assert_eq!(track.slip[0], 0x80 | 0x03);
        assert!(!track.half[0]);
        assert_eq!(
            events,
            [RtkEvent::SlipHalfCycle {
                satellite: gps(9),
                receiver: Receiver::Rover,
                frequency: 0,
                previous: 0,
                current: 2,
            }]
        );
        // the next epoch: the saved LLI 2 and the observed 0
        track.slip[0] &= 0xFC;
        rover.time = at(130.0);
        rover.lli[0] = 0;
        let mut events = Vec::new();
        detect_loss_of_lock(track, &rover, 30.0, &options, &mut events);
        assert_eq!(track.slip[0], 0x01);
        assert!(track.half[0]);
        assert_eq!(
            events,
            [RtkEvent::SlipHalfCycle {
                satellite: gps(9),
                receiver: Receiver::Rover,
                frequency: 0,
                previous: 2,
                current: 0,
            }]
        );
        // the same bit twice: no slip
        rover.time = at(160.0);
        rover.lli[0] = 2;
        track.slip[0] = 0x80;
        let mut events = Vec::new();
        detect_loss_of_lock(track, &rover, 30.0, &options, &mut events);
        assert_eq!((track.slip[0], events.len()), (0x80 | 0x02, 0));
    }

    /// 684-687: a record within `DTTOL` of the saved phase time, and a record without phase
    /// and LLI, change nothing; a record outside `DTTOL` is used.
    #[test]
    fn a_skipped_record_changes_nothing() {
        let options = RtkOptions::default();
        let mut tracks = new_tracks();
        let track = track_of(&mut tracks, 7);
        track.phase_time[0][0] = Some(at(100.0));
        track.slip[0] = 0x40;
        track.half[0] = false;
        let before = track.clone();
        let mut rover = record(7, Receiver::Rover, 100.01); // 0.01 s, below 0.025 s
        rover.phase[0] = Some(1.0);
        rover.lli[0] = 1;
        let mut events = Vec::new();
        detect_loss_of_lock(track, &rover, 0.01, &options, &mut events);
        assert_eq!((*track == before, events.len()), (true, 0));
        // no phase and no LLI
        let mut tracks = new_tracks();
        let track = track_of(&mut tracks, 7);
        track.half[0] = false;
        let before = track.clone();
        detect_loss_of_lock(
            track,
            &record(7, Receiver::Rover, 5.0),
            30.0,
            &options,
            &mut events,
        );
        assert_eq!((*track == before, events.len()), (true, 0));
        // 0.05 s is outside the tolerance
        let mut tracks = new_tracks();
        let track = track_of(&mut tracks, 7);
        track.phase_time[0][0] = Some(at(100.0));
        rover.time = at(100.05);
        detect_loss_of_lock(track, &rover, 0.05, &options, &mut events);
        assert_eq!((track.slip[0], events.len()), (0x41, 1));
    }

    /// An observation with an LLI but no phase is used (684: only `L==0 && LLI==0` skips).
    /// The bits above bit 1 are not read (known difference D14): with the LLI 0x81 (the
    /// slip bit and `LLI_HALFS`) C gives `slip=0x81` (698) and the message prints 81 (696),
    /// so the saved rover LLI is 2 bits at 7-6 (`setbitu` writes 01) and the OR of 719 puts
    /// 0x81 on top: 0xC1. The port reads `0x81&3=1`: the slip is 0x41 and the event has `lli` 1.
    #[test]
    fn an_lli_without_a_phase_is_used_and_only_two_bits_are_read() {
        let options = RtkOptions::default();
        let mut tracks = new_tracks();
        let track = track_of(&mut tracks, 7);
        let mut rover = record(7, Receiver::Rover, 100.0);
        rover.lli[0] = 0x81; // LLI_HALFS (0x80) and LLI_SLIP: only bit 0 is read
        let mut events = Vec::new();
        detect_loss_of_lock(track, &rover, 30.0, &options, &mut events);
        assert_eq!(track.slip[0], 0x41); // C: 0xC1
        assert_eq!(
            events,
            [RtkEvent::SlipLossOfLock {
                satellite: gps(7),
                receiver: Receiver::Rover,
                frequency: 0,
                lli: 1, // C prints 81
                backward: false,
            }]
        );
    }

    fn gf_records(rover_l: [f64; 2], base_l: [f64; 2]) -> (ObsRecord, ObsRecord) {
        let mut rover = record(3, Receiver::Rover, 100.0);
        let mut base = record(3, Receiver::Base, 100.0);
        rover.code[0] = Some(Code::L1C);
        rover.code[1] = Some(Code::L2W);
        rover.phase = [Some(rover_l[0]), Some(rover_l[1]), None, None];
        base.phase = [Some(base_l[0]), Some(base_l[1]), None, None];
        (rover, base)
    }

    /// The C value of `gfobs` (398) for the single differences `l1`, `l2` of GPS L1 and L2.
    fn gf_value(l1: f64, l2: f64) -> f64 {
        const FREQ1: f64 = 1.57542E9;
        const FREQ2: f64 = 1.2276E9;
        l1 * CLIGHT / FREQ1 - l2 * CLIGHT / FREQ2
    }

    /// 739-749: the first value is stored without a test; a jump above `thresslip` sets
    /// `LLI_SLIP` on the slot 0 and the slot k with one event (`dGF=gf0-gf1`); a jump equal
    /// to the threshold does not (`>`, 744); the stored value is replaced in both cases.
    #[test]
    fn a_geometry_free_jump_above_the_threshold_sets_both_slots() {
        let nav = Navigation::new(Vec::new(), None);
        let mut options = RtkOptions::default();
        let first = gf_records([1000.0, 800.0], [900.0, 700.0]);
        let gf0 = gf_value(1000.0 - 900.0, 800.0 - 700.0);
        let second = gf_records([1000.0, 800.5], [900.0, 700.0]);
        let gf1 = gf_value(1000.0 - 900.0, 800.5 - 700.0);
        let jump = (gf1 - gf0).abs();
        assert!(jump > 0.05);
        // exactly at the threshold: no slip
        options.slip_threshold_gf = Some(jump);
        let mut tracks = new_tracks();
        let track = track_of(&mut tracks, 3);
        let mut events = Vec::new();
        detect_geometry_free(track, &first.0, &first.1, &nav, &options, &mut events);
        assert_eq!((track.gf[0], track.slip, events.len()), (gf0, [0; 4], 0));
        detect_geometry_free(track, &second.0, &second.1, &nav, &options, &mut events);
        assert_eq!((track.gf[0], track.slip, events.len()), (gf1, [0; 4], 0));
        // just below the jump: a slip
        options.slip_threshold_gf = Some(jump.next_down());
        let mut tracks = new_tracks();
        let track = track_of(&mut tracks, 3);
        detect_geometry_free(track, &first.0, &first.1, &nav, &options, &mut events);
        detect_geometry_free(track, &second.0, &second.1, &nav, &options, &mut events);
        assert_eq!(track.slip, [LLI_SLIP, LLI_SLIP, 0, 0]);
        assert_eq!(track.gf[0], gf1);
        assert_eq!(
            events,
            [RtkEvent::SlipGeometryFree {
                satellite: gps(3),
                frequency: 1,
                jump: gf0 - gf1
            }]
        );
    }

    /// 733-735, 739: the test is off without a threshold and with 0 (`thresslip==0`); it
    /// returns when a slip is set on any slot, without storing; a part that is missing gives
    /// no value and keeps the stored one.
    #[test]
    fn the_geometry_free_test_has_its_off_cases() {
        let nav = Navigation::new(Vec::new(), None);
        let (rover, base) = gf_records([1000.0, 800.0], [900.0, 700.0]);
        for threshold in [None, Some(0.0)] {
            let options = RtkOptions {
                slip_threshold_gf: threshold,
                ..RtkOptions::default()
            };
            let mut tracks = new_tracks();
            let track = track_of(&mut tracks, 3);
            let mut events = Vec::new();
            detect_geometry_free(track, &rover, &base, &nav, &options, &mut events);
            assert_eq!((track.gf[0], events.len()), (0.0, 0));
        }
        let options = RtkOptions::default();
        // a slip on the slot 1 (not 0) is also seen
        let mut tracks = new_tracks();
        let track = track_of(&mut tracks, 3);
        track.slip[1] = LLI_SLIP;
        let mut events = Vec::new();
        detect_geometry_free(track, &rover, &base, &nav, &options, &mut events);
        assert_eq!(track.gf[0], 0.0);
        // a missing phase of the base gives no value: the stored value stays
        let mut tracks = new_tracks();
        let track = track_of(&mut tracks, 3);
        track.gf[0] = 5.0;
        let mut base_missing = base.clone();
        base_missing.phase[1] = None;
        detect_geometry_free(track, &rover, &base_missing, &nav, &options, &mut events);
        assert_eq!((track.gf[0], track.slip, events.len()), (5.0, [0; 4], 0));
        // a slot without a code gives no frequency
        let mut no_code = rover.clone();
        no_code.code[1] = None;
        detect_geometry_free(track, &no_code, &base, &nav, &options, &mut events);
        assert_eq!((track.gf[0], events.len()), (5.0, 0));
    }

    /// A tracks set with five satellites that have a saved phase of 1000.0 cycles at the
    /// tow 100.0; the rover epoch is 1.0 s later.
    fn doppler_setup() -> (Tracks, Vec<ObsRecord>) {
        let mut tracks = new_tracks();
        let mut obs = Vec::new();
        for prn in 1..=5 {
            let track = track_of(&mut tracks, prn);
            track.phase[0][0] = 1000.0;
            track.phase_time[0][0] = Some(at(100.0));
            obs.push(record(prn, Receiver::Rover, 101.0));
        }
        (tracks, obs)
    }

    fn set_doppler(record: &mut ObsRecord, rate: f64, doppler: f32) {
        record.phase[0] = Some(1000.0 + rate);
        record.doppler[0] = Some(doppler);
    }

    /// 775-800: `dopdif=(L-ph)/tt-(-D)`; a value of at least `3*thresdop` does not enter
    /// the mean (780, `<`); only a satellite with `|dopdif-mean|>thresdop` gets a slip.
    /// With `thresdop=1` and D=-3, the phase rates 3.5, 3.5, 5.5, 103 and 6 cycles/s give
    /// 0.5, 0.5, 2.5, 100 and 3.0; the last two are not below 3 and stay out of the mean
    /// (0.5+0.5+2.5)/3. The satellites 3, 4 and 5 are more than 1 away from the mean.
    #[test]
    fn the_doppler_test_sets_only_the_satellite_with_a_jump() {
        let options = RtkOptions {
            slip_threshold_doppler: Some(1.0),
            ..RtkOptions::default()
        };
        let (mut tracks, mut obs) = doppler_setup();
        for (record, rate) in obs.iter_mut().zip([3.5, 3.5, 5.5, 103.0, 6.0]) {
            set_doppler(record, rate, -3.0);
        }
        let mean = (0.5 + 0.5 + 2.5) / 3.0;
        let mut events = Vec::new();
        detect_doppler(&mut tracks, &obs, &[0, 1, 2, 3, 4], &options, &mut events);
        let slips: Vec<[u8; 4]> = (1..=5).map(|p| track_of(&mut tracks, p).slip).collect();
        assert_eq!(
            slips,
            [[0; 4], [0; 4], [1, 0, 0, 0], [1, 0, 0, 0], [1, 0, 0, 0]]
        );
        let expected = |prn, dif: f64| RtkEvent::SlipDoppler {
            satellite: gps(prn),
            receiver: Receiver::Rover,
            frequency: 0,
            difference: dif - mean,
            offset: mean,
            interval: 1.0,
        };
        assert_eq!(
            events,
            [expected(3, 2.5), expected(4, 100.0), expected(5, 3.0)]
        );
        // only the three values below 3 give the mean: a mean of all five would differ
        assert_ne!(mean, (0.5 + 0.5 + 2.5 + 100.0 + 3.0) / 5.0);
    }

    /// One satellite with a jump among three that agree: only it has a slip.
    #[test]
    fn the_doppler_test_flags_one_of_three() {
        let options = RtkOptions {
            slip_threshold_doppler: Some(1.0),
            ..RtkOptions::default()
        };
        let (mut tracks, mut obs) = doppler_setup();
        for (record, rate) in obs.iter_mut().zip([3.5, 3.5, 5.5]) {
            set_doppler(record, rate, -3.0);
        }
        let mut events = Vec::new();
        detect_doppler(&mut tracks, &obs, &[0, 1, 2], &options, &mut events);
        let slips: Vec<u8> = (1..=3).map(|p| track_of(&mut tracks, p).slip[0]).collect();
        assert_eq!(slips, [0, 0, 1]);
        assert_eq!(events.len(), 1);
    }

    /// 776: the Doppler `D` is a C `float` (`src/rtklib.h:596`) and enters as `-D` in `dpt`:
    /// the values 0.1 and 0.5 of `f32` give the differences 0.1f32, 0.1f32 and 0.5, and the
    /// mean is not the mean of the `f64` 0.1.
    #[test]
    fn the_doppler_enters_as_a_float() {
        let options = RtkOptions {
            slip_threshold_doppler: Some(0.2),
            ..RtkOptions::default()
        };
        let (mut tracks, mut obs) = doppler_setup();
        set_doppler(&mut obs[0], 0.0, 0.1);
        set_doppler(&mut obs[1], 0.0, 0.1);
        set_doppler(&mut obs[2], 0.0, 0.5);
        let a = f64::from(0.1_f32);
        assert_ne!(a, 0.1);
        let mean = (a + a + 0.5) / 3.0;
        assert_ne!(mean, (0.1 + 0.1 + 0.5) / 3.0);
        let mut events = Vec::new();
        detect_doppler(&mut tracks, &obs, &[0, 1, 2], &options, &mut events);
        // dopdif = (L-ph)/tt - (-D) = D; the satellite 3 is 0.2667 from the mean
        assert_eq!(
            events,
            [RtkEvent::SlipDoppler {
                satellite: gps(3),
                receiver: Receiver::Rover,
                frequency: 0,
                difference: 0.5 - mean,
                offset: mean,
                interval: 1.0,
            }]
        );
    }

    /// 771-772, 775-800 for the base (`rcv=2`): the base uses `ph[1]` and `pt[1]`. The saved
    /// phase and time of the rover are made wrong on purpose (5000 cycles at 50 s): with
    /// them every base record would be a jump. The base records have the rates 3.5, 3.5,
    /// 5.5 and D=-3, so only the third is more than 1 from the mean; the event has the
    /// receiver `Base`.
    #[test]
    fn the_doppler_test_of_the_base_reads_the_saved_phase_of_the_base() {
        let options = RtkOptions {
            slip_threshold_doppler: Some(1.0),
            ..RtkOptions::default()
        };
        let mut tracks = new_tracks();
        let mut obs = Vec::new();
        for prn in 1..=3 {
            let track = track_of(&mut tracks, prn);
            track.phase[0][0] = 5000.0;
            track.phase_time[0][0] = Some(at(50.0));
            track.phase[1][0] = 1000.0;
            track.phase_time[1][0] = Some(at(100.0));
            obs.push(record(prn, Receiver::Base, 101.0));
        }
        for (record, rate) in obs.iter_mut().zip([3.5, 3.5, 5.5]) {
            set_doppler(record, rate, -3.0);
        }
        let mean = (0.5 + 0.5 + 2.5) / 3.0;
        let mut events = Vec::new();
        detect_doppler(&mut tracks, &obs, &[0, 1, 2], &options, &mut events);
        assert_eq!(
            events,
            [RtkEvent::SlipDoppler {
                satellite: gps(3),
                receiver: Receiver::Base,
                frequency: 0,
                difference: 2.5 - mean,
                offset: mean,
                interval: 1.0,
            }]
        );
        let slips: Vec<u8> = (1..=3).map(|p| track_of(&mut tracks, p).slip[0]).collect();
        assert_eq!(slips, [0, 0, 1]);
    }

    /// 684-687 for the base: the skip reads `pt[1]`. The base time of the saved phase is 0.01 s
    /// before the record, the rover time is 100.01 s before: the base record is skipped. A rover
    /// field in the code would not skip it and give a slip.
    #[test]
    fn the_time_skip_of_the_loss_of_lock_test_reads_the_base_time() {
        let options = RtkOptions::default();
        let mut tracks = new_tracks();
        let track = track_of(&mut tracks, 7);
        track.phase_time[0][0] = Some(at(0.0));
        track.phase_time[1][0] = Some(at(100.0));
        let mut base = record(7, Receiver::Base, 100.01);
        base.phase[0] = Some(1.0);
        base.lli[0] = 1;
        let before = track.clone();
        let mut events = Vec::new();
        detect_loss_of_lock(track, &base, 0.01, &options, &mut events);
        assert_eq!((*track == before, events.len()), (true, 0));
    }

    /// 684-687 for the base, the other way: the rover time is 0.01 s before the record, the
    /// base time is 100.01 s before: the base record is not skipped; its LLI is saved in the base
    /// field (bits 5-4).
    #[test]
    fn a_rover_time_within_the_tolerance_does_not_skip_a_base_record() {
        let options = RtkOptions::default();
        let mut tracks = new_tracks();
        let track = track_of(&mut tracks, 7);
        track.phase_time[0][0] = Some(at(100.0));
        track.phase_time[1][0] = Some(at(0.0));
        let mut base = record(7, Receiver::Base, 100.01);
        base.phase[0] = Some(1.0);
        base.lli[0] = 1;
        let mut events = Vec::new();
        detect_loss_of_lock(track, &base, 100.01, &options, &mut events);
        assert_eq!((track.slip[0], events.len()), (0x11, 1));
    }

    /// 762, 771-772, 787: the test is off without a threshold and with 0 or less; a record
    /// without phase or Doppler, with a saved phase of 0, or within `DTTOL` gives no value
    /// and no slip. The satellite 5 agrees with its own mean (dopdif 0.5), so a mean
    /// exists; if a skip were missing, its record would be flagged (an outlier is flagged
    /// too, 796).
    #[test]
    fn the_doppler_test_has_its_off_and_skip_cases() {
        for threshold in [None, Some(0.0)] {
            let options = RtkOptions {
                slip_threshold_doppler: threshold,
                ..RtkOptions::default()
            };
            let (mut tracks, mut obs) = doppler_setup();
            set_doppler(&mut obs[0], 5.0, -3.0);
            set_doppler(&mut obs[1], 9.0, -3.0);
            let mut events = Vec::new();
            detect_doppler(&mut tracks, &obs, &[0, 1], &options, &mut events);
            assert_eq!(events.len(), 0);
        }
        let options = RtkOptions {
            slip_threshold_doppler: Some(1.0),
            ..RtkOptions::default()
        };
        let (mut tracks, mut obs) = doppler_setup();
        obs[0].phase[0] = Some(1005.0); // no Doppler
        obs[1].doppler[0] = Some(-3.0); // no phase
        set_doppler(&mut obs[2], 50.0, -3.0);
        track_of(&mut tracks, 3).phase[0][0] = 0.0; // saved phase 0
        set_doppler(&mut obs[3], 50.0, -3.0);
        obs[3].time = at(100.01); // within DTTOL
        set_doppler(&mut obs[4], 3.5, -3.0); // dopdif 0.5: the only value, the mean is 0.5
        let mut events = Vec::new();
        detect_doppler(&mut tracks, &obs, &[0, 1, 2, 3, 4], &options, &mut events);
        assert_eq!(events.len(), 0);
        for prn in 1..=5 {
            assert_eq!(track_of(&mut tracks, prn).slip, [0; 4]);
        }
    }

    /// The C formulas of the ionosphere-free combination, written once for the tests of this
    /// module, of `residuals.rs` and of `update.rs`: `C1`, `C2` (`src/rtkpos.c:978-979`) and
    /// the sum of the phases in cycles (983) or of the values in m (986).
    pub(crate) fn c_iono_free(freq1: f64, freq2: f64, (a, b): (f64, f64), cycles: bool) -> f64 {
        let c1 = freq1 * freq1 / (freq1 * freq1 - freq2 * freq2); // 978
        let c2 = -(freq2 * freq2) / (freq1 * freq1 - freq2 * freq2); // 979
        if cycles {
            c1 * a * CLIGHT / freq1 + c2 * b * CLIGHT / freq2 // 983
        } else {
            c1 * a + c2 * b // 986
        }
    }

    /// The length of one cycle of the combination of two carriers (m) in the closed form of
    /// the standard deviation of the sum of two independent cycle errors: `CLIGHT *
    /// sqrt(f1^2 + f2^2) / (f1^2 - f2^2)`; written once for the tests of this module.
    pub(crate) fn c_cycle_length(freq1: f64, freq2: f64) -> f64 {
        let (a, b) = (freq1 * freq1, freq2 * freq2);
        CLIGHT * sqrt(a + b) / (a - b)
    }

    /// Known difference KD-RK16 of the module documentation of `rtklib2_core::rtk`: the
    /// length of one cycle of the combination. Carrier frequencies of IS-GPS-200 (L1 1575.42
    /// MHz, L2 1227.60 MHz), IS-GPS-705 (L5 1176.45 MHz) and the GLONASS ICD (G1 1602 MHz and
    /// G2 1246 MHz, channel 0); the values are 0.614143, 0.536887 and 0.600098 m at 6
    /// decimals, and the closed form of the test agrees within a relative 1e-12.
    #[test]
    fn the_cycle_length_of_the_combination() {
        let cases = [
            (FREQL1, FREQL2, 0.614143),
            (FREQL1, FREQL5, 0.536887),
            (1602.0e6, 1246.0e6, 0.600098),
        ];
        for (freq1, freq2, rounded) in cases {
            let length = IonoFreeCombination::new(1, freq1, freq2).cycle_length();
            let wanted = c_cycle_length(freq1, freq2);
            assert!((length - wanted).abs() <= 1e-12 * wanted, "{freq1} {freq2}");
            assert!((length - rounded).abs() < 5e-7, "{freq1} {freq2}");
        }
    }

    fn with_ionosphere(ionosphere: RtkIonosphere, frequencies: usize) -> RtkOptions {
        RtkOptions {
            ionosphere,
            frequencies,
            ..RtkOptions::default()
        }
    }

    /// C 79: `NF` is 1 with the ionosphere-free combination and `opt.nf` else.
    #[test]
    fn state_frequencies_is_one_with_the_ionosphere_free_combination() {
        for frequencies in 1..=3 {
            let free = with_ionosphere(RtkIonosphere::IonoFree, frequencies);
            assert_eq!(state_frequencies(&free), 1);
            for other in [RtkIonosphere::Off, RtkIonosphere::Estimate] {
                let options = with_ionosphere(other, frequencies);
                assert_eq!(state_frequencies(&options), frequencies);
            }
        }
        let many = with_ionosphere(RtkIonosphere::Off, 5);
        assert_eq!(state_frequencies(&many), MAX_FREQUENCIES);
    }

    /// `seliflc` (`src/rtkcmn.c:3768`): slot 1 with 2 frequencies and for GLONASS, else
    /// slot 2.
    #[test]
    fn iono_free_slot_follows_seliflc() {
        let cases = [
            (2, System::Gps, 1),
            (1, System::Gps, 2),
            (3, System::Gps, 2),
            (3, System::Galileo, 2),
            (3, System::BeiDou, 2),
            (2, System::Qzss, 1),
            (3, System::Qzss, 2),
            (1, System::Glonass, 1),
            (2, System::Glonass, 1),
            (3, System::Glonass, 1),
        ];
        for (frequencies, system, slot) in cases {
            assert_eq!(iono_free_slot(frequencies, system), slot, "{system:?}");
        }
    }

    /// `combine` and `combine_cycles` equal the C formulas of `c_iono_free` for L1/L2 and
    /// L1/L5. Independent check, the first order ionosphere delay cancels: a delay of 5 m on
    /// L1 is `5*gamma` m on L2 with `gamma=(f1/f2)^2`, and the combination equals the
    /// geometric range, also in the form `(p2-gamma*p1)/(1-gamma)` of IS-GPS-200 (the section
    /// number 20.3.3.3.3.3 is from memory: unverified).
    #[test]
    fn the_iono_free_combination_follows_the_c_formulas() {
        for (slot, freq2) in [(1, FREQL2), (2, FREQL5)] {
            let combination = IonoFreeCombination::new(slot, FREQL1, freq2);
            let (a, b) = (1.0e8 + 0.25, 7.0e7 - 0.125);
            assert_eq!(
                combination.combine(a, b),
                c_iono_free(FREQL1, freq2, (a, b), false)
            );
            assert_eq!(
                combination.combine_cycles(a, b),
                c_iono_free(FREQL1, freq2, (a, b), true)
            );
            assert_eq!(combination.slot(), slot);
            let gamma = (FREQL1 / freq2) * (FREQL1 / freq2);
            let (p1, p2) = (2.0e7 + 5.0, 2.0e7 + 5.0 * gamma);
            assert!((combination.combine(p1, p2) - 2.0e7).abs() < 1e-6);
            assert!((combination.combine(p1, p2) - (p2 - gamma * p1) / (1.0 - gamma)).abs() < 1e-6);
        }
        let equal = IonoFreeCombination::new(1, FREQL1, FREQL1);
        assert!(!equal.c1.is_finite() && !equal.c2.is_finite());
        assert!(!equal.combine(1.0, 2.0).is_finite());
    }

    /// The variance factor of the combination is the sum of the squared coefficients, the
    /// variance of a combination of two measurements with equal independent variance. The
    /// expected value is worked out in the test from the carrier frequencies of the interface
    /// documents, `(f1^4+f2^4)/(f1^2-f2^2)^2`: GPS L1 1575.42 MHz and L2 1227.60 MHz
    /// (IS-GPS-200), L5 1176.45 MHz (IS-GPS-705), GLONASS G1 1602 MHz and G2 1246 MHz at
    /// channel 0 (GLONASS ICD). Values at 4 decimals: 8.8700, 6.6995 and 8.7520.
    #[test]
    fn the_variance_factor_is_the_sum_of_the_squared_coefficients() {
        let cases = [
            (1575.42e6, 1227.60e6, 8.8700),
            (1575.42e6, 1176.45e6, 6.6995),
            (1602.0e6, 1246.0e6, 8.7520),
        ];
        for (freq1, freq2, printed) in cases {
            let (a, b) = (freq1 * freq1, freq2 * freq2);
            let expected = (a * a + b * b) / ((a - b) * (a - b));
            let factor = IonoFreeCombination::new(1, freq1, freq2).variance_factor();
            assert!((factor - expected).abs() <= 1e-12 * expected);
            assert!((factor - printed).abs() < 5e-5, "{factor} {printed}");
        }
    }

    /// C 840-844: a track made after 3 calls has the outage counter 3 over the `NF` slots
    /// only: slot 0 with the ionosphere-free combination, slots 0 and 1 without it.
    #[test]
    fn track_for_counts_the_outage_of_the_state_frequencies() {
        for (ionosphere, outage) in [
            (RtkIonosphere::IonoFree, [3, 0, 0, 0]),
            (RtkIonosphere::Off, [3, 3, 0, 0]),
        ] {
            let options = with_ionosphere(ionosphere, 2);
            let mut tracks = new_tracks();
            for _ in 0..3 {
                tracks.add_call();
            }
            assert_eq!(track_for(&mut tracks, gps(5), &options).outage, outage);
        }
    }

    /// The slots of the slip tests: the loops of C run over `opt.nf` (`src/rtkpos.c:659`, 682,
    /// 734-737, 769, 815), and `seliflc` (`src/rtkcmn.c:3768`) gives the second slot of the
    /// combination: slot 1 with 2 frequencies and for GLONASS, else slot 2. Only with the
    /// combination and a second slot above the used ones is there an extra slot.
    #[test]
    fn slip_slots_follow_the_frequencies_and_seliflc() {
        let cases = [
            (RtkIonosphere::IonoFree, 1, System::Gps, vec![0, 2]),
            (RtkIonosphere::IonoFree, 1, System::Galileo, vec![0, 2]),
            (RtkIonosphere::IonoFree, 1, System::Glonass, vec![0, 1]),
            (RtkIonosphere::IonoFree, 2, System::Gps, vec![0, 1]),
            (RtkIonosphere::IonoFree, 3, System::Gps, vec![0, 1, 2]),
            (RtkIonosphere::Off, 2, System::Gps, vec![0, 1]),
            (RtkIonosphere::Off, 1, System::Gps, vec![0]),
            (RtkIonosphere::Estimate, 1, System::Gps, vec![0]),
        ];
        for (ionosphere, frequencies, system, slots) in cases {
            let options = with_ionosphere(ionosphere, frequencies);
            let found: Vec<usize> = slip_slots(&options, system).collect();
            assert_eq!(found, slots, "{ionosphere:?} {frequencies} {system:?}");
        }
    }

    /// 693-698, 715-720 on the slot of the combination: with one frequency and the
    /// ionosphere-free combination the second slot of GPS is slot 2 (`seliflc`, 3768). The
    /// LLI 1 of slot 2 gives the slip bit and the saved LLI 1 at bit 6 (0x41), and one event
    /// with the frequency 2; slot 0 stays.
    #[test]
    fn with_one_frequency_and_the_combination_a_lost_lock_on_slot_2_is_found() {
        let options = with_ionosphere(RtkIonosphere::IonoFree, 1);
        let mut tracks = new_tracks();
        let track = track_of(&mut tracks, 7);
        let mut rover = record(7, Receiver::Rover, 100.0);
        rover.phase[0] = Some(1000.5);
        rover.phase[2] = Some(800.5);
        rover.lli[2] = 1;
        let mut events = Vec::new();
        detect_loss_of_lock(track, &rover, 30.0, &options, &mut events);
        assert_eq!(track.slip, [0, 0, 0x41, 0]);
        assert_eq!(
            events,
            [RtkEvent::SlipLossOfLock {
                satellite: gps(7),
                receiver: Receiver::Rover,
                frequency: 2,
                lli: 1,
                backward: false,
            }]
        );
    }

    /// 739-749 on the slot of the combination, GPS L1 and L5 with one frequency. The single
    /// differences are 100.0 and 100.0 cycles at the first epoch and 100.0 and 100.5 at the
    /// second: the geometry-free value `L1*CLIGHT/f1 - L5*CLIGHT/f5` (398) moves by
    /// `0.5*CLIGHT/f5`, which is 0.12741 m, above the threshold 0.05 m. The first call stores
    /// the value (no slip); the second sets the slip on the slots 0 and 2 with one event of
    /// the frequency 2 and the jump `gf0-gf1`. A slip already set on slot 2 stops a third
    /// call (734-735).
    #[test]
    fn with_one_frequency_and_the_combination_a_geometry_free_jump_on_slot_2_is_found() {
        let nav = Navigation::new(Vec::new(), None);
        let mut options = with_ionosphere(RtkIonosphere::IonoFree, 1);
        options.slip_threshold_gf = Some(0.05);
        let epoch = |l5: f64| {
            let mut rover = record(3, Receiver::Rover, 100.0);
            let mut base = record(3, Receiver::Base, 100.0);
            rover.code[0] = Some(Code::L1C);
            rover.code[2] = Some(Code::L5Q);
            rover.phase = [Some(1000.0), None, Some(800.0 + l5), None];
            base.phase = [Some(900.0), None, Some(700.0), None];
            (rover, base)
        };
        let gf = |l5: f64| 100.0 * CLIGHT / FREQL1 - l5 * CLIGHT / FREQL5;
        let (gf0, gf1) = (gf(100.0), gf(100.5));
        assert!(((gf0 - gf1).abs() - 0.12741).abs() < 1e-5);
        let mut tracks = new_tracks();
        let track = track_of(&mut tracks, 3);
        let mut events = Vec::new();
        let (rover, base) = epoch(0.0);
        detect_geometry_free(track, &rover, &base, &nav, &options, &mut events);
        assert_eq!((track.gf[1], track.slip, events.len()), (gf0, [0; 4], 0));
        let (rover, base) = epoch(0.5);
        detect_geometry_free(track, &rover, &base, &nav, &options, &mut events);
        assert_eq!(track.slip, [LLI_SLIP, 0, LLI_SLIP, 0]);
        assert_eq!(track.gf[1], gf1);
        assert_eq!(
            events,
            [RtkEvent::SlipGeometryFree {
                satellite: gps(3),
                frequency: 2,
                jump: gf0 - gf1
            }]
        );
        // 734-735: a slip already set on slot 2 stops the test; the jump to 101.0 is not seen
        track.slip = [0, 0, LLI_SLIP, 0];
        let (rover, base) = epoch(1.0);
        detect_geometry_free(track, &rover, &base, &nav, &options, &mut events);
        assert_eq!((track.gf[1], events.len()), (gf1, 1));
    }

    /// 2214-2218: the phase and its time of the record are saved in the slots that the slip
    /// tests read. With the combination and 2 frequencies, slots 0 and 1 (C saves slot 0
    /// only, `NF` is 1); with the combination and 1 frequency, slots 0 and 2; without it, the
    /// used slots, as C (1, 3 and 4 frequencies). A phase of 0.0 is not saved (2215).
    #[test]
    fn with_the_combination_the_phase_of_slot_1_is_saved() {
        let mut rover = record(7, Receiver::Rover, 100.0);
        rover.phase = [Some(1000.5), Some(800.5), Some(600.5), Some(0.0)];
        let cases = [
            (RtkIonosphere::IonoFree, 2, [true, true, false, false]),
            (RtkIonosphere::Off, 1, [true, false, false, false]),
            (RtkIonosphere::IonoFree, 1, [true, false, true, false]),
            (RtkIonosphere::Off, 3, [true, true, true, false]),
            (RtkIonosphere::Off, 4, [true, true, true, false]),
        ];
        for (ionosphere, frequencies, saved) in cases {
            let options = with_ionosphere(ionosphere, frequencies);
            let mut tracks = new_tracks();
            save_phases(&mut tracks, core::slice::from_ref(&rover), &options);
            let track = track_of(&mut tracks, 7);
            for (f, expected) in saved.into_iter().enumerate() {
                let (phase, time) = (track.phase[0][f], track.phase_time[0][f]);
                let want = (rover.phase[f].unwrap(), Some(at(100.0)));
                let got = if expected { want } else { (0.0, None) };
                assert_eq!((phase, time), got, "{ionosphere:?} {frequencies} slot {f}");
            }
            // the base arrays are not written by a record of the rover
            assert_eq!(track.phase_time[1], [None; MAX_FREQUENCIES]);
        }
    }

    /// 684-685: a record at the saved time of its slot is skipped. With 2 frequencies and the
    /// combination, a base record with the LLI 1 on slot 1 gives the slip once: after
    /// `save_phases` the second read of the same record (a base epoch that pairs with another
    /// rover epoch) is skipped, and the slip bits of the first read stay as saved.
    #[test]
    fn a_repeated_base_epoch_reads_its_lost_lock_once() {
        let options = with_ionosphere(RtkIonosphere::IonoFree, 2);
        let mut tracks = new_tracks();
        let mut base = record(7, Receiver::Base, 100.0);
        base.phase = [Some(900.5), Some(700.5), None, None];
        base.lli[1] = 1;
        let mut events = Vec::new();
        detect_loss_of_lock(track_of(&mut tracks, 7), &base, 30.0, &options, &mut events);
        // the slip bit and the base LLI 1 saved at bit 4
        assert_eq!(track_of(&mut tracks, 7).slip, [0, 0x11, 0, 0]);
        assert_eq!(events.len(), 1);
        save_phases(&mut tracks, core::slice::from_ref(&base), &options);
        // the clear of `udbias` (815) before the next rover epoch
        track_of(&mut tracks, 7).slip[1] &= 0xFC;
        detect_loss_of_lock(track_of(&mut tracks, 7), &base, 30.0, &options, &mut events);
        assert_eq!(track_of(&mut tracks, 7).slip, [0, 0x10, 0, 0]);
        assert_eq!(events.len(), 1);
    }

    /// 659-669 on the slot of the combination, one frequency: slot 2 of GPS stores its
    /// first code without a slip; a new code gives the slip on slot 2 and one event of the
    /// frequency 2. C reads slot 0 only.
    #[test]
    fn with_one_frequency_and_the_combination_a_code_change_on_slot_2_is_found() {
        let options = with_ionosphere(RtkIonosphere::IonoFree, 1);
        let mut tracks = new_tracks();
        let track = track_of(&mut tracks, 6);
        let mut rover = record(6, Receiver::Rover, 100.0);
        rover.code[2] = Some(Code::L5Q);
        let mut events = Vec::new();
        detect_code_change(track, &rover, &options, &mut events);
        assert_eq!(
            (track.code[2][0], track.slip, events.len()),
            (Some(Code::L5Q), [0; 4], 0)
        );
        rover.code[2] = Some(Code::L5X);
        detect_code_change(track, &rover, &options, &mut events);
        assert_eq!(track.slip, [0, 0, LLI_SLIP, 0]);
        assert_eq!(
            events,
            [RtkEvent::SlipCodeChange {
                satellite: gps(6),
                receiver: Receiver::Rover,
                frequency: 2,
                from: Code::L5Q,
                to: Code::L5X,
            }]
        );
    }

    /// 769-799 on the slot of the combination, one frequency, `thresdop` 1. Saved phases
    /// 1000.0 (slot 0) and 800.0 (slot 2) at the tow 100.0; at 101.0 the phases 1010.5 and
    /// 809.0 with the Dopplers -10 and -4 give `dopdif` 0.5 and 5.0. 5.0 is not below 3, so
    /// the mean is 0.5 (780); slot 2 is 4.5 from it: one slip and one event of the
    /// frequency 2. C reads slot 0 only and finds no slip.
    #[test]
    fn with_one_frequency_and_the_combination_the_doppler_test_reads_slot_2() {
        let mut options = with_ionosphere(RtkIonosphere::IonoFree, 1);
        options.slip_threshold_doppler = Some(1.0);
        let mut tracks = new_tracks();
        let track = track_of(&mut tracks, 4);
        for (f, phase) in [(0, 1000.0), (2, 800.0)] {
            track.phase[0][f] = phase;
            track.phase_time[0][f] = Some(at(100.0));
        }
        let mut rover = record(4, Receiver::Rover, 101.0);
        rover.phase[0] = Some(1010.5);
        rover.doppler[0] = Some(-10.0);
        rover.phase[2] = Some(809.0);
        rover.doppler[2] = Some(-4.0);
        let mut events = Vec::new();
        detect_doppler(&mut tracks, &[rover], &[0], &options, &mut events);
        assert_eq!(track_of(&mut tracks, 4).slip, [0, 0, LLI_SLIP, 0]);
        assert_eq!(
            events,
            [RtkEvent::SlipDoppler {
                satellite: gps(4),
                receiver: Receiver::Rover,
                frequency: 2,
                difference: 4.5,
                offset: 0.5,
                interval: 1.0,
            }]
        );
    }
}
