use super::super::options::Rtcm3Options;
use super::*;
use crate::navmsg::bits::set_bitu;
use rtklib2_core::obs::{ObsEpoch, SignalObs};
use rtklib2_core::sat::Satellite;
use rtklib2_core::time::{CalendarFields, Time};

// Source of the expected values: the tables `msm_sig_*` of
// `reference/RTKLIB-EX/src/rtcm3.c:83-126`; the id is the position in the table plus 1.

/// The GPS ids: 2 is L1 C, 3 is L1 P, 10 is L2 W, 23 is L5 Q, 32 is L1 X; ids 1, 5 and 25
/// have an empty text and no code.
#[test]
fn gps_ids_give_the_c_codes() {
    let g = |id| signal_code(System::Gps, id);
    assert_eq!(g(2), Some(Code::L1C));
    assert_eq!(g(3), Some(Code::L1P));
    assert_eq!(g(10), Some(Code::L2W));
    assert_eq!(g(23), Some(Code::L5Q));
    assert_eq!(g(32), Some(Code::L1X));
    assert_eq!(g(1), None);
    assert_eq!(g(5), None);
    assert_eq!(g(25), None);
}

/// An id of 0 or above 32 has no code.
#[test]
fn ids_out_of_range_have_no_code() {
    for system in [System::Gps, System::BeiDou, System::Navic] {
        assert_eq!(signal_code(system, 0), None);
        assert_eq!(signal_code(system, 33), None);
    }
}

/// The other systems at some listed ids (C tables, lines 89-126).
#[test]
fn other_systems_give_the_c_codes() {
    assert_eq!(signal_code(System::Glonass, 8), Some(Code::L2C));
    assert_eq!(signal_code(System::Glonass, 24), Some(Code::L6X));
    assert_eq!(signal_code(System::Galileo, 3), Some(Code::L1A));
    assert_eq!(signal_code(System::Galileo, 24), Some(Code::L5X));
    assert_eq!(signal_code(System::Qzss, 5), Some(Code::L1E));
    assert_eq!(signal_code(System::Qzss, 32), Some(Code::L1X));
    assert_eq!(signal_code(System::Sbas, 2), Some(Code::L1C));
    assert_eq!(signal_code(System::Sbas, 24), Some(Code::L5X));
    assert_eq!(signal_code(System::BeiDou, 2), Some(Code::L2I));
    assert_eq!(signal_code(System::BeiDou, 26), Some(Code::L7P));
    assert_eq!(signal_code(System::Navic, 8), Some(Code::L9A));
    assert_eq!(signal_code(System::Navic, 25), Some(Code::L5X));
}

/// The codes of the ids of a system, as the decoder reads them.
fn codes(system: System, ids: &[u8]) -> Vec<Option<Code>> {
    ids.iter().map(|&id| signal_code(system, id)).collect()
}

/// One signal on each of three frequencies takes the slots 0, 1 and 2 (`src/rtcm3.c:2133`
/// to `2150`; the frequency indexes of GPS L1, L2 and L5 are 0, 1 and 2).
#[test]
fn one_signal_per_frequency_takes_its_index() {
    // ids 2 (1C), 10 (2W) and 23 (5Q)
    let slots = signal_index(
        System::Gps,
        &codes(System::Gps, &[2, 10, 23]),
        &CodeOptions::default(),
    );
    assert_eq!(slots, [Some(0), Some(1), Some(2)]);
}

/// Two signals of one frequency: the one of the higher priority takes the index and the
/// other takes the first extended slot. GPS L1 priority is "CPYWMNSLX", so C is better
/// than P: 14 and 13 (`getcodepri`, `src/rtkcmn.c:839`). The order in the message does not
/// change that: with P first, the later C replaces it (`src/rtcm3.c:2145-2147`).
#[test]
fn the_better_signal_of_a_frequency_takes_the_index() {
    // ids 2 (1C) and 3 (1P)
    let slots = signal_index(
        System::Gps,
        &codes(System::Gps, &[2, 3]),
        &CodeOptions::default(),
    );
    assert_eq!(slots, [Some(0), Some(NFREQ)]);
    let slots = signal_index(
        System::Gps,
        &codes(System::Gps, &[3, 2]),
        &CodeOptions::default(),
    );
    assert_eq!(slots, [Some(NFREQ), Some(0)]);
}

/// Five signals of GPS L1 (ids 2, 3, 4, 30 and 31: C, P, W, S and L): C wins. The other
/// four are extended in the order of the message; only `NEXOBS` = 3 fit, the fourth has
/// no slot (`src/rtcm3.c:2154-2157`).
#[test]
fn extended_slots_run_out_after_three() {
    let slots = signal_index(
        System::Gps,
        &codes(System::Gps, &[2, 3, 4, 30, 31]),
        &CodeOptions::default(),
    );
    assert_eq!(slots, [Some(0), Some(4), Some(5), Some(6), None]);
}

/// A frequency index from `NFREQ` on is extended at once (`src/rtcm3.c:2137-2140`):
/// BeiDou ids 5 (1S, index 4) and 24 (5X, index 2). The 1S slot is the first extended one.
#[test]
fn a_high_frequency_index_is_extended() {
    let slots = signal_index(
        System::BeiDou,
        &codes(System::BeiDou, &[5, 24, 2]),
        &CodeOptions::default(),
    );
    // 5X takes index 2, 2I index 0 (BeiDou B1I is index 0)
    assert_eq!(slots, [Some(NFREQ), Some(2), Some(0)]);
}

/// An id with no code has no slot and takes no part (`src/rtcm3.c:2134`).
#[test]
fn an_id_with_no_code_has_no_slot() {
    let slots = signal_index(
        System::Gps,
        &codes(System::Gps, &[1, 2]),
        &CodeOptions::default(),
    );
    assert_eq!(slots, [None, Some(0)]);
}

/// Writes the fields of a payload in order, most significant bit first (the payload
/// starts with the message number).
struct Payload {
    bytes: Vec<u8>,
    pos: usize,
}

impl Payload {
    fn new(size: usize, number: u16) -> Payload {
        let mut payload = Payload {
            bytes: alloc::vec![0; size],
            pos: 0,
        };
        payload.put(12, u32::from(number));
        payload
    }

    fn put(&mut self, len: usize, value: u32) {
        while self.bytes.len() * 8 < self.pos + len {
            self.bytes.push(0);
        }
        set_bitu(&mut self.bytes, self.pos, len, value).unwrap();
        self.pos += len;
    }

    /// A signed field, in two's complement.
    fn put_signed(&mut self, len: usize, value: i32) {
        self.put(len, value as u32 & (u32::MAX >> (32 - len)));
    }

    fn frame(&self) -> Rtcm3Frame {
        Rtcm3Frame::from_payload(&self.bytes).unwrap()
    }
}

/// The header of an MSM message for `time_field` (30 bits; GLONASS: day 0 and 27 bits),
/// satellite ids `sats`, signal ids `sigs` and the cell mask `cells` (one 0/1 per cell).
fn header(size: usize, number: u16, glonass: bool, time_field: u32, sync: u32) -> Payload {
    let mut payload = Payload::new(size, number);
    payload.put(12, 611);
    if glonass {
        payload.put(3, 0);
        payload.put(27, time_field);
    } else {
        payload.put(30, time_field);
    }
    payload.put(1, sync);
    payload.put(18, 0);
    payload
}

/// Writes the masks and the cell mask after `header`.
fn masks(payload: &mut Payload, sats: &[u8], sigs: &[u8], cells: &[u32]) {
    for id in 1..=64 {
        payload.put(1, u32::from(sats.contains(&id)));
    }
    for id in 1..=32 {
        payload.put(1, u32::from(sigs.contains(&id)));
    }
    for &cell in cells {
        payload.put(1, cell);
    }
}

fn gps_decoder() -> Rtcm3Decoder {
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(Time::from_gps_week(1562, 515_220.0).unwrap());
    decoder
}

/// 36 + 157 bits of header and a 6-cell mask: 3 satellites, 2 signals: 193 + 6 = 199 bits,
/// 25 bytes with the 3 header bytes, so 22 payload bytes.
const HEAD_SIZE: usize = 22;

/// The fields of the header: the ids of the masks, the cell mask with its count (the
/// cell mask `1 0 1 1 1 0` has 4 cells), the flag, and the end of the header (36 + 157 +
/// 6 = 199).
#[test]
fn head_gives_the_masks_and_the_cells() {
    let mut payload = header(HEAD_SIZE, 1077, false, 515_221_000, 1);
    masks(&mut payload, &[3, 7, 64], &[2, 32], &[1, 0, 1, 1, 1, 0]);
    let mut decoder = gps_decoder();
    let head = decoder
        .decode_msm_head(&payload.frame(), System::Gps)
        .unwrap();
    assert!(head.sync);
    assert_eq!(head.satellites, [3, 7, 64]);
    assert_eq!(head.signals, [2, 32]);
    assert_eq!(head.cells, [true, false, true, true, true, false]);
    assert_eq!(head.cell_count, 4);
    assert_eq!(head.end, 199);
    assert_eq!(decoder.time().unwrap().to_gps_week(), (1562, 515_221.0));
}

/// BeiDou adds 14 s to the time of week before the week is completed (`src/rtcm3.c:2300`):
/// 515220000 ms is 515220 s, so the time is 515234 s.
#[test]
fn beidou_time_is_14_seconds_later() {
    let mut payload = header(HEAD_SIZE, 1127, false, 515_220_000, 0);
    masks(&mut payload, &[1, 2, 3], &[2, 3], &[1, 1, 1, 1, 1, 1]);
    let mut decoder = gps_decoder();
    decoder
        .decode_msm_head(&payload.frame(), System::BeiDou)
        .unwrap();
    assert_eq!(decoder.time().unwrap().to_gps_week(), (1562, 515_234.0));
}

/// The GLONASS time of day 7600000 ms is 7600 s of GLONASS time: with the decoder at GPS
/// 2009-12-18 23:07:00 the time is GPS 23:06:55 (the hand values of `adjday_glot`).
#[test]
fn glonass_time_of_day_is_completed_from_the_decoder() {
    let mut payload = header(HEAD_SIZE, 1087, true, 7_600_000, 0);
    masks(&mut payload, &[1, 2, 3], &[2, 3], &[1, 1, 1, 1, 1, 1]);
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(
        Time::from_calendar(CalendarFields::from_raw([
            2009.0, 12.0, 18.0, 23.0, 7.0, 0.0,
        ]))
        .unwrap(),
    );
    decoder
        .decode_msm_head(&payload.frame(), System::Glonass)
        .unwrap();
    assert_eq!(
        decoder.time().unwrap().to_calendar().into_array(),
        [2009.0, 12.0, 18.0, 23.0, 6.0, 55.0]
    );
}

/// The size check `i+157<=len*8` (`src/rtcm3.c:2290`) counts the 3 header bytes, so the
/// header needs 36 + 157 = 193 bits, 22 payload bytes (21 give 192 bits). The check of
/// the cell mask (`2335`) needs 9 more bits for 3 satellites and 3 signals: 202 bits, 23
/// payload bytes. A finished epoch is cleared before both checks (`2285`).
#[test]
fn short_message_is_a_length_error() {
    let mut decoder = gps_decoder();
    let satellite = Satellite::new(System::Gps, 5).unwrap();
    decoder.obsindex(decoder.time().unwrap(), satellite);
    decoder.obs_complete = true;
    let short = header(21, 1077, false, 515_221_000, 0).frame();
    let result = decoder.decode_msm_head(&short, System::Gps);
    assert!(matches!(result, Err(Error::Rtcm3 { number: 1077, .. })));
    assert!(!decoder.obs_complete);
    assert!(decoder.first_obs_time().is_none());
    // the masks fit 22 bytes, the 9 cells do not
    let mut payload = header(22, 1077, false, 515_221_000, 0);
    masks(&mut payload, &[1, 2, 3], &[2, 3, 4], &[]);
    let result = decoder.decode_msm_head(&payload.frame(), System::Gps);
    assert!(matches!(result, Err(Error::Rtcm3 { number: 1077, .. })));
    // with 23 bytes the same message is good
    let mut payload = header(23, 1077, false, 515_221_000, 0);
    masks(&mut payload, &[1, 2, 3], &[2, 3, 4], &[1; 9]);
    assert!(
        decoder
            .decode_msm_head(&payload.frame(), System::Gps)
            .is_ok()
    );
}

/// 9 satellites and 8 signals are 72 cells: more than 64 is an error (`src/rtcm3.c:2330`).
/// 8 satellites and 8 signals are 64 cells and pass.
#[test]
fn more_than_64_cells_is_an_error() {
    let sats: Vec<u8> = (1..=9).collect();
    let sigs: Vec<u8> = (2..=9).collect();
    let mut payload = header(30, 1077, false, 515_221_000, 0);
    masks(&mut payload, &sats, &sigs, &[]);
    let result = gps_decoder().decode_msm_head(&payload.frame(), System::Gps);
    assert!(matches!(result, Err(Error::Rtcm3 { number: 1077, .. })));
    let mut payload = header(30, 1077, false, 515_221_000, 0);
    masks(&mut payload, &sats[..8], &sigs, &[1; 64]);
    let head = gps_decoder().decode_msm_head(&payload.frame(), System::Gps);
    assert_eq!(head.unwrap().cell_count, 64);
}

/// A station id that differs from the stored one is an error (`src/rtcm3.c:2328`), but the
/// time of the message has moved the time of the decoder before (`2305`).
#[test]
fn other_station_is_an_error_after_the_time_moved() {
    let mut payload = header(HEAD_SIZE, 1077, false, 515_221_000, 0);
    masks(&mut payload, &[1, 2, 3], &[2, 3], &[1; 6]);
    let mut decoder = gps_decoder();
    decoder.station_id = 612;
    let result = decoder.decode_msm_head(&payload.frame(), System::Gps);
    assert!(matches!(result, Err(Error::Rtcm3 { number: 1077, .. })));
    assert_eq!(decoder.time().unwrap().to_gps_week(), (1562, 515_221.0));
}

/// A decoder with no time gives an error for a message that needs it.
#[test]
fn no_time_is_an_error() {
    let mut payload = header(HEAD_SIZE, 1077, false, 515_221_000, 0);
    masks(&mut payload, &[1, 2, 3], &[2, 3], &[1; 6]);
    let result = Rtcm3Decoder::new().decode_msm_head(&payload.frame(), System::Gps);
    assert!(matches!(result, Err(Error::Rtcm3 { number: 1077, .. })));
}

/// The raw fields of one satellite of an MSM5 or MSM7 message (MSM4 and MSM6 use the
/// rough range and the fine range only).
#[derive(Clone, Copy)]
struct SatFields {
    rough: u32,
    extended: u32,
    fine: u32,
    rate: i32,
}

/// The raw fields of one cell.
#[derive(Clone, Copy)]
struct CellFields {
    pseudorange: i32,
    phase: i32,
    lock: u32,
    half: u32,
    cnr: u32,
    rate: i32,
}

/// The widths of the cell fields of MSM4 to MSM7, from RTCM 10403.3 tables 3.5-78 to
/// 3.5-84: pseudorange, phase range, lock time, signal to noise ratio; and whether the
/// message has the rates.
fn widths(kind: u8) -> (usize, usize, usize, usize, bool) {
    match kind {
        4 => (15, 22, 4, 6, false),
        5 => (15, 22, 4, 6, true),
        6 => (20, 24, 10, 10, false),
        _ => (20, 24, 10, 10, true),
    }
}

/// An MSM4 to MSM7 message `number` of `kind` 4 to 7: header, masks and the data of the
/// satellites and cells in the order of the standard (all fields of one kind together).
#[allow(clippy::too_many_arguments, reason = "the fields of one message")]
fn message(
    number: u16,
    kind: u8,
    glonass: bool,
    time_field: u32,
    sync: u32,
    sats: &[(u8, SatFields)],
    sigs: &[u8],
    mask: &[u32],
    cells: &[CellFields],
) -> Payload {
    let mut payload = header(0, number, glonass, time_field, sync);
    let ids: Vec<u8> = sats.iter().map(|(id, _)| *id).collect();
    masks(&mut payload, &ids, sigs, mask);
    let (pr_bits, cp_bits, lock_bits, cnr_bits, rates) = widths(kind);
    for (_, sat) in sats {
        payload.put(8, sat.rough);
    }
    if rates {
        for (_, sat) in sats {
            payload.put(4, sat.extended);
        }
    }
    for (_, sat) in sats {
        payload.put(10, sat.fine);
    }
    if rates {
        for (_, sat) in sats {
            payload.put_signed(14, sat.rate);
        }
    }
    for cell in cells {
        payload.put_signed(pr_bits, cell.pseudorange);
    }
    for cell in cells {
        payload.put_signed(cp_bits, cell.phase);
    }
    for cell in cells {
        payload.put(lock_bits, cell.lock);
    }
    for cell in cells {
        payload.put(1, cell.half);
    }
    for cell in cells {
        payload.put(cnr_bits, cell.cnr);
    }
    if rates {
        for cell in cells {
            payload.put_signed(15, cell.rate);
        }
    }
    payload
}

/// Satellite 5, signal 1C: rough range 70 (70 ms of light, 20985472.06 m), fine range 512
/// (0.5 ms, 149896.229 m), so the range is 21135368.289 m; rate 100 m/s.
const SAT5: SatFields = SatFields {
    rough: 70,
    extended: 15,
    fine: 512,
    rate: 100,
};

/// MSM7 cell: pseudorange 2^18 * 2^-29 ms = 146.3830361 m, phase range 2^22 * 2^-31 ms
/// = 585.5321445 m, lock 100, half-cycle flag 1, 720 * 0.0625 = 45 dB-Hz, fine rate
/// 5000 * 0.0001 = 0.5 m/s.
const CELL7: CellFields = CellFields {
    pseudorange: 262_144,
    phase: 4_194_304,
    lock: 100,
    half: 1,
    cnr: 720,
    rate: 5000,
};

/// The epoch of a frame: the decoder output must be an epoch.
fn epoch_of(decoder: &mut Rtcm3Decoder, payload: &Payload) -> ObsEpoch {
    match decoder.decode_frame(&payload.frame()) {
        Ok(Rtcm3Output::Epoch(epoch)) => epoch,
        other => panic!("no epoch: {other:?}"),
    }
}

/// MSM7 of GPS (1077), one satellite, one signal (id 2, L1 C). The values, by hand in
/// double arithmetic (outside this code): pseudorange 21135368.289 + 146.3830361 =
/// 21135514.672036 m; phase (21135368.289 + 585.5321445) * 1575.42e6 / 299792458 =
/// 111070186.992187 cycles; Doppler -(100 + 0.5) * 1575.42e6 / 299792458 = -528.1310646 Hz,
/// rounded to a float (C `D` is a float): -528.1310424804688. LLI: lock 100 is not below
/// the stored 0, no slip, plus 2 for the half-cycle flag.
#[test]
fn msm7_gives_the_values_of_the_cell() {
    let payload = message(
        1077,
        7,
        false,
        515_221_000,
        0,
        &[(5, SAT5)],
        &[2],
        &[1],
        &[CELL7],
    );
    let epoch = epoch_of(&mut gps_decoder(), &payload);
    assert_eq!(epoch.time.to_gps_week(), (1562, 515_221.0));
    assert_eq!(epoch.satellites.len(), 1);
    let sat = &epoch.satellites[0];
    assert_eq!(sat.satellite, Satellite::new(System::Gps, 5).unwrap());
    assert_eq!(sat.signals.len(), 1);
    let signal = &sat.signals[0];
    assert_eq!(signal.code, Code::L1C);
    assert!((signal.pseudorange.unwrap() - 21_135_514.672_036).abs() < 1e-5);
    assert!((signal.phase.unwrap() - 111_070_186.992_187).abs() < 1e-5);
    assert_eq!(signal.doppler, Some(-528.131_042_480_468_8));
    assert_eq!(signal.snr, Some(45.0));
    assert_eq!(signal.lli, 2);
}

/// The cell of MSM4, MSM5, MSM6 and MSM7 with the same values: pseudorange 146.3830361 m
/// (2^13 * 2^-24 ms for 15 bits, 2^18 * 2^-29 for 20 bits), phase range 585.5321445 m
/// (2^20 * 2^-29 ms for 22 bits, 2^22 * 2^-31 for 24 bits) and 40 dB-Hz (40 for 6 bits,
/// 640 * 0.0625 for 10 bits). With the satellite of `SAT5` all four give the pseudorange
/// and the phase of `msm7_gives_the_values_of_the_cell`.
fn same_cell(kind: u8) -> CellFields {
    let low = kind < 6;
    CellFields {
        pseudorange: if low { 8192 } else { 262_144 },
        phase: if low { 1_048_576 } else { 4_194_304 },
        lock: 5,
        half: 0,
        cnr: if low { 40 } else { 640 },
        rate: 5000,
    }
}

/// MSM4 to MSM7 give the same values from their own field widths and units. Only MSM5 and
/// MSM7 give the Doppler (-528.1310425 Hz as above). The lock time 5 is no slip and the
/// half-cycle flag is 0, so the LLI is 0.
#[test]
fn the_four_layouts_give_the_same_values() {
    for kind in 4..=7_u8 {
        let number = 1070 + u16::from(kind);
        let cell = same_cell(kind);
        let payload = message(
            number,
            kind,
            false,
            515_221_000,
            0,
            &[(5, SAT5)],
            &[2],
            &[1],
            &[cell],
        );
        let epoch = epoch_of(&mut gps_decoder(), &payload);
        let signal = &epoch.satellites[0].signals[0];
        assert!((signal.pseudorange.unwrap() - 21_135_514.672_036).abs() < 1e-5);
        assert!((signal.phase.unwrap() - 111_070_186.992_187).abs() < 1e-5);
        assert_eq!(signal.snr, Some(40.0));
        assert_eq!(signal.lli, 0);
        let rates = kind == 5 || kind == 7;
        assert_eq!(signal.doppler.is_some(), rates);
        if rates {
            assert_eq!(signal.doppler, Some(-528.131_042_480_468_8));
        }
    }
}

/// The invalid markers (`src/rtcm3.c:2390`, `2397-2415`): the rough range 255 gives range
/// 0, so no pseudorange and no phase even when their fields are valid; the other markers
/// of MSM7 are -524288 (pseudorange), -8388608 (phase) and -16384 (fine rate). A value
/// that is not marked is kept: the phase here, with the pseudorange marked.
#[test]
fn invalid_fields_give_no_value() {
    let no_range = SatFields { rough: 255, ..SAT5 };
    let payload = message(
        1077,
        7,
        false,
        515_221_000,
        0,
        &[(5, no_range)],
        &[2],
        &[1],
        &[CELL7],
    );
    let epoch = epoch_of(&mut gps_decoder(), &payload);
    let signal = &epoch.satellites[0].signals[0];
    assert_eq!((signal.pseudorange, signal.phase), (None, None));
    // the Doppler needs only the fine rate: the rate of the satellite is read as is
    assert!(signal.doppler.is_some());
    let marked = CellFields {
        pseudorange: -524_288,
        rate: -16_384,
        ..CELL7
    };
    let payload = message(
        1077,
        7,
        false,
        515_221_000,
        0,
        &[(5, SAT5)],
        &[2],
        &[1],
        &[marked],
    );
    let epoch = epoch_of(&mut gps_decoder(), &payload);
    let signal = &epoch.satellites[0].signals[0];
    assert_eq!(signal.pseudorange, None);
    assert!((signal.phase.unwrap() - 111_070_186.992_187).abs() < 1e-5);
    assert_eq!(signal.doppler, None);
    let marked = CellFields {
        phase: -8_388_608,
        ..CELL7
    };
    let payload = message(
        1077,
        7,
        false,
        515_221_000,
        0,
        &[(5, SAT5)],
        &[2],
        &[1],
        &[marked],
    );
    let epoch = epoch_of(&mut gps_decoder(), &payload);
    let signal = &epoch.satellites[0].signals[0];
    assert_eq!(signal.phase, None);
    assert!(signal.pseudorange.is_some());
}

/// A one-cell MSM7 message of GPS satellite `id` at the time of week `ms` with the flag
/// `sync`.
fn gps_msm7(id: u8, ms: u32, sync: u32) -> Payload {
    message(
        1077,
        7,
        false,
        ms,
        sync,
        &[(id, SAT5)],
        &[2],
        &[1],
        &[CELL7],
    )
}

/// The prns of an epoch.
fn prns(epoch: &ObsEpoch) -> Vec<u8> {
    epoch.satellites.iter().map(|s| s.satellite.prn()).collect()
}

/// The flag "more messages follow" 1 gives no data and keeps the records; the message with
/// 0 gives the epoch with the satellites of both (`return sync?0:1`, `src/rtcm3.c:2418`).
#[test]
fn the_epoch_ends_with_the_message_that_has_flag_0() {
    let mut decoder = gps_decoder();
    let first = gps_msm7(5, 515_221_000, 1);
    assert_eq!(
        decoder.decode_frame(&first.frame()).unwrap(),
        Rtcm3Output::NoData
    );
    assert!(!decoder.obs_complete);
    let epoch = epoch_of(&mut decoder, &gps_msm7(7, 515_221_000, 0));
    assert_eq!(prns(&epoch), [5, 7]);
    assert!(decoder.obs_complete);
}

/// A message of another time starts a new epoch (`src/rtcm3.c:2223-2226`), and a finished
/// epoch is cleared by the next header (`2285`).
#[test]
fn a_new_time_or_a_finished_epoch_starts_a_new_epoch() {
    let mut decoder = gps_decoder();
    decoder
        .decode_frame(&gps_msm7(5, 515_221_000, 1).frame())
        .unwrap();
    let epoch = epoch_of(&mut decoder, &gps_msm7(7, 515_222_000, 0));
    assert_eq!(prns(&epoch), [7]);
    assert_eq!(epoch.time.to_gps_week(), (1562, 515_222.0));
    // the epoch is finished: the next message of the same time starts again
    let epoch = epoch_of(&mut decoder, &gps_msm7(9, 515_222_000, 0));
    assert_eq!(prns(&epoch), [9]);
}

/// BeiDou time is 14 s behind: the same raw time is a later time than GPS, so it does not
/// join the GPS epoch and the epoch holds only BeiDou (the reason that C writes only the
/// BeiDou records of a stream that sends GPS time in all messages).
#[test]
fn beidou_does_not_join_a_gps_epoch_of_the_same_raw_time() {
    let mut decoder = gps_decoder();
    decoder
        .decode_frame(&gps_msm7(5, 515_221_000, 1).frame())
        .unwrap();
    let beidou = message(
        1127,
        7,
        false,
        515_221_000,
        0,
        &[(3, SAT5)],
        &[2],
        &[1],
        &[CELL7],
    );
    let epoch = epoch_of(&mut decoder, &beidou);
    assert_eq!(epoch.satellites.len(), 1);
    assert_eq!(epoch.satellites[0].satellite.system(), System::BeiDou);
    assert_eq!(epoch.time.to_gps_week(), (1562, 515_235.0));
}

/// The cell mask has holes: the cells run satellite by satellite over the signals that the
/// mask keeps (`src/rtcm3.c:2248-2272`). Satellites 5 and 7 and signals 2 and 3 with the
/// mask `1 0 0 1`: cell 0 is satellite 5 with 1C, cell 1 is satellite 7 with 1P (its
/// pseudorange 2^17 * 2^-29 ms = 73.19151807 m, so 21135368.289 + 73.191518 =
/// 21135441.480518 m). Satellite 40 has no GPS number and its cell is skipped.
#[test]
fn the_cells_follow_the_mask() {
    let second = CellFields {
        pseudorange: 131_072,
        ..CELL7
    };
    let sats = [(5, SAT5), (7, SAT5), (40, SAT5)];
    let mask = [1, 0, 0, 1, 1, 0];
    let cells = [CELL7, second, CELL7];
    let payload = message(
        1077,
        7,
        false,
        515_221_000,
        0,
        &sats,
        &[2, 3],
        &mask,
        &cells,
    );
    let epoch = epoch_of(&mut gps_decoder(), &payload);
    assert_eq!(prns(&epoch), [5, 7]);
    let first = &epoch.satellites[0].signals;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].code, Code::L1C);
    assert!((first[0].pseudorange.unwrap() - 21_135_514.672_036).abs() < 1e-5);
    let signal = &epoch.satellites[1].signals[0];
    assert_eq!(signal.code, Code::L1P);
    assert!((signal.pseudorange.unwrap() - 21_135_441.480_518).abs() < 1e-5);
}

/// Two signals of GPS L1 (1C and 1P): C takes slot 0 and P the first extended slot, so the
/// signals come in the order of the slots (C, then P), each with its own cell.
#[test]
fn signals_take_their_slots() {
    let second = CellFields {
        pseudorange: 131_072,
        ..CELL7
    };
    let cells = [CELL7, second];
    let payload = message(
        1077,
        7,
        false,
        515_221_000,
        0,
        &[(5, SAT5)],
        &[2, 3],
        &[1, 1],
        &cells,
    );
    let epoch = epoch_of(&mut gps_decoder(), &payload);
    let signals = &epoch.satellites[0].signals;
    let codes: Vec<Code> = signals.iter().map(|s| s.code).collect();
    assert_eq!(codes, [Code::L1C, Code::L1P]);
    assert!((signals[0].pseudorange.unwrap() - 21_135_514.672_036).abs() < 1e-5);
    assert!((signals[1].pseudorange.unwrap() - 21_135_441.480_518).abs() < 1e-5);
}

/// A lock time that is smaller than the last one is a slip (`lossoflock`,
/// `src/rtcm3.c:244-249`): 10 then 5 gives LLI 0 then 1; no half-cycle flag here.
#[test]
fn a_smaller_lock_time_is_a_slip() {
    let mut decoder = gps_decoder();
    let cell = |lock| CellFields {
        lock,
        half: 0,
        ..CELL7
    };
    let first = message(
        1077,
        7,
        false,
        515_221_000,
        0,
        &[(5, SAT5)],
        &[2],
        &[1],
        &[cell(10)],
    );
    assert_eq!(
        epoch_of(&mut decoder, &first).satellites[0].signals[0].lli,
        0
    );
    let second = message(
        1077,
        7,
        false,
        515_222_000,
        0,
        &[(5, SAT5)],
        &[2],
        &[1],
        &[cell(5)],
    );
    assert_eq!(
        epoch_of(&mut decoder, &second).satellites[0].signals[0].lli,
        1
    );
}

/// The decoder of the GLONASS tests: GPS 2009-12-18 23:07:00, as the time of day test.
fn glonass_decoder() -> Rtcm3Decoder {
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(
        Time::from_calendar(CalendarFields::from_raw([
            2009.0, 12.0, 18.0, 23.0, 7.0, 0.0,
        ]))
        .unwrap(),
    );
    decoder
}

/// An MSM5 message of GLONASS satellite `id` with extended information `extended`: one
/// signal (id 2, L1 C) and the cell of `same_cell`.
fn glonass_msm5(id: u8, extended: u32) -> Payload {
    let sat = SatFields { extended, ..SAT5 };
    message(
        1085,
        5,
        true,
        7_600_000,
        0,
        &[(id, sat)],
        &[2],
        &[1],
        &[same_cell(5)],
    )
}

/// The first signal of the first satellite of the epoch of a message.
fn first_signal(decoder: &mut Rtcm3Decoder, payload: &Payload) -> SignalObs {
    epoch_of(decoder, payload).satellites[0].signals[0].clone()
}

/// The extended information 10 is the channel 3 (10 - 7, `src/rtcm3.c:2236`): the G1
/// frequency is 1602 MHz + 3 * 0.5625 MHz = 1603.6875 MHz, so the phase is
/// (21135368.289 + 585.5321445) * 1603.6875e6 / 299792458 = 113063100.952148 cycles and
/// the Doppler -(100 + 0.5) * 1603.6875e6 / 299792458 = -537.607238 Hz (a float). The
/// channel is stored: a later message with 15 ("not known") and 14 take it.
#[test]
fn glonass_channel_comes_from_the_extended_information_and_is_kept() {
    let mut decoder = glonass_decoder();
    let signal = first_signal(&mut decoder, &glonass_msm5(3, 10));
    assert!((signal.phase.unwrap() - 113_063_100.952_148).abs() < 1e-4);
    assert_eq!(signal.doppler, Some(-537.607_238_769_531_2));
    let satellite = Satellite::new(System::Glonass, 3).unwrap();
    assert_eq!(decoder.glonass_channel(satellite), Some(3));
    for extended in [15, 14] {
        let signal = first_signal(&mut decoder, &glonass_msm5(3, extended));
        assert!((signal.phase.unwrap() - 113_063_100.952_148).abs() < 1e-4);
    }
}

/// A satellite with no channel known has the frequency 0 (`fcn=-8`, `src/rtcm3.c:2234`,
/// `2252`): the pseudorange is kept, the phase and the Doppler are 0, so `None`.
#[test]
fn glonass_without_a_channel_has_no_phase() {
    let signal = first_signal(&mut glonass_decoder(), &glonass_msm5(3, 15));
    assert!(signal.pseudorange.is_some());
    assert_eq!((signal.phase, signal.doppler), (None, None));
}

/// A message 1020 with the channel field 12 (channel 5) for slot 5.
fn glonass_ephemeris_1020(prn: u32) -> Payload {
    // 12 bits of number and 348 of body: 45 bytes; the fields after the channel are 0.
    let mut payload = Payload::new(45, 1020);
    payload.put(6, prn);
    payload.put(5, 12);
    payload
}

/// The order of the channel sources (`src/rtcm3.c:2235-2246`): the extended information
/// first, then the stored ephemeris, then the stored channel. Slot 5 has channel 5 in its
/// ephemeris (frequency 1602 MHz + 5 * 0.5625 MHz: phase 113142415.649414 cycles). With
/// the information 15 the ephemeris gives it, also when an earlier message stored channel
/// 3 in the channel table; the information 10 wins over the ephemeris.
#[test]
fn glonass_channel_order_is_information_then_ephemeris_then_table() {
    let mut decoder = glonass_decoder();
    // the table holds channel 3 for slot 5
    first_signal(&mut decoder, &glonass_msm5(5, 10));
    let output = decoder.decode_frame(&glonass_ephemeris_1020(5).frame());
    assert!(matches!(output, Ok(Rtcm3Output::Navigation(_))));
    let signal = first_signal(&mut decoder, &glonass_msm5(5, 15));
    assert!((signal.phase.unwrap() - 113_142_415.649_414).abs() < 1e-4);
    let signal = first_signal(&mut decoder, &glonass_msm5(5, 10));
    assert!((signal.phase.unwrap() - 113_063_100.952_148).abs() < 1e-4);
    // the ephemeris does not change the table
    let satellite = Satellite::new(System::Glonass, 5).unwrap();
    assert_eq!(decoder.glonass_channel(satellite), Some(3));
}

/// MSM1 to MSM3 (1071 to 1073) read the header only (`decode_msm0`, `src/rtcm3.c:2358`):
/// no record is added, and the flag ends the epoch that the earlier messages built.
#[test]
fn msm1_to_msm3_end_the_epoch_without_records() {
    let mut decoder = gps_decoder();
    decoder
        .decode_frame(&gps_msm7(5, 515_221_000, 1).frame())
        .unwrap();
    let mut payload = header(HEAD_SIZE, 1073, false, 515_221_000, 1);
    masks(&mut payload, &[5], &[2], &[1]);
    assert_eq!(
        decoder.decode_frame(&payload.frame()).unwrap(),
        Rtcm3Output::NoData
    );
    let mut payload = header(HEAD_SIZE, 1071, false, 515_221_000, 0);
    masks(&mut payload, &[7], &[2], &[1]);
    let epoch = epoch_of(&mut decoder, &payload);
    assert_eq!(prns(&epoch), [5]);
}

/// A message that holds the header but not the data of its cells is no error: it adds no
/// record and returns the flag (`src/rtcm3.c:2378-2384`). The payload of the MSM7 message
/// of one cell has 12 + 157 + 1 = 170 bits up to the data and 36 + 80 = 116 bits of data
/// (8 + 4 + 10 + 14 for the satellite, 20 + 24 + 10 + 1 + 10 + 15 for the cell): 286
/// bits. 35 bytes hold 280 bits and 36 bytes hold 288 bits.
#[test]
fn a_message_with_missing_data_adds_nothing() {
    let full = gps_msm7(5, 515_221_000, 0);
    assert_eq!(full.bytes.len(), 36);
    let short = Rtcm3Frame::from_payload(&full.bytes[..35]).unwrap();
    let mut decoder = gps_decoder();
    let Ok(Rtcm3Output::Epoch(epoch)) = decoder.decode_frame(&short) else {
        panic!("no epoch");
    };
    assert!(epoch.satellites.is_empty());
    let more = gps_msm7(5, 515_221_000, 1);
    let short = Rtcm3Frame::from_payload(&more.bytes[..35]).unwrap();
    assert_eq!(decoder.decode_frame(&short).unwrap(), Rtcm3Output::NoData);
    assert!(!decoder.obs_complete);
}

/// The numbers: 1078 to 1080 and the other gaps of the groups have no decoder; 1137 is
/// NavIC MSM7 (satellite 3, signal 2 is 1D, `src/rtcm3.c:2840`), 1117 QZSS (id 1 is PRN 193)
/// and 1107 SBAS (id 1 is PRN 120, signal 2 is 1C).
#[test]
fn the_numbers_of_the_systems() {
    let mut decoder = gps_decoder();
    for number in [1078, 1080, 1088, 1138] {
        let payload = header(HEAD_SIZE, number, false, 515_221_000, 0);
        assert_eq!(
            decoder.decode_frame(&payload.frame()).unwrap(),
            Rtcm3Output::NoData
        );
    }
    for (number, id, system, prn) in [
        (1137, 3, System::Navic, 3),
        (1117, 1, System::Qzss, 193),
        (1107, 1, System::Sbas, 120),
    ] {
        let sats = [(id, SAT5)];
        let payload = message(
            number,
            7,
            false,
            515_221_000,
            0,
            &sats,
            &[2],
            &[1],
            &[CELL7],
        );
        let epoch = epoch_of(&mut decoder, &payload);
        assert_eq!(epoch.satellites.len(), 1);
        assert_eq!(epoch.satellites[0].satellite.system(), system);
        assert_eq!(epoch.satellites[0].satellite.prn(), prn);
        assert!(epoch.satellites[0].signals[0].pseudorange.is_some());
    }
}

/// The Doppler of an earlier epoch does not stay: a satellite that comes back in the next
/// epoch with a message that has no rates (MSM4) has no Doppler.
#[test]
fn a_doppler_does_not_stay_in_the_next_epoch() {
    let mut decoder = gps_decoder();
    let signal = first_signal(&mut decoder, &gps_msm7(5, 515_221_000, 0));
    assert!(signal.doppler.is_some());
    let next = message(
        1074,
        4,
        false,
        515_222_000,
        0,
        &[(5, SAT5)],
        &[2],
        &[1],
        &[same_cell(4)],
    );
    assert_eq!(first_signal(&mut decoder, &next).doppler, None);
}

/// A message 1004 of the time of week `ms` with the flag `sync` and the GPS satellites
/// `prns`: the header of C `decode_head1001` (`src/rtcm3.c:301-316`: station 611,
/// smoothing 0, interval 0) and per satellite the fields of `decode_type1004`
/// (`404-415`), all 0. Such a satellite has a record with codes and no value.
fn gps_1004(ms: u32, sync: u32, prns: &[u8]) -> Payload {
    let mut payload = Payload::new(0, 1004);
    payload.put(12, 611);
    payload.put(30, ms);
    payload.put(1, sync);
    payload.put(5, prns.len() as u32);
    payload.put(1, 0);
    payload.put(3, 0);
    for &prn in prns {
        payload.put(6, u32::from(prn));
        for width in [1, 24, 20, 7, 8, 8, 2, 14, 20, 7, 8] {
            payload.put(width, 0);
        }
    }
    payload
}

/// A legacy message that ends the epoch gives the Doppler of the MSM records: C keeps
/// `D` in the record (`src/rtcm3.c:2263-2266`); 1004 does not clear the unfinished
/// epoch (`307`) and does not write `D` (`394-453`). Value as in
/// `msm7_gives_the_values_of_the_cell`.
#[test]
fn a_legacy_message_that_ends_the_epoch_keeps_the_msm_doppler() {
    let mut decoder = gps_decoder();
    let first = decoder.decode_frame(&gps_msm7(5, 515_221_000, 1).frame());
    assert_eq!(first.unwrap(), Rtcm3Output::NoData);
    let epoch = epoch_of(&mut decoder, &gps_1004(515_221_000, 0, &[]));
    assert_eq!(prns(&epoch), [5]);
    let doppler = epoch.satellites[0].signals[0].doppler;
    assert_eq!(doppler, Some(-528.131_042_480_468_8));
}

/// A record made after a legacy header cleared the epoch has no old Doppler: 1077 with
/// flag 0 ends the epoch; 1004 of the same time with flag 1 clears it (`307`) and adds
/// G07; 1077 of the same time with the fine rate marked invalid (-16384) adds G05 as a
/// new record, `D` 0 (`270`), and writes no `D` (`2263`).
#[test]
fn a_new_record_after_a_legacy_clear_has_no_old_doppler() {
    let mut decoder = gps_decoder();
    let signal = first_signal(&mut decoder, &gps_msm7(5, 515_221_000, 0));
    assert!(signal.doppler.is_some());
    let header = decoder.decode_frame(&gps_1004(515_221_000, 1, &[7]).frame());
    assert_eq!(header.unwrap(), Rtcm3Output::NoData);
    let marked = CellFields {
        rate: -16_384,
        ..CELL7
    };
    let again = message(
        1077,
        7,
        false,
        515_221_000,
        0,
        &[(5, SAT5)],
        &[2],
        &[1],
        &[marked],
    );
    let epoch = epoch_of(&mut decoder, &again);
    assert_eq!(prns(&epoch), [7, 5]);
    let signal = &epoch.satellites[1].signals[0];
    assert_eq!(signal.code, Code::L1C);
    assert!(signal.pseudorange.is_some());
    assert_eq!(signal.doppler, None);
}

/// A frame with a good CRC and a payload of 1 byte whose number, read from the bits that
/// run into the CRC as C does (`src/rtcm3.c:2729`), is 1077: the payload byte is 0x43 and
/// the CRC starts with the nibble 0x5, so the 12 bits are 0x435. The 6 reserved bits are
/// 010001, which C does not read; with them the CRC is 0x5774D1 (CRC-24Q of
/// `D3 44 01 43`, computed outside this code).
const SHORT_1077: [u8; 7] = [0xD3, 0x44, 0x01, 0x43, 0x57, 0x74, 0xD1];

/// The decoder output of a byte stream.
fn outputs(bytes: &[u8]) -> Vec<Rtcm3Output> {
    let mut reader = crate::rtcm3::Rtcm3Reader::new();
    let mut decoder = gps_decoder();
    reader.push(bytes);
    let mut out = Vec::new();
    while let Some(frame) = reader.next_frame() {
        out.push(decoder.decode_frame(&frame).unwrap());
    }
    out
}

/// A short frame that C reads as 1077 clears a finished epoch before its length check
/// (`src/rtcm3.c:2285`). The reader drops the frame, so the decoder keeps the finished
/// epoch until the next MSM header, which clears it the same way: the outputs equal
/// those of the stream without the short frame.
#[test]
fn short_frame_with_an_msm_number_changes_no_output() {
    let epoch1 = gps_msm7(5, 515_221_000, 0).frame();
    let epoch2 = gps_msm7(7, 515_222_000, 0).frame();
    let mut plain = epoch1.to_bytes();
    plain.extend(epoch2.to_bytes());
    let mut with_short = epoch1.to_bytes();
    with_short.extend(SHORT_1077);
    with_short.extend(epoch2.to_bytes());
    let expected = outputs(&plain);
    assert_eq!(expected.len(), 2);
    assert!(matches!(expected[0], Rtcm3Output::Epoch(_)));
    assert_eq!(outputs(&with_short), expected);
    let mut reader = crate::rtcm3::Rtcm3Reader::new();
    reader.push(&SHORT_1077);
    assert!(reader.next_frame().is_none());
    assert_eq!(reader.stats().short_frames, 1);
}

/// Slots of the codes of `ids` in `system` with the given code options.
fn slots_with(system: System, ids: &[u8], chosen: &[(System, Code)]) -> Vec<Option<usize>> {
    let mut options = CodeOptions::default();
    for &(system, code) in chosen {
        assert!(options.choose(system, code));
    }
    signal_index(system, &codes(system, ids), &options)
}

/// Code options change the choice of `sigindex` (`src/rtcm3.c:2140`, `getcodepri`
/// `src/rtkcmn.c:836`). GPS 2W (id 10) and 2X (id 17): by the table 2W wins (priority
/// 11 against 5); with `L2X` chosen 2X has 15 and 2W has 0, so 2W is extended (slot
/// `NFREQ`) and 2X takes slot 1. GPS 1C (id 2) and 1W (id 4): 1C wins by the table; with
/// `L1W` chosen, 1W takes slot 0. GLONASS 1C (id 2) and 1P (id 3): with `L1P` chosen, 1P
/// takes slot 0.
#[test]
fn code_options_choose_the_slot() {
    assert_eq!(
        slots_with(System::Gps, &[10, 17], &[]),
        [Some(1), Some(NFREQ)]
    );
    assert_eq!(
        slots_with(System::Gps, &[10, 17], &[(System::Gps, Code::L2X)]),
        [Some(NFREQ), Some(1)]
    );
    assert_eq!(
        slots_with(System::Gps, &[2, 4], &[(System::Gps, Code::L1W)]),
        [Some(NFREQ), Some(0)]
    );
    assert_eq!(
        slots_with(System::Glonass, &[2, 3], &[(System::Glonass, Code::L1P)]),
        [Some(NFREQ), Some(0)]
    );
    // an option of another system changes nothing
    assert_eq!(
        slots_with(System::Gps, &[10, 17], &[(System::Qzss, Code::L2X)]),
        [Some(1), Some(NFREQ)]
    );
}

/// The decoder with `-INVPRR`.
fn inverting_decoder() -> Rtcm3Decoder {
    let mut decoder = gps_decoder();
    decoder.set_options(Rtcm3Options {
        invert_phase_range_rate: true,
        ..Rtcm3Options::default()
    });
    decoder
}

/// A message with the satellite rate and the fine rate of the cell given.
fn rate_message(kind: u8, rate: i32, fine: i32) -> Payload {
    let number = 1070 + u16::from(kind);
    let sat = SatFields { rate, ..SAT5 };
    let cell = CellFields {
        rate: fine,
        ..same_cell(kind)
    };
    message(
        number,
        kind,
        false,
        515_221_000,
        0,
        &[(5, sat)],
        &[2],
        &[1],
        &[cell],
    )
}

/// `-INVPRR` negates the rate and the fine rate of MSM7 (`src/rtcm3.c:2582`, `2607`), so
/// the Doppler of `msm7_gives_the_values_of_the_cell` (-(100 + 0.5) * f / c) has the
/// other sign: 528.1310424804688 (the negation is exact).
#[test]
fn invprr_negates_the_msm7_doppler() {
    let signal = first_signal(&mut inverting_decoder(), &rate_message(7, 100, 5000));
    assert_eq!(signal.doppler, Some(528.131_042_480_468_8));
}

/// MSM5 has no such test (`src/rtcm3.c:2456-2481`): the Doppler stays.
#[test]
fn invprr_does_not_change_msm5() {
    let signal = first_signal(&mut inverting_decoder(), &rate_message(5, 100, 5000));
    assert_eq!(signal.doppler, Some(-528.131_042_480_468_8));
}

/// An invalid fine rate (-16384) gives no Doppler, with the option or without
/// (`src/rtcm3.c:2263`). An invalid satellite rate (-8192) stays 0 and is not negated
/// (`2580-2583`), so only the fine rate counts: without the option -(0 + 0.5) * f / c =
/// -2.6275177001953125 (a float), with it the other sign.
#[test]
fn invprr_keeps_the_invalid_values_of_msm7() {
    let invalid_fine = rate_message(7, 100, -16_384);
    assert_eq!(
        first_signal(&mut inverting_decoder(), &invalid_fine).doppler,
        None
    );
    assert_eq!(
        first_signal(&mut gps_decoder(), &invalid_fine).doppler,
        None
    );
    let invalid_rate = rate_message(7, -8192, 5000);
    let plain = first_signal(&mut gps_decoder(), &invalid_rate);
    assert_eq!(plain.doppler, Some(-2.627_517_700_195_312_5));
    let inverted = first_signal(&mut inverting_decoder(), &invalid_rate);
    assert_eq!(inverted.doppler, Some(2.627_517_700_195_312_5));
}

// Source-derived: sigindex considers all mask signals before cell presence, and
// save_msm_obs writes only present cells (rtcm3.c:2126-2162,2214,2248-2270).
#[test]
fn source_slots_preserve_missing_preferred_cells_and_priority_zero() {
    for kind in 4..=7 {
        let mut decoder = gps_decoder();
        let payload = message(
            1070 + u16::from(kind),
            kind,
            false,
            515_221_000,
            0,
            &[(5, SAT5)],
            &[2, 3],
            &[0, 1],
            &[same_cell(kind)],
        );
        let epoch = epoch_of(&mut decoder, &payload);
        let satellite = &epoch.satellites[0];
        assert_eq!(satellite.source_signal(0), None);
        assert_eq!(satellite.source_signal(4).unwrap().code, Code::L1P);
        assert_eq!(
            satellite.pseudorange(0, epoch.code_selection.as_ref()),
            None
        );
        let mut decoder = gps_decoder();
        decoder.set_options(super::super::Rtcm3Options::from_options("-GL1W").unwrap());
        let payload = message(
            1070 + u16::from(kind),
            kind,
            false,
            515_221_000,
            0,
            &[(5, SAT5)],
            &[2],
            &[1],
            &[same_cell(kind)],
        );
        let epoch = epoch_of(&mut decoder, &payload);
        assert_eq!(epoch.satellites[0].source_signal(0), None);
        assert_eq!(
            epoch.satellites[0].source_signal(4).unwrap().code,
            Code::L1C
        );
    }
}

#[test]
fn source_slots_keep_late_preferred_signal_and_mixed_equal_codes() {
    let mut decoder = gps_decoder();
    decoder.set_options(super::super::Rtcm3Options::from_options("-GL2X").unwrap());
    let payload = message(
        1077,
        7,
        false,
        515_221_000,
        0,
        &[(5, SAT5)],
        &[10, 17],
        &[1, 1],
        &[CELL7, CELL7],
    );
    let epoch = epoch_of(&mut decoder, &payload);
    assert_eq!(
        epoch.satellites[0].source_signal(1).unwrap().code,
        Code::L2X
    );
    assert_eq!(
        epoch.satellites[0].source_signal(4).unwrap().code,
        Code::L2W
    );
    let mut decoder = gps_decoder();
    decoder.set_options(super::super::Rtcm3Options::from_options("-GL1P").unwrap());
    let payload = message(
        1077,
        7,
        false,
        515_221_000,
        1,
        &[(5, SAT5)],
        &[2, 3],
        &[1, 1],
        &[CELL7, CELL7],
    );
    decoder.decode_frame(&payload.frame()).unwrap();
    let epoch = epoch_of(&mut decoder, &gps_1004(515_221_000, 0, &[5]));
    let satellite = &epoch.satellites[0];
    assert_eq!(satellite.source_signal(0).unwrap().code, Code::L1C);
    assert_eq!(satellite.source_signal(4).unwrap().code, Code::L1C);
    assert_eq!(satellite.source_signal(0).unwrap().pseudorange, None);
    assert!(satellite.source_signal(4).unwrap().pseudorange.is_some());
    assert_eq!(
        satellite.pseudorange(0, epoch.code_selection.as_ref()),
        None
    );
}
