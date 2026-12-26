//! [`PosWriter`] against the solution files of the RTKLIB-EX program `rnx2rtkp` that are
//! stored under `testdata/reference/`; `testdata/reference/commands.txt` holds the runs.
//!
//! The files of the folder `stable` are those of the program with one changed function.
//! Each file is read with [`PosReader`] and written again with the options of its run.
//! The expected bytes are the bytes of the file, header included, so they come from
//! RTKLIB-EX. The test proves the form, order, names, width and rounding of the text,
//! not that the engines put a value into the right column.
//!
//! Each assert message starts with the name of the stored file.

mod common;

use common::{NO_POSITION_MARK, header_of, option_lines_of, stored_pos_files, testdata};
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::spp::Solution;
use rtklib2_formats::Error;
use rtklib2_formats::pos::{
    PosAngleForm, PosForm, PosHeader, PosHeight, PosOptions, PosReader, PosTimeForm, PosTimeSystem,
    PosWriter,
};
use std::fs;
use std::path::Path;

/// Stored files that the writer cannot write again as a whole, with the reason.
const EXCLUDED: [(&str, &str); 5] = [
    ("pos_form_geoid.pos", "heights above the geoid: own test"),
    ("spp_geoid_dms.pos", "heights above the geoid: own test"),
    ("pos_form_enu_nobase.pos", "the file does not hold the base"),
    ("pos_write_moving.pos", "the file does not hold the base"),
    ("pos_write_long_sep.pos", "the separator is cut: own test"),
];

/// A file of the unchanged program, named from the reference folder (the file of the
/// same name in `stable` is compared). Its filter lost the digits of the covariance
/// (known difference KD-RK18 of `rtklib2_core::rtk`): it prints variances of 0 beside
/// covariances that are not 0, which no solution can hold.
const NO_COVARIANCE_RUN: &str = "rtk_multi_ar_dyn.pos";

/// The file of a baseline run with no base station: it has a header and no line.
const NO_BASE_RUN: &str = "pos_write_single_enu.pos";

/// Names of the velocity columns. A file with them is written with the velocity on.
const VELOCITY_NAMES: [&str; 3] = ["vn(m/s)", "ve(m/s)", "vx(m/s)"];

/// Index of the height among the words of a solution line in degrees: week, time of
/// week, latitude, longitude, height.
const HEIGHT_WORD: usize = 4;

/// One print step of a height column (m).
const HEIGHT_STEP: f64 = 1e-4;

/// Number of velocity fields of a line.
const VELOCITY_FIELDS: usize = 9;

/// One print step of a velocity column (m/s).
const VELOCITY_STEP: f64 = 1e-5;

/// The separator of the run with a long separator, and the part that RTKLIB-EX kept of
/// it between the week and the time of week.
const LONG_SEPARATOR: &str = "ABCDEFGHIJKLMNOPQRST";
const CUT_PART: &str = "ABCDEFGHIJKLMNOP";

/// Number of files and of lines that the test compares. A change of the stored files
/// changes them.
const FILES_COMPARED: usize = 243;
const LINES_COMPARED: usize = 18817;

/// The options of the runs that differ from the default. A file not named here is in
/// degrees, GPS week and time of week with 3 decimals, with blanks.
fn options_of(name: &str) -> PosOptions {
    use PosAngleForm::DegreesMinutesSeconds as Dms;
    use PosForm::{Baseline, Ecef};
    use PosTimeForm::Calendar;
    use PosTimeSystem::{Jst, Utc};
    let mut o = PosOptions::default();
    match name {
        "pos_form_comma.pos" => o.separator = ",".into(),
        "pos_form_tab.pos" => o.separator = "\\t".into(),
        "pos_form_dms.pos" | "pos_form_vel_dms.pos" => o.angle_form = Dms,
        "pos_write_dms_south.pos" => (o.angle_form, o.separator) = (Dms, ";".into()),
        "pos_form_dms_comma.pos" => (o.angle_form, o.separator) = (Dms, ",".into()),
        "pos_form_enu.pos" | "post_comb_enu.pos" | "post_form_vel_enu_events.pos" => {
            o.form = Baseline;
        }
        "pos_form_enu_dms.pos" => (o.form, o.angle_form) = (Baseline, Dms),
        "pos_form_hms.pos"
        | "post_opt_ppk.pos"
        | "post_opt_ppk_events.pos"
        | "post_opt_unusual.pos" => o.time_form = Calendar,
        "pos_form_jst.pos" => o.time_system = Jst,
        "pos_form_jst_hms.pos" => (o.time_system, o.time_form) = (Jst, Calendar),
        "pos_form_utc.pos" => o.time_system = Utc,
        "pos_form_utc_hms.pos"
        | "post_mark_comb_bad.pos"
        | "post_mark_comb_bad_events.pos"
        | "post_mark_fore_bad.pos"
        | "post_mark_fore_bad_events.pos" => {
            (o.time_system, o.time_form) = (Utc, Calendar);
        }
        "pos_form_xyz.pos"
        | "pos_form_vel_xyz.pos"
        | "pos_write_vel_xyz.pos"
        | "pos_write_systems.pos"
        | "pos_write_opts.pos"
        | "post_comb_enu_xyz.pos"
        | "post_vel_xyz.pos"
        | "post_vel_xyz_events.pos" => o.form = Ecef,
        "pos_write_dec20.pos" => o.time_decimals = 20,
        "pos_write_dec20_hms.pos" => (o.time_form, o.time_decimals) = (Calendar, 20),
        "pos_write_enu_jst.pos" => {
            (o.form, o.time_system, o.time_decimals) = (Baseline, Jst, 0);
            o.separator = "\\t".into();
        }
        "pos_write_xyz_utc.pos" => {
            (o.form, o.time_system, o.time_form) = (Ecef, Utc, Calendar);
            (o.time_decimals, o.separator) = (2, ",".into());
        }
        "post_flags.pos" => {
            (o.time_system, o.time_form, o.time_decimals) = (Utc, Calendar, 1);
            o.separator = ";".into();
        }
        "post_flags_over.pos" => o.angle_form = Dms,
        "post_flags_xyz.pos" => {
            (o.form, o.time_system, o.time_form) = (Ecef, Utc, Calendar);
            (o.time_decimals, o.separator) = (1, ";".into());
        }
        "post_flags_enu.pos" => (o.form, o.angle_form, o.time_decimals) = (Baseline, Dms, 2),
        "options_lists.pos" => {
            (o.time_system, o.time_form, o.separator) = (Utc, Calendar, " ;".into());
        }
        "post_form_dec0.pos" => o.time_decimals = 0,
        "post_form_dec12.pos" => (o.time_form, o.time_decimals) = (Calendar, 12),
        _ => {}
    }
    o
}

/// The names that [`options_of`] gives other options than the default.
const NAMED: [&str; 41] = [
    "post_comb_enu_xyz.pos",
    "post_form_vel_enu_events.pos",
    "pos_form_vel_dms.pos",
    "pos_write_dms_south.pos",
    "pos_form_vel_xyz.pos",
    "pos_write_vel_xyz.pos",
    "pos_form_comma.pos",
    "pos_form_tab.pos",
    "pos_form_dms.pos",
    "pos_form_dms_comma.pos",
    "pos_form_enu.pos",
    "post_comb_enu.pos",
    "pos_form_enu_dms.pos",
    "pos_form_hms.pos",
    "post_opt_ppk.pos",
    "post_opt_ppk_events.pos",
    "post_opt_unusual.pos",
    "pos_form_jst.pos",
    "pos_form_jst_hms.pos",
    "pos_form_utc.pos",
    "pos_form_utc_hms.pos",
    "post_mark_comb_bad.pos",
    "post_mark_comb_bad_events.pos",
    "post_mark_fore_bad.pos",
    "post_mark_fore_bad_events.pos",
    "post_vel_xyz.pos",
    "post_vel_xyz_events.pos",
    "pos_form_xyz.pos",
    "pos_write_systems.pos",
    "pos_write_opts.pos",
    "pos_write_dec20.pos",
    "pos_write_dec20_hms.pos",
    "pos_write_enu_jst.pos",
    "pos_write_xyz_utc.pos",
    "post_flags.pos",
    "post_flags_over.pos",
    "post_flags_xyz.pos",
    "post_flags_enu.pos",
    "options_lists.pos",
    "post_form_dec0.pos",
    "post_form_dec12.pos",
];

/// The solutions of a stored file and its base station.
fn read(path: &Path, text: &str) -> (Vec<Solution>, Option<EcefPosition>) {
    let name = path.display();
    let reader = PosReader::open(path).unwrap();
    let base = reader.base_position();
    let mut solutions = Vec::new();
    let mut marks = 0;
    for item in reader {
        match item {
            Ok(record) => solutions.push(record.to_solution().unwrap()),
            Err(Error::Record { .. }) => marks += 1,
            Err(error) => panic!("{name}: {error}"),
        }
    }
    let expected = text
        .lines()
        .filter(|l| l.ends_with(NO_POSITION_MARK))
        .count();
    assert_eq!(marks, expected, "{name}");
    (solutions, base)
}

/// The text that the writer gives for a header, options and solutions.
fn written(header: Option<&PosHeader>, options: &PosOptions, solutions: &[Solution]) -> String {
    let mut writer = PosWriter::with_options(Vec::new(), header, options).unwrap();
    for solution in solutions {
        writer.write(solution).unwrap();
    }
    String::from_utf8(writer.into_inner()).unwrap()
}

/// Whether two fields are the same zero with another sign.
fn same_zero(a: &str, b: &str) -> bool {
    let [a, b] = [a, b].map(|field| field.strip_prefix('-').unwrap_or(field));
    a == b && a.chars().all(|c| c == '0' || c == '.')
}

/// Whether two solution lines differ only in the sign of fields that print as zero:
/// `-0.0000` against ` 0.0000`. The sign of a value below the print step is lost in the
/// text of the stored file. Only the three covariances of the position, which stand
/// before the age and the ratio, and the nine velocity fields may differ.
fn only_zero_signs_differ(ours: &str, theirs: &str, separator: &str, velocity: bool) -> bool {
    let fields = |line: &str| -> Vec<String> {
        let line = line.trim_end();
        let parts: Vec<&str> = match separator {
            "" => line.split_whitespace().collect(),
            "\\t" => line.split('\t').collect(),
            separator => line.split(separator).collect(),
        };
        parts.iter().map(|part| part.trim().to_string()).collect()
    };
    if ours.len() != theirs.len() {
        return false;
    }
    let (ours, theirs) = (fields(ours), fields(theirs));
    let after = if velocity { VELOCITY_FIELDS } else { 0 };
    let end = ours.len().saturating_sub(after);
    let covariances = end.saturating_sub(5)..end.saturating_sub(2);
    ours.len() == theirs.len()
        && (0..ours.len()).all(|i| {
            ours[i] == theirs[i]
                || (covariances.contains(&i) || i >= end) && same_zero(&ours[i], &theirs[i])
        })
}

/// Whether the line `ours` starts with the line `theirs`, but for the sign of fields
/// that print as zero.
fn starts_but_for_zero_signs(ours: &str, theirs: &str) -> bool {
    ours.get(..theirs.len()).is_some_and(|start| {
        let fields = start.split_whitespace().zip(theirs.split_whitespace());
        start.split_whitespace().count() == theirs.split_whitespace().count()
            && fields.into_iter().all(|(a, b)| a == b || same_zero(a, b))
    })
}

/// Whether a solution line in degrees prints a variance of 0 beside a covariance that
/// is not 0: the words 7 to 12 are the deviations north, east and up and the
/// covariances north-east, east-up and up-north.
fn holds_no_covariance(line: &str) -> bool {
    let words: Vec<&str> = line.split_whitespace().collect();
    let value = |index: usize| words.get(index).and_then(|word| word.parse::<f64>().ok());
    [(7, 10), (7, 12), (8, 10), (8, 11), (9, 11), (9, 12)]
        .iter()
        .any(|&(variance, covariance)| {
            value(variance) == Some(0.0) && value(covariance).is_some_and(|c| c != 0.0)
        })
}

#[test]
fn every_stored_file_is_written_again_with_the_same_bytes() {
    let mut files = Vec::new();
    stored_pos_files(&testdata("reference"), &mut files);
    let names: Vec<&str> = files
        .iter()
        .map(|p| p.file_name().unwrap().to_str().unwrap())
        .collect();
    for name in NAMED.iter().chain(EXCLUDED.iter().map(|(name, _)| name)) {
        assert!(names.contains(name), "{name}: not stored");
    }
    let left_out = fs::read_to_string(testdata("reference").join(NO_COVARIANCE_RUN)).unwrap();
    assert!(
        left_out.lines().any(holds_no_covariance),
        "{NO_COVARIANCE_RUN}: no line that is no covariance, so compare the file"
    );
    let (mut compared, mut lines, mut zero_signs) = (0, 0, 0);
    for (path, name) in files.iter().zip(names) {
        let text = fs::read_to_string(path).unwrap();
        let column = text.lines().rfind(|l| l.starts_with("%  "));
        let velocity = column.is_some_and(|l| VELOCITY_NAMES.iter().any(|n| l.contains(n)));
        let no_covariance = *path == testdata("reference").join(NO_COVARIANCE_RUN);
        let baseline = options_of(name).form == PosForm::Baseline
            || column.is_some_and(|l| l.contains("e-baseline"));
        // A baseline line of RTKLIB-EX has no velocity fields, although its names are
        // stored: own test. A file with names and no line is compared here.
        if velocity && baseline && text.lines().any(|l| !l.starts_with('%'))
            || no_covariance
            || name == NO_BASE_RUN
            || EXCLUDED.iter().any(|(n, _)| *n == name)
        {
            continue;
        }
        let (solutions, base) = read(path, &text);
        let mut options = options_of(name);
        options.base = base;
        options.velocity = velocity;
        options.option_lines = option_lines_of(&text);
        let ours = written(header_of(&text).as_ref(), &options, &solutions);
        let expected: Vec<&str> = text
            .split_inclusive('\n')
            .filter(|l| !l.trim_end().ends_with(NO_POSITION_MARK))
            .collect();
        let ours: Vec<&str> = ours.split_inclusive('\n').collect();
        assert_eq!(ours.len(), expected.len(), "{name}");
        for (ours, theirs) in ours.iter().zip(&expected) {
            if ours != theirs {
                assert!(
                    !theirs.starts_with('%')
                        && only_zero_signs_differ(ours, theirs, &options.separator, velocity),
                    "{name}:\nours   {ours:?}\ntheirs {theirs:?}"
                );
                zero_signs += 1;
            }
        }
        compared += 1;
        lines += expected.len();
    }
    println!("{compared} files, {lines} lines, {zero_signs} with another sign of a zero");
    assert_eq!((compared, lines), (FILES_COMPARED, LINES_COMPARED));
}

/// Baseline files with velocity names: RTKLIB-EX writes the names and no numbers, the
/// writer writes both (known difference KD-PS16 of `rtklib2_formats::pos`). So each
/// header line is equal, and each line starts with the stored one and has nine fields
/// more. The sign of a printed zero of a position field is lost in the text.
#[test]
fn a_baseline_with_velocity_writes_the_stored_lines_and_nine_fields() {
    let mut dms = PosOptions::default();
    (dms.form, dms.angle_form) = (PosForm::Baseline, PosAngleForm::DegreesMinutesSeconds);
    (dms.time_system, dms.time_form) = (PosTimeSystem::Jst, PosTimeForm::Calendar);
    let mut degrees = PosOptions::default();
    degrees.form = PosForm::Baseline;
    for (name, mut options) in [
        ("pos_write_enu_dms.pos", dms),
        ("post_form_vel_enu.pos", degrees.clone()),
        ("stable/post_form_vel_enu.pos", degrees),
    ] {
        let path = testdata("reference").join(name);
        let text = fs::read_to_string(&path).unwrap();
        let (solutions, base) = read(&path, &text);
        options.base = base;
        options.velocity = true;
        options.option_lines = option_lines_of(&text);
        let ours = written(header_of(&text).as_ref(), &options, &solutions);
        assert_eq!(ours.lines().count(), text.lines().count(), "{name}");
        for (ours, theirs) in ours.lines().zip(text.lines()) {
            if theirs.starts_with('%') {
                assert_eq!(ours, theirs, "{name}");
                continue;
            }
            assert!(
                starts_but_for_zero_signs(ours, theirs),
                "{name}:\nours   {ours:?}\ntheirs {theirs:?}"
            );
            let count = |line: &str| line.split_whitespace().count();
            assert_eq!(count(ours), count(theirs) + VELOCITY_FIELDS, "{name}");
        }
    }
}

/// The nine numbers that RTKLIB-EX does not write. The solutions of the run in XYZ,
/// written from the base of `post_form_vel_enu`, give its header, and their velocity
/// is that of the run in degrees of the same data, whose base is 9 mm from the rover,
/// so north, east, up are the same axes there. The position fields are not compared:
/// the 4 decimals of the deviations in XYZ do not give those of east, north, up back.
/// The columns of that run are vn, ve, vu, sdvn, sdve, sdvu, sdvne, sdveu, sdvun. The
/// differences that are left come from the print rounding of the two files: one step
/// of 0.00001 m/s for a velocity, two for a deviation, and 1e-5 m2/s2 for a
/// covariance, the value times its size.
#[test]
fn the_velocity_of_a_baseline_is_that_of_the_run_in_degrees() {
    /// Field of the degree line for ve, vn, vu, sdve, sdvn, sdvu, sdven, sdvnu, sdvue.
    const FROM_DEGREES: [usize; 9] = [1, 0, 2, 4, 3, 5, 6, 8, 7];
    let file = |name: &str| fs::read_to_string(testdata("reference").join(name)).unwrap();
    let parsed = |name: &str| read(&testdata("reference").join(name), &file(name));
    let (solutions, _) = parsed("pos_write_vel_xyz.pos");
    let text = file("post_form_vel_enu.pos");
    let mut options = PosOptions::default();
    (options.form, options.velocity) = (PosForm::Baseline, true);
    options.base = parsed("post_form_vel_enu.pos").1;
    let ours = written(header_of(&text).as_ref(), &options, &solutions);
    let degrees = file("pos_write_vel_llh.pos");
    let lines = |text: &str| -> Vec<String> {
        let lines = text.lines().filter(|line| !line.starts_with('%'));
        lines.map(str::to_string).collect()
    };
    let header = |text: &str| -> Vec<String> {
        let lines = text.lines().filter(|line| line.starts_with('%'));
        lines.map(str::to_string).collect()
    };
    assert_eq!(header(&ours), header(&text), "post_form_vel_enu.pos");
    let (ours, degrees) = (lines(&ours), lines(&degrees));
    assert_eq!([ours.len(), degrees.len()], [24; 2]);
    let velocity = |line: &str| -> Vec<f64> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let nine = &words[words.len() - VELOCITY_FIELDS..];
        nine.iter().map(|word| word.parse().unwrap()).collect()
    };
    let steps = |value: f64| (value / VELOCITY_STEP).round();
    for (ours, degrees) in ours.iter().zip(&degrees) {
        let (got, wanted) = (velocity(ours), velocity(degrees));
        for (column, &from) in FROM_DEGREES.iter().enumerate() {
            let (a, b) = (got[column], wanted[from]);
            let near = match column {
                0..3 => (steps(a) - steps(b)).abs() <= 1.0,
                3..6 => (steps(a) - steps(b)).abs() <= 2.0,
                _ => (a * a.abs() - b * b.abs()).abs() <= 1.0e-5,
            };
            assert!(
                near,
                "pos_write_vel_llh.pos: column {column}: {a} and {b}\n{ours:?}"
            );
        }
    }
}

/// The limit of the deviation: the solutions of the run with no limit give the files of
/// the runs with a limit. The limit of 0.34 m tells the largest deviation of x, y and z
/// from that of east, north, up and from the three-dimensional one.
#[test]
fn a_limit_of_the_deviation_leaves_out_the_lines_of_rtklib() {
    let file = |name: &str| fs::read_to_string(testdata("reference").join(name)).unwrap();
    let source = "pos_write_no_limit.pos";
    let (solutions, base) = read(&testdata("reference").join(source), &file(source));
    for (name, limit, lines) in [
        ("pos_write_limit.pos", 0.34, 7),
        ("post_form_maxstd.pos", 0.6, 10),
    ] {
        let text = file(name);
        let mut options = PosOptions::default();
        (options.base, options.max_deviation) = (base, Some(limit));
        let ours = written(header_of(&text).as_ref(), &options, &solutions);
        assert_eq!(ours, text, "{name}");
        let count = ours.lines().filter(|line| !line.starts_with('%')).count();
        assert_eq!((solutions.len(), count), (12, lines), "{name}");
    }
}

/// The solutions of the run in degrees, written with heights above the geoid, give the
/// file of the run with `out-height=geodetic`: header, `ref pos` line and every field
/// of a line are equal but the height, which differs by at most one last digit. The
/// height that is read from the file of the run in degrees has 4 decimals, hence the
/// step.
#[test]
fn heights_above_the_geoid_are_those_of_c() {
    let file = |name: &str| fs::read_to_string(testdata("reference").join(name)).unwrap();
    let source = "pos_form_llh.pos";
    let (solutions, base) = read(&testdata("reference").join(source), &file(source));
    let text = file("pos_form_geoid.pos");
    let mut options = PosOptions::default();
    (options.base, options.height) = (base, PosHeight::Geodetic);
    let ours = written(header_of(&text).as_ref(), &options, &solutions);
    assert_eq!(ours.lines().count(), text.lines().count());
    let words = |line: &str| -> Vec<String> { line.split_whitespace().map(String::from).collect() };
    let steps = |word: &str| (word.parse::<f64>().unwrap() / HEIGHT_STEP).round();
    let mut lines = 0;
    for (ours, theirs) in ours.lines().zip(text.lines()) {
        if theirs.starts_with('%') {
            assert_eq!(ours, theirs, "pos_form_geoid.pos");
            continue;
        }
        assert_eq!(ours.len(), theirs.len(), "{theirs}");
        let (mut ours, mut theirs) = (words(ours), words(theirs));
        let (got, wanted) = (ours.remove(HEIGHT_WORD), theirs.remove(HEIGHT_WORD));
        assert_eq!(ours, theirs, "pos_form_geoid.pos");
        assert!(
            (steps(&got) - steps(&wanted)).abs() <= 1.0,
            "pos_form_geoid.pos: height {got} against {wanted}"
        );
        lines += 1;
    }
    assert_eq!(lines, solutions.len());
}

#[test]
fn a_long_separator_is_written_whole() {
    let file = |name: &str| fs::read_to_string(testdata("reference").join(name)).unwrap();
    let twin = file("pos_write_dec20.pos");
    let (solutions, base) = read(&testdata("reference").join("pos_write_dec20.pos"), &twin);
    let mut options = PosOptions::default();
    options.separator = LONG_SEPARATOR.into();
    options.base = base;
    let text = file("pos_write_long_sep.pos");
    let ours = written(header_of(&text).as_ref(), &options, &solutions);
    let expected: String = text
        .split_inclusive('\n')
        .map(|line| {
            if line.starts_with('%') {
                return line.to_string();
            }
            assert!(line.contains(CUT_PART), "{line:?}");
            line.replacen(CUT_PART, LONG_SEPARATOR, 1)
        })
        .collect();
    assert_eq!(ours, expected, "pos_write_long_sep.pos");
}

#[test]
fn a_baseline_run_with_no_base_station_gives_an_error() {
    let text = fs::read_to_string(testdata("reference").join(NO_BASE_RUN)).unwrap();
    let mut options = PosOptions::default();
    options.form = PosForm::Baseline;
    options.option_lines = option_lines_of(&text);
    let result = PosWriter::with_options(Vec::new(), header_of(&text).as_ref(), &options);
    assert!(
        matches!(result, Err(Error::PosOptions { .. })),
        "{NO_BASE_RUN}"
    );
}
