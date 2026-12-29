// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The cycle slip tests and the time update of the phase biases of the PPP engine.

use super::corrections::Corrections;
use super::track::Tracks;
use super::{PppEvent, PppIonosphere, PppOptions};
use crate::consts::CLIGHT;
use crate::ephemeris::Navigation;
use crate::math;
use crate::rtk::slip::{IonoFreeCombination, LLI_HALFC, LLI_SLIP, iono_free_slot, slot_frequency};
use crate::rtk::state::{MAX_FREQUENCIES, ObsRecord, StateKey, States};
use alloc::vec::Vec;

/// Initial variance of a phase bias (m^2). This and the other values of this module are
/// RTKLIB-EX values.
const VAR_BIAS: f64 = 60.0 * 60.0;
/// Limit of the jump of the wide-lane combination (m).
const WIDE_LANE_LIMIT: f64 = 10.0;
/// A mean offset of the biases above this value (m), 0.5 ms of light, is a jump of the
/// code against the phase.
const CODE_JUMP_LIMIT: f64 = 0.0005 * CLIGHT;
/// Tenths of a second in a day.
const TENTHS_OF_A_DAY: f64 = 864_000.0;

/// The values of each slot of a record: the frequency (Hz), and the phase and the code
/// (m) without the corrections; 0.0 where there is none.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Slots {
    pub(super) frequency: [f64; MAX_FREQUENCIES],
    pub(super) phase: [f64; MAX_FREQUENCIES],
    pub(super) code: [f64; MAX_FREQUENCIES],
}

/// The values of the slots of a record.
///
/// A slot below the number of frequencies counts when it has a code, a phase and a
/// pseudorange and the signal strength mask of the slot does not reject it at `elevation`.
/// The corrections of `shift` come off the phase and the code of each slot.
pub(super) fn slot_values(
    record: &ObsRecord,
    options: &PppOptions,
    nav: &Navigation,
    elevation: f64,
    shift: &Corrections,
) -> Slots {
    let count = options.frequencies.min(record.code.len());
    let mut slots = Slots::default();
    let Slots {
        frequency,
        phase,
        code,
    } = &mut slots;
    for i in 0..count {
        frequency[i] = slot_frequency(record, i, nav).unwrap_or(0.0);
        let l = record.phase[i].unwrap_or(0.0);
        let p = record.pseudorange[i].unwrap_or(0.0);
        let snr = f64::from(record.snr[i].unwrap_or(0.0));
        let masked = options.snr_mask_rover && options.snr_mask.rejects(i, elevation, snr);
        if frequency[i] == 0.0 || l == 0.0 || p == 0.0 || masked {
            continue;
        }
        let turns = shift.windup * CLIGHT / frequency[i];
        phase[i] = l * CLIGHT / frequency[i] - shift.range[i] - turns;
        code[i] = p - shift.range[i];
    }
    slots
}

/// The ionosphere-free phase and code of a record (m), 0.0 where there is none: those of
/// its [`slot_values`] of slot 0 and of the second slot of the combination.
pub(super) fn combination(
    record: &ObsRecord,
    options: &PppOptions,
    nav: &Navigation,
    elevation: f64,
    shift: &Corrections,
) -> (f64, f64) {
    let slots = slot_values(record, options, nav, elevation, shift);
    let second = iono_free_slot(options.frequencies, record.satellite.system());
    let Slots {
        frequency,
        phase,
        code,
    } = slots;
    let (f1, f2) = (frequency[0], frequency[second]);
    if f1 == 0.0 || f2 == 0.0 {
        return (0.0, 0.0);
    }
    let combination = IonoFreeCombination::new(second, f1, f2);
    let combine = |v: &[f64; 4]| {
        if v[0] != 0.0 && v[second] != 0.0 {
            combination.combine(v[0], v[second])
        } else {
            0.0
        }
    };
    (combine(&phase), combine(&code))
}

/// Loss of lock or half cycle flag of a phase.
///
/// A flag marks a slip between its epoch and the epoch before it in time. With `tt` below 0
/// the run goes back in time, so the slip between the last epoch and this one is in the flag
/// of the last record with a phase, which the track holds.
fn detect_loss_of_lock(
    tracks: &mut Tracks,
    records: &[ObsRecord],
    options: &PppOptions,
    tt: f64,
    events: &mut Vec<PppEvent>,
) {
    for record in records {
        for f in 0..options.frequencies {
            if record.phase[f].unwrap_or(0.0) == 0.0 {
                continue;
            }
            let track = tracks.track_mut(record.satellite);
            let held = core::mem::replace(&mut track.lli[f], record.lli[f]);
            let flags = if tt < 0.0 { held } else { record.lli[f] };
            if flags & (LLI_SLIP | LLI_HALFC) == 0 {
                continue;
            }
            track.slip[f] = true;
            events.push(PppEvent::SlipLossOfLock {
                satellite: record.satellite,
                frequency: f,
            });
        }
    }
}

/// A combination of the phases of slot 0 and slot `k` of a record (m): the geometry-free
/// one, or the Melbourne-Wubbena wide lane with the pseudoranges. 0.0 where a value is
/// missing.
fn measure(record: &ObsRecord, k: usize, wide_lane: bool, nav: &Navigation) -> f64 {
    let f1 = slot_frequency(record, 0, nav).unwrap_or(0.0);
    let f2 = slot_frequency(record, k, nav).unwrap_or(0.0);
    let l1 = record.phase[0].unwrap_or(0.0);
    let l2 = record.phase[k].unwrap_or(0.0);
    if f1 == 0.0 || f2 == 0.0 || l1 == 0.0 || l2 == 0.0 {
        return 0.0;
    }
    if !wide_lane {
        return (l1 / f1 - l2 / f2) * CLIGHT;
    }
    let p1 = record.pseudorange[0].unwrap_or(0.0);
    let p2 = record.pseudorange[k].unwrap_or(0.0);
    if p1 == 0.0 || p2 == 0.0 {
        return 0.0;
    }
    (l1 - l2) * CLIGHT / (f1 - f2) - (f1 * p1 + f2 * p2) / (f1 + f2)
}

/// A jump of a combination against the last value of the satellite above `limit` is a slip
/// of both slots. A slot that already has a slip is not tested and keeps its last value.
fn detect_jumps(
    tracks: &mut Tracks,
    records: &[ObsRecord],
    options: &PppOptions,
    nav: &Navigation,
    wide_lane: bool,
    limit: f64,
    events: &mut Vec<PppEvent>,
) {
    for record in records {
        let satellite = record.satellite;
        let track = tracks.track_mut(satellite);
        for k in 1..options.frequencies {
            if track.slip[k] {
                continue;
            }
            let value = measure(record, k, wide_lane, nav);
            if value == 0.0 {
                continue;
            }
            let store = if wide_lane {
                &mut track.wide_lane
            } else {
                &mut track.geometry_free
            };
            let last = core::mem::replace(&mut store[k - 1], value);
            if last != 0.0 && (value - last).abs() > limit {
                track.slip[0] = true;
                track.slip[k] = true;
                let jump = value - last;
                events.push(if wide_lane {
                    PppEvent::SlipWideLane {
                        satellite,
                        frequency: k,
                        jump,
                    }
                } else {
                    PppEvent::SlipGeometryFree {
                        satellite,
                        frequency: k,
                        jump,
                    }
                });
            }
        }
    }
}

/// Whether the time of the first observation, rounded to 0.1 s, is the start of a day.
fn starts_a_day(records: &[ObsRecord]) -> bool {
    records.first().is_some_and(|first| {
        let (_, tow) = first.time.to_gps_week();
        math::floor(tow * 10.0 + 0.5) % TENTHS_OF_A_DAY == 0.0
    })
}

/// The number of slots with a phase bias: the combination has one.
pub(super) fn bias_slots(options: &PppOptions) -> usize {
    match options.ionosphere {
        PppIonosphere::IonoFree => 1,
        PppIonosphere::Estimate | PppIonosphere::Broadcast => options.frequencies,
    }
}

/// The start value of the bias of slot `f` of a record (m), 0.0 where there is none, and
/// whether that bias has a slip.
///
/// The combination takes phase minus code of the combination. A slot on its own takes phase
/// minus code plus two times its ionosphere delay, which the pseudoranges of slot 0 and the
/// slot give.
fn start(
    record: &ObsRecord,
    tracks: &mut Tracks,
    options: &PppOptions,
    nav: &Navigation,
    f: usize,
) -> (f64, bool) {
    let track = tracks.track_mut(record.satellite);
    let elevation = track.azel.map_or(0.0, |azel| azel[1]);
    // RTKLIB-EX starts a bias from the values without the corrections
    let raw = Corrections::default();
    if options.ionosphere == PppIonosphere::IonoFree {
        let (phase, code) = combination(record, options, nav, elevation, &raw);
        // RTKLIB-EX takes this slot without the system of the satellite
        let second = if options.frequencies == 2 { 1 } else { 2 };
        return (phase - code, track.slip[0] || track.slip[second]);
    }
    let slots = slot_values(record, options, nav, elevation, &raw);
    let (phase, code) = (slots.phase[f], slots.code[f]);
    if phase == 0.0 || code == 0.0 {
        return (0.0, false);
    }
    let p1 = record.pseudorange[0].unwrap_or(0.0);
    let p2 = record.pseudorange[f].unwrap_or(0.0);
    let f1 = slot_frequency(record, 0, nav).unwrap_or(0.0);
    let f2 = slot_frequency(record, f, nav).unwrap_or(0.0);
    let ratio = (f1 / f2) * (f1 / f2);
    let ionosphere = if f == 0 || p1 == 0.0 || p2 == 0.0 || f1 == 0.0 || f2 == 0.0 {
        0.0
    } else {
        (p1 - p2) / (1.0 - ratio)
    };
    let squared = if f2 == 0.0 { 0.0 } else { ratio };
    (phase - code + 2.0 * ionosphere * squared, track.slip[f])
}

/// The time update of the phase biases over `tt` seconds, with the slip tests. `records`
/// are the records of the epoch.
///
/// A bias is removed after an outage or at the start of a day, moves with the others when
/// the code jumps against the phase, takes its process noise, and starts again from phase
/// minus code after a slip or when the satellite has none.
pub(super) fn update_biases(
    states: &mut States,
    tracks: &mut Tracks,
    records: &[ObsRecord],
    options: &PppOptions,
    nav: &Navigation,
    tt: f64,
    events: &mut Vec<PppEvent>,
) {
    for (_, track) in tracks.iter_mut() {
        track.slip = Default::default();
    }
    detect_loss_of_lock(tracks, records, options, tt, events);
    if let Some(limit) = options.slip_threshold_gf.filter(|v| *v != 0.0) {
        detect_jumps(tracks, records, options, nav, false, limit, events);
    }
    detect_jumps(tracks, records, options, nav, true, WIDE_LANE_LIMIT, events);

    let new_day = options.day_boundary_reset && starts_a_day(records);
    let slots = bias_slots(options);
    for f in 0..slots {
        let key = |satellite| StateKey::Bias(f, satellite);
        for (satellite, track) in tracks.iter_mut() {
            track.outage[f] = track.outage[f].wrapping_add(1);
            if track.outage[f] > options.max_outage || options.instantaneous || new_day {
                states.init(key(*satellite), 0.0, 0.0);
            }
        }

        // the start value of each bias and whether the satellite has a slip
        let starts: Vec<(f64, bool)> = records
            .iter()
            .map(|record| start(record, tracks, options, nav, f))
            .collect();
        move_biases(states, records, &starts, f, events);

        let noise = (options.bias_noise * options.bias_noise) * tt.abs();
        for (record, &(start, slip)) in records.iter().zip(&starts) {
            let key = key(record.satellite);
            states.add_variance(key, noise);
            if start == 0.0 || (states.value(key) != 0.0 && !slip) {
                continue;
            }
            states.init(key, start, VAR_BIAS);
        }
    }
    tracks.add_update(slots);
}

/// Moves all biases of slot `f` by the mean jump of the code against the phase, when 2 or
/// more satellites show one above [`CODE_JUMP_LIMIT`].
fn move_biases(
    states: &mut States,
    records: &[ObsRecord],
    starts: &[(f64, bool)],
    f: usize,
    events: &mut Vec<PppEvent>,
) {
    let mut offset = 0.0;
    let mut count = 0_u32;
    for (record, &(start, slip)) in records.iter().zip(starts) {
        let bias = states.value(StateKey::Bias(f, record.satellite));
        if bias == 0.0 || slip || start == 0.0 {
            continue;
        }
        offset += start - bias;
        count += 1;
    }
    if count < 2 || (offset / f64::from(count)).abs() <= CODE_JUMP_LIMIT {
        return;
    }
    let jump = offset / f64::from(count);
    let held: Vec<StateKey> = states
        .keys()
        .iter()
        .copied()
        .filter(|k| matches!(k, StateKey::Bias(slot, _) if *slot == f) && states.value(*k) != 0.0)
        .collect();
    for k in held {
        states.add_value(k, jump);
    }
    events.push(PppEvent::PhaseCodeJump {
        frequency: f,
        satellites: count as usize,
        jump,
    });
}
