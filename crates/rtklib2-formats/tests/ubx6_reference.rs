//! Task RR-99: `UbxDecoder` against the C output of the public log of a u-blox 6 receiver
//! (`testdata/raw/ubx_20080526.ubx`: RXM-RAW and RXM-SFRB messages, no RXM-RAWX).
//!
//! Both tests feed the whole log through `UbxDecoder::push_bytes` and compare with the
//! stored output of the C program `convbin` of run u1 and run u2 (section 19 of
//! `testdata/reference/commands.txt`). The expected values come only from those files.
//! Both tests are public and not ignored.
//!
//! - `ubx6_observations` (rule ids XR): the epochs against `ubx_20080526_304.obs` (u1),
//!   after the rules that `convbin` applies to the epochs (`convbin::written_epochs_304`).
//! - `ubx6_navigation` (rule ids XS): the GPS ephemerides against `ubx_20080526_211.nav`
//!   (u2), in order. The u1 navigation file also holds SBAS records, which this library
//!   does not decode (RR-196).
//!
//! Known difference K4: the times of the epochs and of the ephemerides come from
//! `Time::to_gps_week` and `Time::to_calendar`, which floor; it matters only before 1970.

mod common;
mod convbin;

use convbin::NavValue;
use rtklib2_core::ephemeris::{Ephemeris, GroupDelay, ura_index};
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::time::Time;
use rtklib2_formats::navmsg::NavEvent;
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

/// The public log and what `UbxDecoder` gives for it.
struct Decoded {
    epochs: Vec<ObsEpoch>,
    ephemerides: Vec<Ephemeris>,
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
    for event in events {
        match event {
            RawEvent::Epoch(epoch) => epochs.push(epoch),
            RawEvent::Navigation(NavEvent::Ephemeris(eph)) => ephemerides.push(eph),
            _ => {}
        }
    }
    Decoded {
        epochs,
        ephemerides,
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
        let text_time = Time::from_calendar(epoch_text.calendar).expect("XR3 a time");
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

/// Checks one value of a navigation record: `|x - p| <= 0.51 * 10^(E-12)`, and for a
/// printed zero `|x| < 1e-99` (`convbin::nav_value_matches`). `#[track_caller]` gives the
/// line of the call, so a failure names the field.
#[track_caller]
fn same_nav_value(x: f64, p: &NavValue) {
    assert!(
        convbin::nav_value_matches(x, p, convbin::NAV_DIGITS),
        "XS3 a value of the record"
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
///   clock before GPS week 2504 (planner derivation, RR-99 A1), so a stored run with a
///   later clock would fail at the week.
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
        let toc = Time::from_calendar(rec.toc).expect("XS2 a toc");
        assert!(
            (eph.toc - toc).abs() <= convbin::print_bound(convbin::TOC_DECIMALS),
            "XS2 the toc"
        );
        let [
            f0,
            f1,
            f2,
            iode,
            crs,
            deln,
            m0,
            cuc,
            e,
            cus,
            sqrt_a,
            toes,
            cic,
            omg0,
            cis,
            i0,
            crc,
            omg,
            omgd,
            idot,
            code,
            week,
            flag,
            ura,
            svh,
            tgd,
            iodc,
            ttr,
            fit,
        ] = rec.values.as_slice()
        else {
            panic!("XS3 the record has 29 values");
        };
        let GroupDelay::Tgd(tgd_value) = eph.group_delay else {
            panic!("XS3 the group delay is a GPS TGD");
        };
        same_nav_value(eph.f0, f0);
        same_nav_value(eph.f1, f1);
        same_nav_value(eph.f2, f2);
        same_nav_value(f64::from(eph.iode), iode);
        same_nav_value(eph.crs, crs);
        same_nav_value(eph.deln, deln);
        same_nav_value(eph.m0, m0);
        same_nav_value(eph.cuc, cuc);
        same_nav_value(eph.e, e);
        same_nav_value(eph.cus, cus);
        same_nav_value(eph.a.sqrt(), sqrt_a);
        same_nav_value(eph.toes, toes);
        same_nav_value(eph.cic, cic);
        same_nav_value(eph.omg0, omg0);
        same_nav_value(eph.cis, cis);
        same_nav_value(eph.i0, i0);
        same_nav_value(eph.crc, crc);
        same_nav_value(eph.omg, omg);
        same_nav_value(eph.omgd, omgd);
        same_nav_value(eph.idot, idot);
        same_nav_value(f64::from(eph.code), code);
        same_nav_value(f64::from(eph.week), week);
        same_nav_value(f64::from(eph.flag), flag);
        // The URA is printed as a value in m (`uravalue`); C reads it back as an index.
        assert_eq!(ura_index(ura.value), eph.sva, "XS3 the URA index");
        same_nav_value(f64::from(eph.svh), svh);
        same_nav_value(tgd_value, tgd);
        same_nav_value(f64::from(eph.iodc), iodc);
        same_nav_value(convbin::ttr_value(eph.ttr, eph.week), ttr);
        same_nav_value(eph.fit, fit);
    }
    println!(
        "ubx6_navigation: {} ephemerides, {} sbas subframes skipped",
        decoded.ephemerides.len(),
        decoded.stats.skipped_sbas_subframes
    );
}
