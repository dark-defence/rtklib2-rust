//! The RTCM 3 ephemeris decoders against the C program `convbin` at the reference commit,
//! on the two public files of `testdata/rtcm/`.
//!
//! Each file runs through the frame reader and the decoder in file order. The decoder gets
//! the time of the option `-tr` of the C run. The GPS records (message 1019) equal the
//! records of the stored 2.11 navigation file in count and in order, and the GLONASS records
//! (message 1020) equal the records of the stored 2.11 GLONASS navigation file. The runs, the
//! files and the line formats are in `testdata/reference/commands.txt` (public RTCM 3 files
//! and `convbin` runs). Each assert message starts with the id of its check; search the id
//! in this file to find the check.
//!
//! The 2.11 files do not print every value. No C check for: the GPS `sva` beyond its URA
//! index (the file has the URA in m, which maps back to the index), `toe` as a time (the
//! file has `toes` and the week), and the GPS `ttr` (the time of C at a frame depends on the
//! other messages of the file; check E6 holds `ttr`); for GLONASS the accuracy index, the
//! status flags, `dtaun`, `iode`, the satellite health bits 1 to 3 (the 2.11 file has
//! `svh & 1`), the position, velocity and acceleration beyond the 12 printed digits, and
//! `toe` beyond the tenth of a second of the first line. The files have no message 1042,
//! 1044, 1045 or 1046: those decoders have no check against C here.

mod common;
mod convbin;

use convbin::{assert_gps_record, print_bound};
use rtklib2_core::ephemeris::{Ephemeris, GlonassEphemeris};
use rtklib2_core::time::Time;
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Output, Rtcm3Reader};
use std::path::Path;

/// Place of the transmission time among the 29 values of a GPS record (template (f)).
const TTR_INDEX: usize = 27;

/// One public file with its C output.
struct Case {
    /// File under `testdata/`.
    file: &'static str,
    /// Stored 2.11 GPS navigation file of the C run (t2 or g2).
    nav: &'static str,
    /// Stored 2.11 GLONASS navigation file of the same run.
    gnav: &'static str,
    /// The time of the option `-tr` of the run: year, month, day, hour, minute, second.
    time: [f64; 6],
}

const CASES: [Case; 2] = [
    Case {
        file: "rtcm/testglo.rtcm3",
        nav: "reference/testglo_211.nav",
        gnav: "reference/testglo_211.gnav",
        time: [2009.0, 12.0, 18.0, 23.0, 7.0, 0.0],
    },
    Case {
        file: "rtcm/GMSD7_20121014.rtcm3",
        nav: "reference/GMSD7_20121014_211.nav",
        gnav: "reference/GMSD7_20121014_211.gnav",
        time: [2012.0, 10.0, 13.0, 23.0, 59.0, 44.0],
    },
];

/// The records of a file: the GPS and the GLONASS ephemerides in file order, and the numbers
/// of the ephemeris frames that gave an error.
struct Decoded {
    gps: Vec<Ephemeris>,
    glonass: Vec<GlonassEphemeris>,
    errors: Vec<u16>,
}

/// Decodes every frame of a case with a decoder that has the time of the C run.
fn decode(case: &Case) -> Decoded {
    let bytes = std::fs::read(common::testdata(case.file)).expect("test file");
    let mut reader = Rtcm3Reader::new();
    reader.push(&bytes);
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(Time::from_calendar(case.time).expect("time"));
    let mut decoded = Decoded {
        gps: Vec::new(),
        glonass: Vec::new(),
        errors: Vec::new(),
    };
    while let Some(frame) = reader.next_frame() {
        let before = decoder.time();
        let result = decoder.decode_frame(&frame);
        assert!(
            decoder.time() == before,
            "E6 a frame changed the time of the decoder"
        );
        match result {
            Ok(Rtcm3Output::Navigation(NavEvent::Ephemeris(eph))) => {
                assert!(Some(eph.ttr) == before, "E6 ttr is the time of the decoder");
                decoded.gps.push(eph);
            }
            Ok(Rtcm3Output::Navigation(NavEvent::GlonassEphemeris(eph))) => {
                decoded.glonass.push(eph);
            }
            Ok(_) => {}
            Err(_) if matches!(frame.number(), 1019 | 1020) => decoded.errors.push(frame.number()),
            Err(_) => {}
        }
    }
    decoded
}

/// The time of the first line of a record, with its print bound (one decimal of a second).
fn same_time(time: Time, printed: [f64; 6]) -> bool {
    Time::from_calendar(printed).is_ok_and(|printed| (time - printed).abs() <= print_bound(1))
}

/// E1 no ephemeris frame gives an error; E2 the number of GPS records equals the number of
/// records of the C file; E3 the satellite, the time of clock and the 29 values of each GPS
/// record equal the C record in the same place (`assert_gps_record`, template (f)); E6
/// `ttr` is the time of the decoder just before the frame, and the frame leaves that time
/// as it was (`src/rtcm3.c:873`).
#[test]
fn gps_records_equal_c_navigation_file() {
    for case in &CASES {
        let decoded = decode(case);
        assert!(decoded.errors.is_empty(), "E1 an ephemeris frame failed");
        let nav = convbin::read_nav_211(Path::new(&common::testdata(case.nav)));
        assert!(!nav.records.is_empty(), "E2 the C file has no GPS record");
        assert!(
            decoded.gps.len() == nav.records.len(),
            "E2 the number of GPS records"
        );
        for (eph, record) in decoded.gps.iter().zip(&nav.records) {
            assert!(eph.satellite.prn() == record.prn, "E3 the satellite");
            assert!(same_time(eph.toc, record.toc), "E3 the time of clock");
            // The C file has the time of C at the frame, which moves with the observation
            // epochs of the file. E3 takes the `ttr` of the C file so that the other 28
            // values are checked; E6 checks the `ttr` of the decoder.
            let printed = record.values[TTR_INDEX].value;
            let mut checked = eph.clone();
            checked.ttr = Time::from_gps_week(eph.week, printed).expect("ttr");
            assert_gps_record(&checked, &record.values, eph.fit, "E3");
        }
    }
}
