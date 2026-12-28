// The course of the RMC sentences over the sessions and the events file of one `.pos`
// file. Source of the expected values: the RTKLIB-EX source (read) and the rule of the
// known difference KD-NM1 of rtklib2. The solutions and marks are made by hand: on the
// equator at longitude 0 east is ECEF y, north is z and up is x.

use std::fs;

use rtklib2_core::consts::RE_WGS84;
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::post::PostOptions;
use rtklib2_core::spp::{SolutionStatus, SppOptions, Velocity};

use super::*;

/// A solution at `tow` of GPS week 2200 with a velocity east, north (m/s).
fn moving(tow: f64, [east, north]: [f64; 2]) -> Solution {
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
            ecef: [0.0, east, north],
            covariance: [[0.0; 3]; 3],
            clock_drift: None,
        }),
    }
}

fn line(tow: f64, velocity: [f64; 2]) -> Line {
    let solution = moving(tow, velocity);
    Line {
        epoch: Some(solution.time),
        shown: true,
        solution,
    }
}

/// A mark with the time and the position of a solution.
fn mark(tow: f64, velocity: [f64; 2]) -> MarkSolution {
    let solution = moving(tow, velocity);
    let navigation = rtklib2_core::ephemeris::Navigation::new(Vec::new(), None);
    let marks = [TimeMark {
        time: solution.time,
        epoch: 0,
    }];
    let mut input = PostInput::single(&[], &navigation);
    input.marks = &marks;
    let run = PostOptions::single(SppOptions::default());
    let mut result = process(&input, &run, &mut |_| ControlFlow::Continue(())).unwrap();
    let mut mark = result.marks.remove(0);
    mark.solution = Some(solution);
    mark
}

fn nmea() -> PosOptions {
    let mut options = PosOptions::default();
    options.form = PosForm::Nmea;
    options
}

/// The course field of each RMC sentence of `text`.
fn courses(text: &[u8]) -> Vec<String> {
    std::str::from_utf8(text)
        .unwrap()
        .lines()
        .filter(|line| line.starts_with("$GPRMC,"))
        .map(|line| line.split(',').nth(8).unwrap().to_owned())
        .collect()
}

/// A session that starts slower than 1 m/s keeps the course of the session before.
#[test]
fn the_course_goes_on_from_session_to_session() {
    let mut out = Vec::new();
    let mut course = Course::default();
    let first = [line(0.0, [5.0, 0.0])];
    write_lines(&mut out, None, &nmea(), &first, &mut course).unwrap();
    let second = [line(1.0, [0.0, 0.0]), line(2.0, [0.0, -5.0])];
    write_lines(&mut out, None, &nmea(), &second, &mut course).unwrap();
    let third = [line(3.0, [0.5, 0.0])];
    write_lines(&mut out, None, &nmea(), &third, &mut course).unwrap();
    assert_eq!(courses(&out), ["90.00", "90.00", "180.00", "180.00"]);
}

/// A slow mark takes the course of the `.pos` file after the line of the first epoch at or
/// after it, a mark behind the last line that of the last line, and a fast mark changes no
/// other sentence. The lines are given in falling order, as a backward run writes them.
#[test]
fn a_mark_takes_the_course_of_the_file_at_its_place() {
    let folder = std::env::temp_dir().join(format!("rtklib2-nmea-marks-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let name = folder.join("out.nmea");
    let name = name.to_str().unwrap();
    let mut sink = Sink::new(name);
    sink.pos = Some(BufWriter::new(File::create(name).unwrap()));
    sink.events = Some(BufWriter::new(File::create(&sink.events_name).unwrap()));
    sink.form = Some(nmea());
    let lines = [
        line(30.0, [0.0, -5.0]),
        line(20.0, [0.0, 0.0]),
        line(10.0, [5.0, 0.0]),
    ];
    write_lines(
        sink.pos.as_mut().unwrap(),
        None,
        &nmea(),
        &lines,
        &mut sink.course,
    )
    .unwrap();
    // The file holds 180, 180 and 90 in the order of the lines.
    sink.marks = vec![
        mark(5.0, [0.0, 0.0]),
        mark(15.0, [-5.0, 0.0]),
        mark(16.0, [0.0, 0.0]),
        mark(35.0, [0.0, 0.0]),
    ];
    sink.write_events(&[]).unwrap();
    let events = fs::read(&sink.events_name).unwrap();
    assert_eq!(courses(&events), ["90.00", "270.00", "180.00", "90.00"]);
    fs::remove_dir_all(folder).unwrap();
}
