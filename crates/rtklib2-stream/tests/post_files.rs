//! Runs over files (`rtklib2_stream::post_files`) against the files of the C program.
//!
//! Source of every expected file: the C program `rnx2rtkp` built from the reference commit,
//! run as `testdata/reference/commands.txt` says (sections 42, 38, 44, 49, 59 and 67).
//! The option files of those runs give the options of the port.
//!
//! In a release build on macOS ARM64 a file must equal the C file byte for byte. The files
//! of `ZERO_SIGN_FILES` may differ in the sign of a covariance that prints as zero. In every
//! other build the header must be equal and every solution line within the bounds of the
//! other RTK tests.

#[path = "../../rtklib2-formats/tests/common/mod.rs"]
mod common;
#[path = "post_files/plan.rs"]
mod plan_runs;
#[path = "../../rtklib2-formats/tests/rtk_harness/mod.rs"]
mod rtk_harness;
#[path = "../../rtklib2-formats/tests/status_text/mod.rs"]
mod status_text;

use std::io::Write;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::Once;

use rtklib2_core::coord::{EcefPosition, Geodetic, ecef_to_geodetic, geodetic_to_ecef};
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::post::{Direction, PostMethod, PostOptions, mean_position};
use rtklib2_core::rtk::{RtkMode, RtkOptions};
use rtklib2_core::spp::SppOptions;
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::options::read_options_file;
use rtklib2_formats::pos::PosForm;
use rtklib2_formats::status::StatusLevel;
use rtklib2_stream::post_files::{
    BasePosition, PostError, PostFiles, PostOutput, PostReport, PostSpan, read_data,
    rover_position, run_to_files, run_to_writer,
};

use common::{
    BASE_LINE_DEVIATION_BOUND, DEVIATION_BOUND, Largest, POSITION_BOUND, RTK_RATIO_BOUND,
    ZERO_SIGN_FILES, assert_pos_values, assert_printed_position, assert_zero_sign_text,
    conf_entries, conf_value, parse_pos_lines, read_reference_text, read_stable_or_original_text,
    testdata,
};
use rtk_harness::{
    RtkRun, WHOLE_C_TEXT_RULE, navsys_systems, pair_options, solution_from_pos_line,
};
use status_text::{assert_single_status, status_keys};

/// The program name of the stored files.
const PROGRAM: &str = "RTKLIB ver.EX 2.5.1";

const GPS: [&str; 3] = [
    "testdata/rinex/07590920.05o",
    "testdata/rinex/30400920.05o",
    "testdata/rinex/07590920.05n",
];
const MULTI: [&str; 3] = [
    "testdata/rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx",
    "testdata/rinex/STR200AUS_R_20263000000_01H_30S_MO.rnx",
    "testdata/rinex/STR100AUS_R_20263000000_01D_MN.rnx",
];

/// The position of station `STR1` in `testdata/station/stations.pos` (degrees, degrees, m).
const PREFIX_BASE: [f64; 3] = [-35.316218, 149.010149, 802.5];

/// Makes the workspace root the working folder, so the input names of the headers are those
/// of the C commands. Every test calls it before it opens a file.
fn at_root() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| std::env::set_current_dir(testdata("..")).expect("workspace root"));
}

/// A folder of the test that is removed at its end.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        let path =
            std::env::temp_dir().join(format!("rtklib2-post-files-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("temp folder");
        Temp(path)
    }

    fn name(&self, file: &str) -> String {
        self.0.join(file).to_str().expect("UTF-8 path").to_owned()
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn files(names: &[&str]) -> PostFiles {
    let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
    PostFiles::from_arguments(&names).expect("inputs")
}

/// The options of the option file `name`, with its direction.
fn options(name: &str) -> (PostOptions, Vec<(String, String)>) {
    let mut conf = conf_entries(&read_reference_text(name));
    let mut direction = Direction::Forward;
    // `pair_options` of the harness takes forward option files only.
    for (key, value) in &mut conf {
        if key == "pos1-soltype" && value.trim() == "backward" {
            direction = Direction::Backward;
            *value = "forward".to_string();
        }
    }
    let mask: u32 = conf_value(&conf, "pos1-navsys")
        .trim()
        .parse()
        .expect("a mask");
    // `pair_options` of the harness takes a rover position of `xyz` only. A rover
    // position from data is set per run (`rover_source`), and stands over these zeros.
    let mut harness_conf = conf.clone();
    let types = harness_conf
        .iter_mut()
        .filter(|(key, value)| key == "ant1-postype" && value.trim() != "xyz");
    let mut from_data = false;
    for (_, value) in types {
        *value = "xyz".to_string();
        from_data = true;
    }
    if from_data {
        for axis in 1..=3 {
            harness_conf.push((format!("ant1-pos{axis}"), "0".to_string()));
        }
    }
    let run = RtkRun {
        systems: navsys_systems(mask),
        conf: harness_conf,
        rover: Vec::new(),
        base: Vec::new(),
        nav: Navigation::new(Vec::new(), None),
        base_position: EcefPosition::from_raw([0.0; 3]),
        pairs: Vec::new(),
        stations: Default::default(),
    };
    let mut options = PostOptions::relative(pair_options(&run));
    options.direction = direction;
    (options, conf)
}

fn geodetic_position([latitude, longitude, height]: [f64; 3]) -> EcefPosition {
    let angles = [latitude.to_radians(), longitude.to_radians()];
    geodetic_to_ecef(&Geodetic::from_raw([angles[0], angles[1], height]))
}

/// The base position of an option file with `ant2-postype` `xyz` or `llh`.
fn base_position(conf: &[(String, String)]) -> EcefPosition {
    let values = [1, 2, 3].map(|axis| {
        let value = conf_value(conf, &format!("ant2-pos{axis}")).trim();
        value.parse::<f64>().expect("a number")
    });
    match conf_value(conf, "ant2-postype").trim() {
        "xyz" => EcefPosition::from_raw(values),
        "llh" => geodetic_position(values),
        other => panic!("ant2-postype {other:?}"),
    }
}

/// Where the option file `conf` takes the base position from.
fn source(conf: &[(String, String)]) -> BasePosition {
    match conf_value(conf, "ant2-postype").trim() {
        "single" => BasePosition::MeanOfSinglePoints,
        "posfile" => {
            BasePosition::StationFile(conf_value(conf, "file-staposfile").trim().to_string())
        }
        "rinexhead" => BasePosition::Header,
        _ => BasePosition::Given(base_position(conf)),
    }
}

/// Where the option file `conf` takes the rover position of the mode `fixed` from.
fn rover_source(conf: &[(String, String)]) -> BasePosition {
    match conf_value(conf, "ant1-postype").trim() {
        "single" => BasePosition::MeanOfSinglePoints,
        "posfile" => {
            BasePosition::StationFile(conf_value(conf, "file-staposfile").trim().to_string())
        }
        "rinexhead" => BasePosition::Header,
        other => panic!("ant1-postype {other:?}"),
    }
}

fn output() -> PostOutput {
    let mut output = PostOutput::default();
    output.program = PROGRAM.to_string();
    output
}

fn time(hour: f64, minute: f64, second: f64) -> Time {
    let fields = [2005.0, 4.0, 2.0, hour, minute, second];
    Time::from_calendar(CalendarFields::from_raw(fields)).expect("time")
}

/// The span of the options `-ts`, `-te` and `-ti`.
fn span(start: Option<Time>, end: Option<Time>, interval: f64) -> PostSpan {
    let mut span = PostSpan::default();
    span.start = start;
    span.end = end;
    span.interval = Some(interval);
    span
}

/// Runs `inputs` with the options of `conf` into the file `out.pos` of a new folder and
/// gives the report and the text of the file.
fn run(
    test: &str,
    inputs: &[&str],
    conf: &str,
    span: &PostSpan,
    output: &PostOutput,
) -> (PostReport, String) {
    at_root();
    let temp = Temp::new(test);
    let name = temp.name("out.pos");
    let (options, conf) = options(conf);
    let report = run_to_files(
        &files(inputs),
        span,
        &source(&conf),
        output,
        &name,
        &mut |_, _| Ok(options.clone()),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("run");
    let text = std::fs::read_to_string(&name).expect("output file");
    (report, text)
}

fn header_of(text: &str) -> Vec<&str> {
    text.split_inclusive('\n')
        .filter(|line| line.starts_with('%'))
        .collect()
}

/// The rule of a whole file, see the module documentation.
fn assert_file(context: &str, port: &str, c: &str) {
    if WHOLE_C_TEXT_RULE {
        assert_eq!(port, c, "{context}");
        return;
    }
    assert_eq!(header_of(port), header_of(c), "{context}: header");
    assert_lines(context, port, c);
}

/// The solution lines of `port` against those of `c`, within the bounds. The position
/// columns of the two printed lines are compared in steps of their last digit.
fn assert_lines(context: &str, port: &str, c: &str) {
    let words = |text: &str| -> Vec<Vec<String>> {
        text.lines()
            .filter(|line| !line.starts_with('%') && !line.trim().is_empty())
            .map(|line| line.split_whitespace().map(str::to_owned).collect())
            .collect()
    };
    for (index, (port, c)) in words(port).iter().zip(&words(c)).enumerate() {
        let [port, c] = [port, c].map(|line| line.iter().map(String::as_str).collect::<Vec<_>>());
        assert_printed_position(&format!("{context}: line {index}"), &port, &c);
    }
    let (mut port, c) = (parse_pos_lines(port), parse_pos_lines(c));
    assert_eq!(port.len(), c.len(), "{context}: solution lines");
    let mut largest = Largest::default();
    for (index, (port, c)) in port.iter_mut().zip(&c).enumerate() {
        let deviation = if c.q == 1 {
            BASE_LINE_DEVIATION_BOUND
        } else {
            DEVIATION_BOUND
        };
        // The harness gives a solution for a line without a ratio: compare it here.
        let ratio = std::mem::take(&mut port.ratio);
        assert!(
            (ratio - c.ratio).abs() <= RTK_RATIO_BOUND,
            "{context}: line {index}: ratio {ratio} against {}",
            c.ratio
        );
        assert_eq!(port.age, c.age, "{context}: line {index}: age");
        let port = solution_from_pos_line(port);
        assert_pos_values(
            context,
            index,
            &port,
            c,
            &mut largest,
            // Compared above, in printed steps.
            f64::INFINITY,
            deviation,
        );
    }
}

/// A run of `GPS` with the options of `post_base_llh.conf` against the C file `c`.
/// `epochs` is the count of rover epochs in the span, `lines` that of the lines of `c`.
fn check_base_llh(test: &str, span: &PostSpan, c: &str, epochs: usize, lines: usize) {
    let (report, text) = run(test, &GPS, "post_base_llh.conf", span, &output());
    assert_file(test, &text, &read_stable_or_original_text(c));
    assert_eq!(report.rover_epochs, epochs);
    assert_eq!(report.solutions, lines);
    assert_eq!(parse_pos_lines(&text).len(), lines);
}

#[test]
fn a_run_with_a_step_and_a_span_gives_the_files_of_c() {
    check_base_llh(
        "base-llh",
        &span(None, None, 900.0),
        "post_base_llh.pos",
        4,
        4,
    );
    let inner = span(
        Some(time(0.0, 10.0, 0.0)),
        Some(time(0.0, 20.0, 0.0)),
        150.0,
    );
    check_base_llh("span", &inner, "post_span.pos", 5, 5);
    let from = span(Some(time(0.0, 50.0, 0.0)), None, 150.0);
    check_base_llh("start", &from, "post_start.pos", 4, 3);
    let to = span(None, Some(time(0.0, 10.0, 0.0)), 150.0);
    check_base_llh("end", &to, "post_end.pos", 5, 5);
}

/// The header of a run that puts the option lines of its set into the writer, as
/// `prepare` can do, is that of C: program, inputs, times, option lines, base line.
/// The second run asks for a solid tide, which the engine does not model, so only the
/// header is compared.
#[test]
fn the_option_lines_of_a_run_give_the_header_of_c() {
    at_root();
    for (name, conf, inputs) in [
        ("lines-rtk", "post_form_rtk", &MULTI),
        ("lines-opts", "pos_write_opts", &GPS),
    ] {
        let set = read_options_file(testdata("reference").join(format!("{conf}.conf")))
            .expect("option file")
            .0;
        let folder = Temp::new(name);
        let out = folder.name("out.pos");
        let mut output = output();
        output.pos = set.pos_options().0;
        output.header = set.writes_header();
        let base = BasePosition::Given(set.base_position().expect("a base position"));
        run_to_files(
            &files(inputs),
            &span(None, None, 1800.0),
            &base,
            &output,
            &out,
            &mut |_, pos| {
                pos.option_lines = set.option_lines(None);
                Ok(set.post_options().0)
            },
            &mut |_| ControlFlow::Continue(()),
        )
        .expect("a run");
        let header = |text: &str| -> String {
            text.split_inclusive('\n')
                .filter(|line| line.starts_with('%'))
                .collect()
        };
        let c = read_stable_or_original_text(&format!("{conf}.pos"));
        let text = std::fs::read_to_string(&out).expect("output");
        assert_eq!(header(&text), header(&c), "{conf}");
    }
}

#[test]
fn a_backward_run_gives_the_file_of_c() {
    let (report, text) = run(
        "back",
        &GPS,
        "post_back_float.conf",
        &PostSpan::default(),
        &output(),
    );
    assert_file(
        "back",
        &text,
        &read_stable_or_original_text("post_back_float.pos"),
    );
    assert_eq!(report.solutions, 115);
}

/// The runs with fix-and-hold and the GLONASS modes, each with the options that
/// `post_options` takes from its stored option file.
///
/// Where the whole file need not equal that of C, the header must, and the solutions of
/// the engine are compared with the C lines, as the tests of the engine do: two printed
/// values can differ by one step of the last digit, which is above the bound.
#[test]
fn runs_with_hold_and_glonass_modes_of_an_option_file_give_the_files_of_c() {
    at_root();
    for (name, inputs) in [
        ("rtk_gps_ar_hold", GPS),
        ("rtk_multi_ar_hold", MULTI),
        ("rtk_multi_ar_glo", MULTI),
        ("rtk_multi_ar_auto", MULTI),
        ("rtk_multi_ar_kin", MULTI),
        ("rtk_multi_ar_slip", MULTI),
    ] {
        let path = format!("testdata/reference/{name}.conf");
        let (set, _) = read_options_file(&path).expect("option file");
        assert!(set.unsupported().is_empty(), "{name}");
        let (options, unsupported) = set.post_options();
        assert!(unsupported.is_empty(), "{name}");
        let base = set.base_position().expect("a base position");
        let mut output = output();
        output.pos = set.pos_options().0;
        let temp = Temp::new(name);
        let out = temp.name("out.pos");
        let mut solved = Vec::new();
        run_to_files(
            &files(&inputs),
            &PostSpan::default(),
            &BasePosition::Given(base),
            &output,
            &out,
            &mut |_, _| Ok(options.clone()),
            &mut |step| {
                solved.extend(step.solution.ok().cloned());
                ControlFlow::Continue(())
            },
        )
        .expect("run");
        let text = std::fs::read_to_string(&out).expect("output file");
        let c = read_stable_or_original_text(&format!("{name}.pos"));
        if WHOLE_C_TEXT_RULE {
            assert_eq!(text, c, "{name}");
            continue;
        }
        assert_eq!(header_of(&text), header_of(&c), "{name}: header");
        let lines = parse_pos_lines(&c);
        assert_eq!(parse_pos_lines(&text).len(), lines.len(), "{name}");
        assert_eq!(solved.len(), lines.len(), "{name}");
        let mut largest = Largest::default();
        for (index, (solution, line)) in solved.iter().zip(&lines).enumerate() {
            assert_pos_values(
                name,
                index,
                solution,
                line,
                &mut largest,
                POSITION_BOUND,
                DEVIATION_BOUND,
            );
            let ratio = solution.ratio.unwrap_or(0.0);
            assert!(
                (ratio - line.ratio).abs() <= RTK_RATIO_BOUND,
                "{name}: line {index}: ratio {ratio} against {}",
                line.ratio
            );
        }
    }
}

#[test]
fn a_file_without_a_header_gives_the_file_of_c() {
    let mut output = output();
    output.header = false;
    let step = span(None, None, 1800.0);
    let (_, text) = run("bare", &GPS, "post_form_bare.conf", &step, &output);
    assert_file(
        "bare",
        &text,
        &read_stable_or_original_text("post_form_bare.pos"),
    );
    assert!(!text.contains("% program"));
}

#[test]
fn files_of_two_versions_give_the_lines_of_one_file() {
    at_root();
    let temp = Temp::new("mix");
    let name = temp.name("out.pos");
    let [_, base, navigation] = MULTI;
    let mut inputs = PostFiles::default();
    inputs.rover = vec![
        "testdata/reference/post_mix_a_211.obs".to_string(),
        "testdata/reference/post_mix_b_304.obs".to_string(),
    ];
    inputs.base = vec![base.to_string()];
    inputs.navigation = vec![navigation.to_string()];
    let (options, _) = options("post_base_prefix.conf");
    run_to_files(
        &inputs,
        &span(None, None, 900.0),
        &BasePosition::Given(geodetic_position(PREFIX_BASE)),
        &output(),
        &name,
        &mut |_, _| Ok(options.clone()),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("run");
    let text = std::fs::read_to_string(&name).expect("output");
    let c = read_stable_or_original_text("post_base_prefix.pos");
    if WHOLE_C_TEXT_RULE {
        assert_eq!(
            rtk_harness::pos_solution_text_lines(&text),
            rtk_harness::pos_solution_text_lines(&c)
        );
    }
    assert_lines("mix", &text, &c);
    assert_eq!(parse_pos_lines(&text).len(), 4);
}

#[test]
fn a_run_with_a_status_file_gives_both_files_of_c() {
    at_root();
    let temp = Temp::new("status");
    let name = temp.name("out.pos");
    let (options, conf) = options("rtk_gps_ar_gap.conf");
    let mut output = output();
    output.status = Some(StatusLevel::Residual);
    let report = run_to_files(
        &files(&GPS),
        &span(None, None, 330.0),
        &BasePosition::Given(base_position(&conf)),
        &output,
        &name,
        &mut |_, _| Ok(options.clone()),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("run");
    let status_name = format!("{name}.stat");
    assert_eq!(report.files, [name.clone(), status_name.clone()]);
    let text = std::fs::read_to_string(&name).expect("output");
    assert_file(
        "ar_gap",
        &text,
        &read_stable_or_original_text("rtk_gps_ar_gap.pos"),
    );
    let status = std::fs::read_to_string(&status_name).expect("status file");
    let c = read_reference_text("rtk_gps_ar_gap.pos.stat");
    if WHOLE_C_TEXT_RULE {
        assert_eq!(status, c);
    } else {
        assert_eq!(status_keys(&status), status_keys(&c));
    }
    assert_eq!(status.lines().count(), 173);
}

#[test]
fn prepare_sees_the_data_once_and_changes_the_form_of_the_file() {
    at_root();
    let temp = Temp::new("prepare");
    let name = temp.name("out.pos");
    let (options, conf) = options("post_base_llh.conf");
    let base = base_position(&conf);
    let mut wrong = output();
    wrong.pos.base = Some(EcefPosition::from_raw([1.0, 2.0, 3.0]));
    let mut calls = 0;
    let report = run_to_files(
        &files(&GPS),
        &span(None, None, 900.0),
        &BasePosition::Given(base),
        &wrong,
        &name,
        &mut |data, pos| {
            calls += 1;
            assert_eq!(data.rover.len(), 4);
            assert_eq!(data.rover_station.marker_name, "0759");
            assert_eq!(data.base_station.marker_name, "3040");
            let header = EcefPosition::from_raw([-3978242.4348, 3382841.1715, 3649902.7667]);
            assert_eq!(data.base_station.position, Some(header));
            pos.option_lines = vec!["a".to_string()];
            Ok(options.clone())
        },
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("run");
    assert_eq!(calls, 1);
    let c = read_stable_or_original_text("post_base_llh.pos");
    let ref_pos = c.find("% ref pos").expect("base line");
    let expected = format!("{}% a\r\n{}", &c[..ref_pos], &c[ref_pos..]);
    let text = std::fs::read_to_string(&name).expect("output");
    assert_file("prepare", &text, &expected);
    // The base of the run is in the file and in the report, not that of the caller.
    assert_eq!((report.rover_epochs, report.solutions), (4, 4));
    assert!(!report.stopped);
    assert_eq!(report.base_position, Some(base));
    assert_eq!(report.files, [name]);
}

#[test]
fn a_stop_of_the_observer_keeps_the_solved_epochs() {
    at_root();
    let temp = Temp::new("stop");
    let name = temp.name("out.pos");
    let (options, conf) = options("post_base_llh.conf");
    let mut seen = 0;
    let report = run_to_files(
        &files(&GPS),
        &span(None, None, 900.0),
        &BasePosition::Given(base_position(&conf)),
        &output(),
        &name,
        &mut |_, _| Ok(options.clone()),
        &mut |_| {
            seen += 1;
            if seen == 2 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        },
    )
    .expect("run");
    assert_eq!((report.rover_epochs, report.solutions), (4, 2));
    assert!(report.stopped);
    let c = read_stable_or_original_text("post_base_llh.pos");
    let lines: Vec<&str> = c.split_inclusive('\n').collect();
    let expected = lines[..lines.len() - 2].concat();
    let text = std::fs::read_to_string(&name).expect("output");
    assert_file("stop", &text, &expected);
}

#[test]
fn a_run_with_no_solution_writes_the_header_only() {
    at_root();
    let temp = Temp::new("none");
    let name = temp.name("out.pos");
    let mut spp = SppOptions::default();
    spp.elevation_mask = 89.0_f64.to_radians();
    let [rover, _, navigation] = GPS;
    let report = run_to_files(
        &files(&[rover, navigation]),
        &PostSpan::default(),
        // A single point run does not use the base.
        &BasePosition::Header,
        &output(),
        &name,
        &mut |_, _| Ok(PostOptions::single(spp.clone())),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("run");
    assert_eq!((report.solutions, report.base_position), (0, None));
    let text = std::fs::read_to_string(&name).expect("output");
    assert!(text.starts_with("% program"));
    assert!(text.lines().all(|line| line.starts_with('%')), "{text}");
    assert!(!text.contains("% ref pos"));
}

/// The names and bytes of all files of a folder, in the order of the names.
fn folder(temp: &Temp) -> Vec<(String, Vec<u8>)> {
    let mut entries: Vec<(String, Vec<u8>)> = std::fs::read_dir(&temp.0)
        .expect("temp folder")
        .map(|entry| {
            let entry = entry.expect("entry");
            let name = entry.file_name().to_string_lossy().into_owned();
            // A sub folder counts with its name only.
            let bytes = if entry.path().is_dir() {
                Vec::new()
            } else {
                std::fs::read(entry.path()).expect("bytes")
            };
            (name, bytes)
        })
        .collect();
    entries.sort();
    entries
}

/// A run that must fail before its outputs: `inputs` with the options of
/// `post_base_llh.conf` into `out.pos` of `temp`, which keeps its files.
fn failure(temp: &Temp, inputs: &PostFiles, span: &PostSpan, output: &PostOutput) -> PostError {
    let name = temp.name("out.pos");
    let before = folder(temp);
    let (options, conf) = options("post_base_llh.conf");
    let error = run_to_files(
        inputs,
        span,
        &BasePosition::Given(base_position(&conf)),
        output,
        &name,
        &mut |_, _| Ok(options.clone()),
        &mut |_| panic!("no epoch is solved"),
    )
    .expect_err("a run that fails");
    assert_eq!(folder(temp), before, "{error}");
    error
}

/// `GPS` with the lists set by hand.
fn gps_lists() -> PostFiles {
    let [rover, base, navigation] = GPS.map(str::to_string);
    let mut inputs = PostFiles::default();
    inputs.rover = vec![rover];
    inputs.base = vec![base];
    inputs.navigation = vec![navigation];
    inputs
}

#[test]
fn an_input_that_cannot_be_used_is_named_and_no_file_is_made() {
    at_root();
    let temp = Temp::new("inputs");
    std::fs::write(temp.name("out.pos"), "old").expect("old output");
    let garbage = temp.name("garbage.sp3");
    std::fs::write(&garbage, "#dP2005  4  2\n* 2005\n").expect("garbage");
    let none = temp.name("none.obs");
    let all = (PostSpan::default(), output());
    for (bad, kind) in [(&none, "open"), (&garbage, "read")] {
        for list in 0..3 {
            let mut inputs = gps_lists();
            [&mut inputs.rover, &mut inputs.base, &mut inputs.navigation][list].push(bad.clone());
            match failure(&temp, &inputs, &all.0, &all.1) {
                PostError::Open { name, .. } if kind == "open" => assert_eq!(&name, bad),
                PostError::Read { name, .. } if kind == "read" => assert_eq!(&name, bad),
                other => panic!("{kind} in list {list}: {other}"),
            }
        }
    }
    let mut inputs = gps_lists();
    inputs.rover = inputs.navigation.clone();
    let error = failure(&temp, &inputs, &all.0, &all.1);
    assert!(matches!(error, PostError::FileKind { name } if name == GPS[2]));
}

#[test]
fn the_arguments_are_sorted_by_the_kind_of_each_file() {
    at_root();
    let [rover, base, navigation] = GPS.map(str::to_string);
    let arguments = [navigation.clone(), rover.clone(), base.clone()];
    let sorted = PostFiles::from_arguments(&arguments).expect("inputs");
    assert_eq!(sorted.rover, std::slice::from_ref(&rover));
    assert_eq!(sorted.base, [base]);
    assert_eq!(sorted.navigation, [navigation]);
    let third = PostFiles::from_arguments(&[rover.clone(), rover.clone(), rover.clone()]);
    assert!(matches!(third, Err(PostError::ThirdReceiver { name }) if name == rover));
    let other = PostFiles::from_arguments(&["testdata/station/stations.pos".to_string()]);
    assert!(matches!(other, Err(PostError::FileKind { .. })));
    // The header of a file lists the inputs in the order of the arguments.
    let temp = Temp::new("order");
    let name = temp.name("out.pos");
    let (options, conf) = options("post_base_llh.conf");
    run_to_files(
        &sorted,
        &span(None, None, 900.0),
        &BasePosition::Given(base_position(&conf)),
        &output(),
        &name,
        &mut |_, _| Ok(options.clone()),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("run");
    let text = std::fs::read_to_string(&name).expect("output");
    let listed: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("% inp file  : "))
        .collect();
    assert_eq!(listed, arguments);
}

#[test]
fn a_run_without_data_or_with_bad_options_makes_no_file() {
    at_root();
    let temp = Temp::new("data");
    std::fs::write(temp.name("out.pos"), "old").expect("old output");
    let (all, plain) = (PostSpan::default(), output());
    let late = span(Some(time(5.0, 0.0, 0.0)), None, 900.0);
    let error = failure(&temp, &gps_lists(), &late, &plain);
    assert!(matches!(error, PostError::NoRoverData), "{error}");
    let mut inputs = gps_lists();
    inputs.base.clear();
    let error = failure(&temp, &inputs, &all, &plain);
    assert!(matches!(error, PostError::NoBaseData), "{error}");
    inputs = gps_lists();
    inputs.navigation.clear();
    let error = failure(&temp, &inputs, &all, &plain);
    assert!(matches!(error, PostError::NoNavigationData), "{error}");

    let name = temp.name("out.pos");
    let [rover, _, navigation] = GPS;
    let refused = |options: PostOptions, output: &PostOutput, base: BasePosition| {
        run_to_files(
            &files(&[rover, rover, navigation]),
            &all,
            &base,
            output,
            &name,
            &mut |_, _| Ok(options.clone()),
            &mut |_| panic!("no epoch is solved"),
        )
        .expect_err("a run that fails")
    };
    let (relative, _) = options("post_base_llh.conf");
    let single = PostOptions::single(SppOptions::default());
    let mut baseline = output();
    baseline.pos.form = PosForm::Baseline;
    let error = refused(single.clone(), &baseline, BasePosition::Header);
    assert!(matches!(error, PostError::NoBaseForForm), "{error}");
    let mut out = Vec::new();
    let error = run_to_writer(
        &files(&[rover, rover, navigation]),
        &all,
        &BasePosition::Header,
        &baseline,
        &mut out,
        &mut |_, _| Ok(single.clone()),
        &mut |_| panic!("no epoch is solved"),
    )
    .expect_err("no base station");
    assert!(matches!(error, PostError::NoBaseForForm), "{error}");
    assert!(out.is_empty());
    let zero = BasePosition::Given(EcefPosition::from_raw([0.0; 3]));
    let error = refused(relative.clone(), &baseline, zero);
    assert!(matches!(error, PostError::NoBaseForForm), "{error}");
    let missing = BasePosition::StationFile(temp.name("none.pos"));
    let error = refused(relative, &plain, missing);
    assert!(matches!(error, PostError::Open { .. }), "{error}");
    assert_eq!(folder(&temp).len(), 1);
    assert_eq!(std::fs::read(&name).expect("old output"), b"old");
}

#[test]
fn a_run_that_prepare_refuses_changes_no_file_and_writes_nothing() {
    at_root();
    let temp = Temp::new("refused");
    let name = temp.name("out.pos");
    std::fs::write(&name, "old").expect("old output");
    let refuse = |_: &_, _: &mut _| Err(PostError::Refused("text".to_string()));
    let inputs = gps_lists();
    let base = BasePosition::Header;
    let error = run_to_files(
        &inputs,
        &PostSpan::default(),
        &base,
        &output(),
        &name,
        &mut { refuse },
        &mut |_| ControlFlow::Continue(()),
    )
    .expect_err("refused");
    assert_eq!(error.to_string(), "text");
    assert_eq!(folder(&temp), [("out.pos".to_string(), b"old".to_vec())]);
    let mut out = Vec::new();
    let error = run_to_writer(
        &inputs,
        &PostSpan::default(),
        &base,
        &output(),
        &mut out,
        &mut { refuse },
        &mut |_| ControlFlow::Continue(()),
    )
    .expect_err("refused");
    assert_eq!(error.to_string(), "text");
    assert!(out.is_empty());
}

#[test]
fn base_epochs_are_read_from_a_minute_before_to_a_minute_after_the_span() {
    at_root();
    let inner = span(Some(time(0.0, 10.0, 0.0)), Some(time(0.0, 20.0, 0.0)), 30.0);
    let data = read_data(&files(&GPS), &inner).expect("data");
    // Both files have an epoch each 30 s: 10 minutes, and 12 minutes for the base.
    assert_eq!((data.rover.len(), data.base.len()), (21, 25));
    // The receiver times are within 0.025 s of the whole 30 s.
    assert!((data.rover[0].time - data.base[0].time - 60.0).abs() < 0.025);
}

#[test]
fn an_output_that_names_an_input_or_the_other_output_is_refused() {
    at_root();
    let temp = Temp::new("alias");
    let copies = ["rover.obs", "base.obs", "brdc.nav"].map(|name| temp.name(name));
    for (copy, source) in copies.iter().zip(GPS) {
        std::fs::copy(source, copy).expect("copy");
    }
    let [rover, base, navigation] = copies.each_ref().map(String::as_str);
    let mut inputs = files(&[rover, base, navigation]);
    let protected = temp.name("run.conf");
    std::fs::write(&protected, "options").expect("protected file");
    inputs.protected = vec![protected.clone()];
    let mut status = output();
    status.status = Some(StatusLevel::State);
    let (options, conf) = options("post_base_llh.conf");
    let refused = |name: &str, output: &PostOutput| {
        let before = folder(&temp);
        let error = run_to_files(
            &inputs,
            &PostSpan::default(),
            &BasePosition::Given(base_position(&conf)),
            output,
            name,
            &mut |_, _| Ok(options.clone()),
            &mut |_| panic!("no epoch is solved"),
        )
        .expect_err("a run that fails");
        assert_eq!(folder(&temp), before, "{error}");
        match error {
            PostError::Output { name, .. } => name,
            other => panic!("{other}"),
        }
    };
    let dotted = temp.name("./base.obs");
    for name in [rover, &dotted, &protected] {
        assert_eq!(refused(name, &output()), name);
    }
    // A hard link has another canonical path, which is the identity on Windows.
    #[cfg(unix)]
    {
        let out = temp.name("out.pos");
        std::fs::write(&out, "old").expect("old output");
        let beside = format!("{out}.stat");
        std::fs::hard_link(rover, &beside).expect("link");
        assert_eq!(refused(&out, &status), beside);
        std::fs::remove_file(&beside).expect("remove");
        std::fs::hard_link(&out, &beside).expect("link");
        assert_eq!(refused(&out, &status), beside);
    }
    #[cfg(not(unix))]
    let _ = &status;
}

#[test]
fn an_output_that_cannot_be_opened_leaves_the_old_files_and_no_new_one() {
    at_root();
    let mut status = output();
    status.status = Some(StatusLevel::State);
    for old in [true, false] {
        let temp = Temp::new(if old { "old-kept" } else { "new-removed" });
        let name = temp.name("out.pos");
        if old {
            std::fs::write(&name, "old").expect("old output");
        }
        // A folder has the name of the status file.
        let status_name = format!("{name}.stat");
        std::fs::create_dir(&status_name).expect("folder");
        match failure(&temp, &gps_lists(), &PostSpan::default(), &status) {
            PostError::Output { name, .. } => assert_eq!(name, status_name),
            other => panic!("{other}"),
        }
    }
}

#[test]
fn a_writer_gets_the_bytes_of_the_file_and_no_file_is_made() {
    at_root();
    let step = span(None, None, 900.0);
    let (_, text) = run("writer", &GPS, "post_base_llh.conf", &step, &output());
    let (options, conf) = options("post_base_llh.conf");
    let base_value = BasePosition::Given(base_position(&conf));
    let write = |output: &PostOutput, out: &mut dyn Write| {
        run_to_writer(
            &files(&GPS),
            &step,
            &base_value,
            output,
            out,
            &mut |_, _| Ok(options.clone()),
            &mut |_| ControlFlow::Continue(()),
        )
    };
    let mut out = Vec::new();
    let report = write(&output(), &mut out).expect("run");
    assert_eq!(out, text.as_bytes());
    assert!(report.files.is_empty());

    // With the inputs in a folder of their own, the run adds no file to it.
    let temp = Temp::new("writer-folder");
    let copies = ["rover.obs", "base.obs", "brdc.nav"].map(|name| temp.name(name));
    for (copy, source) in copies.iter().zip(GPS) {
        std::fs::copy(source, copy).expect("copy");
    }
    let before = folder(&temp);
    run_to_writer(
        &files(&copies.each_ref().map(String::as_str)),
        &step,
        &base_value,
        &output(),
        &mut Vec::new(),
        &mut |_, _| Ok(options.clone()),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("run");
    assert_eq!(folder(&temp), before);

    let mut status = output();
    status.status = Some(StatusLevel::State);
    let error = write(&status, &mut Vec::new()).expect_err("status");
    assert!(matches!(error, PostError::StatusWithoutName), "{error}");
    let error = write(&output(), &mut Full).expect_err("a full writer");
    assert!(
        matches!(&error, PostError::Write { name: None, .. }),
        "{error}"
    );
}

/// A writer that takes nothing.
struct Full;

impl Write for Full {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("full"))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The system gives a write error for every write to `/dev/full`.
#[cfg(target_os = "linux")]
#[test]
fn a_write_error_names_the_output() {
    at_root();
    let (options, conf) = options("post_base_llh.conf");
    let error = run_to_files(
        &files(&GPS),
        &PostSpan::default(),
        &BasePosition::Given(base_position(&conf)),
        &output(),
        "/dev/full",
        &mut |_, _| Ok(options.clone()),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect_err("a full device");
    let named = matches!(&error, PostError::Write { name: Some(name), .. } if name == "/dev/full");
    assert!(named, "{error}");
}

#[test]
fn a_single_point_run_gives_the_lines_of_c() {
    at_root();
    let temp = Temp::new("single");
    let name = temp.name("out.pos");
    // The option file of the C run: mask 15 degrees and `pos1-navsys` 61.
    let mut spp = SppOptions::default();
    spp.systems = navsys_systems(61);
    let report = run_to_files(
        &files(&MULTI),
        &span(None, None, 1800.0),
        &BasePosition::Header,
        &output(),
        &name,
        &mut |_, _| Ok(PostOptions::single(spp.clone())),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("run");
    assert_eq!((report.solutions, report.base_position), (2, None));
    let text = std::fs::read_to_string(&name).expect("output");
    let c = read_stable_or_original_text("post_form_single.pos");
    let lines = rtk_harness::pos_solution_text_lines(&text);
    if WHOLE_C_TEXT_RULE {
        assert_eq!(lines, rtk_harness::pos_solution_text_lines(&c));
    }
    assert_lines("single", &text, &c);
    assert_eq!(lines.len(), 2);
}

/// The status file of a combined run holds the lines of both passes, forward first.
#[test]
fn a_combined_run_with_a_status_file_gives_both_files_of_c() {
    at_root();
    let temp = Temp::new("combined-status");
    let name = temp.name("out.pos");
    let path = testdata("reference").join("post_stat_comb.conf");
    let (set, _) = read_options_file(path).expect("option file");
    let (options, unsupported) = set.post_options();
    assert_eq!(unsupported, []);
    let base = set.base_position().expect("a base position");
    let mut output = output();
    output.status = Some(StatusLevel::Residual);
    let report = run_to_files(
        &files(&GPS),
        &span(None, None, 300.0),
        &BasePosition::Given(base),
        &output,
        &name,
        &mut |_, _| Ok(options.clone()),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("run");
    let status_name = format!("{name}.stat");
    assert_eq!(report.files, [name.clone(), status_name.clone()]);
    let text = std::fs::read_to_string(&name).expect("output");
    assert_file(
        "stat_comb",
        &text,
        &read_stable_or_original_text("post_stat_comb.pos"),
    );
    assert_eq!(parse_pos_lines(&text).len(), 12);
    let status = std::fs::read_to_string(&status_name).expect("status file");
    let c = read_reference_text("post_stat_comb.pos.stat");
    if WHOLE_C_TEXT_RULE {
        assert_eq!(status, c);
    } else {
        assert_eq!(status_keys(&status), status_keys(&c));
    }
    let count = |kind: &str| status.lines().filter(|line| line.starts_with(kind)).count();
    let counts = ["$POS", "$VELACC", "$CLK", "$SAT"].map(count);
    assert_eq!(counts, [24, 24, 24, 304]);
    assert_eq!(status.lines().count(), 376);
}

/// A static run with `out-solstatic` `single` through the files gives the one line of
/// RTKLIB-EX, and the report counts one solution of the five epochs.
#[test]
fn a_static_run_with_one_line_gives_the_file_of_c() {
    at_root();
    let temp = Temp::new("one-line");
    let name = temp.name("out.pos");
    let path = testdata("reference").join("post_one_comb.conf");
    let (set, _) = read_options_file(path).expect("option file");
    let (options, unsupported) = set.post_options();
    assert_eq!(unsupported, []);
    assert!(options.one_solution);
    let base = set.base_position().expect("a base position");
    let end = Time::from_gps_week(2442, 172_920.0).expect("a time");
    let report = run_to_files(
        &files(&MULTI),
        &span(None, Some(end), 0.0),
        &BasePosition::Given(base),
        &output(),
        &name,
        &mut |_, _| Ok(options.clone()),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("run");
    assert_eq!((report.solutions, report.rover_epochs), (1, 5));
    let text = std::fs::read_to_string(&name).expect("output");
    assert_file(
        "one_comb",
        &text,
        &read_stable_or_original_text("post_one_comb.pos"),
    );
}

/// A single point run writes the status file of RTKLIB-EX.
#[test]
fn a_single_point_run_with_a_status_file_gives_both_files_of_c() {
    at_root();
    let temp = Temp::new("single-status");
    let name = temp.name("out.pos");
    let path = testdata("reference").join("post_stat_single.conf");
    let (set, _) = read_options_file(path).expect("option file");
    let (spp, unsupported) = set.spp_options();
    assert_eq!(unsupported, []);
    let mut output = output();
    output.status = Some(StatusLevel::Residual);
    let report = run_to_files(
        &files(&MULTI),
        &span(None, None, 600.0),
        &BasePosition::Header,
        &output,
        &name,
        &mut |_, _| Ok(PostOptions::single(spp.clone())),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("run");
    let status_name = format!("{name}.stat");
    assert_eq!(report.files, [name.clone(), status_name.clone()]);
    let text = std::fs::read_to_string(&name).expect("output");
    let c = read_stable_or_original_text("post_stat_single.pos");
    assert_lines("single status", &text, &c);
    let status = std::fs::read_to_string(&status_name).expect("status file");
    let c = read_reference_text("post_stat_single.pos.stat");
    if WHOLE_C_TEXT_RULE {
        assert_single_status(&status, &c);
    } else {
        assert_eq!(status_keys(&status), status_keys(&c));
    }
    assert_eq!(status.lines().count(), 230);
}

/// Runs `inputs` with the options of `post_base_llh.conf` and a step of 900 s into `name`.
fn base_llh_into(inputs: &PostFiles, name: &str) -> PostReport {
    let (options, conf) = options("post_base_llh.conf");
    run_to_files(
        inputs,
        &span(None, None, 900.0),
        &BasePosition::Given(base_position(&conf)),
        &output(),
        name,
        &mut |_, _| Ok(options.clone()),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("run")
}

#[test]
fn a_missing_output_folder_is_made() {
    at_root();
    let temp = Temp::new("folders");
    let name = temp.name("a/b/out.pos");
    base_llh_into(&gps_lists(), &name);
    let text = std::fs::read_to_string(&name).expect("output");
    let c = read_stable_or_original_text("post_base_llh.pos");
    assert_file("folders", &text, &c);
}

#[test]
fn two_navigation_files_give_the_lines_of_one_in_both_orders() {
    at_root();
    let temp = Temp::new("two-nav");
    let whole = std::fs::read_to_string(GPS[2]).expect("navigation file");
    let lines: Vec<&str> = whole.split_inclusive('\n').collect();
    let header_end = lines.iter().position(|line| line.contains("END OF HEADER"));
    let (header, records) = lines.split_at(header_end.expect("a header") + 1);
    // A GPS record of this version has 8 lines.
    assert_eq!(records.len() % 8, 0);
    let (first, second) = records.split_at(records.len() / 16 * 8);
    let parts = [("first.05n", first), ("second.05n", second)].map(|(name, part)| {
        let name = temp.name(name);
        std::fs::write(&name, format!("{}{}", header.concat(), part.concat())).expect("part");
        name
    });
    let c = read_stable_or_original_text("post_base_llh.pos");
    for (index, order) in [[0, 1], [1, 0]].into_iter().enumerate() {
        let mut inputs = gps_lists();
        inputs.navigation = order.map(|part| parts[part].clone()).to_vec();
        let name = temp.name(&format!("out{index}.pos"));
        base_llh_into(&inputs, &name);
        let text = std::fs::read_to_string(&name).expect("output");
        if WHOLE_C_TEXT_RULE {
            assert_eq!(
                rtk_harness::pos_solution_text_lines(&text),
                rtk_harness::pos_solution_text_lines(&c)
            );
        }
        assert_lines("two-nav", &text, &c);
    }
}

#[test]
fn a_relative_run_with_no_solution_writes_the_header_only() {
    at_root();
    let temp = Temp::new("none-relative");
    let name = temp.name("out.pos");
    let (mut options, conf) = options("post_base_llh.conf");
    if let PostMethod::Relative(rtk) = &mut options.method {
        rtk.elevation_mask = 89.0_f64.to_radians();
    }
    let report = run_to_files(
        &files(&GPS),
        &PostSpan::default(),
        &BasePosition::Given(base_position(&conf)),
        &output(),
        &name,
        &mut |_, _| Ok(options.clone()),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("run");
    assert_eq!(report.solutions, 0);
    let text = std::fs::read_to_string(&name).expect("output");
    assert!(text.starts_with("% program"));
    assert!(text.lines().all(|line| line.starts_with('%')), "{text}");
}

#[test]
fn an_empty_cut_or_wrong_file_is_named_and_no_file_is_made() {
    at_root();
    let temp = Temp::new("broken");
    let empty = temp.name("empty.obs");
    std::fs::write(&empty, "").expect("empty file");
    let cut = temp.name("cut.obs");
    let whole = std::fs::read(GPS[0]).expect("rover file");
    // Ends inside the header.
    std::fs::write(&cut, &whole[..200]).expect("cut file");
    let all = (PostSpan::default(), output());
    for bad in [&empty, &cut] {
        let mut inputs = gps_lists();
        inputs.rover = vec![bad.clone()];
        match failure(&temp, &inputs, &all.0, &all.1) {
            PostError::Read { name, .. } => assert_eq!(&name, bad),
            other => panic!("{other}"),
        }
    }
    let sorted = PostFiles::from_arguments(std::slice::from_ref(&empty));
    assert!(matches!(sorted, Err(PostError::FileKind { name }) if name == empty));
    let mut inputs = gps_lists();
    inputs.navigation = inputs.base.clone();
    let error = failure(&temp, &inputs, &all.0, &all.1);
    assert!(matches!(error, PostError::FileKind { name } if name == GPS[1]));
    let reversed = span(Some(time(0.0, 20.0, 0.0)), Some(time(0.0, 10.0, 0.0)), 30.0);
    let error = failure(&temp, &gps_lists(), &reversed, &all.1);
    assert!(matches!(error, PostError::NoRoverData), "{error}");
}

#[test]
fn a_stop_of_a_run_with_a_status_file_keeps_both_files_up_to_that_epoch() {
    at_root();
    let temp = Temp::new("stop-status");
    let name = temp.name("out.pos");
    let (options, conf) = options("rtk_gps_ar_gap.conf");
    let mut output = output();
    output.status = Some(StatusLevel::Residual);
    let mut seen = 0;
    let report = run_to_files(
        &files(&GPS),
        &span(None, None, 330.0),
        &BasePosition::Given(base_position(&conf)),
        &output,
        &name,
        &mut |_, _| Ok(options.clone()),
        &mut |_| {
            seen += 1;
            if seen == 2 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        },
    )
    .expect("run");
    assert!(report.stopped);
    assert_eq!(report.solutions, 2);
    // The first two solution lines of C, and its status lines of the first two times.
    let c = read_stable_or_original_text("rtk_gps_ar_gap.pos");
    let kept = header_of(&c).len() + 2;
    let expected: String = c.split_inclusive('\n').take(kept).collect();
    let text = std::fs::read_to_string(&name).expect("output");
    assert_file("stop-status", &text, &expected);
    let c = read_reference_text("rtk_gps_ar_gap.pos.stat");
    let mut times = Vec::new();
    let expected: String = c
        .split_inclusive('\n')
        .take_while(|line| {
            let time = line.split(',').nth(2);
            if !times.contains(&time) {
                times.push(time);
            }
            times.len() <= 2
        })
        .collect();
    let status = std::fs::read_to_string(format!("{name}.stat")).expect("status file");
    if WHOLE_C_TEXT_RULE {
        assert_eq!(status, expected);
    } else {
        assert_eq!(status_keys(&status), status_keys(&expected));
    }
}

/// The line `ref pos` of the position of a report.
fn ref_line(position: EcefPosition) -> String {
    let [latitude, longitude, height] = ecef_to_geodetic(&position).into_array();
    format!(
        "% ref pos   :{:14.9} {:14.9} {height:10.4}",
        latitude.to_degrees(),
        longitude.to_degrees()
    )
}

/// The runs that take the base position from the data give the whole C files.
#[test]
fn the_base_position_comes_from_the_header_a_station_file_or_the_mean() {
    let swapped = [MULTI[1], MULTI[0], MULTI[2]];
    let runs = [
        ("base_file", GPS),
        ("base_prefix", MULTI),
        ("base_sinex", MULTI),
        ("base_single", GPS),
        ("base_header", swapped),
    ];
    for (name, inputs) in runs {
        let conf = format!("post_{name}.conf");
        let step = span(None, None, 900.0);
        let (report, text) = run(name, &inputs, &conf, &step, &output());
        let c = read_stable_or_original_text(&format!("post_{name}.pos"));
        assert_file(name, &text, &c);
        // The position of the report is the one of the line of the C file.
        let position = report.base_position.expect("a base position");
        let line = c.lines().find(|line| line.starts_with("% ref pos"));
        assert_eq!(Some(ref_line(position).as_str()), line, "{name}");
    }
}

/// The base file without marker name gives the position of the station of its file name.
#[test]
fn a_base_file_without_a_marker_name_is_named_by_its_file() {
    at_root();
    let temp = Temp::new("marker");
    let base = temp.name("30400920.05o");
    let text = std::fs::read_to_string(GPS[1]).expect("base file");
    let blank = format!("{:60}MARKER NAME", "");
    let changed = text.replacen(&format!("{:60}MARKER NAME", "3040"), &blank, 1);
    assert_ne!(changed, text);
    std::fs::write(&base, changed).expect("copy");
    let inputs = [GPS[0], base.as_str(), GPS[2]];
    let step = span(None, None, 900.0);
    let (_, text) = run("unmarked", &inputs, "post_base_file.conf", &step, &output());
    let c = read_stable_or_original_text("post_base_file.pos");
    let ref_pos = |text: &str| {
        let line = text.lines().find(|line| line.starts_with("% ref pos"));
        line.map(str::to_string)
    };
    assert_eq!(ref_pos(&text), ref_pos(&c));
    assert_lines("unmarked", &text, &c);
}

/// Only the epochs at whole seconds count for the mean.
#[test]
fn the_mean_position_leaves_out_epochs_between_whole_seconds() {
    at_root();
    let data = read_data(&files(&GPS), &PostSpan::default()).expect("data");
    let (options, _) = options("post_base_single.conf");
    let PostMethod::Relative(rtk) = &options.method else {
        panic!("a relative run")
    };
    let spp = rtk.single_point_options();
    let mean = mean_position(&data.base, &data.navigation, &spp).expect("a mean");
    let mut doubled = Vec::new();
    for epoch in &data.base {
        let mut later = epoch.clone();
        later.time = later.time + 0.5;
        doubled.extend([epoch.clone(), later]);
    }
    let again = mean_position(&doubled, &data.navigation, &spp).expect("a mean");
    let bits = |position: EcefPosition| position.into_array().map(f64::to_bits);
    assert_eq!(bits(mean), bits(again));
}

/// The mode `fixed` with a rover position from the data: the mean of its single point
/// solutions, a station file and the header of its observation file.
#[test]
fn a_rover_position_from_the_data_gives_the_files_of_c() {
    at_root();
    let temp = Temp::new("rover-files");
    for (name, inputs) in [
        ("rover_single", GPS),
        ("rover_sinex", MULTI),
        ("rover_header", MULTI),
    ] {
        let (options, conf) = options(&format!("post_{name}.conf"));
        let rover = rover_source(&conf);
        let files = files(&inputs);
        let out = temp.name(&format!("{name}.pos"));
        run_to_files(
            &files,
            &span(None, None, 900.0),
            &source(&conf),
            &output(),
            &out,
            &mut |data, _| {
                let mut options = options.clone();
                let PostMethod::Relative(rtk) = &mut options.method else {
                    panic!("a relative run")
                };
                rtk.rover_position = Some(rover_position(&rover, &files, data, rtk)?);
                Ok(options)
            },
            &mut |_| ControlFlow::Continue(()),
        )
        .expect("run");
        let text = std::fs::read_to_string(&out).expect("output file");
        let c = read_stable_or_original_text(&format!("post_{name}.pos"));
        let file = format!("post_{name}.pos");
        if WHOLE_C_TEXT_RULE && ZERO_SIGN_FILES.contains(&file.as_str()) {
            assert_zero_sign_text(name, &text, &c);
        } else {
            assert_file(name, &text, &c);
        }
    }
}

/// A rover position of the mode `fixed` that cannot be found stops the run before any
/// output, with an error that names the rover.
#[test]
fn a_run_without_a_rover_position_names_why_and_makes_no_file() {
    at_root();
    let temp = Temp::new("rover-position");
    let name = temp.name("out.pos");
    std::fs::write(&name, "old").expect("old output");
    let other = temp.name("other.pos");
    std::fs::write(&other, "1 2 3 OTHER\n").expect("station file");
    let bare = temp.name("bare.05o");
    let text = std::fs::read_to_string(GPS[0]).expect("rover file");
    let lines: Vec<&str> = text
        .split_inclusive('\n')
        .filter(|line| !line.contains("APPROX POSITION XYZ"))
        .collect();
    std::fs::write(&bare, lines.concat()).expect("copy");
    let (options, conf) = options("post_base_llh.conf");
    let PostMethod::Relative(mut rtk) = options.method.clone() else {
        panic!("a relative run")
    };
    rtk.mode = RtkMode::Fixed;
    let refused = |rover: &str, source: BasePosition, rtk: &RtkOptions| {
        let before = folder(&temp);
        let inputs = files(&[rover, GPS[1], GPS[2]]);
        let error = run_to_files(
            &inputs,
            &PostSpan::default(),
            &BasePosition::Given(base_position(&conf)),
            &output(),
            &name,
            &mut |data, _| {
                let mut rtk = rtk.clone();
                rtk.rover_position = Some(rover_position(&source, &inputs, data, &rtk)?);
                Ok(PostOptions::relative(rtk))
            },
            &mut |_| panic!("no epoch is solved"),
        )
        .expect_err("a run that fails");
        assert_eq!(folder(&temp), before, "{error}");
        error.to_string()
    };
    let text = refused(&bare, BasePosition::Header, &rtk);
    assert_eq!(text, format!("{bare}: no position in the header"));
    let text = refused(GPS[0], BasePosition::StationFile(other.clone()), &rtk);
    assert_eq!(text, format!("no position of 0759 in {other}"));
    let mut high = (*rtk).clone();
    high.elevation_mask = 89.0_f64.to_radians();
    let text = refused(GPS[0], BasePosition::MeanOfSinglePoints, &high);
    let expected = "no rover position: no single point solution of the rover";
    assert_eq!(text, expected);
}

/// The header and the mean of the single point solutions give the rover its own position,
/// not that of the base; a given position comes back as it is. The run `rover_sinex` checks
/// the station file.
#[test]
fn the_rover_position_comes_from_the_data_of_the_rover() {
    at_root();
    let inputs = files(&MULTI);
    let data = read_data(&inputs, &PostSpan::default()).expect("data");
    let rtk = RtkOptions::default();
    let position =
        |source: &BasePosition| rover_position(source, &inputs, &data, &rtk).expect("a position");
    let header = data.rover_station.position.expect("a header position");
    assert_eq!(position(&BasePosition::Header), header);
    assert_ne!(Some(header), data.base_station.position);
    let mean = mean_position(&data.rover, &data.navigation, &rtk.single_point_options());
    assert_eq!(Some(position(&BasePosition::MeanOfSinglePoints)), mean);
    assert_eq!(position(&BasePosition::Given(header)), header);
}

/// A base position that cannot be found stops the run before any output, with an error that
/// names what is missing.
#[test]
fn a_run_without_a_base_position_names_why_and_makes_no_file() {
    at_root();
    let temp = Temp::new("position");
    let name = temp.name("out.pos");
    std::fs::write(&name, "old").expect("old output");
    let other = temp.name("other.pos");
    std::fs::write(&other, "1 2 3 OTHER\n").expect("station file");
    let bare = temp.name("bare.05o");
    let text = std::fs::read_to_string(GPS[1]).expect("base file");
    let lines: Vec<&str> = text
        .split_inclusive('\n')
        .filter(|line| !line.contains("APPROX POSITION XYZ"))
        .collect();
    std::fs::write(&bare, lines.concat()).expect("copy");
    let (mut options, _) = options("post_base_llh.conf");
    let none = temp.name("none.pos");
    let refused = |base: &str, source: BasePosition, options: &PostOptions| {
        let before = folder(&temp);
        let error = run_to_files(
            &files(&[GPS[0], base, GPS[2]]),
            &PostSpan::default(),
            &source,
            &output(),
            &name,
            &mut |_, _| Ok(options.clone()),
            &mut |_| panic!("no epoch is solved"),
        )
        .expect_err("a run that fails");
        assert_eq!(folder(&temp), before, "{error}");
        error.to_string()
    };
    let station = BasePosition::StationFile(other.clone());
    let text = refused(GPS[1], station, &options);
    assert_eq!(text, format!("no position of 3040 in {other}"));
    let text = refused(&bare, BasePosition::Header, &options);
    assert_eq!(text, format!("{bare}: no position in the header"));
    let text = refused(GPS[1], BasePosition::StationFile(none.clone()), &options);
    assert!(text.starts_with(&format!("cannot open {none}: ")), "{text}");
    let PostMethod::Relative(rtk) = &mut options.method else {
        panic!("a relative run")
    };
    rtk.elevation_mask = 89.0_f64.to_radians();
    let text = refused(GPS[1], BasePosition::MeanOfSinglePoints, &options);
    let expected = "no base position: no single point solution of the base";
    assert_eq!(text, expected);
}

/// An output that names an input is refused, also the station file that gave the base
/// position and is not in the protected files.
#[test]
fn an_output_that_names_the_navigation_or_station_file_is_refused() {
    at_root();
    let temp = Temp::new("station-alias");
    let navigation = temp.name("brdc.nav");
    std::fs::copy(GPS[2], &navigation).expect("copy");
    let station = temp.name("stations.pos");
    std::fs::copy("testdata/station/stations.pos", &station).expect("copy");
    let inputs = files(&[GPS[0], GPS[1], &navigation]);
    assert!(inputs.protected.is_empty());
    let (options, _) = options("post_base_file.conf");
    for name in [&navigation, &station] {
        let before = folder(&temp);
        let error = run_to_files(
            &inputs,
            &PostSpan::default(),
            &BasePosition::StationFile(station.clone()),
            &output(),
            name,
            &mut |_, _| Ok(options.clone()),
            &mut |_| panic!("no epoch is solved"),
        )
        .expect_err("a run that fails");
        assert!(matches!(error, PostError::Output { .. }), "{error}");
        assert_eq!(folder(&temp), before);
    }
}

/// A base file that covers a part of the rover file gives the whole C files, with the age
/// of each line. A span with no base epoch is an error.
#[test]
fn a_base_file_of_a_part_of_the_time_gives_the_files_of_c() {
    let inputs = [GPS[0], "testdata/rinex/3040_part_0920.05o", GPS[2]];
    let all = PostSpan::default();
    let runs = [
        ("post_base_llh.conf", "post_part_near.pos", 5),
        ("rtk_gps_intp.conf", "post_part_intp.pos", 6),
    ];
    for (conf, expected, lines) in runs {
        let (report, text) = run("part", &inputs, conf, &all, &output());
        assert_file(expected, &text, &read_stable_or_original_text(expected));
        assert_eq!((report.rover_epochs, report.solutions), (120, lines));
    }
    at_root();
    let temp = Temp::new("no-part");
    let early = span(None, Some(time(0.0, 8.0, 0.0)), 0.0);
    let error = failure(&temp, &files(&inputs), &early, &output());
    assert!(matches!(error, PostError::NoBaseData), "{error}");
}

/// A rover file cut before the last satellite of an epoch gives the lines of the epochs
/// before it.
#[test]
fn a_cut_rover_file_gives_the_lines_of_the_whole_epochs() {
    at_root();
    let temp = Temp::new("cut");
    let cut = |source: &str, name: &str, lines: usize| {
        let text = std::fs::read_to_string(source).expect("rover file");
        let part: String = text.split_inclusive('\n').take(lines).collect();
        std::fs::write(temp.name(name), part).expect("copy");
        temp.name(name)
    };
    let gps = cut(GPS[0], "cut.05o", 247);
    let step = span(None, None, 150.0);
    let inputs = [gps.as_str(), GPS[1], GPS[2]];
    let (report, text) = run("cut-gps", &inputs, "post_base_llh.conf", &step, &output());
    let c = read_stable_or_original_text("post_end.pos");
    assert_lines("cut gps", &text, &c);
    assert_eq!((report.rover_epochs, report.solutions), (5, 5));
    let multi = cut(MULTI[0], "cut.rnx", 4_872);
    let name = temp.name("multi.pos");
    let (options, _) = options("post_base_prefix.conf");
    let report = run_to_files(
        &files(&[&multi, MULTI[1], MULTI[2]]),
        &span(None, None, 900.0),
        &BasePosition::Given(geodetic_position(PREFIX_BASE)),
        &output(),
        &name,
        &mut |_, _| Ok(options.clone()),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("run");
    let text = std::fs::read_to_string(&name).expect("output");
    let c = read_stable_or_original_text("post_base_prefix.pos");
    let c_lines: Vec<&str> = c.split_inclusive('\n').collect();
    let first_three = c_lines[..c_lines.len() - 1].concat();
    if WHOLE_C_TEXT_RULE {
        assert_eq!(
            rtk_harness::pos_solution_text_lines(&text),
            rtk_harness::pos_solution_text_lines(&first_three)
        );
    }
    assert_lines("cut multi", &text, &first_three);
    assert_eq!((report.rover_epochs, report.solutions), (3, 3));
}

/// A writer that takes every byte and cannot flush them.
struct NoFlush;

impl std::io::Write for NoFlush {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        Ok(buffer.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Err(std::io::Error::other("the disk is gone"))
    }
}

#[test]
fn a_failed_flush_and_an_empty_output_name_are_errors() {
    at_root();
    let (options, conf) = options("post_base_llh.conf");
    let base = BasePosition::Given(base_position(&conf));
    let error = run_to_writer(
        &files(&GPS),
        &PostSpan::default(),
        &base,
        &output(),
        &mut NoFlush,
        &mut |_, _| Ok(options.clone()),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect_err("no flush");
    let text = error.to_string();
    assert!(text.starts_with("cannot write to the writer: "), "{text}");
    let source = std::error::Error::source(&error).expect("a source");
    assert!(source.to_string().contains("the disk is gone"), "{source}");

    let error = run_to_files(
        &files(&GPS),
        &PostSpan::default(),
        &base,
        &output(),
        "",
        &mut |_, _| panic!("no file is read"),
        &mut |_| panic!("no epoch is solved"),
    )
    .expect_err("an empty name");
    assert_eq!(error.to_string(), "no output name");
}

/// Rover with time marks (made up) and navigation file of one recording.
const MARKED: [&str; 3] = [
    "testdata/reference/ubx_20080526_tm2_304.obs",
    "testdata/reference/ubx_20080526_304.obs",
    "testdata/reference/ubx_20080526_304.nav",
];

/// Time marks in the rover file of `MARKED`.
const MARKS: usize = 6;

/// A single point run of the marked rover into `name`; the observer stops the run after
/// `stop` epochs.
fn marked_run(name: &str, stop: Option<usize>) -> Result<PostReport, PostError> {
    at_root();
    let [rover, _, navigation] = MARKED;
    let mut seen = 0;
    run_to_files(
        &files(&[rover, navigation]),
        &PostSpan::default(),
        &BasePosition::Header,
        &output(),
        name,
        &mut |_, _| Ok(PostOptions::single(SppOptions::default())),
        &mut |_| {
            seen += 1;
            if stop == Some(seen) {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        },
    )
}

/// The lines of an events file that are not of the header.
fn event_lines(name: &str) -> Vec<String> {
    let text = std::fs::read_to_string(name).expect("events file");
    text.lines()
        .filter(|line| !line.starts_with('%'))
        .map(String::from)
        .collect()
}

/// The first pair of names is that of a stored run of the C program; the others follow from
/// the rule that only the file name is cut.
#[test]
fn the_events_file_is_named_after_the_file_name_of_the_output() {
    for (index, (output, events)) in [
        ("post_mark_comb.pos", "post_mark_comb_events.pos"),
        ("folder.1/res", "folder.1/res_events.pos"),
        ("a.b.pos", "a.b_events.pos"),
        (".res", ".res_events.pos"),
        ("res.", "res_events.pos"),
    ]
    .into_iter()
    .enumerate()
    {
        let temp = Temp::new(&format!("events-name-{index}"));
        let [name, events] = [output, events].map(|file| temp.name(file));
        let report = marked_run(&name, None).expect("run");
        assert_eq!(report.files, [name.clone(), events.clone()], "{output}");
        assert_eq!(report.marks, MARKS);
        assert_eq!(report.earlier_events_file, None);
        assert_eq!(event_lines(&events).len(), MARKS, "{output}");
        let pos = std::fs::read_to_string(&name).expect("output");
        let marks = std::fs::read_to_string(&events).expect("events");
        assert_eq!(header_of(&marks), header_of(&pos), "{output}");
    }
}

#[test]
fn a_run_without_marks_leaves_an_earlier_events_file() {
    at_root();
    let temp = Temp::new("events-earlier");
    let [name, events] = ["out.pos", "out_events.pos"].map(|file| temp.name(file));
    let run = || {
        let (options, conf) = options("post_base_llh.conf");
        run_to_files(
            &files(&GPS),
            &span(None, None, 900.0),
            &BasePosition::Given(base_position(&conf)),
            &output(),
            &name,
            &mut |_, _| Ok(options.clone()),
            &mut |_| ControlFlow::Continue(()),
        )
        .expect("run")
    };
    let report = run();
    assert_eq!((report.marks, report.earlier_events_file), (0, None));
    assert_eq!(folder(&temp).len(), 1);
    std::fs::write(&events, "old").expect("an earlier events file");
    let report = run();
    assert_eq!(report.earlier_events_file.as_deref(), Some(events.as_str()));
    assert_eq!(report.files, std::slice::from_ref(&name));
    assert_eq!(std::fs::read_to_string(&events).expect("events"), "old");
}

#[test]
fn a_stopped_run_keeps_the_marks_of_the_solved_epochs() {
    let temp = Temp::new("events-stop");
    let [name, events] = ["out.pos", "out_events.pos"].map(|file| temp.name(file));
    let report = marked_run(&name, Some(5)).expect("run");
    assert!(report.stopped);
    assert_eq!(report.marks, 1);
    let lines = event_lines(&events);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with("1481 107967.300 "), "{lines:?}");

    // A combined run that is stopped has no solution and no mark.
    let (mut options, conf) = options("post_base_llh.conf");
    options.direction = Direction::Combined;
    let mut seen = 0;
    let report = run_to_files(
        &files(&MARKED),
        &PostSpan::default(),
        &BasePosition::Given(base_position(&conf)),
        &output(),
        &name,
        &mut |_, _| Ok(options.clone()),
        &mut |_| {
            seen += 1;
            if seen == 30 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        },
    )
    .expect("run");
    assert_eq!((report.stopped, report.marks), (true, 0));
    assert_eq!(event_lines(&events), Vec::<String>::new());
    let text = std::fs::read_to_string(&events).expect("events");
    assert!(text.starts_with("% program"));
}

#[test]
fn a_writer_gets_the_count_of_marks_and_no_events_file() {
    at_root();
    let [rover, _, navigation] = MARKED;
    let mut out = Vec::new();
    let report = run_to_writer(
        &files(&[rover, navigation]),
        &PostSpan::default(),
        &BasePosition::Header,
        &output(),
        &mut out,
        &mut |_, _| Ok(PostOptions::single(SppOptions::default())),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("run");
    assert_eq!((report.marks, report.earlier_events_file), (MARKS, None));
    assert!(report.files.is_empty());
    let text = String::from_utf8(out).expect("text");
    assert!(!text.contains("Time mark"), "{text}");
}

#[test]
fn an_events_file_that_would_be_another_file_of_the_run_is_refused() {
    let temp = Temp::new("events-alias");
    let [name, events] = ["out.pos", "out_events.pos"].map(|file| temp.name(file));
    // A folder has the name: no file of the run is made.
    std::fs::create_dir(&events).expect("folder");
    let before = folder(&temp);
    match marked_run(&name, None).expect_err("a folder") {
        PostError::Output { name, .. } => assert_eq!(name, events),
        other => panic!("{other}"),
    }
    assert_eq!(folder(&temp), before);
    std::fs::remove_dir(&events).expect("remove");
    // The events file and the status file are one file.
    #[cfg(unix)]
    {
        at_root();
        let status_name = format!("{name}.stat");
        std::fs::write(&events, "old").expect("old");
        std::fs::hard_link(&events, &status_name).expect("link");
        let before = folder(&temp);
        let mut status = output();
        status.status = Some(StatusLevel::State);
        let [rover, _, navigation] = MARKED;
        let error = run_to_files(
            &files(&[rover, navigation]),
            &PostSpan::default(),
            &BasePosition::Header,
            &status,
            &name,
            &mut |_, _| Ok(PostOptions::single(SppOptions::default())),
            &mut |_| panic!("no epoch is solved"),
        )
        .expect_err("one file twice");
        match error {
            PostError::Output { name, .. } => assert_eq!(name, events),
            other => panic!("{other}"),
        }
        assert_eq!(folder(&temp), before);
    }
}

/// The system gives a write error for every write to `/dev/full`.
#[cfg(target_os = "linux")]
#[test]
fn a_write_error_names_the_events_file() {
    let temp = Temp::new("events-full");
    let [name, events] = ["out.pos", "out_events.pos"].map(|file| temp.name(file));
    std::os::unix::fs::symlink("/dev/full", &events).expect("link");
    let error = marked_run(&name, None).expect_err("a full device");
    let named = matches!(&error, PostError::Write { name: Some(name), .. } if *name == events);
    assert!(named, "{error}");
}

#[cfg(unix)]
#[test]
fn an_output_that_is_a_device_gets_no_events_file() {
    let temp = Temp::new("events-device");
    let link = temp.name("link.pos");
    std::os::unix::fs::symlink("/dev/null", &link).expect("link");
    for name in ["/dev/null", link.as_str()] {
        let report = marked_run(name, None).expect("run");
        assert_eq!(report.files, [name], "{name}");
        assert_eq!((report.marks, report.earlier_events_file), (MARKS, None));
    }
    assert_eq!(std::fs::read_dir(&temp.0).expect("folder").count(), 1);
}
