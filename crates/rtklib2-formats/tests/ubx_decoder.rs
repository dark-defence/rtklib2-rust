//! Task RR-98: the one UBX decoder `UbxDecoder` against the test oracle `decode_ubx_log`
//! (the input loop of the C program `convbin`, `tests/convbin/mod.rs`).
//!
//! The made-up frames use the layouts of UBX-22008968 R01: UBX-RXM-RAWX is 3.17.6 and
//! UBX-RXM-SFRBX is 3.17.9.1. The rules of the routing are the module documentation of
//! `rtklib2_formats::ubx::decoder`. A test here proves that the decoder and the oracle
//! agree; both use the same message decoders, so it says nothing about the message
//! decoders (the tests of those are in `src/ubx/`). The local test is the last one.

mod common;
mod convbin;
mod local_record;

use convbin::decode_ubx_log;
use local_record::{
    LOCAL_RECORD, ZEDF9P_20261205, ZEDF9P_20261205_COUNTS, local_file, quiet_panics,
    read_local_record, ubx_log_relative,
};
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::raw::{RawDecoder, RawEvent};
use rtklib2_formats::ubx::decoder::{DecoderStats, EARLY_SUBFRAME_LIMIT, UbxDecoder};
use rtklib2_formats::ubx::rawx::Rawx;
use rtklib2_formats::ubx::sfrbx::Sfrbx;
use rtklib2_formats::ubx::{Frame, FrameReader, Message};

/// Size of the RAWX header (3.17.6): rcvTow (8), week (2), leapS (1), numMeas (1),
/// recStat (1), version (1), reserved (2).
const RAWX_HEADER_LEN: usize = 16;
/// Size of one RAWX measurement block (3.17.6).
const RAWX_MEASUREMENT_LEN: usize = 32;
/// Byte offsets in the RAWX header (3.17.6).
const RAWX_WEEK_AT: usize = 8;
const RAWX_NUM_MEAS_AT: usize = 11;
/// Byte offsets in a measurement block (3.17.6).
const MEAS_PR_AT: usize = 0;
const MEAS_GNSS_ID_AT: usize = 20;
const MEAS_SV_ID_AT: usize = 21;
const MEAS_FREQ_ID_AT: usize = 23;
const MEAS_CNO_AT: usize = 26;
const MEAS_TRK_STAT_AT: usize = 30;
/// `trkStat` bit 0: pseudorange valid (3.17.6).
const TRK_PR_VALID: u8 = 1;
/// `gnssId` of GPS and of GLONASS (UBX-22008968 R01, section 1.5.4).
const GNSS_GPS: u8 = 0;
const GNSS_GLONASS: u8 = 6;
/// `freqId` 9 is the GLONASS channel 2: `freqId - 7` (3.17.6).
const FREQ_ID_CHANNEL_2: u8 = 9;
/// Size of the SFRBX header before the words (3.17.9.1) and the offset of `numWords`.
const SFRBX_HEADER_LEN: usize = 8;
const SFRBX_NUM_WORDS_AT: usize = 4;
/// A week and a time of week of the made-up epochs.
const TEST_WEEK: u16 = 2447;
const TEST_TOW: f64 = 1.0e3;
/// A class that is not RXM.
const OTHER_CLASS: u8 = 0x01;
/// The piece sizes of the epic: 1, 7 and 4096 bytes.
const PIECE_SIZES: [usize; 3] = [1, 7, 1 << 12];
/// Words of a GPS LNAV subframe in SFRBX: 10 words; each word has 24 data bits above 6
/// parity bits (doc of `navmsg::gps_lnav`, `GpsLnav::push`).
const LNAV_WORDS: usize = 10;

fn rawx_frame(week: u16, tow: f64, measurements: &[[u8; RAWX_MEASUREMENT_LEN]]) -> Frame {
    let mut payload = vec![0u8; RAWX_HEADER_LEN];
    payload[..RAWX_WEEK_AT].copy_from_slice(&tow.to_le_bytes());
    payload[RAWX_WEEK_AT..RAWX_WEEK_AT + 2].copy_from_slice(&week.to_le_bytes());
    payload[RAWX_NUM_MEAS_AT] = u8::try_from(measurements.len()).unwrap();
    for measurement in measurements {
        payload.extend_from_slice(measurement);
    }
    Frame::new(Rawx::CLASS, Rawx::ID, payload).unwrap()
}

fn measurement(
    gnss_id: u8,
    sv_id: u8,
    freq_id: u8,
    pseudorange: f64,
) -> [u8; RAWX_MEASUREMENT_LEN] {
    let mut block = [0u8; RAWX_MEASUREMENT_LEN];
    block[MEAS_PR_AT..MEAS_PR_AT + 8].copy_from_slice(&pseudorange.to_le_bytes());
    block[MEAS_GNSS_ID_AT] = gnss_id;
    block[MEAS_SV_ID_AT] = sv_id;
    block[MEAS_FREQ_ID_AT] = freq_id;
    block[MEAS_CNO_AT] = 40;
    block[MEAS_TRK_STAT_AT] = TRK_PR_VALID;
    block
}

/// A GPS SFRBX frame with ten words that give a Klobuchar event: subframe id 4 (word 2,
/// bits 20 to 22), data id 2 (word 3, bits 1 and 2), SV id 56 (word 3, bits 3 to 8), then
/// `seed` in the first ionosphere byte (word 3, bits 9 to 16). The parity bits are not
/// checked by the decoder (`src/rcv/ublox.c:906`), so they stay 0.
fn ion_frame(seed: u8) -> Frame {
    let mut words = [0u32; LNAV_WORDS];
    words[1] = 4 << (24 - 22 + 6);
    words[2] = ((2 << 22) | (56 << 16) | (u32::from(seed) << 8)) << 6;
    sfrbx_frame_words(GNSS_GPS, 5, &words)
}

fn sfrbx_frame_words(gnss_id: u8, sv_id: u8, words: &[u32]) -> Frame {
    let mut payload = vec![0u8; SFRBX_HEADER_LEN];
    payload[0] = gnss_id;
    payload[1] = sv_id;
    payload[SFRBX_NUM_WORDS_AT] = u8::try_from(words.len()).unwrap();
    for word in words {
        payload.extend_from_slice(&word.to_le_bytes());
    }
    Frame::new(Sfrbx::CLASS, Sfrbx::ID, payload).unwrap()
}

/// An SFRBX frame with the given number of zero words (9 words: the decoder rejects it).
fn sfrbx_zero_frame(words: usize) -> Frame {
    sfrbx_frame_words(GNSS_GPS, 1, &vec![0u32; words])
}

fn other_frame() -> Frame {
    Frame::new(OTHER_CLASS, 0, vec![0u8; 4]).unwrap()
}

fn satellite(system: System, prn: u8) -> Satellite {
    Satellite::new(system, prn).unwrap()
}

/// The frames of the made-up log, in order: two SFRBX before the first epoch (one with
/// an event, one the decoder rejects), a RAWX with week 0, a RAWX that does not decode,
/// the first epoch, an SFRBX with an event, a frame to ignore, an epoch with no
/// measurement, an SFRBX with an event and a last epoch (10 frames).
fn log_frames() -> Vec<Frame> {
    let bad_rawx = Frame::new(Rawx::CLASS, Rawx::ID, vec![0u8; 4]).unwrap();
    vec![
        ion_frame(11),
        sfrbx_zero_frame(9),
        rawx_frame(0, TEST_TOW, &[]),
        bad_rawx,
        rawx_frame(
            TEST_WEEK,
            TEST_TOW,
            &[
                measurement(GNSS_GPS, 5, 0, 2.2e7),
                measurement(GNSS_GLONASS, 3, FREQ_ID_CHANNEL_2, 2.1e7),
            ],
        ),
        ion_frame(22),
        other_frame(),
        rawx_frame(TEST_WEEK, TEST_TOW + 1.0, &[]),
        ion_frame(33),
        rawx_frame(
            TEST_WEEK,
            TEST_TOW + 2.0,
            &[measurement(GNSS_GPS, 7, 0, 2.3e7)],
        ),
    ]
}

/// The bytes of the made-up log, with three bytes that are no frame in front.
fn log_bytes() -> Vec<u8> {
    let mut bytes = vec![1u8, 2, 3];
    for frame in log_frames() {
        bytes.extend_from_slice(&frame.to_bytes());
    }
    bytes
}

/// The epochs and the navigation events of an event list, each in its order.
fn split(events: &[RawEvent]) -> (Vec<ObsEpoch>, Vec<NavEvent>) {
    let mut epochs = Vec::new();
    let mut nav = Vec::new();
    for event in events {
        match event {
            RawEvent::Epoch(epoch) => epochs.push(epoch.clone()),
            RawEvent::Navigation(event) => nav.push(event.clone()),
            _ => panic!("a variant that this test does not know"),
        }
    }
    (epochs, nav)
}

/// Rule 2: the events of `UbxDecoder` are the epochs and the navigation events of the
/// oracle, in the same order, also with pieces of 1, 7 and 4096 bytes and with frames
/// that the caller cuts. The premises make the comparison not empty: epochs with and
/// without satellites, navigation events before and after the first epoch.
#[test]
fn events_equal_the_oracle_for_every_piece_size() {
    let bytes = log_bytes();
    let oracle = decode_ubx_log(&bytes);
    assert_eq!(oracle.epochs.len(), 3, "premise: three epochs");
    assert_eq!(oracle.nav.len(), 3, "premise: three events");
    assert_eq!(oracle.nav_before_first_epoch, 1, "premise: an early event");
    assert!(oracle.epochs.iter().any(|e| e.satellites.is_empty()));
    assert!(oracle.epochs.iter().any(|e| !e.satellites.is_empty()));

    let mut whole = UbxDecoder::new();
    let mut whole_events = Vec::new();
    whole.push_bytes(&bytes, &mut whole_events);
    let (epochs, nav) = split(&whole_events);
    assert_eq!(epochs, oracle.epochs);
    assert_eq!(nav, oracle.nav);

    for size in PIECE_SIZES {
        let mut decoder = UbxDecoder::new();
        let mut events = Vec::new();
        for piece in bytes.chunks(size) {
            decoder.push_bytes(piece, &mut events);
        }
        assert_eq!(events, whole_events, "piece size {size}");
        assert_eq!(decoder.stats(), whole.stats(), "piece size {size}");
    }

    let mut reader = FrameReader::new();
    reader.push(&bytes);
    let mut by_frame = UbxDecoder::new();
    let mut frame_events = Vec::new();
    while let Some(frame) = reader.next_frame() {
        by_frame.push_frame(&frame, &mut frame_events);
    }
    assert_eq!(frame_events, whole_events);
}

/// The order of the events of one decoder: the early navigation event comes before the
/// first epoch, the later ones between the epochs.
#[test]
fn early_event_comes_before_the_first_epoch() {
    let mut decoder = UbxDecoder::new();
    let mut events = Vec::new();
    decoder.push_bytes(&log_bytes(), &mut events);
    let kinds: Vec<bool> = events
        .iter()
        .map(|event| matches!(event, RawEvent::Epoch(_)))
        .collect();
    assert_eq!(kinds, [false, true, false, true, false, true]);
}

/// The counters of the made-up log. Hand count of the frames of `log_frames`: one SFRBX
/// of 9 words (decoder error), one RAWX that does not decode, one RAWX with week 0; the
/// reader skips the three bytes in front and cuts ten frames.
#[test]
fn counters_follow_the_frames() {
    let mut decoder = UbxDecoder::new();
    decoder.push_bytes(&log_bytes(), &mut Vec::new());
    let stats = decoder.stats();
    assert_eq!(stats.bad_messages, 2);
    assert_eq!(stats.rawx_without_epoch, 1);
    assert_eq!(stats.dropped_subframes, 0);
    assert_eq!(stats.reader.frames, 10);
    assert_eq!(stats.reader.skipped_bytes, 3);
}

/// F4 of A1: the queue holds `EARLY_SUBFRAME_LIMIT` messages. The first message is one
/// that the decoder rejects: it counts as bad when it is kept (when the queue holds
/// the limit) and as dropped when one message more came.
#[test]
fn waiting_queue_has_a_limit() {
    for (extra, bad, dropped) in [(0, 1, 0), (1, 0, 1)] {
        let mut decoder = UbxDecoder::new();
        let mut events = Vec::new();
        decoder.push_frame(&sfrbx_zero_frame(9), &mut events);
        for n in 0..EARLY_SUBFRAME_LIMIT - 1 + extra {
            decoder.push_frame(&ion_frame(u8::try_from(n % 200).unwrap()), &mut events);
        }
        assert!(events.is_empty());
        decoder.push_frame(&rawx_frame(TEST_WEEK, TEST_TOW, &[]), &mut events);
        let stats = decoder.stats();
        assert_eq!(
            (stats.bad_messages, stats.dropped_subframes),
            (bad, dropped),
            "extra {extra}"
        );
        assert!(matches!(events.last(), Some(RawEvent::Epoch(_))));
    }
}

/// The GLONASS channel is `freqId - 7` of the first measurement of the satellite
/// (3.17.6), and `None` for a satellite with no measurement and for another system.
#[test]
fn glonass_channel_comes_from_rawx() {
    let mut decoder = UbxDecoder::new();
    let glonass = satellite(System::Glonass, 3);
    assert_eq!(decoder.glonass_channel(glonass), None);
    decoder.push_bytes(&log_bytes(), &mut Vec::new());
    assert_eq!(decoder.glonass_channel(glonass), Some(2));
    assert_eq!(decoder.glonass_channel(satellite(System::Glonass, 4)), None);
    assert_eq!(decoder.glonass_channel(satellite(System::Gps, 5)), None);
}

/// Rule E12: a caller of another crate builds the decoder with `new` and `default`, and
/// the counters of a fresh decoder are zero.
#[test]
fn decoder_is_built_by_new_and_default() {
    assert_eq!(UbxDecoder::new().stats(), DecoderStats::default());
    assert_eq!(UbxDecoder::default().stats(), DecoderStats::default());
}

/// Rule 3 (E8): for the local log, the epochs and the navigation events of `UbxDecoder`
/// equal those of `decode_ubx_log`. The log has fewer than `EARLY_SUBFRAME_LIMIT`
/// messages before its first epoch when this passes (rule F4: if not, stop). The test
/// prints no value.
#[test]
#[ignore = "local data (Q3)"]
fn local_ubx_decoder_matches_oracle() {
    quiet_panics();
    let folder = common::local_testdata_dir();
    let record_file = local_file(&folder, LOCAL_RECORD);
    let _record = read_local_record(&record_file, ZEDF9P_20261205, &ZEDF9P_20261205_COUNTS);
    let log_file = local_file(&folder, &ubx_log_relative(ZEDF9P_20261205));
    let log_bytes = std::fs::read(log_file);
    assert!(log_bytes.is_ok(), "D0 the log can be read");
    let log_bytes = log_bytes.unwrap_or_default();
    let oracle = decode_ubx_log(&log_bytes);
    assert!(!oracle.epochs.is_empty(), "D1 premise: epochs");
    assert!(!oracle.nav.is_empty(), "D2 premise: navigation events");

    let mut decoder = UbxDecoder::new();
    let mut events = Vec::new();
    decoder.push_bytes(&log_bytes, &mut events);
    let (epochs, nav) = split(&events);
    assert!(
        decoder.stats().dropped_subframes == 0,
        "D3 no dropped message"
    );
    assert!(epochs == oracle.epochs, "D4 epochs equal the oracle");
    assert!(nav == oracle.nav, "D5 navigation events equal the oracle");
}
