//! Tests of the reader of solution files on the stored output of RTKLIB-EX in
//! `testdata/reference/`. Expected numbers are computed from the text of the stored files
//! with 50-digit arithmetic, or are read from their columns.

use std::io::{self, BufRead, Read};
use std::path::PathBuf;

use super::*;
use crate::cursor::Epochs;
use rtklib2_core::coord::ecef_to_geodetic;

/// The folder of the stored solution files.
fn stored() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/reference")
}

fn text(name: &str) -> Vec<u8> {
    std::fs::read(stored().join(format!("{name}.pos"))).expect("a stored file")
}

fn read_bytes(bytes: &[u8]) -> Result<SolutionFile, Failure> {
    let all = Limits::of_program(0);
    read("x.pos".to_owned(), bytes, all, &Progress::default())
}

fn failure(bytes: &[u8]) -> String {
    match read_bytes(bytes) {
        Err(Failure::Message(text)) => text,
        other => panic!("not refused: {other:?}"),
    }
}

fn file(name: &str) -> SolutionFile {
    read_bytes(&text(name)).expect("a solution file")
}

/// The points of fix, float, corrected, single and other.
fn kinds(file: &SolutionFile) -> [usize; 5] {
    match &file.places {
        Places::Earth { points, .. } => SolutionKind::ALL.map(|kind| points.count(kind)),
        Places::FromBase(points) => {
            SolutionKind::ALL.map(|kind| points.iter().filter(|p| p.kind == kind).count())
        }
    }
}

/// Stored files that must be found, so that a walk that misses them fails.
const MUST_BE_STORED: [&str; 3] = [
    "rtk_gps_age.pos",
    "pos_form_enu_nobase.pos",
    "decoder_slots/default/output.pos",
];

/// The fewest stored files that the walk must find.
const FILES_AT_LEAST: usize = 72;

/// The first two names of each form of a column line. RTKLIB-EX value.
const POSITION_NAMES: [(&str, &str); 4] = [
    ("latitude(deg)", "longitude(deg)"),
    ("latitude(d'\")", "longitude(d'\")"),
    ("x-ecef(m)", "y-ecef(m)"),
    ("e-baseline(m)", "n-baseline(m)"),
];

/// Bytes of a long separator that RTKLIB-EX writes between week and time of week.
/// RTKLIB-EX value.
const SEPARATOR_KEPT: usize = 16;

/// Whether a solution line holds a cut separator. RTKLIB-EX writes a long separator whole
/// into the column line and between most fields, but cut after the week, and such a line
/// cannot be read.
fn separator_is_cut(bytes: &[u8], lines: &[&[u8]]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    let separator = text
        .lines()
        .filter(|line| line.starts_with('%'))
        .find_map(|line| {
            POSITION_NAMES.iter().find_map(|(first, second)| {
                let after = line.split_once(first)?.1;
                Some(after.split_once(second)?.0.trim_matches(' '))
            })
        });
    let Some((separator, kept)) =
        separator.and_then(|s| Some((s, s.get(..SEPARATOR_KEPT).filter(|kept| *kept != s)?)))
    else {
        return false;
    };
    lines.iter().any(|line| {
        String::from_utf8_lossy(line)
            .replace(separator, "")
            .contains(kept)
    })
}

// Lines of a file that are not empty and do not start with `%` are its solutions. A line
// of a time mark without a position is no solution: it is counted as not read.
#[test]
fn every_stored_file_gives_a_point_for_each_solution_line() {
    let mut paths = Vec::new();
    let mut folders = vec![stored()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).expect("a folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e == "pos") {
                paths.push(path);
            }
        }
    }
    assert!(paths.len() >= FILES_AT_LEAST, "{}", paths.len());
    for name in MUST_BE_STORED {
        assert!(paths.contains(&stored().join(name)), "{name}");
    }
    for path in &paths {
        let bytes = std::fs::read(path).expect("a stored file");
        let lines: Vec<&[u8]> = bytes
            .split(|&b| b == b'\n')
            .map(<[u8]>::trim_ascii_end)
            .filter(|line| !line.is_empty() && !line.starts_with(b"%"))
            .collect();
        let marks = lines
            .iter()
            .filter(|line| line.ends_with(NO_POSITION_MARK))
            .count();
        let points = lines.len() - marks;
        let cut = separator_is_cut(&bytes, &lines);
        match read_bytes(&bytes) {
            Ok(read) => {
                let got = (read.places.len(), read.values.len(), read.bad.count);
                assert_eq!((got, cut), ((points, points, marks), false), "{path:?}");
            }
            Err(Failure::Message(text)) if cut => {
                assert!(
                    text.starts_with("Not a solution file. "),
                    "{path:?}: {text}"
                );
            }
            // Some stored files have a header only.
            Err(failure) => {
                let none = Failure::Message("No solution lines.".to_owned());
                assert_eq!((failure, lines.len()), (none, 0), "{path:?}");
            }
        }
    }
}

// The counts of the quality column, the range of the column `ns` and the largest `ratio`.
#[test]
fn stored_files_give_their_kinds_satellites_ratio_and_base() {
    // The line `ref pos` of each header: latitude and longitude in degrees, height in m.
    let japan = [35.132_066_140_f64, 139.624_302_130, 75.8027];
    let australia = [-35.316_153_519_f64, 149.010_157_631, 802.4500];
    for (name, expected, satellites, ratio, station) in [
        ("rtk_gps_age", [0, 73, 0, 42, 0], (5.0, 7.0), 0.0, japan),
        (
            "rtk_gps_ar_cont",
            [111, 4, 0, 0, 0],
            (5.0, 7.0),
            419.1,
            japan,
        ),
        (
            "rtk_multi_ar_cont",
            [118, 2, 0, 0, 0],
            (33.0, 37.0),
            8.3,
            australia,
        ),
        ("rtk_gps_kin", [0, 119, 1, 0, 0], (3.0, 7.0), 0.0, japan),
    ] {
        let file = file(name);
        assert_eq!(kinds(&file), expected, "{name}");
        let ns = file.values.iter().map(|v| v.satellites);
        let range = (
            ns.clone().fold(f32::INFINITY, f32::min),
            ns.fold(f32::NEG_INFINITY, f32::max),
        );
        assert_eq!(range, satellites, "{name}");
        let largest = file.values.iter().map(|v| v.ratio).fold(0.0, f32::max);
        assert_eq!(largest, ratio, "{name}");
        let base = ecef_to_geodetic(&file.base.expect("a base station"));
        for (got, expected) in [
            (base.latitude_rad(), station[0].to_radians()),
            (base.longitude_rad(), station[1].to_radians()),
        ] {
            assert!((got - expected).abs() < 1e-10, "{name}: {got} {expected}");
        }
        assert!((base.height_m() - station[2]).abs() < 1e-4, "{name}");
    }
}

#[test]
fn each_form_of_a_file_gives_its_kind_of_places() {
    let heights = |name| match file(name).places {
        Places::Earth { heights, .. } => Some(heights),
        Places::FromBase(_) => None,
    };
    assert_eq!(heights("pos_form_geoid"), Some(Heights::Geoid));
    assert_eq!(heights("pos_form_enu"), Some(Heights::Ellipsoid));
    assert_eq!(heights("pos_form_xyz"), Some(Heights::Ellipsoid));
    // The three columns after the time of each solution line.
    let written: Vec<[f64; 3]> = String::from_utf8(text("pos_form_enu_nobase"))
        .expect("text")
        .lines()
        .filter(|line| !line.starts_with('%'))
        .map(|line| {
            let mut fields = line.split_whitespace().skip(2);
            [(); 3].map(|()| {
                fields
                    .next()
                    .and_then(|f| f.parse().ok())
                    .expect("a number")
            })
        })
        .collect();
    let Places::FromBase(points) = file("pos_form_enu_nobase").places else {
        panic!("not from a base");
    };
    assert_eq!(written.len(), 5);
    assert_eq!(points.iter().map(|p| p.vector).collect::<Vec<_>>(), written);
}

// `spp_multi_str1` has 120 epochs 30 s apart; the column `age` of `pos_form_geoid` runs
// from -30.00 to 0.00.
#[test]
fn a_file_has_its_name_step_spread_and_ages() {
    let spp = file("spp_multi_str1");
    assert_eq!((spp.name.as_str(), spp.step_s), ("x.pos", Some(30.0)));
    let spread = spp.spread_m.expect("places on Earth");
    assert!((spread - 0.272199).abs() < 1e-6, "{spread}");
    assert_eq!(file("pos_form_enu_nobase").spread_m, None);
    let ages = file("pos_form_geoid").values;
    let oldest = ages.iter().map(|v| v.age_s).fold(0.0, f32::min);
    assert_eq!(oldest, -30.0);
}

/// The position of each point of places on Earth.
fn places(file: &SolutionFile) -> Vec<[f64; 3]> {
    let Places::Earth { points, .. } = &file.places else {
        panic!("not on Earth");
    };
    points.points().map(TrackPoint::ecef).collect()
}

/// The header of `rtk_gps_age` (10 lines) and its solution lines.
fn age_lines() -> (String, Vec<String>) {
    let text = String::from_utf8(text("rtk_gps_age")).expect("text");
    let (header, lines): (Vec<&str>, Vec<&str>) = text.lines().partition(|l| l.starts_with('%'));
    assert_eq!(header.len(), 10);
    let lines = lines.into_iter().map(str::to_owned).collect();
    (header.join("\n") + "\n", lines)
}

fn joined(header: &str, lines: &[String]) -> Vec<u8> {
    format!("{header}{}\n", lines.join("\n")).into_bytes()
}

// The line of index 0 of the solution lines is line 11 of the file.
#[test]
fn broken_lines_are_counted_and_the_others_stay() {
    let (header, mut lines) = age_lines();
    let broken = [
        (2, "x"),
        (4, "1316"),
        (5, "1316 518400.000 91 139 70 2"),
        (6, "$GPGGA,000000.00"),
        (7, "$POS,1316,518400.000"),
        (20, "3001 0 35 139 70 2"),
        (30, "1316 604800 35 139 70 2"),
        (40, "1316 518400.000 35 139 seventy 2"),
        (50, "1316 518400.000 35 139 70 999"),
        (60, "1316 518400.000 35 139 70 2 -1"),
        (70, "2009/13/01 00:00:00 35 139 70 2"),
        (80, "1316 518400.000 35 139 70 2 7 1 2"),
    ];
    let mut kept = places(&file("rtk_gps_age"));
    for &(index, line) in broken.iter().rev() {
        lines[index] = line.to_owned();
        kept.remove(index);
    }
    let file = read_bytes(&joined(&header, &lines)).expect("a solution file");
    assert_eq!(
        (file.bad.count, &file.bad.first[..]),
        (12, &[13, 15, 16, 17, 18][..])
    );
    assert_eq!(
        file.bad.text().as_deref(),
        Some("12 lines not read, first: lines 13, 15, 16, 17, 18")
    );
    assert_eq!(places(&file), kept);
    assert_eq!(file.note, None);
}

#[test]
fn one_bad_line_is_named_alone() {
    let (header, mut lines) = age_lines();
    lines[0] = "x".to_owned();
    let file = read_bytes(&joined(&header, &lines)).expect("a solution file");
    assert_eq!(file.bad.text().as_deref(), Some("1 line not read: line 11"));
    assert_eq!(self::file("rtk_gps_age").bad.text(), None);
}

#[test]
fn a_position_far_from_the_surface_or_of_another_form_is_not_read() {
    let xyz = "%  GPST x-ecef(m) y-ecef(m) z-ecef(m) Q\n";
    let enu = "%  GPST e-baseline(m) n-baseline(m) u-baseline(m) Q\n";
    let text = format!(
        "{xyz}100 1 6400000 0 0 1\n100 2 0 0 0 1\n{enu}100 3 1 2 3 1\n{xyz}100 4 0 6400000 0 1\n"
    );
    let file = read_bytes(text.as_bytes()).expect("a solution file");
    assert_eq!(
        places(&file),
        [[6_400_000.0, 0.0, 0.0], [0.0, 6_400_000.0, 0.0]]
    );
    assert_eq!((file.bad.count, &file.bad.first[..]), (2, &[3, 5][..]));
    assert_eq!(
        failure(format!("{xyz}100 2 0 0 0 1\n").as_bytes()),
        "Not a solution file. Line 2: position is not near the Earth"
    );
}

// Made-up lines in the two forms of the time: a date and time, and week and time of week,
// with both line ends.
#[test]
fn a_file_of_time_marks_without_a_position_says_so() {
    let head = "%  GPST latitude(deg) longitude(deg) height(m) Q ns\n";
    let date = "2008/05/26 13:00:00.000   Q=0, Time mark is not valid\n";
    let week = "1481   133200.000   Q=0, Time mark is not valid\r\n";
    let text = "The file holds time marks with no position, and no solution.";
    for lines in [date.repeat(3), week.repeat(2), format!("{date}{week}")] {
        assert_eq!(
            failure(format!("{head}{lines}").as_bytes()),
            text,
            "{lines}"
        );
    }
    // More than the lines after which a file with no point is given up.
    assert_eq!(
        failure(format!("{head}{}", date.repeat(1_500)).as_bytes()),
        text
    );
    // With another line that is not read, the first one is named as before.
    assert_eq!(
        failure(format!("{head}{date}2008/05/26 13:00:00.000 x\n").as_bytes()),
        "Not a solution file. Line 2: position does not parse"
    );
    // Beside a solution the marks are lines that are not read.
    let good = "2008/05/26 13:00:01.000 35 139 70 1 7\n";
    let file = read_bytes(format!("{head}{date}{good}").as_bytes()).expect("a solution file");
    assert_eq!((file.places.len(), file.bad.count), (1, 1));
}

#[test]
fn a_part_of_the_header_that_does_not_parse_is_a_note() {
    let file = read_bytes(b"100 5 35 139 70 1\n").expect("a solution file");
    assert_eq!(
        file.note.as_deref(),
        Some(
            "Line 1: no column line; lines are read as latitude, longitude and height in \
             degrees and GPS time"
        )
    );
    assert_eq!((file.bad.count, file.places.len()), (0, 1));
}

#[test]
fn a_file_of_another_kind_is_refused_with_its_first_bad_line() {
    let stored = |path: &str| std::fs::read(self::stored().join("..").join(path)).expect("a file");
    for path in ["raw/ubx_20080526.ubx", "rinex/07590920.05o"] {
        let text = failure(&stored(path));
        assert!(
            text.starts_with("Not a solution file. Line "),
            "{path}: {text}"
        );
    }
    assert_eq!(
        failure(b"$GPGGA,1\n$GPGGA,2\n"),
        "Not a solution file. Line 1: NMEA sentence, not a solution line"
    );
    assert_eq!(failure(b""), "No solution lines.");
    assert_eq!(failure(age_lines().0.as_bytes()), "No solution lines.");
}

/// A reader that gives its text and then fails, or says that the work shall stop after
/// it has given `lines` lines.
struct Faulty<'a> {
    text: &'a [u8],
    fail_at_end: bool,
    cancel: Option<(&'a Progress, usize)>,
}

impl Read for Faulty<'_> {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        unreachable!("the reader takes whole lines")
    }
}

impl BufRead for Faulty<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.text.is_empty() && self.fail_at_end {
            return Err(io::Error::other("made-up failure"));
        }
        let end = self.text.iter().position(|&b| b == b'\n');
        Ok(&self.text[..end.map_or(self.text.len(), |end| end + 1)])
    }

    fn consume(&mut self, amount: usize) {
        let ends = self.text[..amount].contains(&b'\n');
        self.text = &self.text[amount..];
        if let Some((progress, lines)) = &mut self.cancel
            && ends
        {
            *lines -= 1;
            if *lines == 0 {
                progress.cancel();
            }
        }
    }
}

#[test]
fn a_read_ends_at_a_cancel_at_the_limit_and_at_a_failed_read() {
    let spp = text("spp_multi_str1");
    let all = Limits::of_program(0);
    let progress = Progress::default();
    let header = spp.split(|&b| b == b'\n').filter(|l| l.starts_with(b"%"));
    let cancelled = Faulty {
        text: &spp,
        fail_at_end: false,
        cancel: Some((&progress, header.count() + 10)),
    };
    let result = read("x".to_owned(), cancelled, all, &progress);
    assert_eq!(result.expect_err("stopped"), Failure::Cancelled);

    let open = |limit, open| Limits {
        points: limit,
        open,
    };
    let over = "Too many points: the limit for all open files is 50.";
    let result = read("x".to_owned(), &spp[..], open(50, 0), &Progress::default());
    assert_eq!(
        result.expect_err("too many"),
        Failure::Message(over.to_owned())
    );
    for (limits, fits) in [(open(120, 0), true), (open(121, 2), false)] {
        let result = read("x".to_owned(), &spp[..], limits, &Progress::default());
        assert_eq!(result.is_ok(), fits, "{limits:?}");
    }
    assert_eq!(all.points, 4_000_000);
    assert_eq!(grouped(all.points), "4,000,000");

    let broken = Faulty {
        text: &spp,
        fail_at_end: true,
        cancel: None,
    };
    let result = read("x".to_owned(), broken, all, &Progress::default());
    let text = "Cannot read the file: made-up failure";
    assert_eq!(
        result.expect_err("failed"),
        Failure::Message(text.to_owned())
    );
}

// The read of the text after the last bad line would fail, so it is never asked for.
#[test]
fn a_file_without_a_point_is_given_up_after_1000_bad_lines() {
    let bad = "$GPGGA\n".repeat(1_000);
    let input = Faulty {
        text: bad.as_bytes(),
        fail_at_end: true,
        cancel: None,
    };
    let result = read(
        "x".to_owned(),
        input,
        Limits::of_program(0),
        &Progress::default(),
    );
    let text = "Not a solution file. Line 1: NMEA sentence, not a solution line";
    assert_eq!(
        result.expect_err("refused"),
        Failure::Message(text.to_owned())
    );
    // With a point before them the whole file is read.
    let text = format!("100 5 35 139 70 1\n{}", "$GPGGA\n".repeat(1_500));
    let file = read_bytes(text.as_bytes()).expect("a solution file");
    assert_eq!(file.bad.count, 1_500);
    assert_eq!(
        file.bad.text().as_deref(),
        Some("1,500 lines not read, first: lines 2, 3, 4, 5, 6")
    );
}

#[test]
fn points_out_of_order_are_sorted_with_their_values() {
    let (header, mut lines) = age_lines();
    lines.reverse();
    let reversed = read_bytes(&joined(&header, &lines)).expect("a solution file");
    let whole = file("rtk_gps_age");
    assert_eq!(places(&reversed), places(&whole));
    let values = |file: &SolutionFile| -> Vec<[u32; 3]> {
        let bits = |v: &Values| [v.satellites, v.age_s, v.ratio].map(f32::to_bits);
        file.values.iter().map(bits).collect()
    };
    assert_eq!(values(&reversed), values(&whole));
    assert_eq!(reversed.step_s, whole.step_s);
    // Vectors from an unnamed base station are sorted too.
    let enu = "%  GPST e-baseline(m) n-baseline(m) u-baseline(m) Q ns\n";
    let text = format!("{enu}100 3 3 0 0 1 13\n100 1 1 0 0 1 11\n100 2 2 0 0 1 12\n");
    let file = read_bytes(text.as_bytes()).expect("a solution file");
    let Places::FromBase(points) = &file.places else {
        panic!("not from a base");
    };
    let east: Vec<f64> = points.iter().map(|p| p.vector[0]).collect();
    let satellites: Vec<f32> = file.values.iter().map(|v| v.satellites).collect();
    assert_eq!(
        (east, satellites),
        (vec![1.0, 2.0, 3.0], vec![11.0, 12.0, 13.0])
    );
}

#[test]
fn a_quality_outside_1_to_6_keeps_its_point() {
    let header = "%  GPST latitude(deg) longitude(deg) height(m) Q\n";
    let text = format!("{header}100 1 35 139 70 0\n100 2 35 139 70 9\n100 3 35 139 70\n");
    let file = read_bytes(text.as_bytes()).expect("a solution file");
    assert_eq!(kinds(&file), [0, 0, 0, 0, 3]);
    let text = format!(
        "{header}{}",
        (1..=6)
            .map(|q| format!("100 {q} 35 139 70 {q}\n"))
            .collect::<String>()
    );
    // Fix, float, three kinds of corrections, single.
    let file = read_bytes(text.as_bytes()).expect("a solution file");
    assert_eq!(kinds(&file), [1, 1, 3, 1, 0]);
}

/// East, north and the signed root of their covariance of the point `index` (m).
fn deviations_of(file: &SolutionFile, index: usize) -> [f64; 3] {
    let Places::Earth { points, .. } = &file.places else {
        panic!("not on Earth");
    };
    let estimate = points.points().nth(index).expect("a point").estimate();
    let Estimate::Ellipse { east, north, cross } = estimate else {
        panic!("no ellipse: {estimate:?}");
    };
    [east, north, cross].map(f64::from)
}

// One run in three forms. The degree form prints east, north and up at the point. The
// Earth-fixed columns are turned to the point, and the columns of a vector from the base
// station are turned at the station and then at the point: the expected numbers are
// these turns of the printed columns, worked out apart from this code. The first and the
// tenth line.
#[test]
fn every_form_gives_east_and_north_at_the_point() {
    for (name, first, tenth) in [
        (
            "pos_form_llh",
            [1.2230, 1.5867, 0.6000],
            [0.3578, 0.1519, -0.1720],
        ),
        (
            "pos_form_xyz",
            [1.223101, 1.586786, 0.6000053],
            [0.3578173, 0.1518490, -0.1720067],
        ),
        (
            "pos_form_enu",
            [1.222964, 1.586663, 0.6000629],
            [0.3578258, 0.1518806, -0.1720411],
        ),
    ] {
        let file = file(name);
        for (index, expected) in [(0, first), (9, tenth)] {
            let got = deviations_of(&file, index);
            let off: f64 = (0..3)
                .map(|i| (got[i] - expected[i]).abs())
                .fold(0.0, f64::max);
            assert!(off < 2e-6, "{name} {index}: {got:?}");
        }
    }
}

// The half axes and the angle of the first printed line of two stored files.
#[test]
fn a_stored_line_has_the_ellipse_of_its_columns() {
    for (name, major, minor, angle_deg) in [
        ("spp_multi_str1", 4.201537799, 3.858606039, 92.166042),
        ("pos_form_llh", 3.970863976, 2.877161605, 72.416154),
    ] {
        let Places::Earth { points, .. } = file(name).places else {
            panic!("not on Earth");
        };
        let estimate = points.points().next().expect("a point").estimate();
        let got = estimate.axes().expect("an ellipse");
        assert!((got.major_m / major - 1.0).abs() < 1e-6, "{name} {got:?}");
        assert!((got.minor_m / minor - 1.0).abs() < 1e-6, "{name} {got:?}");
        let turn = (got.angle_rad.to_degrees() - angle_deg).rem_euclid(180.0);
        assert!(turn.min(180.0 - turn) < 1e-3, "{name} {got:?}");
    }
}

// Heights above the geoid change neither east nor north.
#[test]
fn a_geoid_file_has_the_columns_of_its_lines() {
    assert_eq!(
        deviations_of(&file("pos_form_geoid"), 0),
        deviations_of(&file("pos_form_llh"), 0)
    );
}

#[test]
fn a_file_without_deviations_has_no_estimate() {
    let header = "%  GPST latitude(deg) longitude(deg) height(m) Q ns";
    let bare = format!("{header}\n100 1 35 139 70 1 8\n");
    let zero = format!(
        "{header} sdn(m) sde(m) sdu(m) sdne(m) sdeu(m) sdun(m)\n\
         100 1 35 139 70 1 8 0 0 0 0 0 0\n"
    );
    for text in [bare, zero] {
        let file = read_bytes(text.as_bytes()).expect("a solution file");
        let Places::Earth { points, .. } = &file.places else {
            panic!("not on Earth");
        };
        let estimates: Vec<Estimate> = points.points().map(TrackPoint::estimate).collect();
        assert_eq!(estimates, [Estimate::None]);
    }
}

// The points of a file have the step of all their times, also when the newest steps are
// others: 2,000 steps of 1 s and then 1,100 of 2 s.
#[test]
fn the_points_of_a_file_have_the_step_of_the_file() {
    let header = "%  GPST latitude(deg) longitude(deg) height(m) Q\n";
    let times = (0..=2_000).chain((1..=1_100).map(|i| 2_000 + 2 * i));
    let lines: String = times.map(|t| format!("100 {t} 35 139 70 1\n")).collect();
    let file = read_bytes(format!("{header}{lines}").as_bytes()).expect("a solution file");
    let Places::Earth { points, .. } = &file.places else {
        panic!("not on Earth");
    };
    assert_eq!((file.step_s, points.step_s()), (Some(1.0), Some(1.0)));
}

// A size test with made-up lines: the position of one stored line with new times.
#[test]
fn a_day_of_one_point_a_second_takes_338_blocks() {
    let (header, lines) = age_lines();
    let rest = lines[0].split_once("518400.000").expect("a time of week").1;
    let day: Vec<String> = (0..86_400)
        .map(|second| format!("1316 {}.000{rest}", 518_400 + second))
        .collect();
    let file = read_bytes(&joined(&header, &day)).expect("a solution file");
    let Places::Earth { points, .. } = &file.places else {
        panic!("not on Earth");
    };
    assert_eq!((points.len(), points.blocks().len()), (86_400, 338));
    assert_eq!(file.step_s, Some(1.0));
    assert!(size_of::<TrackPoint>() <= 96, "{}", size_of::<TrackPoint>());
    assert_eq!(size_of::<Values>(), 12);
}

#[test]
fn the_folder_of_a_file_is_in_no_text() {
    const FOLDER: &str = "made-up-private-folder";
    let folder = std::env::temp_dir().join(format!("{FOLDER}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    let good = folder.join("good.pos");
    std::fs::write(&good, text("rtk_gps_age")).expect("a file");
    let bad = folder.join("bad.pos");
    std::fs::write(&bad, "x\n").expect("a file");
    let all = Limits::of_program(0);
    let progress = Progress::default();
    let results = [
        open(&good, all, &progress),
        open(&bad, all, &Progress::default()),
        open(&folder.join("missing.pos"), all, &Progress::default()),
        open(&folder, all, &Progress::default()),
    ];
    let read_bytes = (progress.done(), progress.total());
    let stopped = Progress::default();
    stopped.cancel();
    let cancelled = open(&good, all, &stopped);
    std::fs::remove_dir_all(&folder).expect("removed");

    let length = text("rtk_gps_age").len() as u64;
    assert_eq!(read_bytes, (length, length));
    assert_eq!(cancelled.expect_err("stopped"), Failure::Cancelled);
    assert_eq!(
        results[0].as_ref().expect("a solution file").name,
        "good.pos"
    );
    assert_eq!(
        results[3].as_ref().expect_err("a folder"),
        &Failure::Message("Not a regular file.".to_owned())
    );
    let missing = results[2].as_ref().expect_err("no file");
    assert!(
        matches!(missing, Failure::Message(text) if text.starts_with("Cannot read the file: ")),
        "{missing:?}"
    );
    for result in &results {
        assert!(!format!("{result:?}").contains(FOLDER));
    }
}

#[test]
fn a_path_without_a_file_name_still_names_its_row() {
    for (path, name) in [
        ("a/b.pos", "b.pos"),
        (".", "."),
        ("..", ".."),
        ("a/..", ".."),
        ("/", "(no name)"),
        ("", "(no name)"),
    ] {
        assert_eq!(file_name(Path::new(path)), name, "{path:?}");
    }
}
