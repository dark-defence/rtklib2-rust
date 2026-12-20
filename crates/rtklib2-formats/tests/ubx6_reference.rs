//! `UbxDecoder` against the C output of the public log of a u-blox 6 receiver
//! (`testdata/raw/ubx_20080526.ubx`: RXM-RAW and RXM-SFRB messages, no RXM-RAWX).
//!
//! The tests feed the whole log through `UbxDecoder::push_bytes` and compare with the
//! stored output of the C program `convbin` of runs u1, u2 and u5 (section 19 of
//! `testdata/reference/commands.txt`). Expected values come from those files; position
//! bits use coded integers and C scales. Tests public, not ignored.
//!
//! - `ubx6_observations` (rule ids XR): the epochs against `ubx_20080526_304.obs` (u1),
//!   after the rules that `convbin` applies to the epochs (`convbin::written_epochs_304`).
//! - `ubx6_navigation` (rule ids XS): the GPS ephemerides against `ubx_20080526_211.nav`
//!   (u2), in order.
//! - `ubx6_sbas` (rule ids XB): the SBAS messages against the C log `ubx_20080526.sbs`
//!   (u5) and the type 9 records against the `S` records of `ubx_20080526_304.nav` (u1).
//!
//! Each assert message starts with the id of its check; search the id in this file to find
//! the check.
//!
//! Known difference K4: the times of the epochs and of the ephemerides come from
//! `Time::to_gps_week` and `Time::to_calendar`, which floor; it matters only before 1970.

mod common;
mod convbin;

use rtklib2_core::ephemeris::Ephemeris;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::navmsg::sbas::{SbasMessage, SbasNav};
use rtklib2_formats::raw::{RawDecoder, RawEvent};
use rtklib2_formats::ubx::FrameReader;
use rtklib2_formats::ubx::decoder::{DecoderStats, UbxDecoder};
use rtklib2_formats::ubx::rxm_raw::RxmRaw;

/// The number of epoch lines (`>`) of the stored file of run u1: `grep -c '^>'` on
/// `testdata/reference/ubx_20080526_304.obs` gives 242. It is also the number of RXM-RAW
/// frames of the log.
const EPOCH_LINES: usize = 242;

/// The number of GPS records of the stored file of run u2: the records of
/// `testdata/reference/ubx_20080526_211.nav` (18; 5 header lines, 8 lines for each
/// record).
const NAV_RECORDS: usize = 18;

/// The number of lines of the C log of run u5: `wc -l` on
/// `testdata/reference/ubx_20080526.sbs` gives 482, and `convbin` reports `S=482`.
const SBAS_LOG_LINES: usize = 482;

/// The number of `S` records of the stored file of run u1: `grep -c '^S'` on
/// `testdata/reference/ubx_20080526_304.nav` gives 4.
const SBAS_RECORDS: usize = 4;

/// The public log and what `UbxDecoder` gives for it.
struct Decoded {
    epochs: Vec<ObsEpoch>,
    ephemerides: Vec<Ephemeris>,
    sbas: Vec<SbasMessage>,
    stats: DecoderStats,
}

/// The bytes of the public log.
fn public_log() -> Vec<u8> {
    let path = common::testdata("raw/ubx_20080526.ubx");
    std::fs::read(&path).expect("the public log can be read")
}

/// Feeds the whole log through `push_bytes` in one piece.
fn decode_public_log() -> Decoded {
    let bytes = public_log();
    let mut decoder = UbxDecoder::new();
    let mut events = Vec::new();
    decoder.push_bytes(&bytes, &mut events);
    let mut epochs = Vec::new();
    let mut ephemerides = Vec::new();
    let mut sbas = Vec::new();
    for event in events {
        match event {
            RawEvent::Epoch(epoch) => epochs.push(epoch),
            RawEvent::Navigation(NavEvent::Ephemeris(eph)) => ephemerides.push(eph),
            RawEvent::Navigation(NavEvent::SbasMessage(message)) => sbas.push(message),
            _ => {}
        }
    }
    Decoded {
        epochs,
        ephemerides,
        sbas,
        stats: decoder.stats(),
    }
}

/// Rules XR1 to XR5: every written epoch of the decoder against the 3.04 observation file
/// of run u1.
///
/// - XR1: no message of the log is bad or gives no epoch, and the decoder gives 242
///   epochs.
/// - XR2: the number of epochs of the file is 242 and the number of written epochs equals
///   it. Premise: no slot has two signals (`written_epochs_304` counts them).
/// - XR3: the same satellites in the same order, and the time within the print bound.
/// - XR4: the field is blank exactly when the decoder has no value there, and a value
///   equals the printed one within half a print step.
/// - XR5: the LLI digit of a phase field equals the printed one.
/// - XR6: the log has no RXM-RAW message of week 0, no record whose PRN has no satellite
///   or repeats a PRN of its message (every record becomes a satellite), and no message
///   with `MAXOBS` records or more. So the checks above do not reach these branches of C
///   (`src/rcv/ublox.c:328-331`, `354-357`, `340`). Row 302 of the port map names week 0
///   and a PRN with no satellite; the cap of line 340 and a repeated PRN are known
///   differences KD-U6-4 and KD-U6-5 of `ubx/rxm_raw.rs`.
#[test]
fn ubx6_observations() {
    let decoded = decode_public_log();
    let obs = convbin::read_obs_304(&common::testdata("reference/ubx_20080526_304.obs"));
    let (written, shared) = convbin::written_epochs_304(&decoded.epochs, &obs.types);

    assert_eq!(decoded.stats.bad_messages, 0, "XR1 a message is bad");
    assert_eq!(decoded.stats.rxm_raw_without_epoch, 0, "XR1 no epoch");
    assert_eq!(
        decoded.epochs.len(),
        EPOCH_LINES,
        "XR1 epochs of the decoder"
    );
    assert_eq!(obs.epochs.len(), EPOCH_LINES, "XR2 epochs of the file");
    assert_eq!(written.len(), obs.epochs.len(), "XR2 written epochs");
    assert_eq!(shared, 0, "XR2 a slot has two signals");

    for (written_epoch, epoch_text) in written.iter().zip(&obs.epochs) {
        let same_satellites = written_epoch
            .satellites
            .iter()
            .map(|sat| sat.satellite)
            .eq(epoch_text.satellites.iter().copied());
        assert!(same_satellites, "XR3 the satellites and their order");
        let text_time =
            Time::from_calendar(CalendarFields::from_raw(epoch_text.calendar)).expect("XR3 a time");
        assert!(
            (written_epoch.time - text_time).abs()
                <= convbin::print_bound(convbin::SECOND_DECIMALS),
            "XR3 the epoch time"
        );

        for (sat, fields) in written_epoch.satellites.iter().zip(&epoch_text.fields) {
            let codes = convbin::slot_codes(&sat.slots);
            let types = obs.types_of(sat.satellite.system());
            assert_eq!(types.len(), fields.len(), "XR4 one field for each type");
            for (rinex_type, field) in types.iter().zip(fields) {
                let kind = rinex_type.chars().next().unwrap_or('?');
                let slot = convbin::rinex3_slot(&codes, rinex_type);
                let signal = slot.and_then(|index| sat.slots[index].as_ref());
                let value = signal.and_then(|signal| convbin::signal_kind_value(signal, kind));
                assert_eq!(
                    value.is_some(),
                    field.value.is_some(),
                    "XR4 the field is blank exactly when there is no value"
                );
                if let (Some(value), Some(printed)) = (value, field.value) {
                    assert!(
                        convbin::printed_value_matches(value, printed),
                        "XR4 the value of the field"
                    );
                }
                assert_eq!(
                    field.lli,
                    convbin::printed_lli(signal, kind),
                    "XR5 the LLI digit"
                );
            }
        }
    }

    let mut reader = FrameReader::new();
    reader.push(&public_log());
    let (mut records, mut week_zero, mut most) = (0, 0, 0);
    while let Some(frame) = reader.next_frame() {
        if let Some(Ok(message)) = frame.decode::<RxmRaw>() {
            records += message.records.len();
            most = most.max(message.records.len());
            week_zero += usize::from(message.week == 0);
        }
    }
    let satellites: usize = decoded
        .epochs
        .iter()
        .map(|epoch| epoch.satellites.len())
        .sum();
    assert_eq!(week_zero, 0, "XR6 a message has week 0");
    assert_eq!(records, satellites, "XR6 a record gives no satellite");
    assert!(
        most < convbin::MAXOBS,
        "XR6 a message has MAXOBS records or more"
    );
    println!(
        "ubx6_observations: {} epochs, {} written, {} types lists",
        decoded.epochs.len(),
        written.len(),
        obs.types.len()
    );
}

/// Rules XS1 to XS3: the GPS ephemerides of the decoder against the 2.11 navigation file
/// of run u2, in order (the k-th event with the k-th record).
///
/// - XS1: no message is bad, the decoder gives 18 ephemerides and the file has 18 records.
/// - XS2: the PRN and the time of clock of each pair.
/// - XS3: the 29 values of template (f), each within half a print step. The week is the
///   printed week 1481. C makes it with the computer clock (`adjgpsweek`,
///   `src/rtkcmn.c:2029-2035`), the decoder with the time of the epoch; they agree for a
///   clock before GPS week 2504 (a derivation by hand), so a stored run with a later
///   clock would fail at the week.
#[test]
fn ubx6_navigation() {
    let decoded = decode_public_log();
    let nav = convbin::read_nav_211(&common::testdata("reference/ubx_20080526_211.nav"));

    assert_eq!(decoded.stats.bad_messages, 0, "XS1 a message is bad");
    assert_eq!(nav.records.len(), NAV_RECORDS, "XS1 records of the file");
    assert_eq!(
        decoded.ephemerides.len(),
        NAV_RECORDS,
        "XS1 ephemerides of the decoder"
    );

    for (eph, rec) in decoded.ephemerides.iter().zip(&nav.records) {
        assert_eq!(eph.satellite.prn(), rec.prn, "XS2 the PRN of the record");
        let toc = Time::from_calendar(CalendarFields::from_raw(rec.toc)).expect("XS2 a toc");
        assert!(
            (eph.toc - toc).abs() <= convbin::print_bound(convbin::TOC_DECIMALS),
            "XS2 the toc"
        );
        convbin::assert_gps_record(eph, &rec.values, eph.fit, "XS3");
    }
    println!("ubx6_navigation: {} ephemerides", decoded.ephemerides.len());
}

/// The line of the C log for a message: the template of `sbsoutmsg`
/// (`src/sbas.c:599-600`), `"%4d %6d %3d %2d : "` and the 29 bytes, each `"%02X"`.
fn sbas_log_line(message: &SbasMessage) -> String {
    let bytes: String = message
        .msg
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect();
    format!(
        "{:4} {:6} {:3} {:2} : {bytes}",
        message.week,
        message.tow,
        message.prn,
        message.message_type()
    )
}

/// Rules XB1 to XB4: the SBAS messages of the decoder against the C log of run u5 and the
/// type 9 records against the `S` records of the u1 navigation file.
///
/// - XB1: no message is bad (no CRC failure), the C log has 482 lines and the decoder
///   gives 482 SBAS messages.
/// - XB2: message k in the C line template (`src/sbas.c:599-600`) equals line k of the C
///   log: week and time of week (`src/sbas.c:913-914`), PRN, type and the 29 bytes
///   (`src/sbas.c:916-919`).
/// - XB3: `SbasNav` over the messages in order gives 4 records and the file has 4 `S`
///   records; record k equals `S` record k (`convbin::assert_sbas_record`). C writes a
///   record for each new type 9 message, in order (`src/convrnx.c:1229-1235`).
/// - XB4: the public log has no SBAS message whose CRC fails (XB1) and only the PRN 129
///   and 137, so the CRC branch (`src/sbas.c:923`) and a PRN with no satellite
///   (`src/sbas.c:233-236`) have no check here.
/// - XB5: first type 9 (PRN 137, line 120 of `ubx_20080526.sbs`) keeps ECEF position
///   bits through `SbasNav` and propagation at `t0`. Signed counts at message bits 39,
///   69, 99 (widths 30, 30, 25): -431804239, 302042860, -2867. C `decode_sbstype9`
///   scales by 0.08, 0.08, 0.4 m (`src/sbas.c:246-248`). First `S` record of
///   `ubx_20080526_304.nav` confirms counts at coded step; decimal text is rounded.
///   At `t0`, velocity and acceleration terms vanish (`src/ephemeris.c:422-426`).
#[test]
fn ubx6_sbas() {
    const FIRST_PRN: u8 = 137;
    const FIRST_POSITION_BITS: [u64; 3] = [
        0xc180_78d6_98f5_c28f,
        0x4177_0b46_4ccc_cccd,
        0xc091_eb33_3333_3333,
    ];
    let decoded = decode_public_log();
    let log_text = std::fs::read_to_string(common::testdata("reference/ubx_20080526.sbs"))
        .expect("the C log of SBAS messages can be read");
    let log_lines: Vec<&str> = log_text.lines().collect();
    let nav = convbin::read_nav_304(&common::testdata("reference/ubx_20080526_304.nav"));

    assert_eq!(decoded.stats.bad_messages, 0, "XB1 a message is bad");
    assert_eq!(log_lines.len(), SBAS_LOG_LINES, "XB1 lines of the C log");
    assert_eq!(decoded.sbas.len(), SBAS_LOG_LINES, "XB1 messages");
    for (message, line) in decoded.sbas.iter().zip(&log_lines) {
        assert_eq!(sbas_log_line(message), *line, "XB2 a message");
    }

    let mut store = SbasNav::new();
    let records: Vec<_> = decoded
        .sbas
        .iter()
        .filter_map(|message| store.push(message))
        .collect();
    assert_eq!(nav.sbas.len(), SBAS_RECORDS, "XB3 S records of the file");
    assert_eq!(records.len(), SBAS_RECORDS, "XB3 records of the decoder");
    for (record, text) in records.iter().zip(&nav.sbas) {
        convbin::assert_sbas_record(record, text, "XB3");
    }
    let first = records.first().expect("XB5 first SBAS ephemeris");
    assert_eq!(first.satellite.prn(), FIRST_PRN, "XB5 first SBAS PRN");
    assert_eq!(
        first.position.into_array().map(f64::to_bits),
        FIRST_POSITION_BITS,
        "XB5 raw ECEF position bits"
    );
    assert_eq!(
        first
            .position(first.t0)
            .position
            .into_array()
            .map(f64::to_bits),
        FIRST_POSITION_BITS,
        "XB5 ECEF position bits at t0"
    );
    println!(
        "ubx6_sbas: {} messages, {} records",
        decoded.sbas.len(),
        records.len()
    );
}
