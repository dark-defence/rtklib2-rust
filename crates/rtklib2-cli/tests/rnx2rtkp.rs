//! Runs built `rtklib2 rnx2rtkp` against the files of the C program `rnx2rtkp`
//! built from the reference commit. Commands of the stored files:
//! `testdata/reference/commands.txt`, sections 6, 9, 37, 42, 50 and 66. Files of
//! runs that a stable covariance update changes are those of section 45, those of
//! the modes `dgps` and `fixed` are of section 67.
//!
//! In a release build on macOS ARM64 a whole file must equal the C file but for
//! the program line. The files of `ZERO_SIGN_FILES` may differ in the sign of a
//! covariance that prints as zero. In every other build the header must be equal,
//! and each solution line must have the time, Q and ns of C and positions and
//! deviations within the bounds of the library tests.
//!
//! Two single point runs are not compared as whole text: known difference K10 of
//! `rtklib2_formats::pos` (RTKLIB-EX stores the covariance in single precision)
//! changes the last digit of a few deviations of those runs. In a release build on
//! macOS ARM64 their header and every column of their solution lines but the six
//! deviations must equal the text of the C file, so one step in the last digit of
//! a position fails. The deviations are held within their bound.
//!
//! The files of the runs with tides (section 73) come from Linux: they are compared
//! within the bounds on every host, see `rnx2rtkp_tides`.
//!
//! Errors, messages and exit codes follow the known differences KD-RX1 to KD-RX10
//! of `../src/rnx2rtkp/mod.rs`.

#[path = "../../rtklib2-formats/tests/common/mod.rs"]
mod common;
#[path = "rnx2rtkp_forms/mod.rs"]
mod forms;
#[path = "rnx2rtkp_names/mod.rs"]
mod names;
#[path = "rnx2rtkp_nmea/mod.rs"]
mod nmea_runs;
#[path = "../../rtklib2-formats/tests/nmea_text/mod.rs"]
mod nmea_text;
#[path = "../../rtklib2-formats/tests/rtk_harness/mod.rs"]
mod rtk_harness;
mod shared;
#[path = "../../rtklib2-formats/tests/status_text/mod.rs"]
mod status_text;
#[path = "rnx2rtkp_tides/mod.rs"]
mod tides;

use std::path::{Path, PathBuf};
use std::process::Stdio;

use common::{
    BASE_LINE_DEVIATION_BOUND, DEVIATION_BOUND, RTK_RATIO_BOUND, STORED_OUTPUT_HOST,
    ZERO_SIGN_FILES, assert_printed_position, assert_zero_sign_text, read_reference_text,
    read_stable_or_original_text,
};
use shared::{TempDir, program};
use status_text::{VELOCITY_FIELDS, check_status_text};

/// The files of the GPS pair and its navigation file.
const GPS: [&str; 3] = [
    "testdata/rinex/07590920.05o",
    "testdata/rinex/30400920.05o",
    "testdata/rinex/07590920.05n",
];

/// The rover, base and navigation files of the public multi-system set.
const MULTI: [&str; 3] = [
    "testdata/rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx",
    "testdata/rinex/STR200AUS_R_20263000000_01H_30S_MO.rnx",
    "testdata/rinex/STR100AUS_R_20263000000_01D_MN.rnx",
];

/// The base position of `-r` in the runs of the GPS pair.
const GPS_BASE: [&str; 4] = ["-r", "-3869317", "3436570", "3717371"];

/// A run of the single point solution of the GPS rover.
const SINGLE: [&str; 4] = ["-p", "0", "-sys", "G"];

/// Width of the label of the program line of a `.pos` file.
const PROGRAM_LABEL: &str = "% program   : ";

fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Runs the command in `folder` and gives the exit code, stdout and stderr.
fn run_in(folder: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let output = program()
        .arg("rnx2rtkp")
        .args(args)
        .current_dir(folder)
        .output()
        .expect("run rnx2rtkp");
    (
        output.status.code(),
        String::from_utf8(output.stdout).expect("standard output text"),
        String::from_utf8(output.stderr).expect("standard error text"),
    )
}

fn text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn utf8(path: &Path) -> String {
    path.to_str().expect("UTF-8 path").to_owned()
}

/// The port's text with its program line, which is checked, replaced by that of C.
fn as_c_program(port: &str, c: &str) -> String {
    let own = format!("{PROGRAM_LABEL}rtklib2 {}", env!("CARGO_PKG_VERSION"));
    let Some(theirs) = c.lines().find(|line| line.starts_with(PROGRAM_LABEL)) else {
        return port.to_owned();
    };
    assert!(port.starts_with(&format!("{own}\n")), "program line");
    port.replacen(&own, theirs.trim_end_matches('\r'), 1)
}

fn lines_of(text: &str, header: bool) -> Vec<&str> {
    text.split_inclusive('\n')
        .filter(|line| line.starts_with('%') == header)
        .collect()
}

/// The words of a solution line; `;`, `,` and a tab are the separators of runs.
fn words(line: &str) -> Vec<&str> {
    line.split([' ', ';', ',', '\t', '\r', '\n'])
        .filter(|word| !word.is_empty())
        .collect()
}

fn number(word: &str) -> f64 {
    word.parse()
        .unwrap_or_else(|_| panic!("not a number: {word}"))
}

/// The stored files in which known difference K10 changes a digit.
const K10_FILES: [&str; 2] = ["spp_gps_0759.pos", "spp_qzss_str1.pos"];

/// The rule of a whole file, see the module documentation.
fn assert_c_file(context: &str, port: &str, c: &str, whole: bool) {
    if whole && STORED_OUTPUT_HOST && !cfg!(debug_assertions) {
        if ZERO_SIGN_FILES
            .iter()
            .any(|file| *file == format!("post_{context}.pos"))
        {
            assert_zero_sign_text(context, port, c);
            return;
        }
        assert_eq!(port, c, "{context}");
        return;
    }
    assert_eq!(lines_of(port, true), lines_of(c, true), "{context}: header");
    assert_c_lines(context, port, c);
}

/// The solution lines of `port` against those of `c`, within the bounds. In a
/// release build on the host of the stored files every word but a deviation must
/// also equal that of `c`.
fn assert_c_lines(context: &str, port: &str, c: &str) {
    let exact = STORED_OUTPUT_HOST && !cfg!(debug_assertions);
    assert_lines(context, port, c, exact);
}

/// The solution lines of `port` against those of `c`, within the bounds; with `exact`
/// every word but a deviation must also equal that of `c`. A file that was not made on
/// the host of the stored files is compared without `exact`.
fn assert_lines(context: &str, port: &str, c: &str, exact: bool) {
    let (port, c) = (lines_of(port, false), lines_of(c, false));
    assert_eq!(port.len(), c.len(), "{context}: solution lines");
    for (index, (port, c)) in port.iter().zip(&c).enumerate() {
        let (port, c) = (words(port), words(c));
        let at = format!("{context}: line {index}");
        // Two words of time, those of the position, Q, ns, six deviations, age,
        // ratio.
        assert_eq!(port.len(), c.len(), "{at}: words");
        let q = 2 + assert_printed_position(&at, &port, &c);
        let deviations = q + 2..q + 8;
        if exact {
            for column in (0..c.len()).filter(|column| !deviations.contains(column)) {
                assert_eq!(port[column], c[column], "{at}: word {column}");
            }
        }
        assert_eq!(port[..2], c[..2], "{at}: time");
        assert_eq!(port[q..q + 2], c[q..q + 2], "{at}: Q and ns");
        let bound = if c[q] == "1" {
            BASE_LINE_DEVIATION_BOUND
        } else {
            DEVIATION_BOUND
        };
        for column in deviations {
            let difference = (number(port[column]) - number(c[column])).abs();
            assert!(difference <= bound, "{at}: deviation {column}");
        }
        assert_eq!(port[q + 8], c[q + 8], "{at}: age");
        let ratio = (number(port[q + 9]) - number(c[q + 9])).abs();
        assert!(ratio <= RTK_RATIO_BOUND, "{at}: ratio");
    }
}

/// One step of the last printed digit of a position column passes, two steps fail.
/// The lines are made by hand. With degrees, minutes and seconds a step over a
/// full minute is one step.
#[test]
fn a_printed_position_passes_one_step_and_fails_two() {
    let decimal = "1316 0.000 35.132066140 139.624302130 75.8027 2";
    let dms = "1316 0.000 -0 59 59.99999 139 37 27.48767 75.8027 2";
    let passes = |c: &str, port: &str| {
        let compare = || assert_printed_position("made", &words(port), &words(c));
        std::panic::catch_unwind(compare).is_ok()
    };
    for (c, from, one, two) in [
        (decimal, "35.132066140", "35.132066141", "35.132066142"),
        (decimal, "139.624302130", "139.624302129", "139.624302128"),
        (decimal, "75.8027", "75.8028", "75.8029"),
        (dms, "-0 59 59.99999", "-1 00 00.00000", "-1 00 00.00001"),
        (dms, "75.8027", "75.8026", "75.8025"),
    ] {
        assert!(passes(c, &c.replace(from, one)), "{one}");
        assert!(!passes(c, &c.replace(from, two)), "{two}");
    }
    // Another sign of an angle of zero degrees is another position.
    assert!(!passes(dms, &dms.replace("-0 59", "0 59")));
}

/// Runs `args` from the workspace root with an output file and compares it with
/// the C file `c_name`. Gives the last line of stderr.
fn check(test: &str, args: &[&str], c_name: &str) -> String {
    check_in(&TempDir::new(test), test, args, c_name)
}

/// [`check`] with the output `out.pos` in `folder`.
fn check_in(folder: &TempDir, test: &str, args: &[&str], c_name: &str) -> String {
    let output = utf8(&folder.file("out.pos"));
    let mut all = vec!["-o", output.as_str()];
    all.extend_from_slice(args);
    let (code, stdout, stderr) = run_in(&workspace(), &all);
    assert_eq!((code, stdout.as_str()), (Some(0), ""), "{test}: {stderr}");
    let c = read_stable_or_original_text(c_name);
    let port = as_c_program(&text(&folder.file("out.pos")), &c);
    assert_c_file(test, &port, &c, !K10_FILES.contains(&c_name));
    stderr.lines().last().unwrap_or_default().to_owned()
}

fn join<'a>(parts: &[&[&'a str]]) -> Vec<&'a str> {
    parts.iter().flat_map(|part| part.iter().copied()).collect()
}

#[test]
fn single_point_runs_give_the_files_of_c() {
    let last = check(
        "spp-gps",
        &join(&[&SINGLE, &[GPS[0], GPS[2]]]),
        "spp_gps_0759.pos",
    );
    assert_eq!(last, "solutions: 115 of 120 epochs");
    let multi = ["-p", "0", "-sys", "G,R,E,J,C", MULTI[0], MULTI[2]];
    check("spp-multi", &multi, "spp_multi_str1.pos");
    let snr = join(&[&["-k", "testdata/reference/spp_snr.conf"], &multi]);
    check("spp-snr", &snr, "spp_snr_str1.pos");
}

/// Heights above the geoid in degrees, minutes and seconds, in the southern
/// hemisphere.
#[test]
fn a_run_with_heights_above_the_geoid_gives_the_file_of_c() {
    let options = [
        "-k",
        "testdata/reference/pos_form_geoid.conf",
        "-p",
        "0",
        "-sys",
        "G,R,E,J,C",
        "-te",
        "2026/10/27",
        "00:04:30",
        "-g",
    ];
    let run = join(&[&options, &[MULTI[0], MULTI[2]]]);
    check("geoid-dms", &run, "spp_geoid_dms.pos");
}

#[test]
fn runs_with_an_option_file_give_the_files_of_c() {
    let base = ["-k", "testdata/reference/post_base_llh.conf"];
    let step = |span: &[&'static str]| join(&[&base, span, &GPS]);
    let runs: [(&str, Vec<&str>); 4] = [
        ("base_llh", step(&["-ti", "900"])),
        (
            "span",
            step(&[
                "-ts", "2005/4/2", "0:10:00", "-te", "2005/4/2", "0:20:00", "-ti", "150",
            ]),
        ),
        ("start", step(&["-ts", "2005/4/2", "0:50:00", "-ti", "150"])),
        ("end", step(&["-te", "2005/4/2", "0:10:00", "-ti", "150"])),
    ];
    for (name, args) in runs {
        check(name, &args, &format!("post_{name}.pos"));
    }
    for (name, extra) in [
        ("back_float", &[][..]),
        ("form_dec12", &["-ti", "1800"]),
        ("form_bare", &["-ti", "1800"]),
    ] {
        let conf = format!("testdata/reference/post_{name}.conf");
        let args = join(&[&["-k", &conf], extra, &GPS]);
        check(name, &args, &format!("post_{name}.pos"));
    }
}

#[test]
fn runs_with_options_alone_give_the_files_of_c() {
    let xyz = [
        "-p",
        "3",
        "-m",
        "20",
        "-sys",
        "G,R,E",
        "-f",
        "1",
        "-i",
        "-r",
        "-4467075.2351",
        "2683011.8470",
        "-3667007.0409",
        "-e",
        "-t",
        "-u",
        "-d",
        "1",
        "-s",
        ";",
        "-ti",
        "900",
    ];
    check("flags-xyz", &join(&[&xyz, &MULTI]), "post_flags_xyz.pos");
    let enu = [
        "-p",
        "2",
        "-m",
        "12.5",
        "-sys",
        "G",
        "-f",
        "2",
        "-i",
        "-v",
        "60",
        "-l",
        "35.132066140",
        "139.624302130",
        "75.8027",
        "-a",
        "-g",
        "-d",
        "2",
        "-ts",
        "2005/4/2",
        "0:10:00",
        "-te",
        "2005/4/2",
        "0:40:00",
        "-ti",
        "300",
    ];
    check("flags-enu", &join(&[&enu, &GPS]), "post_flags_enu.pos");
}

/// `-c` and the two combined words of an option file give the files of RTKLIB-EX.
#[test]
fn combined_runs_give_the_files_of_c() {
    let option = ["-k", "testdata/reference/rtk_gps_nodyn.conf", "-c"];
    let last = check(
        "comb-option",
        &join(&[&option, &GPS]),
        "post_comb_float.pos",
    );
    assert_eq!(last, "solutions: 115 of 120 epochs");
    let keep = ["-k", "testdata/reference/post_keep_float.conf"];
    check("keep", &join(&[&keep, &GPS]), "post_keep_float.pos");
    let words = [
        "-p",
        "3",
        "-m",
        "20",
        "-sys",
        "G,R,E",
        "-f",
        "1",
        "-c",
        "-i",
        "-r",
        "-4467075.2351",
        "2683011.8470",
        "-3667007.0409",
        "-t",
        "-u",
        "-d",
        "1",
        "-s",
        ";",
        "-ti",
        "900",
    ];
    let last = check("comb-words", &join(&[&words, &MULTI]), "post_flags.pos");
    assert_eq!(last, "solutions: 4 of 4 epochs");
}

/// `out-solstatic` `single` in a static run: one line, and the end line counts it.
#[test]
fn a_static_run_with_one_line_gives_the_file_of_c() {
    let words = [
        "-k",
        "testdata/reference/post_one_comb.conf",
        "-te",
        "2026/10/27",
        "0:02:00",
    ];
    let last = check("one-line", &join(&[&words, &MULTI]), "post_one_comb.pos");
    assert_eq!(last, "solutions: 1 of 5 epochs");
}

/// A single point run is forward, so `-c` changes nothing.
#[test]
fn a_single_point_run_does_not_change_with_the_option_of_a_combined_run() {
    let folder = TempDir::new("single-combined");
    let [plain, combined] = [("plain.pos", &[][..]), ("c.pos", &["-c"])].map(|(name, extra)| {
        let output = utf8(&folder.file(name));
        let args = join(&[&["-o", &output], extra, &SINGLE, &[GPS[0], GPS[2]]]);
        let (code, _, stderr) = run_in(&workspace(), &args);
        assert_eq!(code, Some(0), "{stderr}");
        text(&folder.file(name))
    });
    assert_eq!(combined, plain);
}

/// `-b` over a forward copy of an option file of a backward run is that run.
#[test]
fn an_option_on_the_command_line_stands_over_the_option_file() {
    let folder = TempDir::new("back-option");
    let stored = common::read_reference_text("post_back_float.conf");
    let forward = stored.replace("=backward", "=forward");
    assert_ne!(forward, stored);
    std::fs::write(folder.file("forward.conf"), forward).unwrap();
    let conf = utf8(&folder.file("forward.conf"));
    check(
        "back-b",
        &join(&[&["-b", "-k", &conf], &GPS]),
        "post_back_float.pos",
    );
}

/// The 16 files of RTKLIB-EX are not a limit: the only navigation file with
/// records is the 17th.
#[test]
fn the_seventeenth_input_file_is_used() {
    let folder = TempDir::new("seventeen");
    let nav = text(&workspace().join(GPS[2]));
    let end = nav.find("END OF HEADER").expect("header end");
    let header = &nav[..end + nav[end..].find('\n').unwrap() + 1];
    let empty: Vec<String> = (0..15)
        .map(|index| {
            let path = folder.file(&format!("empty{index}.nav"));
            std::fs::write(&path, header).unwrap();
            utf8(&path)
        })
        .collect();
    let empty: Vec<&str> = empty.iter().map(String::as_str).collect();
    let args = join(&[&SINGLE, &[GPS[0]], &empty, &[GPS[2]]]);
    let (code, stdout, stderr) = run_in(&workspace(), &args);
    assert_eq!(code, Some(0), "{stderr}");
    let c = read_stable_or_original_text("spp_gps_0759.pos");
    assert_c_lines("seventeen", &stdout, &c);
}

/// Without `-o` the text of the file goes to stdout, no file is made and the
/// messages go to stderr.
#[test]
fn without_an_output_file_the_text_goes_to_standard_output() {
    let root = workspace();
    let inputs: Vec<String> = [GPS[0], GPS[2]]
        .iter()
        .map(|name| utf8(&root.join(name)))
        .collect();
    let args = join(&[&SINGLE, &[&inputs[0], &inputs[1]]]);
    let folder = TempDir::new("stdout");
    let (code, stdout, stderr) = run_in(&folder.0, &args);
    assert_eq!(code, Some(0));
    assert_eq!(stderr, "solutions: 115 of 120 epochs\n");
    assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 0);
    let file = TempDir::new("stdout-file");
    let output = utf8(&file.file("out.pos"));
    let (code, _, _) = run_in(&folder.0, &join(&[&["-o", &output], &args]));
    assert_eq!(code, Some(0));
    assert_eq!(stdout, text(&file.file("out.pos")));
}

/// Runs a command that is refused: exit code 1, no standard output, and the output
/// file, made before with `old` in it, keeps its bytes.
fn refused(test: &str, args: &[&str]) -> String {
    let folder = TempDir::new(test);
    std::fs::write(folder.file("out.pos"), "old").unwrap();
    let output = utf8(&folder.file("out.pos"));
    let (code, stdout, stderr) = run_in(&workspace(), &join(&[&["-o", &output], args]));
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{test}: {stderr}");
    assert_eq!(text(&folder.file("out.pos")), "old", "{test}");
    stderr
}

#[test]
fn values_that_the_library_cannot_do_are_listed_and_change_nothing() {
    let fixed: &[&str] = &[
        "-i",
        "-r",
        GPS_BASE[1],
        GPS_BASE[2],
        GPS_BASE[3],
        GPS[0],
        GPS[1],
        GPS[2],
    ];
    let folder = TempDir::new("geoid-conf");
    let geoid = utf8(&folder.file("o.conf"));
    std::fs::write(&geoid, "out-geoid=egm96\n").unwrap();
    for (name, options, lines) in [
        (
            "kine",
            &["-p", "7"][..],
            "option not supported: pos1-posmode=ppp-kine\n",
        ),
        (
            "moving",
            &["-p", "5"],
            "option not supported: pos1-posmode=movingbase\n",
        ),
        (
            "geoid",
            &["-k", &geoid, "-n"],
            "option not supported: out-geoid=egm96\n",
        ),
        (
            "two",
            &["-k", &geoid, "-p", "7", "-n"],
            "option not supported: pos1-posmode=ppp-kine\n\
             option not supported: out-geoid=egm96\n",
        ),
    ] {
        assert_eq!(refused(name, &join(&[options, fixed])), lines, "{name}");
    }
}

/// The runs whose option file asks for the lines of the processing options: the
/// whole header is that of C. The run `post_ant_name` takes the names and deltas
/// of its antenna file.
#[test]
fn runs_with_option_lines_give_the_files_of_c() {
    let runs: [(&str, &[&str], &[&str]); 5] = [
        ("form_rtk", &["-ti", "1800"], &MULTI),
        ("form_single", &["-ti", "1800"], &MULTI),
        ("form_ztd", &["-ti", "1800"], &MULTI),
        ("form_only_opts", &["-ti", "1800"], &GPS),
        ("ant_name", &[], &MULTI),
    ];
    for (name, extra, files) in runs {
        let conf = format!("testdata/reference/post_{name}.conf");
        let args = join(&[&["-k", &conf], extra, files]);
        check(name, &args, &format!("post_{name}.pos"));
    }
}

/// The option file of `rtkpost` asks for the option lines: the solution file and
/// the events file are those of C.
#[test]
fn a_combined_run_with_option_lines_gives_both_files_of_c() {
    let folder = TempDir::new("opt-ppk");
    let output = utf8(&folder.file("out.pos"));
    let conf = "testdata/options/f9p_ppk.conf";
    let args = join(&[&["-o", &output, "-k", conf, "-y", "0"], &GPS_BASE, &MARKED]);
    let (code, _, stderr) = run_in(&workspace(), &args);
    assert_eq!(code, Some(0), "{stderr}");
    let c = read_stable_or_original_text("post_opt_ppk.pos");
    let port = as_c_program(&text(&folder.file("out.pos")), &c);
    assert_c_file("opt-ppk", &port, &c, true);
    // The option file asks for the time as date and time of day.
    assert_events_with(
        "opt-ppk",
        &text(&folder.file("out_events.pos")),
        "post_opt_ppk_events.pos",
        false,
        "2008/05/26 05:59:48.500   Q=0, Time mark is not valid\n",
    );
}

/// The ionosphere-free combination weighs the phases in another way than
/// RTKLIB-EX, so only the header of its run is compared.
#[test]
fn a_run_with_the_ionosphere_free_combination_has_the_header_of_c() {
    let folder = TempDir::new("lc-header");
    let output = utf8(&folder.file("out.pos"));
    let conf = ["-k", "testdata/reference/post_form_lc.conf", "-ti", "1800"];
    let args = join(&[&["-o", &output], &conf, &GPS]);
    let (code, _, stderr) = run_in(&workspace(), &args);
    assert_eq!(code, Some(0), "{stderr}");
    let c = read_stable_or_original_text("post_form_lc.pos");
    let port = as_c_program(&text(&folder.file("out.pos")), &c);
    assert_eq!(lines_of(&port, true), lines_of(&c, true));
}

#[test]
fn east_north_up_of_a_single_point_run_is_an_error() {
    let args = join(&[&["-a", "-p", "0"], &GPS]);
    assert_eq!(
        refused("enu", &args),
        "east, north, up needs a base station\n"
    );
}

/// Every file of `folder` with its bytes.
fn contents(folder: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            (utf8(&path), std::fs::read(&path).unwrap())
        })
        .collect();
    files.sort();
    files
}

/// An output that names an input or the option file, also by another text or a
/// link, is refused and no byte changes.
#[test]
fn an_output_that_names_an_input_is_refused() {
    let folder = TempDir::new("alias");
    for (name, source) in [("rover.obs", GPS[0]), ("nav.nav", GPS[2])] {
        std::fs::copy(workspace().join(source), folder.file(name)).unwrap();
    }
    std::fs::write(folder.file("o.conf"), "pos1-posmode=single\n").unwrap();
    let names = ["rover.obs", "o.conf", "./nav.nav"];
    #[cfg(unix)]
    let links = {
        std::os::unix::fs::symlink("rover.obs", folder.file("soft")).unwrap();
        std::fs::hard_link(folder.file("o.conf"), folder.file("hard")).unwrap();
        ["soft", "hard"]
    };
    // A link needs no special right on Unix only, and a hard link is not seen as
    // the same file on Windows.
    #[cfg(not(unix))]
    let links: [&str; 0] = [];
    let before = contents(&folder.0);
    for output in names.into_iter().chain(links) {
        let args = ["-k", "o.conf", "-o", output, "rover.obs", "nav.nav"];
        let (code, _, stderr) = run_in(&folder.0, &args);
        assert_eq!(code, Some(1), "{output}");
        assert_eq!(stderr, format!("output names an input file: {output}\n"));
        assert_eq!(contents(&folder.0), before, "{output}");
    }
}

/// An input or a folder that cannot be used: exit code 1, a text with its name and
/// no file. A folder of the output that is not there is made, as RTKLIB-EX does.
#[test]
fn a_file_that_cannot_be_used_is_named_and_no_file_is_made() {
    let folder = TempDir::new("unusable");
    let root = workspace();
    for (name, source) in [
        ("rover.obs", GPS[0]),
        ("base.obs", GPS[1]),
        ("third.obs", GPS[1]),
        ("nav.nav", GPS[2]),
    ] {
        std::fs::copy(root.join(source), folder.file(name)).unwrap();
    }
    std::fs::create_dir(folder.file("sub")).unwrap();
    let before = std::fs::read_dir(&folder.0).unwrap().count();
    let runs: [(&[&str], &str); 6] = [
        (&["-o", "out", "gone.obs", "nav.nav"], "gone.obs"),
        (&["-k", "gone.conf", "rover.obs", "nav.nav"], "gone.conf"),
        (
            &["-o", "nav.nav/out", "rover.obs", "nav.nav"],
            "nav.nav/out",
        ),
        (&["-o", "sub", "rover.obs", "nav.nav"], "sub"),
        (
            &["-o", "out", "rover.obs", "base.obs", "third.obs"],
            "third.obs",
        ),
        (&["-o", "out", "rover.obs"], "navigation"),
    ];
    for (args, name) in runs {
        let args = join(&[&["-p", "0"], args]);
        let (code, stdout, stderr) = run_in(&folder.0, &args);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{name}: {stderr}");
        assert!(stderr.contains(name), "{name}: {stderr}");
        assert_eq!(
            std::fs::read_dir(&folder.0).unwrap().count(),
            before,
            "{name}"
        );
    }
}

/// With a mask above every satellite the file holds the header only; the run is
/// done.
#[test]
fn a_run_with_no_solution_writes_the_header_only() {
    let folder = TempDir::new("mask");
    let output = utf8(&folder.file("out.pos"));
    let args = join(&[&SINGLE, &["-m", "89", "-o", &output, GPS[0], GPS[2]]]);
    let (code, _, stderr) = run_in(&workspace(), &args);
    assert_eq!(
        (code, stderr.as_str()),
        (Some(0), "solutions: 0 of 120 epochs\n")
    );
    let text = text(&folder.file("out.pos"));
    assert!(text.starts_with(PROGRAM_LABEL), "{text}");
    assert!(lines_of(&text, false).is_empty(), "{text}");
}

#[test]
fn a_closed_standard_output_is_an_error() {
    let (reader, writer) = std::io::pipe().expect("pipe");
    drop(reader);
    let output = program()
        .arg("rnx2rtkp")
        .args(join(&[&SINGLE, &[GPS[0], GPS[2]]]))
        .current_dir(workspace())
        .stdout(Stdio::from(writer))
        .stderr(Stdio::piped())
        .output()
        .expect("run rnx2rtkp");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.starts_with("cannot write to standard output: "),
        "{stderr}"
    );
}

#[test]
fn help_and_version_of_the_program_end_with_exit_code_zero() {
    let root = workspace();
    let (code, stdout, help) = run_in(&root, &["--help"]);
    assert_eq!((code, stdout.as_str()), (Some(0), ""));
    assert!(help.contains("usage: rtklib2 rnx2rtkp"), "{help}");
    for args in [["-?"], ["-h"]] {
        assert_eq!(run_in(&root, &args), (Some(0), String::new(), help.clone()));
    }
    let version = format!("rtklib2 {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(
        run_in(&root, &["--version"]),
        (Some(0), String::new(), version)
    );
    let main = program().arg("-h").output().expect("run");
    assert!(String::from_utf8(main.stderr).unwrap().contains("rnx2rtkp"));
}

#[test]
fn a_wrong_command_line_ends_with_exit_code_two() {
    for args in [
        &["-m", "15deg", "a"][..],
        &["-sys", "GR", "a"],
        &["-q", "a"],
        &["-x", "3", "a"],
        &["a", "-m"],
        &["-te", "2005/4/2", "0", "-ts", "2005/4/3", "0", "a"],
    ] {
        let (code, stdout, stderr) = run_in(&workspace(), args);
        assert_eq!((code, stdout.as_str()), (Some(2), ""), "{args:?}");
        let option = args.iter().find(|arg| arg.starts_with('-')).unwrap();
        assert!(stderr.contains(option), "{args:?}: {stderr}");
    }
    let (code, _, stderr) = run_in(&workspace(), &["-p", "0"]);
    assert_eq!(
        (code, stderr.as_str()),
        (Some(1), "error : no input file\n")
    );
}

/// Runs `args` in `folder` with the GPS files by their absolute names after them.
/// The run is refused with exit code 1; gives stderr. `base` adds the base file.
fn refused_in(folder: &Path, args: &[&str], base: bool) -> String {
    let files = GPS.map(|name| utf8(&workspace().join(name)));
    let mut all = args.to_vec();
    all.push(&files[0]);
    if base {
        all.push(&files[1]);
    }
    all.push(&files[2]);
    let (code, stdout, stderr) = run_in(folder, &all);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{args:?}: {stderr}");
    stderr
}

/// A key word that the arguments give no value for is an error, and no file is
/// made. RTKLIB-EX writes a file with the key word in its name.
#[test]
fn a_key_word_with_no_value_in_the_output_name_is_an_error() {
    let folder = TempDir::new("key-words");
    for (name, text) in [
        ("out_%Y.pos", "a key word of time needs -ts"),
        ("out_%r.pos", "no name for %r (--rover)"),
        ("out_%b.pos", "no name for %b (--base)"),
    ] {
        let stderr = refused_in(&folder.0, &["-p", "0", "-o", name], false);
        assert_eq!(stderr, format!("{name}: {text}\n"));
        assert!(contents(&folder.0).is_empty(), "{name}");
    }
}

#[test]
fn an_output_that_names_a_data_file_of_the_options_is_refused() {
    let folder = TempDir::new("data-file");
    std::fs::write(folder.file("ant.atx"), "antenna data").unwrap();
    let options = "pos1-posmode=single\nfile-rcvantfile=ant.atx\n";
    std::fs::write(folder.file("o.conf"), options).unwrap();
    let before = contents(&folder.0);
    let stderr = refused_in(&folder.0, &["-k", "o.conf", "-o", "ant.atx"], false);
    assert_eq!(stderr, "output names an input file: ant.atx\n");
    assert_eq!(contents(&folder.0), before);
}

/// A note names the file, the line and the key, never the value of an unknown key.
#[test]
fn a_note_of_the_option_file_goes_to_standard_error() {
    let folder = TempDir::new("note");
    let conf = utf8(&folder.file("o.conf"));
    std::fs::write(&conf, "pos1-posmode=single\nmy-password=hunter2\n").unwrap();
    let args = join(&[&["-k", &conf], &[GPS[0], GPS[2]]]);
    let (code, _, stderr) = run_in(&workspace(), &args);
    assert_eq!(code, Some(0), "{stderr}");
    let note = format!("{conf}: line 2: unknown key \"my-password\"\n");
    assert!(stderr.starts_with(&note), "{stderr}");
    assert!(!stderr.contains("hunter2"), "{stderr}");
}

#[test]
fn a_relative_run_with_no_base_position_is_refused() {
    let folder = TempDir::new("no-base");
    let args = ["-p", "2", "-i", "-r", "0", "0", "0", "-o", "out.pos"];
    assert_eq!(
        refused_in(&folder.0, &args, true),
        "no base position: ant2-pos1, ant2-pos2 and ant2-pos3 give none\n"
    );
    assert!(contents(&folder.0).is_empty());
}

#[test]
fn the_help_says_that_some_options_are_refused() {
    let (_, _, help) = run_in(&workspace(), &["--help"]);
    assert!(
        help.ends_with(
            "\n Some options and values are refused by this version; the program names them. The\n \
             list is in guide/rnx2rtkp.md.\n"
        ),
        "{help}"
    );
}

/// The base position from the header, a station file or the mean of the base: the
/// files of RTKLIB-EX.
#[test]
fn runs_with_a_base_position_from_the_data_give_the_files_of_c() {
    let swapped = [MULTI[1], MULTI[0], MULTI[2]];
    let runs: [(&str, &[&str], [&str; 3]); 9] = [
        ("base_file", &[], GPS),
        ("base_prefix", &[], MULTI),
        ("base_sinex", &[], MULTI),
        ("base_single", &[], GPS),
        ("base_header", &[], swapped),
        // The mean takes the options of the run, here another elevation mask.
        ("base_mask", &["-m", "20"], GPS),
        // The rover position of the mode `fixed` from the data.
        ("rover_single", &[], GPS),
        ("rover_sinex", &[], MULTI),
        ("rover_header", &[], MULTI),
    ];
    for (name, extra, files) in runs {
        let conf = match name {
            "base_mask" => "testdata/reference/post_base_single.conf".to_string(),
            _ => format!("testdata/reference/post_{name}.conf"),
        };
        let args = join(&[&["-k", &conf], extra, &["-ti", "900"], &files]);
        check(name, &args, &format!("post_{name}.pos"));
    }
}

/// Without any option a relative run takes the defaults of RTKLIB-EX: kinematic,
/// the base position as the mean of the base, the integer search with fix-and-hold
/// and GLONASS on.
#[test]
fn a_plain_run_takes_the_defaults_of_c() {
    let files = [
        "testdata/reference/ubx_20080526_tm2_304.obs",
        "testdata/reference/ubx_20080526_304.obs",
        "testdata/reference/ubx_20080526_304.nav",
    ];
    check("plain", &files, "post_flags_none.pos");
}

/// Fix-and-hold of an option file and of the option `-h`.
#[test]
fn runs_with_fix_and_hold_give_the_files_of_c() {
    let conf = ["-k", "testdata/reference/rtk_gps_ar_hold.conf"];
    check("hold", &join(&[&conf, &GPS]), "rtk_gps_ar_hold.pos");
    let over = [
        "-k",
        "testdata/reference/post_base_llh.conf",
        "-b",
        "-h",
        "-v",
        "60",
        "-bl",
        "3335.4",
        "0.01",
        "-l",
        "35.132066140",
        "139.624302130",
        "75.8027",
        "-g",
        "-te",
        "2005/4/2",
        "0:10:00",
    ];
    check("over", &join(&[&over, &GPS]), "post_flags_over.pos");
}

/// `-p 1` and `-p 6` give the files of the two new modes: DGPS of a run with
/// code and phase, and the known rover position of a run that the option file
/// has in another mode.
#[test]
fn the_dgps_and_fixed_modes_of_the_command_line_give_the_files_of_c() {
    let conf = ["-k", "testdata/reference/rtk_gps_nodyn.conf", "-p", "1"];
    check("dgps", &join(&[&conf, &GPS]), "rtk_gps_dgps.pos");
    let folder = TempDir::new("fixed-conf");
    let path = utf8(&folder.file("o.conf"));
    let stored = text(&workspace().join("testdata/reference/rtk_gps_fixed_iono.conf"));
    let changed = stored.replace("pos1-posmode       =fixed", "pos1-posmode       =kinematic");
    assert_ne!(changed, stored);
    std::fs::write(&path, changed).unwrap();
    let args = join(&[&["-k", &path, "-p", "6"], &GPS]);
    check("fixed", &args, "rtk_gps_fixed_iono.pos");
}

/// A mode `fixed` with no rover position is refused before the inputs are read,
/// so that the files that are not there are not reached.
#[test]
fn a_fixed_run_without_a_rover_position_is_refused() {
    let inputs = ["gone.obs", "gone2.obs", "gone.nav"];
    let conf = ["-k", "testdata/reference/rtk_gps_nodyn.conf", "-p", "6"];
    let args = join(&[&conf, &inputs]);
    assert_eq!(
        refused("no-rover", &args),
        "no rover position: ant1-pos1, ant1-pos2 and ant1-pos3 give none\n"
    );
    let folder = TempDir::new("rover-conf");
    let path = utf8(&folder.file("o.conf"));
    std::fs::write(&path, "pos1-posmode=fixed\nant1-postype=posfile\n").unwrap();
    let args = join(&[&["-k", &path], &inputs]);
    assert_eq!(
        refused("no-station-file", &args),
        "no station file: file-staposfile is empty\n"
    );
    std::fs::write(&path, "pos1-posmode=fixed\nant1-postype=rtcm\n").unwrap();
    assert_eq!(
        refused("rover-rtcm", &args),
        "option not supported: ant1-postype=rtcm\n"
    );
}

/// A base position of `rtcm` is refused; `posfile` without a station file is
/// refused before the inputs are read.
#[test]
fn a_base_position_that_the_command_cannot_take_is_refused() {
    let folder = TempDir::new("base-conf");
    let conf = utf8(&folder.file("o.conf"));
    for (lines, inputs, expected) in [
        (
            "ant2-postype=rtcm",
            GPS,
            "option not supported: ant2-postype=rtcm\n",
        ),
        (
            "ant2-postype=posfile",
            ["gone.obs", "gone2.obs", "gone.nav"],
            "no station file: file-staposfile is empty\n",
        ),
    ] {
        std::fs::write(&conf, format!("pos2-armode=off\n{lines}\n")).unwrap();
        let args = join(&[&["-k", &conf], &inputs]);
        assert_eq!(refused("base-refused", &args), expected);
    }
}

/// The options that the library took into the engines are those of a run: the run
/// with the ionosphere of QZSS gives the file of RTKLIB-EX
/// (`testdata/reference/commands.txt`, section 51).
#[test]
fn a_run_with_the_ionosphere_of_qzss_gives_the_file_of_c() {
    let conf = ["-k", "testdata/reference/spp_qzss.conf", "-p", "0"];
    let files = ["-sys", "G,R,E,J,C", MULTI[0], MULTI[2]];
    let values = ["testdata/rinex/brdc3050_header.12q"];
    let args = join(&[&conf, &files, &values]);
    check("qzss", &args, "spp_qzss_str1.pos");
}

/// Each input that cannot be used is refused with its own text, and no file is
/// made.
#[test]
fn inputs_that_cannot_be_used_say_why() {
    let folder = TempDir::new("texts");
    let data = |name: &str| utf8(&workspace().join(name));
    let [rover, base, nav] = GPS.map(data);
    let station = data("testdata/station/stations.pos");
    let old = utf8(&folder.file("old.obs"));
    let version = "     1.00           OBSERVATION DATA                        \
                   RINEX VERSION / TYPE\n";
    std::fs::write(&old, version).unwrap();
    let empty = utf8(&folder.file("empty.obs"));
    let header = text(Path::new(&base));
    let end = header.find("END OF HEADER").expect("header end");
    let header = &header[..end + header[end..].find('\n').unwrap() + 1];
    std::fs::write(&empty, header).unwrap();
    let before = contents(&folder.0);

    let runs: [(&[&str], String); 4] = [
        (
            &["-o", "out.pos", &old, &nav],
            format!("cannot read {old}: "),
        ),
        (
            &["-o", "out.pos", &rover, &station],
            format!("{station}: not a RINEX file of a kind that is used here\n"),
        ),
        (
            &["-o", "out.pos", "-ts", "2006/1/1", "0", &rover, &nav],
            "no epoch in the rover observation files\n".to_owned(),
        ),
        (
            &[
                "-o", "out.pos", "-p", "2", "-i", "-r", "1", "2", "3", &rover, &empty, &nav,
            ],
            "no epoch in the base observation files\n".to_owned(),
        ),
    ];
    for (args, expected) in runs {
        let args = join(&[&["-p", "0"], args]);
        let (code, stdout, stderr) = run_in(&folder.0, &args);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{args:?}: {stderr}");
        assert!(stderr.starts_with(&expected), "{args:?}: {stderr}");
        assert_eq!(contents(&folder.0), before, "{args:?}");
    }
}

/// The source of the base position of an option file is not used by a single point
/// run: a station file that is not there and the header of the base give the same
/// text.
#[test]
fn a_source_of_the_base_position_changes_no_single_point_run() {
    let folder = TempDir::new("base-source");
    let run = |source: &str| {
        let conf = utf8(&folder.file("o.conf"));
        let options = format!("pos1-posmode=single\nant2-postype={source}\n");
        std::fs::write(&conf, options).unwrap();
        let (code, stdout, stderr) = run_in(&workspace(), &["-k", &conf, GPS[0], GPS[2]]);
        assert_eq!(code, Some(0), "{source}: {stderr}");
        stdout
    };
    let given = run("llh");
    assert!(!lines_of(&given, false).is_empty(), "{given}");
    for source in ["posfile", "rinexhead"] {
        assert_eq!(run(source), given, "{source}");
    }
}

/// An output that the system cannot look up, here a link to itself, is named.
#[cfg(unix)]
#[test]
fn an_output_that_cannot_be_looked_up_is_named() {
    let folder = TempDir::new("loop");
    std::os::unix::fs::symlink("loop", folder.file("loop")).unwrap();
    let stderr = refused_in(&folder.0, &["-p", "0", "-o", "loop"], false);
    assert!(stderr.starts_with("output loop: "), "{stderr}");
    assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 1);
}

/// Antenna types of an option file: the files of RTKLIB-EX.
#[test]
fn runs_with_antennas_give_the_files_of_c() {
    for (name, inputs) in [
        ("ant_offset", &MULTI),
        ("ant_pcv", &MULTI),
        ("ant_star", &MULTI),
        ("ant_ngs", &GPS),
    ] {
        let conf = format!("testdata/reference/post_{name}.conf");
        check(
            name,
            &join(&[&["-k", &conf], inputs]),
            &format!("post_{name}.pos"),
        );
    }
}

/// A type with no entry in the antenna file is named for each receiver (known
/// difference KD-RX7 of `../src/rnx2rtkp/mod.rs`), with a control character of
/// the name escaped. The run goes on with the delta. A file that cannot be read
/// ends it.
#[test]
fn an_antenna_that_is_not_in_the_file_is_named() {
    let folder = TempDir::new("no-antenna");
    let conf = utf8(&folder.file("o.conf"));
    let stored = common::read_reference_text("post_ant_offset.conf");
    let change = |from: &str, to: &str| {
        let text = stored.replace(from, to);
        assert_ne!(text, stored, "{from}");
        std::fs::write(&conf, text).unwrap();
    };
    let run = |base: bool| {
        let output = utf8(&folder.file("out.pos"));
        let args = join(&[&["-o", &output, "-k", &conf], &MULTI]);
        let (code, _, stderr) = run_in(&workspace(), &args);
        assert_eq!(code, Some(i32::from(!base)), "{stderr}");
        stderr
    };
    change("=*", "=NO\u{1b}SUCH");
    let stderr = run(true);
    for receiver in ["rover", "base"] {
        let line = format!(
            "{receiver}: no calibration of NO\\u{{1b}}SUCH: only the antenna delta is used\n"
        );
        assert!(stderr.contains(&line), "{stderr}");
    }
    // The start of a name that the file has is another model.
    change("=*", "=TRM29659");
    let stderr = run(true);
    for receiver in ["rover", "base"] {
        let line =
            format!("{receiver}: no calibration of TRM29659: only the antenna delta is used\n");
        assert!(stderr.contains(&line), "{stderr}");
    }
    change("igs14_cut.atx", "no_such.atx");
    let stderr = run(false);
    assert!(
        stderr.starts_with("file open error: testdata/antenna/no_such.atx: "),
        "{stderr}"
    );
}

/// Rover with time marks (made up), base and navigation files of one recording.
const MARKED: [&str; 3] = [
    "testdata/reference/ubx_20080526_tm2_304.obs",
    "testdata/reference/ubx_20080526_304.obs",
    "testdata/reference/ubx_20080526_304.nav",
];

/// The line of the mark behind the last epoch, which RTKLIB-EX does not write
/// (known difference KD-PP15 of `rtklib2_core::post`). The time is that of the
/// last record of the observation file, 2008-05-26 05:59:48.5 GPS time; the words
/// are those of the other lines of RTKLIB-EX.
const NOT_VALID_LAST: &str = "1481   107988.500   Q=0, Time mark is not valid\n";

/// The lines of an events file against the lines of C and the added line, which
/// is first in a backward run.
fn assert_events(test: &str, port: &str, c_name: &str, backward: bool) {
    assert_events_with(test, port, c_name, backward, NOT_VALID_LAST);
}

/// [`assert_events`] with `added` as the line of the mark behind the last epoch.
fn assert_events_with(test: &str, port: &str, c_name: &str, backward: bool, added: &str) {
    let c = read_stable_or_original_text(c_name);
    let mut expected: Vec<&str> = c.split_inclusive('\n').collect();
    let header = lines_of(&c, true).len();
    let at = if backward { header } else { expected.len() };
    expected.insert(at, added);
    let port = as_c_program(port, &c);
    if STORED_OUTPUT_HOST && !cfg!(debug_assertions) {
        assert_eq!(port, expected.concat(), "{test}");
        return;
    }
    assert_eq!(lines_of(&port, true), lines_of(&c, true), "{test}: header");
    let mut lines = lines_of(&port, false);
    assert!(at - header < lines.len(), "{test}: lines {lines:#?}");
    assert_eq!(lines.remove(at - header), added, "{test}");
    assert_c_lines(test, &lines.concat(), &c);
}

/// A run with time marks writes the events file beside its output: the plain run,
/// a combined run and a backward run.
#[test]
fn a_run_with_time_marks_writes_the_events_file_of_c() {
    let comb = ["-k", "testdata/reference/post_mark_comb.conf"];
    let back = ["-k", "testdata/reference/post_mark_back.conf"];
    for (test, options, c_name, backward) in [
        ("marks-plain", &[][..], "post_flags_none_events.pos", false),
        ("marks-comb", &comb[..], "post_mark_comb_events.pos", false),
        ("marks-back", &back[..], "post_mark_back_events.pos", true),
    ] {
        let folder = TempDir::new(test);
        let output = utf8(&folder.file("x.pos"));
        let args = join(&[&["-o", output.as_str()], options, &MARKED]);
        let (code, stdout, stderr) = run_in(&workspace(), &args);
        assert_eq!((code, stdout.as_str()), (Some(0), ""), "{test}: {stderr}");
        let last: Vec<&str> = stderr.lines().rev().take(2).collect();
        assert_eq!(last[0], "time marks: 6", "{test}");
        assert!(last[1].starts_with("solutions: "), "{test}: {stderr}");
        assert_events(test, &text(&folder.file("x_events.pos")), c_name, backward);
    }
}

#[test]
fn a_run_without_marks_makes_no_events_file_and_names_an_earlier_one() {
    let folder = TempDir::new("no-marks");
    let output = utf8(&folder.file("out.pos"));
    let args = join(&[&["-o", output.as_str()], &SINGLE, &[GPS[0], GPS[2]]]);
    let (code, _, stderr) = run_in(&workspace(), &args);
    assert_eq!(code, Some(0), "{stderr}");
    let names: Vec<String> = contents(&folder.file(""))
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(names, std::slice::from_ref(&output));
    assert!(!stderr.contains("events file"), "{stderr}");
    assert!(!stderr.contains("time marks"), "{stderr}");

    let events = folder.file("out_events.pos");
    std::fs::write(&events, "old").expect("an earlier events file");
    let (code, _, stderr) = run_in(&workspace(), &args);
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(text(&events), "old");
    let note = format!(
        "events file of an earlier run, not changed: {}",
        utf8(&events)
    );
    assert!(stderr.lines().any(|line| line == note), "{stderr}");
}

#[test]
fn an_input_at_the_name_of_the_events_file_is_refused() {
    let workspace = workspace();
    let marked = MARKED.map(|name| utf8(&workspace.join(name)));
    let [rover, base, navigation] = marked.each_ref().map(String::as_str);
    // The navigation file has the name itself; on Unix links lead to it too.
    let kinds: &[&str] = if cfg!(unix) {
        &["name", "symbolic", "hard"]
    } else {
        &["name"]
    };
    for kind in kinds {
        let folder = TempDir::new(&format!("events-input-{kind}"));
        let events = folder.file("out_events.pos");
        let copy = match *kind {
            "name" => events.clone(),
            _ => folder.file("copy.nav"),
        };
        std::fs::copy(navigation, &copy).expect("copy");
        #[cfg(unix)]
        match *kind {
            "symbolic" => std::os::unix::fs::symlink(&copy, &events).expect("link"),
            "hard" => std::fs::hard_link(&copy, &events).expect("link"),
            _ => {}
        }
        let before = contents(&folder.file(""));
        let copy = utf8(&copy);
        let args = ["-o", "out.pos", rover, base, &copy];
        let (code, stdout, stderr) = run_in(&folder.file(""), &args);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{kind}: {stderr}");
        let last = stderr.lines().last().unwrap_or_default();
        assert_eq!(last, "output names an input file: out_events.pos", "{kind}");
        assert_eq!(contents(&folder.file("")), before, "{kind}");
    }
}

#[test]
fn standard_output_gets_no_events_file_and_the_count_of_marks() {
    let workspace = workspace();
    let marked = MARKED.map(|name| utf8(&workspace.join(name)));
    let folder = TempDir::new("marks-stdout");
    let args = marked.each_ref().map(String::as_str);
    let (code, stdout, stderr) = run_in(&folder.file(""), &args);
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(stderr.lines().last(), Some("time marks: 6"));
    assert!(!stdout.contains("Time mark"), "{stdout}");
    assert_eq!(contents(&folder.file("")), []);
}

/// An output that is a device gets no events file beside it, and the run is not
/// refused for it.
#[cfg(unix)]
#[test]
fn an_output_that_is_a_device_gets_no_events_file() {
    let folder = TempDir::new("marks-device");
    let link = folder.file("link.pos");
    std::os::unix::fs::symlink("/dev/null", &link).expect("link");
    let before = contents(&folder.file(""));
    for output in ["/dev/null".to_owned(), utf8(&link)] {
        let args = join(&[&["-o", output.as_str()], &MARKED]);
        let (code, _, stderr) = run_in(&workspace(), &args);
        assert_eq!(code, Some(0), "{output}: {stderr}");
        assert_eq!(stderr.lines().last(), Some("time marks: 6"), "{output}");
    }
    assert_eq!(contents(&folder.file("")), before);
}

/// Runs `args` with the output `out.pos`, compares it with the C file `c_pos` and
/// gives the text of the status file `out.pos.stat`. A file that is not there
/// gives an empty text, so the compare with C fails.
fn status_of(test: &str, args: &[&str], c_pos: &str) -> String {
    let folder = TempDir::new(test);
    check_in(&folder, test, args, c_pos);
    std::fs::read_to_string(folder.file("out.pos.stat")).unwrap_or_default()
}

/// The status file of each level and run is that of RTKLIB-EX. A number with a
/// point may differ by one unit of its last digit. In a release build on macOS
/// ARM64 only the velocity of `post_flags` and `post_stat_single` may differ so.
#[test]
fn a_status_file_is_that_of_c() {
    // Level 1, a combined run by options only. The Doppler of the reader can
    // move a velocity by one unit (known difference K8 of
    // `rtklib2_formats::rinex::obs`).
    let flags = [
        &[
            "-p", "3", "-m", "20", "-sys", "G,R,E", "-f", "1", "-c", "-i",
        ][..],
        &["-r", "-4467075.2351", "2683011.8470", "-3667007.0409"],
        &["-t", "-u", "-d", "1", "-s", ";", "-y", "1", "-ti", "900"],
        &MULTI,
    ];
    let status = status_of("flags-stat", &join(&flags), "post_flags.pos");
    let c = read_reference_text("post_flags.pos.stat");
    check_status_text("post_flags", &status, &c, &[], &VELOCITY_FIELDS);
    assert_eq!(status.lines().count(), 24);

    let option_file = |name: &str| format!("testdata/reference/{name}.conf");
    let run = |name: &str, step: &str, inputs: &[&str]| {
        let conf = option_file(name);
        let args = join(&[&["-k", &conf, "-ti", step], inputs]);
        let status = status_of(name, &args, &format!("{name}.pos"));
        (status, read_reference_text(&format!("{name}.pos.stat")))
    };
    let (status, c) = run("post_stat_single", "600", &MULTI);
    check_status_text("post_stat_single", &status, &c, &[], &VELOCITY_FIELDS);
    assert_eq!(status.lines().count(), 230);

    let (status, c) = run("post_stat_comb", "300", &GPS);
    check_status_text("post_stat_comb", &status, &c, &[], &[]);
    assert_eq!(status.lines().count(), 376);

    let (status, c) = run("post_stat_state", "300", &MULTI);
    check_status_text("post_stat_state", &status, &c, &[], &[]);
    assert_eq!(status.lines().count(), 507);
}

/// Known difference KD-RX8 of `../src/rnx2rtkp/mod.rs`: a status level above 0
/// with no output file is an error before any input is read, and no file is made.
#[test]
fn a_status_file_without_an_output_file_is_an_error() {
    let folder = TempDir::new("stat-no-output");
    let inputs = ["gone.obs", "gone.nav"];
    for (name, level) in [("state.conf", "state"), ("residual.conf", "residual")] {
        let lines = format!("pos1-posmode=single\nout-outstat={level}\n");
        std::fs::write(folder.file(name), lines).unwrap();
    }
    let before = contents(&folder.0);
    for options in [
        &["-y", "1"][..],
        &["-y", "2", "-o", ""],
        &["-k", "state.conf"],
        &["-k", "residual.conf"],
    ] {
        let (code, stdout, stderr) = run_in(&folder.0, &join(&[options, &inputs]));
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{options:?}");
        assert_eq!(
            stderr, "a status file needs an output file (-o)\n",
            "{options:?}"
        );
        assert_eq!(contents(&folder.0), before, "{options:?}");
    }
}

/// The level of `-y` and of `out-outstat`: the option wins. Level 0 and below
/// write no status file and leave an old one; 1 has no satellite lines, 2 and
/// more have them.
#[test]
fn the_status_level_says_whether_and_how_much_is_written() {
    let folder = TempDir::new("stat-level");
    let conf = utf8(&folder.file("o.conf"));
    let stat = folder.file("out.pos.stat");
    let output = utf8(&folder.file("out.pos"));
    for (key, option, satellites) in [
        ("off", None, None),
        ("off", Some("0"), None),
        ("off", Some("-1"), None),
        ("residual", Some("0"), None),
        ("state", None, Some(false)),
        ("residual", None, Some(true)),
        ("off", Some("1"), Some(false)),
        ("residual", Some("1"), Some(false)),
        ("off", Some("2"), Some(true)),
        ("state", Some("5"), Some(true)),
    ] {
        let context = format!("{key} {option:?}");
        std::fs::write(&conf, format!("pos1-posmode=single\nout-outstat={key}\n")).unwrap();
        std::fs::write(&stat, "old").unwrap();
        let level = option.map_or(vec![], |level| vec!["-y", level]);
        let args = join(&[&["-k", &conf, "-o", &output], &level, &[GPS[0], GPS[2]]]);
        let (code, _, stderr) = run_in(&workspace(), &args);
        assert_eq!(code, Some(0), "{context}: {stderr}");
        let written = text(&stat);
        match satellites {
            None => assert_eq!(written, "old", "{context}"),
            Some(wanted) => {
                assert!(written.starts_with("$POS,"), "{context}: {written}");
                assert_eq!(written.contains("$SAT,"), wanted, "{context}");
            }
        }
    }
}

/// A status file that names an input, an option file or a data file is refused,
/// also by a link (Unix), and no byte changes.
#[test]
fn a_status_file_that_names_an_input_is_refused() {
    let folder = TempDir::new("stat-alias");
    for (name, source) in [
        ("rover.obs", GPS[0]),
        ("nav.nav", GPS[2]),
        ("navigation.pos.stat", GPS[2]),
    ] {
        std::fs::copy(workspace().join(source), folder.file(name)).unwrap();
    }
    let single = "pos1-posmode=single\n";
    std::fs::write(folder.file("options.pos.stat"), single).unwrap();
    std::fs::write(folder.file("o.conf"), single).unwrap();
    let data = format!("{single}file-satantfile=data.pos.stat\n");
    std::fs::write(folder.file("data.conf"), data).unwrap();
    std::fs::write(folder.file("data.pos.stat"), "data").unwrap();
    let cases = [
        ("o.conf", "navigation.pos", "navigation.pos.stat"),
        ("o.conf", "./navigation.pos", "navigation.pos.stat"),
        ("options.pos.stat", "options.pos", "nav.nav"),
        ("data.conf", "data.pos", "nav.nav"),
    ];
    #[cfg(unix)]
    let cases = {
        std::os::unix::fs::symlink("rover.obs", folder.file("linked.pos.stat")).unwrap();
        cases
            .into_iter()
            .chain([("o.conf", "linked.pos", "nav.nav")])
    };
    let before = contents(&folder.0);
    for (conf, output, navigation) in cases {
        let args = ["-k", conf, "-y", "1", "-o", output, "rover.obs", navigation];
        let (code, _, stderr) = run_in(&folder.0, &args);
        assert_eq!(code, Some(1), "{output}: {stderr}");
        let named = format!("output names an input file: {output}.stat\n");
        assert_eq!(stderr, named, "{output}");
        assert_eq!(contents(&folder.0), before, "{output}");
    }
}

/// A status file that is the solution file, by a link, is refused and no byte
/// changes.
#[cfg(unix)]
#[test]
fn a_status_file_that_is_the_solution_file_is_refused() {
    let folder = TempDir::new("stat-two");
    let root = workspace();
    let [rover, navigation] = [GPS[0], GPS[2]].map(|name| utf8(&root.join(name)));
    for (output, hard) in [("soft.pos", false), ("hard.pos", true)] {
        std::fs::write(folder.file(output), "old").unwrap();
        let status = folder.file(&format!("{output}.stat"));
        match hard {
            true => std::fs::hard_link(folder.file(output), status).unwrap(),
            false => std::os::unix::fs::symlink(output, status).unwrap(),
        }
        let before = contents(&folder.0);
        let args = ["-p", "0", "-y", "1", "-o", output, &rover, &navigation];
        let (code, _, stderr) = run_in(&folder.0, &args);
        assert_eq!(code, Some(1), "{output}: {stderr}");
        let named = format!("output {output}.stat: ");
        assert!(stderr.starts_with(&named), "{output}: {stderr}");
        assert_eq!(contents(&folder.0), before, "{output}");
    }
}

/// An output that is a link to a device still gets its status file beside the
/// link, with the lines of RTKLIB-EX, and no events file, also when the rover
/// has time marks.
#[cfg(unix)]
#[test]
fn an_output_that_is_a_device_gets_a_status_file() {
    let folder = TempDir::new("stat-device");
    let link = folder.file("link.pos");
    std::os::unix::fs::symlink("/dev/null", &link).expect("link");
    let link = utf8(&link);
    let status = folder.file("link.pos.stat");
    let names = || {
        let entries = std::fs::read_dir(&folder.0).unwrap();
        let mut names: Vec<_> = entries.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };

    let conf = ["-k", "testdata/reference/post_stat_single.conf"];
    let options = ["-ti", "600", "-o", link.as_str()];
    let (code, _, stderr) = run_in(&workspace(), &join(&[&conf, &options, &MULTI]));
    assert_eq!(code, Some(0), "{stderr}");
    let c = read_reference_text("post_stat_single.pos.stat");
    check_status_text("device", &text(&status), &c, &[], &VELOCITY_FIELDS);
    assert_eq!(names(), ["link.pos", "link.pos.stat"]);

    let args = join(&[&["-y", "1", "-o", link.as_str()], &MARKED]);
    let (code, _, stderr) = run_in(&workspace(), &args);
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(stderr.lines().last(), Some("time marks: 6"));
    assert!(text(&status).starts_with("$POS,"));
    assert!(!text(&status).contains("$SAT,"));
    assert_eq!(names(), ["link.pos", "link.pos.stat"]);
}
