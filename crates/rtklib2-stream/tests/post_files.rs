//! Runs over files (`rtklib2_stream::post_files`) against the files of the C program.
//!
//! Source of every expected file: the C program `rnx2rtkp` built from the reference commit,
//! run as `testdata/reference/commands.txt` says (sections 42, 38 and 49). The option files
//! of those runs give the options of the port.
//!
//! In a release build on macOS ARM64 a file must equal the C file byte for byte. In every
//! other build the header must be equal and every solution line within the bounds of the
//! other RTK tests.

#[path = "../../rtklib2-formats/tests/common/mod.rs"]
mod common;
#[path = "../../rtklib2-formats/tests/rtk_harness/mod.rs"]
mod rtk_harness;

use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::Once;

use rtklib2_core::coord::{EcefPosition, Geodetic, geodetic_to_ecef};
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::post::{Direction, PostOptions};
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_stream::post_files::{
    BasePosition, PostFiles, PostOutput, PostReport, PostSpan, run_to_files,
};

use common::{
    BASE_LINE_DEVIATION_BOUND, DEVIATION_BOUND, Largest, POSITION_BOUND, assert_pos_values,
    conf_entries, conf_value, parse_pos_lines, read_reference_text, read_stable_or_original_text,
    testdata,
};
use rtk_harness::{
    RtkRun, WHOLE_C_TEXT_RULE, navsys_systems, pair_options, solution_from_pos_line,
};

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
    let run = RtkRun {
        systems: navsys_systems(mask),
        conf: conf.clone(),
        rover: Vec::new(),
        base: Vec::new(),
        nav: Navigation::new(Vec::new(), None),
        base_position: EcefPosition::from_raw([0.0; 3]),
        pairs: Vec::new(),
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
        &BasePosition::Given(base_position(&conf)),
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

/// The solution lines of `port` against those of `c`, within the bounds.
fn assert_lines(context: &str, port: &str, c: &str) {
    let (port, c) = (parse_pos_lines(port), parse_pos_lines(c));
    assert_eq!(port.len(), c.len(), "{context}: solution lines");
    let mut largest = Largest::default();
    for (index, (port, c)) in port.iter().zip(&c).enumerate() {
        let deviation = if c.q == 1 {
            BASE_LINE_DEVIATION_BOUND
        } else {
            DEVIATION_BOUND
        };
        let port = solution_from_pos_line(port);
        assert_pos_values(
            context,
            index,
            &port,
            c,
            &mut largest,
            POSITION_BOUND,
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
