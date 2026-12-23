use super::*;
use crate::consts::{FREQL1, FREQL2, FREQL5};
use crate::sat::{Satellite, System};
use crate::signal::Code;
use crate::time::Time;

// Expected values are worked out from the formulas of RTKLIB-EX (source read).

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
        pseudorange_std: [0.0; MAX_FREQUENCIES],
        phase_std: [0.0; MAX_FREQUENCIES],
        lli: [0; MAX_FREQUENCIES],
    }
}

fn new_tracks() -> Tracks {
    Tracks::new()
}

fn track_of(tracks: &mut Tracks, prn: u8) -> &mut SatTrack {
    tracks.track_mut(gps(prn), 2, 20, 0)
}

/// The first code of a slot is stored without a slip or a message; a code that
/// differs from the stored one gives a slip on that slot and one event; the rover and
/// the base have their own stored codes.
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

/// A slot without a code is skipped, also when the stored code is set.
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

/// Forward (`tt>=0`) the LLI 1 of the observation gives an event and the slip value is
/// the LLI; the rover LLI is saved in the bits 7-6, the base LLI in the bits 5-4; `half`
/// is valid without `LLI_HALFC`.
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

/// The clearing of the slip bits clears only the bits 0-1; the saved LLI of the rover (bits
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
    // the save writes only its own two bits and replaces the old ones
    save_lli(&mut slip, Receiver::Rover, 1);
    assert_eq!(slip, 0x40 | 0x20);
    // only the low 2 bits of the data are written
    save_lli(&mut slip, Receiver::Base, 0xFD);
    assert_eq!(slip, 0x40 | 0x10);
}

/// Backward (`tt<0`) the previous (saved) LLI decides: an event with the saved LLI and
/// the slip value is the LLI; the observed LLI is saved instead.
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
    // the saved bits are replaced by the observed 0; the slip value 1 is added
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
    // `tt=0` is forward (`tt>=0.0`)
    let mut tracks = new_tracks();
    let track = track_of(&mut tracks, 7);
    track.slip[0] = 0x40;
    let mut events = Vec::new();
    detect_loss_of_lock(track, &rover, 0.0, &options, &mut events);
    assert_eq!((track.slip[0], events.len()), (0x00, 0));
}

/// A change of bit 1 between the saved and the observed LLI gives `SlipHalfCycle` and
/// `LLI_SLIP`, in both directions; `half` follows the new LLI.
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
    // the slip value is the LLI 2, then |1; the saved LLI 2 is at the bits 7-6 (0x80)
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

/// A record within `DTTOL` of the saved phase time, and a record without phase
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

/// An observation with an LLI but no phase is used (only a record with no phase and no
/// LLI is skipped). The bits above bit 1 are not read (known difference D14): with the
/// LLI 0x81 (the slip bit and a half cycle bit) C takes 0x81 as the slip value and the
/// message prints 81, so the saved rover LLI is 2 bits at 7-6 (01) and the OR puts 0x81
/// on top: 0xC1. The port reads `0x81&3=1`: the slip is 0x41 and the event has `lli` 1.
///
/// Source: known difference D14 of the module documentation of
/// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
#[test]
fn an_lli_without_a_phase_is_used_and_only_two_bits_are_read() {
    let options = RtkOptions::default();
    let mut tracks = new_tracks();
    let track = track_of(&mut tracks, 7);
    let mut rover = record(7, Receiver::Rover, 100.0);
    rover.lli[0] = 0x81; // a half cycle bit (0x80) and LLI_SLIP: only bit 0 is read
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

/// The geometry-free value for the single differences `l1`, `l2` of GPS L1 and L2.
fn gf_value(l1: f64, l2: f64) -> f64 {
    // carrier frequencies of IS-GPS-200 (L1 1575.42 MHz, L2 1227.60 MHz)
    const FREQ1: f64 = 1.57542E9;
    const FREQ2: f64 = 1.2276E9;
    l1 * CLIGHT / FREQ1 - l2 * CLIGHT / FREQ2
}

/// The first value is stored without a test; a jump above the geometry-free threshold sets
/// `LLI_SLIP` on the slot 0 and the slot k with one event (the jump `gf0-gf1`); a jump equal
/// to the threshold does not (`>`); the stored value is replaced in both cases.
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

/// The test is off without a threshold and with 0; it returns when a slip is set on any
/// slot, without storing; a part that is missing gives no value and keeps the stored
/// one.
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

/// The Doppler difference is `(phase-saved phase)/tt-(-doppler)`; a value of at least 3
/// times the threshold does not enter the mean (strict `<`); only a satellite with a
/// difference from the mean above the threshold gets a slip. With threshold 1 and the
/// Doppler -3, the phase rates 3.5, 3.5, 5.5, 103 and 6 cycles/s give 0.5, 0.5, 2.5, 100
/// and 3.0; the last two are not below 3 and stay out of the mean (0.5+0.5+2.5)/3. The
/// satellites 3, 4 and 5 are more than 1 away from the mean.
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

/// The Doppler is an `f32` and enters with a minus sign: the values 0.1 and 0.5 of `f32` give
/// the differences 0.1f32, 0.1f32 and 0.5, and the mean is not the mean of the `f64`
/// 0.1.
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
    // the Doppler difference is (phase-saved phase)/tt - (-doppler) = doppler; the
    // satellite 3 is 0.2667 from the mean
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

/// The same for the base: the base uses its own saved phase and time. The saved
/// phase and time of the rover are made wrong on purpose (5000 cycles at 50 s): with
/// them every base record would be a jump. The base records have the rates 3.5, 3.5,
/// 5.5 and the Doppler -3, so only the third is more than 1 from the mean; the event has the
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

/// The skip for the base reads the base entry of `phase_time`. The base time of the
/// saved phase is 0.01 s before the record, the rover time is 100.01 s before: the base
/// record is skipped. A rover field in the code would not skip it and give a slip.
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

/// The skip for the base, the other way: the rover time is 0.01 s before the record, the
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

/// The test is off without a threshold and with 0 or less; a record without phase or
/// Doppler, with a saved phase of 0, or within `DTTOL` gives no value and no slip. The
/// satellite 5 agrees with its own mean (difference 0.5), so a mean exists; if a skip were
/// missing, its record would be flagged (an outlier is flagged too).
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
    set_doppler(&mut obs[4], 3.5, -3.0); // Doppler difference 0.5: the only value, the mean is 0.5
    let mut events = Vec::new();
    detect_doppler(&mut tracks, &obs, &[0, 1, 2, 3, 4], &options, &mut events);
    assert_eq!(events.len(), 0);
    for prn in 1..=5 {
        assert_eq!(track_of(&mut tracks, prn).slip, [0; 4]);
    }
}

/// The formulas of the ionosphere-free combination, written once for the tests of this
/// module, of `residuals.rs` and of `update.rs`: the coefficients `C1`, `C2` and
/// the sum of the phases in cycles or of the values in m.
pub(crate) fn c_iono_free(freq1: f64, freq2: f64, (a, b): (f64, f64), cycles: bool) -> f64 {
    let c1 = freq1 * freq1 / (freq1 * freq1 - freq2 * freq2);
    let c2 = -(freq2 * freq2) / (freq1 * freq1 - freq2 * freq2);
    if cycles {
        c1 * a * CLIGHT / freq1 + c2 * b * CLIGHT / freq2
    } else {
        c1 * a + c2 * b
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
///
/// Source: known difference KD-RK16 of the module documentation of
/// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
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

/// The number of state frequencies is 1 with the ionosphere-free combination and the
/// number of used frequencies else.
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

/// The second slot of the combination: slot 1 with 2 frequencies and for GLONASS, else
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

/// `combine` and `combine_cycles` equal the formulas of `c_iono_free` for L1/L2 and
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
///
/// Source: known difference KD-RK11 of the module documentation of
/// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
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

/// A track made after 3 calls has the outage counter 3 over the state frequency slots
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

/// The slots of the slip tests: the loops run over the used frequencies, and the second
/// slot of the combination is slot 1 with 2 frequencies and for GLONASS, else slot 2. Only
/// with the combination and a second slot above the used ones is there an extra slot.
///
/// Source: known difference KD-RK5 of the module documentation of
/// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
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

/// On the slot of the combination: with one frequency and the ionosphere-free
/// combination the second slot of GPS is slot 2. The LLI 1 of slot 2 gives the slip bit
/// and the saved LLI 1 at bit 6 (0x41), and one event with the frequency 2; slot 0
/// stays.
///
/// Source: known difference KD-RK5 of the module documentation of
/// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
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

/// The geometry-free test on the slot of the combination, GPS L1 and L5 with one
/// frequency. The single differences are 100.0 and 100.0 cycles at the first epoch and
/// 100.0 and 100.5 at the second: the geometry-free value `L1*CLIGHT/f1 - L5*CLIGHT/f5`
/// moves by `0.5*CLIGHT/f5`, which is 0.12741 m, above the threshold 0.05 m. The first
/// call stores the value (no slip); the second sets the slip on the slots 0 and 2 with
/// one event of the frequency 2 and the jump `gf0-gf1`. A slip already set on slot 2
/// stops a third call.
///
/// Source: known difference KD-RK5 of the module documentation of
/// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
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
    // a slip already set on slot 2 stops the test; the jump to 101.0 is not seen
    track.slip = [0, 0, LLI_SLIP, 0];
    let (rover, base) = epoch(1.0);
    detect_geometry_free(track, &rover, &base, &nav, &options, &mut events);
    assert_eq!((track.gf[1], events.len()), (gf1, 1));
}

/// The phase and its time of the record are saved in the slots that the slip
/// tests read. With the combination and 2 frequencies, slots 0 and 1 (RTKLIB-EX saves slot 0
/// only, known difference KD-RK6); with the combination and 1 frequency, slots 0 and 2;
/// without it, the used slots (1, 3 and 4 frequencies). A phase of 0.0 is not saved.
///
/// Source: known difference KD-RK6 of the module documentation of
/// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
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

/// A record at the saved time of its slot is skipped. With 2 frequencies and the
/// combination, a base record with the LLI 1 on slot 1 gives the slip once: after
/// `save_phases` the second read of the same record (a base epoch that pairs with another
/// rover epoch) is skipped, and the slip bits of the first read stay as saved.
///
/// Source: known difference KD-RK6 of the module documentation of
/// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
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
    // the clear of the bias update before the next rover epoch
    track_of(&mut tracks, 7).slip[1] &= 0xFC;
    detect_loss_of_lock(track_of(&mut tracks, 7), &base, 30.0, &options, &mut events);
    assert_eq!(track_of(&mut tracks, 7).slip, [0, 0x10, 0, 0]);
    assert_eq!(events.len(), 1);
}

/// On the slot of the combination, one frequency: slot 2 of GPS stores its
/// first code without a slip; a new code gives the slip on slot 2 and one event of the
/// frequency 2. RTKLIB-EX reads slot 0 only (known difference KD-RK5).
///
/// Source: known difference KD-RK5 of the module documentation of
/// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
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

/// The Doppler test on the slot of the combination, one frequency, threshold 1. Saved
/// phases 1000.0 (slot 0) and 800.0 (slot 2) at the tow 100.0; at 101.0 the phases
/// 1010.5 and 809.0 with the Dopplers -10 and -4 give the Doppler differences 0.5 and
/// 5.0. 5.0 is not below 3, so the mean is 0.5; slot 2 is 4.5 from it: one slip and one
/// event of the frequency 2. RTKLIB-EX reads slot 0 only and finds no slip (known
/// difference KD-RK5).
///
/// Source: known difference KD-RK5 of the module documentation of
/// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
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
