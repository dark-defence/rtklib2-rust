//! `rnx2rtkp` with NMEA sentences against the files of the C program `rnx2rtkp`.
//! Commands of the stored files: `testdata/reference/commands.txt`, sections 18 and
//! 68. The rules of the fields are those of `nmea_text`; the mode letter comes from the
//! GGA quality of the same epoch (known difference KD-NM4) and the speed of a moving
//! receiver from the velocity that the C program prints (KD-NM5).
//!
//! In a release build on macOS ARM64 each field must be the text of the C program but
//! speed and course of RMC and the deviations, axes and angle of GST, which may differ
//! by one print step.

use std::path::Path;

use crate::common::{STORED_OUTPUT_HOST, read_reference_text, read_stable_or_original_text};
use crate::nmea_text::{
    VELOCITY, assert_sentence, fields, horizontal_knots, mode_letter, pos_columns, with_fields,
};
use crate::shared::TempDir;
use crate::{GPS, NOT_VALID_LAST, join, run_in, text, utf8, workspace};

/// The lines of the events file of rtklib2 for the events file `c_text` of the C program.
fn expected_events(c_text: &str) -> Vec<String> {
    let mut lines = expected(c_text, None);
    lines.push(NOT_VALID_LAST.to_string());
    lines
}

/// The lines of the C file, each with its end, with the mode letter and, for the moving
/// receiver of `speeds`, the speed of the sentences of rtklib2.
fn expected(c_text: &str, speeds: Option<&str>) -> Vec<String> {
    let mut lines: Vec<String> = c_text.split_inclusive('\n').map(str::to_string).collect();
    let mut velocity = speeds.map(pos_columns).map(Vec::into_iter);
    for at in 0..lines.len() {
        if !lines[at].starts_with("$GPRMC,") {
            continue;
        }
        let letter = mode_letter(fields("expected", &lines[at + 1])[6]);
        let mut changes = vec![(12, letter.to_string())];
        if let Some(velocity) = velocity.as_mut() {
            let values = velocity.next().expect("a velocity line");
            let knots = horizontal_knots(values[VELOCITY], values[VELOCITY + 1]);
            changes.push((7, format!("{knots:.2}")));
        }
        lines[at] = with_fields(&lines[at], &changes);
    }
    lines
}

/// Checks the text `port` against the lines `c`. A line that is no sentence is equal.
fn assert_lines(context: &str, port: &str, c: &[String]) {
    let ours: Vec<&str> = port.split_inclusive('\n').collect();
    assert_eq!(ours.len(), c.len(), "{context}: lines");
    let whole = STORED_OUTPUT_HOST && !cfg!(debug_assertions);
    for (number, (line, c_line)) in ours.into_iter().zip(c).enumerate() {
        let context = format!("{context}: line {}", number + 1);
        if !c_line.starts_with('$') {
            assert_eq!(line, c_line, "{context}");
            continue;
        }
        assert_sentence(&context, line, c_line);
        if !whole {
            continue;
        }
        let ours = fields(&context, line);
        let c = fields(&context, c_line);
        let loose: &[usize] = match c[0] {
            "$GPRMC" => &[7, 8],
            "$GPGST" => &[3, 4, 5, 6, 7, 8],
            _ => &[],
        };
        for (field, (ours, c)) in ours.iter().zip(&c).enumerate() {
            if !loose.contains(&field) {
                assert_eq!(ours, c, "{context}: field {field}");
            }
        }
    }
}

/// Runs the command with `args` and the output `out.nmea` in `folder`; gives that file.
fn run(folder: &TempDir, args: &[&str]) -> String {
    let output = utf8(&folder.file("out.nmea"));
    let (code, stdout, stderr) = run_in(&workspace(), &join(&[&["-o", &output], args]));
    assert_eq!((code, stdout.as_str()), (Some(0), ""), "{stderr}");
    text(Path::new(&output))
}

/// `-n` gives the sentences of the C program: the single point runs of a still and of a
/// moving receiver, an integer run with a float line and a DGPS run.
#[test]
fn the_option_n_gives_the_sentences_of_c() {
    let move_files = [
        "testdata/rinex/WUT000XXX_R_20253310857_05M_01S_MO.rnx",
        "testdata/rinex/JOZE3310_cut.25P",
    ];
    let single: [&str; 3] = ["-p", "0", "-n"];
    let still = [GPS[0], GPS[2]];
    let rtk = ["-k", "testdata/reference/rtk_gps_ar_inst.conf", "-n"];
    for (name, args, c_name, speeds, lines) in [
        (
            "still",
            join(&[&single, &["-sys", "G"], &still]),
            "spp_gps_0759.nmea",
            None,
            345,
        ),
        (
            "moving",
            join(&[&single, &["-sys", "G,E,C"], &move_files]),
            "spp_move.nmea",
            Some("spp_move_vel.txt"),
            900,
        ),
        (
            "integer",
            join(&[&rtk, &GPS]),
            "rtk_gps_ar_inst.nmea",
            None,
            345,
        ),
        (
            "dgps",
            join(&[&["-k", "testdata/reference/rtk_gps_dgps.conf", "-n"], &GPS]),
            "rtk_gps_dgps.nmea",
            None,
            345,
        ),
    ] {
        let folder = TempDir::new(&format!("nmea-{name}"));
        let port = run(&folder, &args);
        let c = expected(&read_stable_or_original_text(c_name), speeds);
        assert_eq!(c.len(), lines, "{name}: lines of C");
        assert!(port.lines().all(|line| line.starts_with("$GP")), "{name}");
        assert_lines(name, &port, &c);
    }
}

/// An option file with the interval 600 and a limit of the deviation gives the four
/// epochs of the C program: of 115 epochs 6 are on the interval and the limit drops 2.
/// An interval below 0 gives an empty file; the second interval changes nothing.
#[test]
fn the_interval_and_the_limit_of_an_option_file_act_as_in_c() {
    let folder = TempDir::new("nmea-interval");
    let conf = utf8(&folder.file("o.conf"));
    let still = [GPS[0], GPS[2]];
    let single = join(&[&["-k", &conf, "-p", "0", "-sys", "G"], &still]);
    let write = |lines: &str| std::fs::write(&conf, lines).expect("option file");

    write("out-solformat=nmea\nout-nmeaintv1=600\nout-maxsolstd=7\n");
    let c = expected(&read_reference_text("nmea_interval.nmea"), None);
    assert_eq!(c.len(), 12);
    assert_lines("interval", &run(&folder, &single), &c);

    write("out-solformat=nmea\nout-nmeaintv1=-1\n");
    assert_eq!(run(&folder, &single), "");

    write("out-solformat=nmea\n");
    let all = run(&folder, &single);
    write("out-solformat=nmea\nout-nmeaintv2=-1\n");
    assert_eq!(run(&folder, &single), all);
    assert_eq!(all.lines().count(), 345);
}

/// The events file of a run with time marks holds the sentences of the marks, the lines of
/// the marks without position as the C program writes them, and the line of the mark
/// behind the last epoch. An interval of the sentences leaves the marks in (known
/// difference KD-NM3).
#[test]
fn time_marks_give_the_events_file_of_c() {
    let files = [
        "testdata/reference/ubx_20080526_tm2_304.obs",
        "testdata/reference/ubx_20080526_304.nav",
    ];
    let read = |folder: &TempDir| text(&folder.file("out_events.pos"));
    for (name, solutions) in [("single", Some("nmea_mark_single.nmea")), ("bad", None)] {
        let folder = TempDir::new(&format!("nmea-{name}"));
        let conf = format!("testdata/reference/post_mark_{name}.conf");
        let port = run(&folder, &join(&[&["-k", &conf, "-n"], &files]));
        if let Some(c_name) = solutions {
            let c = expected(&read_reference_text(c_name), None);
            assert_lines(name, &port, &c);
        }
        let c = read_reference_text(&format!("nmea_mark_{name}_events.nmea"));
        assert_lines(name, &read(&folder), &expected_events(&c));
    }

    let folder = TempDir::new("nmea-marks-interval");
    let conf = utf8(&folder.file("o.conf"));
    let stored = read_reference_text("post_mark_single.conf");
    let changed = format!("{stored}out-nmeaintv1 =10\n");
    std::fs::write(&conf, changed).expect("option file");
    let port = run(&folder, &join(&[&["-k", &conf, "-n"], &files]));
    let every = read_reference_text("nmea_mark_single.nmea");
    // With this option file the C program writes the epochs at 05:59:16 and 05:59:26 UTC.
    let kept: Vec<String> = expected(&every, None)
        .into_iter()
        .filter(|line| line.contains(",055916.00,") || line.contains(",055926.00,"))
        .collect();
    assert_eq!(kept.len(), 6);
    assert_lines("interval", &port, &kept);
    let c = read_reference_text("nmea_mark_single_events.nmea");
    assert_eq!(c.lines().count(), 15);
    assert_lines("interval", &read(&folder), &expected_events(&c));
}
