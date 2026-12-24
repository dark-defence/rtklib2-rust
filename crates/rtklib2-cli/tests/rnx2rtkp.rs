//! Runs built `rtklib2 rnx2rtkp` against the files of the C program `rnx2rtkp` built
//! from the reference commit. Commands of the stored files: `testdata/reference/commands.txt`,
//! sections 6, 9, 37, 42 and 50. Files of runs that a stable covariance update changes
//! are those of section 45.
//!
//! In a release build on macOS ARM64 a whole file must equal the C file but for the
//! program line. In every other build the header must be equal, and each solution line
//! must have the time, Q and ns of C and positions and deviations within the bounds of
//! the library tests.
//!
//! The single point run of GPS is held within the bounds in every build: known
//! difference K10 of `rtklib2_formats::pos` (RTKLIB-EX stores the covariance in single
//! precision) changes the last digit of one value of that run.

#[path = "../../rtklib2-formats/tests/common/mod.rs"]
mod common;
mod shared;

use std::path::{Path, PathBuf};

use common::{
    BASE_LINE_DEVIATION_BOUND, DEVIATION_BOUND, POSITION_BOUND, RTK_RATIO_BOUND,
    STORED_OUTPUT_HOST, read_stable_or_original_text,
};
use rtklib2_core::consts::RE_WGS84;
use shared::{TempDir, program};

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

/// The words of a solution line; `;` is the separator of one run.
fn words(line: &str) -> Vec<&str> {
    line.split([' ', ';', '\r', '\n'])
        .filter(|word| !word.is_empty())
        .collect()
}

fn number(word: &str) -> f64 {
    word.parse()
        .unwrap_or_else(|_| panic!("not a number: {word}"))
}

/// The stored file that known difference K10 reaches.
const K10_FILE: &str = "spp_gps_0759.pos";

/// The rule of a whole file, see the module documentation.
fn assert_c_file(context: &str, port: &str, c: &str, whole: bool) {
    if whole && STORED_OUTPUT_HOST && !cfg!(debug_assertions) {
        assert_eq!(port, c, "{context}");
        return;
    }
    assert_eq!(lines_of(port, true), lines_of(c, true), "{context}: header");
    assert_c_lines(context, port, c);
}

/// The solution lines of `port` against those of `c`, within the bounds.
fn assert_c_lines(context: &str, port: &str, c: &str) {
    let degrees = c.contains("latitude(deg)");
    let (port, c) = (lines_of(port, false), lines_of(c, false));
    assert_eq!(port.len(), c.len(), "{context}: solution lines");
    for (index, (port, c)) in port.iter().zip(&c).enumerate() {
        let (port, c) = (words(port), words(c));
        let at = format!("{context}: line {index}");
        // Two words of time, three of the position, Q, ns, six deviations, age, ratio.
        assert_eq!(port.len(), c.len(), "{at}: words");
        assert_eq!(port[..2], c[..2], "{at}: time");
        assert_eq!(port[5..7], c[5..7], "{at}: Q and ns");
        let latitude = number(c[2]).to_radians();
        for (column, scale) in [(2, 1.0), (3, latitude.cos()), (4, 1.0)] {
            let mut difference = number(port[column]) - number(c[column]);
            if degrees && column < 4 {
                difference = difference.to_radians() * RE_WGS84 * scale;
            }
            assert!(
                difference.abs() <= POSITION_BOUND,
                "{at}: position {column}"
            );
        }
        let bound = if c[5] == "1" {
            BASE_LINE_DEVIATION_BOUND
        } else {
            DEVIATION_BOUND
        };
        for column in 7..13 {
            let difference = (number(port[column]) - number(c[column])).abs();
            assert!(difference <= bound, "{at}: deviation {column}");
        }
        assert_eq!(port[13], c[13], "{at}: age");
        let ratio = (number(port[14]) - number(c[14])).abs();
        assert!(ratio <= RTK_RATIO_BOUND, "{at}: ratio");
    }
}

/// Runs `args` from the workspace root with an output file and compares it with the C
/// file `c_name`. Gives the last line of stderr.
fn check(test: &str, args: &[&str], c_name: &str) -> String {
    let folder = TempDir::new(test);
    let output = utf8(&folder.file("out.pos"));
    let mut all = vec!["-o", output.as_str()];
    all.extend_from_slice(args);
    let (code, stdout, stderr) = run_in(&workspace(), &all);
    assert_eq!((code, stdout.as_str()), (Some(0), ""), "{test}: {stderr}");
    let c = read_stable_or_original_text(c_name);
    let port = as_c_program(&text(&folder.file("out.pos")), &c);
    assert_c_file(test, &port, &c, c_name != K10_FILE);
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

/// The 16 files of RTKLIB-EX are not a limit: the only navigation file with records is
/// the 17th.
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
