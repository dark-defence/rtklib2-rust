// Tests of the NMEA form of the writer. Source of the expected values: the RTKLIB-EX
// source (read), and the rules of the known differences KD-NM1 and KD-NM3 of rtklib2.
// The solutions are made by hand: on the equator at longitude 0 east is ECEF y, north is
// z and up is x.

use super::*;
use core::ops::ControlFlow;
use rtklib2_core::consts::RE_WGS84;
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::obs::TimeMark;
use rtklib2_core::post::{PostInput, PostOptions, process};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::spp::{SolutionStatus, SppOptions, Velocity};

/// A solution at `tow` of GPS week 2200 with a velocity east, north, up (m/s).
fn moving(tow: f64, [east, north, up]: [f64; 3]) -> Solution {
    Solution {
        time: Time::from_gps_week(2200, tow).unwrap(),
        position: EcefPosition::from_raw([RE_WGS84 + 100.0, 0.0, 0.0]),
        covariance: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        clock_bias: 0.0,
        time_offsets: Vec::new(),
        status: SolutionStatus::Single,
        satellites: 7,
        age: None,
        ratio: None,
        raim_excluded: None,
        velocity: Some(Velocity {
            ecef: [up, east, north],
            covariance: [[0.0; 3]; 3],
            clock_drift: None,
        }),
    }
}

/// A mark with the time and the position of `solution`, or with no position.
fn mark(solution: Solution, with_position: bool) -> MarkSolution {
    let navigation = Navigation::new(Vec::new(), None);
    let marks = [TimeMark {
        time: solution.time,
        epoch: 0,
    }];
    let mut input = PostInput::single(&[], &navigation);
    input.marks = &marks;
    let run = PostOptions::single(SppOptions::default());
    let mut result = process(&input, &run, &mut |_| ControlFlow::Continue(())).unwrap();
    let mut mark = result.marks.remove(0);
    mark.solution = with_position.then_some(solution);
    mark
}

fn writer(interval: f64, satellite_interval: f64) -> PosWriter<Vec<u8>> {
    let options = PosOptions {
        form: PosForm::Nmea,
        nmea_interval: interval,
        nmea_satellite_interval: satellite_interval,
        ..PosOptions::default()
    };
    PosWriter::with_options(Vec::new(), None, &options).unwrap()
}

/// The text since the last call.
fn take(writer: &mut PosWriter<Vec<u8>>) -> String {
    String::from_utf8(core::mem::take(&mut writer.out)).unwrap()
}

/// The course of the first RMC sentence of `text`.
fn course(text: &str) -> &str {
    text.split(',').nth(8).unwrap()
}

fn ids(text: &str) -> Vec<&str> {
    text.split_terminator("\r\n")
        .map(|line| &line[..6])
        .collect()
}

/// A header gives no line; a solution gives RMC, GGA and GST.
#[test]
fn the_nmea_form_has_no_header_and_three_sentences() {
    let header = PosHeader {
        program: "rtklib2 test".to_string(),
        inputs: vec!["a.obs".to_string()],
        first_epoch: Time::from_gps_week(2200, 0.0).unwrap(),
        last_epoch: Time::from_gps_week(2200, 0.0).unwrap(),
    };
    let options = PosOptions {
        form: PosForm::Nmea,
        option_lines: vec!["a line".to_string()],
        base: Some(EcefPosition::from_raw([RE_WGS84, 0.0, 0.0])),
        ..PosOptions::default()
    };
    let mut writer = PosWriter::with_options(Vec::new(), Some(&header), &options).unwrap();
    assert!(writer.out.is_empty());
    writer.write(&moving(0.0, [0.0; 3])).unwrap();
    assert_eq!(ids(&take(&mut writer)), ["$GPRMC", "$GPGGA", "$GPGST"]);
}

/// The interval of the sentences: 0 keeps every time, 10 the times near a multiple of 10,
/// a number below 0 none.
#[test]
fn the_interval_leaves_solutions_out() {
    for (interval, kept_at_five) in [(0.0, true), (10.0, false), (-1.0, false)] {
        let mut writer = writer(interval, 0.0);
        let off = moving(5.0, [0.0; 3]);
        assert_eq!(!writer.leaves_out(&off), kept_at_five, "{interval}");
        writer.write(&off).unwrap();
        assert_eq!(take(&mut writer).is_empty(), !kept_at_five, "{interval}");
    }
    let writer = writer(10.0, 0.0);
    assert!(!writer.leaves_out(&moving(20.0, [0.0; 3])));
}

/// GSA and GSV are written in the NMEA form only and follow their own interval.
#[test]
fn satellite_sentences_have_their_own_interval_and_form() {
    let gps = Satellite::new(System::Gps, 5).unwrap();
    let satellites = [NmeaSatellite::new(
        gps,
        Some(1.0),
        Some(0.5),
        Some(44.0),
        true,
    )];
    let at_five = moving(5.0, [0.0; 3]);
    let mut kept = writer(10.0, 0.0);
    kept.write_satellites(&at_five, &satellites).unwrap();
    assert_eq!(ids(&take(&mut kept)), ["$GPGSA", "$GPGSV"]);
    let mut left = writer(0.0, 10.0);
    left.write_satellites(&at_five, &satellites).unwrap();
    assert!(take(&mut left).is_empty());
    let mut lines = PosWriter::with_options(Vec::new(), None, &PosOptions::default()).unwrap();
    take(&mut lines);
    lines.write_satellites(&at_five, &satellites).unwrap();
    assert!(take(&mut lines).is_empty());
}

/// A mark is written whatever a positive interval says (KD-NM3) and not at an interval
/// below 0; the line of a mark without position stays in both cases.
#[test]
fn a_time_mark_does_not_follow_a_positive_interval() {
    let at_five = moving(5.0, [0.0; 3]);
    for (interval, sentences) in [(10.0, 3), (-1.0, 0)] {
        let mut writer = writer(interval, 0.0);
        writer.write_mark(&mark(at_five.clone(), true)).unwrap();
        assert_eq!(take(&mut writer).lines().count(), sentences, "{interval}");
        writer.write_mark(&mark(at_five.clone(), false)).unwrap();
        assert_eq!(
            take(&mut writer),
            "2200        5.000   Q=0, Time mark is not valid\n"
        );
    }
}

/// A slow mark prints the course of the writer, and a fast mark leaves it (KD-NM1). A
/// fast climb with a horizontal speed below 1 m/s keeps the course.
#[test]
fn a_time_mark_does_not_change_the_course() {
    let mut writer = writer(0.0, 0.0);
    writer.write(&moving(0.0, [5.0, 0.0, 0.0])).unwrap();
    assert_eq!(course(&take(&mut writer)), "90.00");
    let slow = mark(moving(1.0, [0.0; 3]), true);
    writer.write_mark(&slow).unwrap();
    assert_eq!(course(&take(&mut writer)), "90.00");
    let fast = mark(moving(2.0, [0.0, 5.0, 0.0]), true);
    writer.write_mark(&fast).unwrap();
    assert_eq!(course(&take(&mut writer)), "0.00");
    writer.write(&moving(3.0, [0.5, 0.0, 30.0])).unwrap();
    assert_eq!(course(&take(&mut writer)), "90.00");
    writer.set_course(12.5);
    writer.write(&moving(4.0, [0.0; 3])).unwrap();
    assert_eq!(
        (writer.course(), course(&take(&mut writer))),
        (12.5, "12.50")
    );
}
