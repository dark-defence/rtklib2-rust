//! The one UBX decoder `UbxDecoder` against the test oracle `decode_ubx_log` (the input
//! loop of the C program `convbin`, `tests/convbin/mod.rs`).
//!
//! The made-up frames use the layouts of UBX-22008968 R01: UBX-RXM-RAWX is 3.17.6 and
//! UBX-RXM-SFRBX is 3.17.9.1. The rules of the routing are the module documentation of
//! `rtklib2_formats::ubx::decoder`. Routing checks prove decoder and oracle agree; both
//! use the same message decoders, so those checks do not prove message decoding.
//! Recorded C checks also cover RAWX source slots and raw values (`commands.txt`,
//! "Decoder slots and positioning"). Message unit tests are in `src/ubx/`. Each
//! assert message of the log checks starts with the id of its check (`D0` to `D6`); search
//! the id in this file to find the check.

mod common;
mod convbin;
mod local_record;

use convbin::{
    decode_ubx_log, ephemeris_frames, ion_frame, rxm_frame, satellite, sfrbx_frame_with,
};
use local_record::{Checked, LocalSet, premise, run_sets, ubx_log_relative};
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::sat::System;
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::raw::{RawDecoder, RawEvent};
use rtklib2_formats::ubx::decoder::{DecoderStats, EARLY_SUBFRAME_LIMIT, UbxDecoder};
use rtklib2_formats::ubx::rawx::Rawx;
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
/// A week and a time of week of the made-up epochs.
const TEST_WEEK: u16 = 2447;
const TEST_TOW: f64 = 1.0e3;
/// A class that is not RXM.
const OTHER_CLASS: u8 = 0x01;
/// The piece sizes: 1, 7 and 4096 bytes.
const PIECE_SIZES: [usize; 3] = [1, 7, 1 << 12];

fn rawx_frame(week: u16, tow: f64, measurements: &[[u8; RAWX_MEASUREMENT_LEN]]) -> Vec<u8> {
    let mut payload = vec![0u8; RAWX_HEADER_LEN];
    payload[..RAWX_WEEK_AT].copy_from_slice(&tow.to_le_bytes());
    payload[RAWX_WEEK_AT..RAWX_WEEK_AT + 2].copy_from_slice(&week.to_le_bytes());
    payload[RAWX_NUM_MEAS_AT] = u8::try_from(measurements.len()).unwrap();
    payload[10] = 18; // leapS (3.17.6).
    payload[12] = 1; // recStat: leap seconds valid (3.17.6).
    payload[13] = 1; // version (3.17.6).
    for measurement in measurements {
        payload.extend_from_slice(measurement);
    }
    rxm_frame(Rawx::ID, payload)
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

/// An SFRBX frame with the given number of zero words (9 words: the decoder rejects it).
fn sfrbx_zero_frame(words: usize) -> Vec<u8> {
    sfrbx_frame_with(GNSS_GPS, 1, 0, &vec![0u32; words])
}

fn other_frame() -> Vec<u8> {
    Frame::new(OTHER_CLASS, 0, vec![0u8; 4]).unwrap().to_bytes()
}

/// The frames of the made-up log, in order: two SFRBX before the first epoch (one with
/// an event, one the decoder rejects), a RAWX with week 0, a RAWX that does not decode,
/// the first epoch, an SFRBX with an event, a frame to ignore, an epoch with no
/// measurement, an SFRBX with an event and a last epoch (10 frames).
fn log_frames() -> Vec<Vec<u8>> {
    let bad_rawx = rxm_frame(Rawx::ID, vec![0u8; 4]);
    vec![
        ion_frame(5, 11, 0),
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
        ion_frame(5, 22, 0),
        other_frame(),
        rawx_frame(TEST_WEEK, TEST_TOW + 1.0, &[]),
        ion_frame(5, 33, 0),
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
        bytes.extend_from_slice(&frame);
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
            // The oracle has no time marks.
            RawEvent::TimeMark(_) => {}
            _ => panic!("a variant that this test does not know"),
        }
    }
    (epochs, nav)
}

/// The number of navigation events before the first epoch event (with no epoch event,
/// every navigation event counts).
fn early_nav_count(events: &[RawEvent]) -> usize {
    events
        .iter()
        .take_while(|event| !matches!(event, RawEvent::Epoch(_)))
        .filter(|event| matches!(event, RawEvent::Navigation(_)))
        .count()
}

/// The events of `UbxDecoder` are the epochs and the navigation events of the oracle,
/// in the same order, also with pieces of 1, 7 and 4096 bytes and with frames that
/// the caller cuts. The premises make the comparison not empty: epochs with and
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
    assert_eq!(
        early_nav_count(&whole_events),
        oracle.nav_before_first_epoch
    );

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

/// The time that the SFRBX decoder gets. Early messages (before the first epoch) are
/// decoded with the time of the first epoch, later ones with the time of the last epoch.
/// The log: an ephemeris of G05 (IODE 49), an epoch of week 2000, an epoch of week 3100,
/// an ephemeris of G05 (IODE 50). The week bits of the ephemeris are 976. Known
/// difference KQ3 of `rtklib2_formats::navmsg::gps_lnav`: expected weeks come from the
/// week rule of C, `week + (w - week + 1) / 1024 * 1024`, with the epoch time in place of
/// the computer clock (`full_week` in `src/navmsg/gps_lnav.rs`). By hand, as in the doc
/// of `decode_ubx_log_decodes_gps_subframes_before_the_first_epoch` (`convbin_rules.rs`):
/// 976 with w = 2000 gives 976 + (2000 - 976 + 1) / 1024 * 1024 = 2000; 976 with w = 3100
/// gives 976 + (3100 - 976 + 1) / 1024 * 1024 = 3024. So the early message gives 2000
/// (the time of the first epoch, not 3024 of the last) and the later one 3024.
///
/// Known difference KD-UD1 of `rtklib2_formats::ubx::decoder`: an early message waits for
/// the first time and is decoded with it; RTKLIB-EX decodes it at once with the time of
/// its receiver state. The expected weeks follow the rule of rtklib2.
#[test]
fn subframes_take_the_time_of_the_first_then_the_last_epoch() {
    let mut bytes = ephemeris_frames(5, 49, 1);
    bytes.extend(rawx_frame(2000, 100.0, &[]));
    bytes.extend(rawx_frame(3100, 200.0, &[]));
    bytes.extend(ephemeris_frames(5, 50, 0));

    let oracle = decode_ubx_log(&bytes);
    assert_eq!(oracle.epochs.len(), 2, "premise: two epochs");
    assert_eq!(oracle.nav.len(), 2, "premise: two events");
    assert_eq!(oracle.nav_before_first_epoch, 1, "premise: an early event");

    let mut decoder = UbxDecoder::new();
    let mut events = Vec::new();
    decoder.push_bytes(&bytes, &mut events);
    let (epochs, nav) = split(&events);
    assert_eq!(epochs, oracle.epochs);
    assert_eq!(nav, oracle.nav);
    assert_eq!(early_nav_count(&events), oracle.nav_before_first_epoch);
    let iode_week: Vec<(i32, i32)> = nav
        .iter()
        .filter_map(|event| match event {
            NavEvent::Ephemeris(eph) if eph.satellite.system() == System::Gps => {
                Some((eph.iode, eph.week))
            }
            _ => None,
        })
        .collect();
    assert_eq!(iode_week, [(49, 2000), (50, 3024)]);
}

/// A NAV-TIMEGPS frame of week 2000 with `iTOW` 100000 ms and `valid` 0x03. The bytes
/// are the ones that C reads (`iTOW` at 0, `fTOW` at 4, week at 8, `valid` at 11), then
/// leap seconds and the rest as zeros.
fn nav_timegps_frame() -> Vec<u8> {
    let mut payload = Vec::from(100_000_u32.to_le_bytes());
    payload.extend(0_i32.to_le_bytes());
    payload.extend(2000_u16.to_le_bytes());
    payload.extend([14, 0x03, 0, 0, 0, 0]);
    Frame::new(0x01, 0x20, payload).unwrap().to_bytes()
}

/// Known difference KD-UD1 of `rtklib2_formats::ubx::decoder`: a NAV-TIMEGPS frame with
/// a valid time ends the wait of the SFRBX frames before it. RTKLIB-EX decodes each
/// SFRBX frame at once with the time of its receiver state; here the first event comes
/// out with the NAV frame. Expected values follow the rule of rtklib2. The log is built
/// by this test, not recorded: SFRBX, NAV-TIMEGPS, SFRBX, RAWX. Both SFRBX frames give
/// an event and both come before the first epoch, so the oracle and the decoder count 2
/// events before the first epoch (an oracle that counts them at the first time would
/// count 1). The time of the NAV frame is 100000 ms * 1e-3 = 100 s of week 2000.
#[test]
fn a_nav_time_frame_ends_the_wait_like_the_oracle() {
    let mut bytes = ion_frame(5, 11, 0);
    bytes.extend(nav_timegps_frame());
    bytes.extend(ion_frame(5, 22, 0));
    bytes.extend(rawx_frame(
        TEST_WEEK,
        TEST_TOW,
        &[measurement(GNSS_GPS, 5, 0, 2.2e7)],
    ));
    let oracle = decode_ubx_log(&bytes);
    assert_eq!(oracle.epochs.len(), 1, "premise: one epoch");
    assert_eq!(oracle.nav.len(), 2, "premise: two events");
    assert_eq!(
        oracle.nav_before_first_epoch, 2,
        "premise: two early events"
    );

    let first = ion_frame(5, 11, 0).len() + nav_timegps_frame().len();
    let mut decoder = UbxDecoder::new();
    let mut events = Vec::new();
    decoder.push_bytes(&bytes[..first], &mut events);
    // The first event comes out with the NAV frame, before the second SFRBX frame.
    assert!(matches!(events.as_slice(), [RawEvent::Navigation(_)]));
    decoder.push_bytes(&bytes[first..], &mut events);
    let (epochs, nav) = split(&events);
    assert_eq!(epochs, oracle.epochs);
    assert_eq!(nav, oracle.nav);
    assert_eq!(early_nav_count(&events), oracle.nav_before_first_epoch);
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

/// The queue holds `EARLY_SUBFRAME_LIMIT` messages. The first message is one that the
/// decoder rejects: it counts as bad when it is kept (when the queue holds the limit)
/// and as dropped when one message more came.
///
/// Known difference KD-UD2 of `rtklib2_formats::ubx::decoder`: RTKLIB-EX has no queue of
/// early subframe messages and drops nothing, so no C value exists. Expected values
/// follow the rule of rtklib2.
#[test]
fn waiting_queue_has_a_limit() {
    for (extra, bad, dropped) in [(0, 1, 0), (1, 0, 1)] {
        let mut decoder = UbxDecoder::new();
        let mut events = Vec::new();
        decoder.push_bytes(&sfrbx_zero_frame(9), &mut events);
        for n in 0..EARLY_SUBFRAME_LIMIT - 1 + extra {
            decoder.push_bytes(
                &ion_frame(5, u32::try_from(n % 200).unwrap(), 0),
                &mut events,
            );
        }
        assert!(events.is_empty());
        decoder.push_bytes(&rawx_frame(TEST_WEEK, TEST_TOW, &[]), &mut events);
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

/// A caller of another crate builds the decoder with `new` and `default`, and the
/// counters of a fresh decoder are zero.
#[test]
fn decoder_is_built_by_new_and_default() {
    assert_eq!(UbxDecoder::new().stats(), DecoderStats::default());
    assert_eq!(UbxDecoder::default().stats(), DecoderStats::default());
}

/// For the local log of each data set, the epochs and the navigation events of
/// `UbxDecoder` equal those of `decode_ubx_log`. The log has fewer than
/// `EARLY_SUBFRAME_LIMIT` messages before its first epoch when this passes. The test
/// prints no value.
#[test]
#[ignore = "local data"]
fn local_ubx_decoder_matches_oracle() {
    run_sets(
        &common::local_testdata_dir(),
        check_ubx_decoder_matches_oracle,
    );
}

/// The check of `local_ubx_decoder_matches_oracle` on one data set.
fn check_ubx_decoder_matches_oracle(set: &LocalSet) -> Checked {
    let _record = set.record();
    let log_file = set.file(&ubx_log_relative(set.name()));
    let log_bytes = std::fs::read(log_file);
    assert!(log_bytes.is_ok(), "D0 the log can be read");
    let log_bytes = log_bytes.unwrap_or_default();
    let oracle = decode_ubx_log(&log_bytes);
    premise(!oracle.epochs.is_empty(), "D1 premise: epochs")?;
    premise(!oracle.nav.is_empty(), "D2 premise: navigation events")?;

    let mut decoder = UbxDecoder::new();
    let mut events = Vec::new();
    decoder.push_bytes(&log_bytes, &mut events);
    let (epochs, nav) = split(&events);
    premise(
        decoder.stats().dropped_subframes == 0,
        "D3 no dropped message",
    )?;
    assert!(epochs == oracle.epochs, "D4 epochs equal the oracle");
    assert!(nav == oracle.nav, "D5 navigation events equal the oracle");
    assert!(
        early_nav_count(&events) == oracle.nav_before_first_epoch,
        "D6 navigation events before the first epoch equal the oracle"
    );
    Ok(())
}

// Recorded C convbin input and result: commands.txt, "Decoder slots and positioning".
// Controlled valid RAWX bytes; no receiver or coordinate claim.
fn decoder_slot_frames() -> Vec<Vec<u8>> {
    [
        vec![
            (0, 5, 4, 1000),
            (2, 23, 1, 1000),
            (2, 24, 5, 1000),
            (5, 2, 4, 1000),
            (5, 3, 1, 1000),
        ],
        vec![(0, 9, 6, 1000), (0, 9, 7, 500)],
    ]
    .into_iter()
    .enumerate()
    .map(|(index, items)| {
        let measurements: Vec<_> = items
            .into_iter()
            .enumerate()
            .map(|(ordinal, (gnss, sv, sig, lock))| {
                let mut block =
                    measurement(gnss, sv, 7, 2.0e7 + 1000.0 * index as f64 + ordinal as f64);
                block[8..16].copy_from_slice(
                    &(1.0e8 + 100.0 * index as f64 + ordinal as f64).to_le_bytes(),
                );
                block[16..20].copy_from_slice(&(-1000.0f32 - ordinal as f32).to_le_bytes());
                block[22] = sig;
                block[24..26].copy_from_slice(&u16::to_le_bytes(lock));
                block[26] = 45;
                block[28] = 1;
                block[30] = 7;
                block
            })
            .collect();
        rawx_frame(2000, 100.0 + index as f64, &measurements)
    })
    .collect()
}

fn decoder_slot_epochs() -> Vec<ObsEpoch> {
    let mut decoder = UbxDecoder::new();
    let mut events = Vec::new();
    decoder.push_bytes(&decoder_slot_frames().concat(), &mut events);
    split(&events).0
}

#[test]
fn decoder_extra_slots_have_no_transmission_range() {
    let epochs = decoder_slot_epochs();
    assert_eq!(epochs.len(), 2);
    assert_eq!(epochs[0].satellites.len(), 5);
    for satellite in &epochs[0].satellites {
        assert_eq!(satellite.signals.len(), 1, "raw signal retained");
        assert!(satellite.signals[0].pseudorange.is_some());
        assert_eq!(
            satellite.transmission_pseudorange(epochs[0].code_selection.as_ref()),
            None,
            "C satposs: no pseudorange in primary slots"
        );
    }
}

#[test]
fn decoder_shared_slot_matches_c_lli() {
    use rtklib2_core::signal::Code;
    let epochs = decoder_slot_epochs();
    let satellite = &epochs[1].satellites[0];
    assert_eq!(satellite.signals.len(), 2, "raw codes retained");
    let q = satellite
        .signals
        .iter()
        .find(|signal| signal.code == Code::L5Q)
        .unwrap();
    assert_eq!(q.phase, Some(100000101.0));
    assert_eq!(q.lli, 1, "C L5Q takes shared slot lock drop");
    assert_eq!(
        satellite.phase(2, epochs[1].code_selection.as_ref()),
        Some((Code::L5Q, 100000101.0))
    );
}

#[test]
fn decoder_source_slots_and_raw_values_equal_c() {
    use rtklib2_core::obs::CodeSelection;
    use rtklib2_core::signal::Code;
    use rtklib2_formats::rinex::read_obs_file;
    assert_eq!(
        decoder_slot_frames().concat(),
        common::read_bytes("raw/rawx_decoder_slots.ubx"),
        "single frame builder owns C input"
    );
    let epochs = decoder_slot_epochs();
    let c = read_obs_file(common::testdata("reference/decoder_slots/ubx.obs"))
        .unwrap()
        .epochs;
    assert_eq!(c.len(), 2);
    for (satellite, slot) in epochs[0].satellites.iter().zip([4, 4, 5, 4, 5]) {
        let c_sat = c[0]
            .satellites
            .iter()
            .find(|sat| sat.satellite == satellite.satellite)
            .unwrap();
        let signal = satellite.source_signal(slot).unwrap();
        let expected = &c_sat.signals[0];
        assert_eq!(signal.code, expected.code);
        assert_eq!(signal.pseudorange, expected.pseudorange);
        assert_eq!(signal.phase, expected.phase);
        assert_eq!(signal.doppler, expected.doppler);
        assert_eq!(signal.snr, expected.snr);
        assert_eq!(signal.lli, expected.lli);
    }
    let satellite = &epochs[1].satellites[0];
    assert_eq!(satellite.signals[0].code, Code::L5I);
    assert_eq!(satellite.signals[0].source_slot, None);
    let selected = satellite.source_signal(2).unwrap();
    let expected = &c[1].satellites[0].signals[0];
    assert_eq!(selected.code, expected.code);
    assert_eq!(selected.phase, expected.phase);
    assert_eq!(selected.lli, expected.lli);
    assert_eq!(
        epochs[1].code_selection,
        Some(CodeSelection::decoder_slots())
    );
}
