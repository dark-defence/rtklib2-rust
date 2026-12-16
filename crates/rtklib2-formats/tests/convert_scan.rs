//! Tests of pass 1 and pass 2 of the converter (`rtklib2_formats::convert::scan` and
//! `rtklib2_formats::convert::write`).
//!
//! Source of expected values: the files that the C program `convbin` wrote for the public
//! UBX log, runs u1 to u9 (`testdata/reference/ubx_20080526_*`; u9 is on the log from its
//! byte 893; the commands and the status lines with the counts are in section 19 of
//! `testdata/reference/commands.txt`). The tests give the library the options of each
//! run. Pass 1 gives headers, and they are compared with the stored ones; pass 2 writes
//! whole files and the SBAS message log, and they are compared with the stored ones. The
//! unit tests of the single rules are in `src/convert/screen.rs`,
//! `src/convert/options.rs`, `src/convert/write.rs`, `src/convert/sbas.rs`,
//! `src/navmsg/sbas.rs` (the log line), `src/ubx/decoder.rs` (the time of early messages)
//! and `src/ubx/rawx.rs`; they are no check against C output.
//!
//! The local tests read the files of every local data set and print only status lines
//! with fixed class texts. Their asserts have fixed texts; they compare headers with
//! `header_difference`, which gives a line number and a fixed text, never a line of a
//! file.

mod common;
mod convbin;
mod local_record;

use std::path::Path;

use convbin::{
    ALL_SYSTEMS, APPROX_POSITION_LABEL, END_LABEL, FileInput, LABEL_AT, assert_c_header,
    header_difference, nav_file_difference, obs_file_difference, stored_text,
};
use local_record::{
    Checked, LocalSet, RECORD_SYSTEM_ORDER, premise, rinex2_gnav_relative, rinex2_nav_relative,
    rinex2_obs_relative, rinex3_nav_combined_relative, rinex3_nav_no_sbas_relative,
    rinex3_nav_relative, rinex3_obs_combined_relative, rinex3_obs_no_sbas_relative,
    rinex3_obs_relative, rinex305_nav_relative, run_sets, ubx_log_relative,
};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;
use rtklib2_formats::convert::obstypes::{ObsKinds, SignalMask};
use rtklib2_formats::convert::options::{
    ConvertInput, ConvertOptions, HeaderFields, InputFormat, add_comment,
};
use rtklib2_formats::convert::scan::{ScanResult, scan};
use rtklib2_formats::convert::write::{RinexOutputs, WriteCounts, write_rinex};
use rtklib2_formats::rinex::{NavFileKind, write_nav_header, write_obs_header};

/// The path text of the input of the C runs, as the header comment `log:` has it.
const LOG_NAME: &str = "testdata/raw/ubx_20080526.ubx";

/// The program text of the stored C files (`PRGNAME`, `VER_RTKLIB`, `PATCH_LEVEL`).
const PROGRAM: &str = "CONVBIN EX 2.5.1";

/// The public log as the input of the C runs.
fn public_log() -> FileInput {
    FileInput {
        name: LOG_NAME.to_string(),
        path: common::testdata("raw/ubx_20080526.ubx"),
    }
}

/// A time of the log, GPS time (`-ts` and `-te` are read as GPS time).
fn at(hour: f64, minute: f64, second: f64) -> Time {
    Time::from_calendar([2008.0, 5.0, 26.0, hour, minute, second]).unwrap()
}

/// The options of every run: `-od -os -oi`, the program text of `convbin`.
fn run_options(version: u16) -> ConvertOptions {
    let mut options = ConvertOptions::default();
    options.version = version;
    options.program = PROGRAM.to_string();
    options.kinds = ObsKinds::new(true, true, true, true);
    options.ionosphere = true;
    options
}

/// u3: the options of the run line, `-hc` through `add_comment` as `convbin` does it.
fn u3_options() -> ConvertOptions {
    let mut options = run_options(304);
    options.start = Some(at(5.0, 59.0, 30.0));
    options.end = Some(at(6.0, 3.0, 20.0));
    options.interval = Some(2.0);
    options.sort_satellites = true;
    add_comment(&mut options.header.comments, "RTKLIB2_TEST");
    let fields = &mut options.header;
    fields.marker_name = "MARKER".to_string();
    fields.marker_number = "0001".to_string();
    fields.marker_type = "GEODETIC".to_string();
    fields.observer = "OBSERVER".to_string();
    fields.agency = "AGENCY".to_string();
    fields.receiver = [
        "0001".to_string(),
        "RECEIVER".to_string(),
        "1.0".to_string(),
    ];
    fields.antenna = ["0001".to_string(), "ANTENNA".to_string()];
    fields.approx_position = Some([1000.0, 2000.0, 3000.0]);
    fields.antenna_delta = [0.1, 0.2, 0.3];
    options.excluded = vec![Satellite::new(System::Gps, 5).unwrap()];
    options
}

/// u4: `-v 3.03 -ts 2008/05/26 06:00:00 -span 0.05 -tt 0.01 -y S`, with the end time of
/// `app/consapp/convbin/convbin.c:603-605`: `ts + span*3600 - 1e-3`.
fn u4_options() -> ConvertOptions {
    let mut options = run_options(303);
    options.kinds = ObsKinds::new(true, true, false, false);
    options.ionosphere = false;
    let start = at(6.0, 0.0, 0.0);
    options.start = Some(start);
    options.end = Some(start + (0.05 * 3600.0 - 1e-3));
    options.tolerance = 0.01;
    options.systems = ALL_SYSTEMS
        .into_iter()
        .filter(|system| *system != System::Sbas)
        .collect();
    options
}

/// The header texts of a scan: the observation header, then the navigation header.
fn header_texts(result: &ScanResult) -> (String, String) {
    let mut obs = String::new();
    write_obs_header(&mut obs, &result.obs_header).expect("observation header");
    let mut nav = String::new();
    write_nav_header(&mut nav, &result.nav_header(NavFileKind::Mixed)).expect("nav header");
    (obs, nav)
}

/// Check against C: the headers that pass 1 gives equal the headers of the 8 stored
/// files of `convbin` for the public log, up to `END OF HEADER` and without the run date.
/// u1 is 3.04 and u2 is 2.11 with `-od -os -oi`; u3 has the time window, the interval,
/// the excluded satellite and the header texts of the run line; u4 is 3.03 without SBAS
/// with a tolerance of 0.01. The line `APPROX POSITION XYZ` of u1, u2 and u4 comes from a
/// single point solution of the data, so it is exact only on the host of the stored
/// output (see `assert_c_header`).
#[test]
fn public_headers_equal_c() {
    let log = public_log();
    let inputs: [&dyn ConvertInput; 1] = [&log];
    let runs = [
        ("u1", run_options(304), "ubx_20080526_304"),
        ("u2", run_options(211), "ubx_20080526_211"),
        ("u3", u3_options(), "ubx_20080526_u3"),
        ("u4", u4_options(), "ubx_20080526_u4"),
    ];
    for (run, options, stem) in runs {
        let result = scan(&inputs, InputFormat::Ubx, &options).expect("scan");
        let (obs, nav) = header_texts(&result);
        assert_c_header(
            &format!("{run} obs"),
            &obs,
            &stored_text(&format!("{stem}.obs")),
        );
        assert_c_header(
            &format!("{run} nav"),
            &nav,
            &stored_text(&format!("{stem}.nav")),
        );
    }
}

/// What pass 2 wrote for the public log.
struct Written {
    observation: String,
    /// The text of each navigation output, in the order of the kinds.
    navigation: Vec<String>,
    /// The text of the SBAS message log; `None` when no log was given.
    log: Option<String>,
    counts: WriteCounts,
}

/// Pass 1 and pass 2 for the public log, with one output for each navigation kind and the
/// SBAS message log when `with_log` is set.
fn written_files(options: &ConvertOptions, kinds: &[NavFileKind], with_log: bool) -> Written {
    let log = public_log();
    let inputs: [&dyn ConvertInput; 1] = [&log];
    let result = scan(&inputs, InputFormat::Ubx, options).expect("scan");
    let mut obs = Vec::new();
    let mut navs: Vec<Vec<u8>> = kinds.iter().map(|_| Vec::new()).collect();
    let mut sbas_log = Vec::new();
    let mut outputs = RinexOutputs::new();
    outputs.observation = Some(&mut obs);
    for (kind, nav) in kinds.iter().zip(navs.iter_mut()) {
        outputs.navigation.push((*kind, nav));
    }
    if with_log {
        outputs.sbas_log = Some(&mut sbas_log);
    }
    let counts = write_rinex(&inputs, &result, &mut outputs).expect("write");
    drop(outputs);
    let text = |bytes| String::from_utf8(bytes).expect("text");
    Written {
        observation: text(obs),
        navigation: navs.into_iter().map(text).collect(),
        log: with_log.then(|| text(sbas_log)),
        counts,
    }
}

/// The line of a text, from 1, for a failure message of public data.
fn line_of(text: &str, number: usize) -> &str {
    number
        .checked_sub(1)
        .and_then(|index| text.split('\n').nth(index))
        .unwrap_or("")
}

/// u7: u4 with the SBAS satellite 129 excluded (`-x S29`; `satid2no` adds 100,
/// `src/rtkcmn.c:497`) and the SBAS message log (`-s`).
fn u7_options() -> ConvertOptions {
    let mut options = u4_options();
    options.excluded = vec![Satellite::new(System::Sbas, 129).unwrap()];
    options
}

/// One run of `convbin` on the public log, to compare with its stored C files.
struct PublicRun {
    name: &'static str,
    options: ConvertOptions,
    /// The stem of the stored observation file.
    observation: &'static str,
    /// The kind of each navigation output and its stored C file.
    navigation: Vec<(NavFileKind, &'static str)>,
    /// The stored C log; `None`: no log output.
    log: Option<&'static str>,
    /// `O=` of the status line.
    epochs: usize,
    /// The counts of the navigation outputs, in the order of `navigation`.
    records: Vec<usize>,
    /// `S=` of the status line.
    log_lines: usize,
}

/// Check against C: the whole observation, navigation and SBAS files and the SBAS message
/// log that pass 2 writes equal the stored files of the runs u1 to u8 of `convbin` for
/// the public log, run date left out (u5 and u8 are the log of u1 and the SBAS file of u1
/// with `-h`, u6 is u2 with the SBAS file, u7 is u4 with the log). The records of the
/// observation file are equal line by line on every target and its header goes by
/// `header_difference` (the line `APPROX POSITION XYZ` within a bound off the host of the
/// stored output or in a debug build); the numbers of the navigation files are within one
/// print step of C, and equal in a release build on the host of the stored output (see
/// `nav_file_difference`); the log is equal byte for byte. The counts are the ones of the
/// status lines of the runs (section 19 of `commands.txt`): `O=`, `N=` and `H=` for the
/// navigation outputs, `S=` for the log.
#[test]
fn public_files_equal_c() {
    let mixed = |file| (NavFileKind::Mixed, file);
    let sbas = |file| (NavFileKind::Sbas, file);
    let runs = [
        PublicRun {
            name: "u1",
            options: run_options(304),
            observation: "ubx_20080526_304.obs",
            navigation: vec![mixed("ubx_20080526_304.nav"), sbas("ubx_20080526_304.hnav")],
            log: Some("ubx_20080526.sbs"),
            epochs: 242,
            records: vec![22, 0],
            log_lines: 482,
        },
        PublicRun {
            name: "u2",
            options: run_options(211),
            observation: "ubx_20080526_211.obs",
            navigation: vec![mixed("ubx_20080526_211.nav"), sbas("ubx_20080526_211.hnav")],
            log: None,
            epochs: 242,
            records: vec![18, 4],
            log_lines: 0,
        },
        PublicRun {
            name: "u3",
            options: u3_options(),
            observation: "ubx_20080526_u3.obs",
            navigation: vec![mixed("ubx_20080526_u3.nav")],
            log: None,
            epochs: 115,
            records: vec![18],
            log_lines: 0,
        },
        PublicRun {
            name: "u4",
            options: u4_options(),
            observation: "ubx_20080526_u4.obs",
            navigation: vec![mixed("ubx_20080526_u4.nav")],
            log: None,
            epochs: 180,
            records: vec![18],
            log_lines: 0,
        },
        PublicRun {
            name: "u7",
            options: u7_options(),
            observation: "ubx_20080526_u4.obs",
            navigation: vec![mixed("ubx_20080526_u4.nav")],
            log: Some("ubx_20080526_u7.sbs"),
            epochs: 180,
            records: vec![18],
            log_lines: 180,
        },
    ];
    for run in runs {
        let name = run.name;
        let kinds: Vec<NavFileKind> = run.navigation.iter().map(|(kind, _)| *kind).collect();
        let written = written_files(&run.options, &kinds, run.log.is_some());
        let stored_obs = stored_text(run.observation);
        let obs = &written.observation;
        if let Some((line, what)) = obs_file_difference(obs, &stored_obs) {
            panic!(
                "{name} obs file: {what}, line {line}\nwritten: {}\nstored:  {}",
                line_of(obs, line),
                line_of(&stored_obs, line)
            );
        }
        for ((_, file), nav) in run.navigation.iter().zip(&written.navigation) {
            let c_nav = stored_text(file);
            if let Some((line, what)) = nav_file_difference(nav, &c_nav) {
                panic!(
                    "{name} {file}: {what}, line {line}\nwritten: {}\nC:       {}",
                    line_of(nav, line),
                    line_of(&c_nav, line)
                );
            }
        }
        if let (Some(file), Some(log)) = (run.log, &written.log) {
            let c_log = stored_text(file);
            if let Some(line) = (1..=log.lines().count().max(c_log.lines().count()))
                .find(|line| line_of(log, *line) != line_of(&c_log, *line))
            {
                panic!(
                    "{name} {file}: line {line}\nwritten: {}\nC:       {}",
                    line_of(log, line),
                    line_of(&c_log, line)
                );
            }
            assert_eq!(log.len(), c_log.len(), "{name} {file} length");
        }
        assert_eq!(
            written.counts.observation, run.epochs,
            "{name} observation count"
        );
        assert_eq!(
            written.counts.navigation, run.records,
            "{name} navigation count"
        );
        assert_eq!(
            written.counts.sbas_log, run.log_lines,
            "{name} SBAS log count"
        );
    }
}

/// The byte of the public log where the input of run u9 starts: the first SBAS RXM-SFRB
/// frame after the first RXM-RAW frame (`tail -c +893`, section 19 of `commands.txt`), so
/// that 2 SBAS messages come before the first epoch.
const U9_START: usize = 892;

/// An input over bytes in memory.
struct Bytes(Vec<u8>);

impl ConvertInput for Bytes {
    fn name(&self) -> &str {
        "cut.ubx"
    }

    fn open(&self) -> std::io::Result<Box<dyn std::io::Read + '_>> {
        Ok(Box::new(self.0.as_slice()))
    }
}

/// Check against C, run u9: SBAS messages before the first epoch, with a start time. C
/// gives them the time of the start minus 1 s (`src/convrnx.c:322`, `1325`, `1357`), and
/// the screen of `convsbs` drops them (`1204`), so the log holds 28 lines and no line of
/// the 2 early messages. Without the time given to the decoder at the file open the 2
/// messages take the time of the first epoch and the log holds 30 lines.
#[test]
fn public_sbas_messages_before_the_first_epoch_equal_c() {
    let bytes = std::fs::read(common::testdata("raw/ubx_20080526.ubx")).expect("the public log");
    let input = Bytes(bytes[U9_START..].to_vec());
    let inputs: [&dyn ConvertInput; 1] = [&input];
    let mut options = run_options(304);
    options.kinds = ObsKinds::new(true, true, false, false);
    options.ionosphere = false;
    options.start = Some(at(5.0, 59.0, 0.0));
    options.end = Some(at(5.0, 59.0, 40.0));
    let result = scan(&inputs, InputFormat::Ubx, &options).expect("scan");
    let (mut obs, mut log) = (Vec::new(), Vec::new());
    let mut outputs = RinexOutputs::new();
    outputs.observation = Some(&mut obs);
    outputs.sbas_log = Some(&mut log);
    let counts = write_rinex(&inputs, &result, &mut outputs).expect("write");
    drop(outputs);
    let log = String::from_utf8(log).expect("log text");
    let c_log = stored_text("ubx_20080526_u9.sbs");
    assert_eq!((counts.observation, counts.sbas_log), (14, 28));
    if let Some(line) = (1..=log.lines().count().max(c_log.lines().count()))
        .find(|line| line_of(&log, *line) != line_of(&c_log, *line))
    {
        panic!(
            "u9 log: line {line}\nwritten: {}\nC:       {}",
            line_of(&log, line),
            line_of(&c_log, line)
        );
    }
}

/// The defaults are the values that `convbin` has before it reads an argument
/// (`app/consapp/convbin/convbin.c:430-441`): RINEX 3.04, code and phase, the seven
/// systems, a tolerance of 0.005 s, six frequencies, a mask that allows every signal and
/// no header text. The type of the options is `#[non_exhaustive]`, so a program builds it
/// from the default as this test does.
#[test]
fn default_options_are_the_defaults_of_convbin() {
    let options = ConvertOptions::default();
    assert_eq!(options.version, 304);
    assert_eq!(options.systems, ALL_SYSTEMS);
    assert_eq!(options.kinds, ObsKinds::new(true, true, false, false));
    assert_eq!(options.tolerance, 0.005);
    assert_eq!(options.frequencies, 6);
    assert_eq!(options.mask, SignalMask::new());
    assert!(options.excluded.is_empty());
    assert!(!options.sort_satellites);
    assert_eq!(
        (options.start, options.end, options.interval),
        (None, None, None)
    );
    assert!(!options.ionosphere);
    assert!(options.receiver_options.is_empty());
    assert!(options.glonass_channels.is_empty());
    assert_eq!(options.header, HeaderFields::default());
    assert_eq!(options.header.approx_position, None);
    assert_eq!(options.header.antenna_delta, [0.0; 3]);
    assert!(options.header.comments.is_empty());
}

/// How a written file compares with its C file. It has no `Debug`.
#[derive(Clone, Copy, PartialEq)]
enum FileMatch {
    Equal,
    /// Equal once the header line `APPROX POSITION XYZ` is left out of both.
    ApproxOnly,
    /// The first difference, a fixed text of `difference_text`.
    Differs(&'static str),
    /// Pass 1 or pass 2 failed, or a C file cannot be read.
    StepFailed,
}

/// A comparison of a written text with a C text: the first difference or `None`
/// (`header_difference`, `obs_file_difference` and `nav_file_difference`).
type Compare = fn(&str, &str) -> Option<(usize, &'static str)>;

/// The text without the header line `APPROX POSITION XYZ`.
fn without_approx(text: &str) -> String {
    let mut in_header = true;
    let mut kept: Vec<&str> = Vec::new();
    for line in text.split('\n') {
        let label = line.get(LABEL_AT..).unwrap_or("");
        if in_header && label.starts_with(APPROX_POSITION_LABEL) {
            continue;
        }
        if label.starts_with(END_LABEL) {
            in_header = false;
        }
        kept.push(line);
    }
    kept.join("\n")
}

/// Compares `written` with `stored`. When they differ, the texts without the approximate
/// position line are compared again: equal gives `ApproxOnly`, else the first difference
/// of those texts is named.
fn file_match(written: &str, stored: &str, compare: Compare) -> FileMatch {
    if compare(written, stored).is_none() {
        return FileMatch::Equal;
    }
    let (written, stored) = (without_approx(written), without_approx(stored));
    match compare(&written, &stored) {
        None => FileMatch::ApproxOnly,
        Some((line, _)) => FileMatch::Differs(difference_text(&stored, line)),
    }
}

/// A fixed text for the first difference at `line` (from 1; 0 is the number of lines) of
/// the C text: the label of a header line, or the kind of a record line. It holds no text
/// of a file.
fn difference_text(c_text: &str, line: usize) -> &'static str {
    if line == 0 {
        return "differs in the number of lines";
    }
    let lines: Vec<&str> = c_text.split('\n').collect();
    let header_end = lines
        .iter()
        .position(|text| {
            text.get(LABEL_AT..)
                .is_some_and(|label| label.starts_with(END_LABEL))
        })
        .map(|index| index + 1);
    if header_end.is_some_and(|end| line <= end) {
        let label = lines[line - 1].get(LABEL_AT..).unwrap_or("");
        return if label.starts_with(APPROX_POSITION_LABEL) {
            "differs in the header line APPROX POSITION XYZ"
        } else if label.starts_with("TIME OF FIRST OBS") {
            "differs in the header line TIME OF FIRST OBS"
        } else if label.starts_with("TIME OF LAST OBS") {
            "differs in the header line TIME OF LAST OBS"
        } else {
            "differs in another header line"
        };
    }
    // A record line: the first line of its record is the nearest line that does not
    // start with a blank.
    let first = lines
        .iter()
        .take(line)
        .rev()
        .find(|text| !text.starts_with(' '))
        .and_then(|text| text.chars().next());
    match first {
        Some('>') => "differs in an epoch line",
        Some('G') => "differs in a line of system G",
        Some('R') => "differs in a line of system R",
        Some('E') => "differs in a line of system E",
        Some('S') => "differs in a line of system S",
        Some('J') => "differs in a line of system J",
        Some('C') => "differs in a line of system C",
        Some('I') => "differs in a line of system I",
        _ => "differs in another record line",
    }
}

/// What the approximate position lines of a set of files show.
#[derive(Clone, Copy, PartialEq)]
enum ApproxCase {
    /// No file differs only in the approximate position.
    None,
    /// The case of known difference KD-CS2 (`rtklib2_formats::convert::scan`): C uses an
    /// SBAS satellite for the position, the port does not, and the run without SBAS
    /// agrees.
    KnownDifference,
    /// A difference that KD-CS2 does not explain.
    Unexplained,
}

/// Classifies `files` (the run is without SBAS, how the file compares) of one data set
/// with `sbas_records` SBAS navigation records. KD-CS2 holds when every file that differs
/// only in the approximate position is of a run with SBAS, at least one file is of a run
/// without SBAS, every such file is equal and the set has SBAS records.
fn approx_case(files: &[(bool, FileMatch)], sbas_records: u64) -> ApproxCase {
    let only = |file: &&(bool, FileMatch)| file.1 == FileMatch::ApproxOnly;
    if !files.iter().any(|file| only(&file)) {
        return ApproxCase::None;
    }
    let all_with_sbas = files.iter().filter(only).all(|(without, _)| !*without);
    let without_sbas: Vec<_> = files.iter().filter(|(without, _)| *without).collect();
    let known = all_with_sbas
        && !without_sbas.is_empty()
        && without_sbas
            .iter()
            .all(|(_, matched)| *matched == FileMatch::Equal)
        && sbas_records > 0;
    if known {
        ApproxCase::KnownDifference
    } else {
        ApproxCase::Unexplained
    }
}

// Tests of the classifier of the local file comparisons. The texts are made up for the
// test of the test code: they follow the layout of a 3.04 file (label at `LABEL_AT`) and
// no run of the converter is involved.

/// A header line: `text` in the data columns and `label` at `LABEL_AT`.
fn labelled(text: &str, label: &str) -> String {
    format!("{text:<width$}{label}", width = LABEL_AT)
}

/// A made-up file: a header of 6 lines, an epoch line, a record of system G, a record of
/// system S with 4 lines, and a record of an unknown letter.
fn made_up_file(x: f64) -> String {
    let position = format!("{x:14.4}{:14.4}{:14.4}", 2000.0, 3000.0);
    [
        labelled("     3.04", "RINEX VERSION / TYPE"),
        labelled(&position, "APPROX POSITION XYZ"),
        labelled("  2008", "TIME OF FIRST OBS"),
        labelled("  2008", "TIME OF LAST OBS"),
        labelled("MARK", "MARKER NAME"),
        labelled("", "END OF HEADER"),
        "> 2008 05 26 06 00 00.0000000  0  1".to_string(),
        "G01  20000000.000".to_string(),
        "S120 2008 05 26 06 00 00 0.1D+00".to_string(),
        "    0.1D+00 0.2D+00 0.3D+00".to_string(),
        "    0.1D+00 0.2D+00 0.3D+00".to_string(),
        "    0.1D+00 0.2D+00 0.3D+00".to_string(),
        "X77 made up".to_string(),
    ]
    .join("\n")
}

#[test]
fn difference_text_names_the_label_and_the_line_kind() {
    let text = made_up_file(1000.0);
    let cases = [
        (0, "differs in the number of lines"),
        (2, "differs in the header line APPROX POSITION XYZ"),
        (3, "differs in the header line TIME OF FIRST OBS"),
        (4, "differs in the header line TIME OF LAST OBS"),
        (5, "differs in another header line"),
        (6, "differs in another header line"),
        (7, "differs in an epoch line"),
        (8, "differs in a line of system G"),
        (9, "differs in a line of system S"),
        (11, "differs in a line of system S"),
        (13, "differs in another record line"),
    ];
    for (line, want) in cases {
        assert!(difference_text(&text, line) == want, "line {line}");
    }
}

#[test]
fn without_approx_drops_only_the_approximate_position_line() {
    let text = made_up_file(1000.0);
    let kept = without_approx(&text);
    assert_eq!(kept.split('\n').count(), text.split('\n').count() - 1);
    assert!(!kept.contains(APPROX_POSITION_LABEL));
    assert!(kept.contains("MARKER NAME"));
    // A line with that label after the header is a record line of some file: it stays.
    let late = format!("{text}\n{}", labelled("1", APPROX_POSITION_LABEL));
    assert!(without_approx(&late).contains(APPROX_POSITION_LABEL));
}

#[test]
fn file_match_tells_equal_approximate_only_and_other_differences() {
    let stored = made_up_file(1000.0);
    let far = made_up_file(900_000_000.0);
    assert!(file_match(&stored, &stored, header_difference) == FileMatch::Equal);
    assert!(file_match(&far, &stored, header_difference) == FileMatch::ApproxOnly);
    let other = stored.replace("MARK ", "MARX ");
    assert!(
        file_match(&other, &stored, header_difference)
            == FileMatch::Differs("differs in another header line")
    );
}

/// The files of a run with SBAS and of a run without SBAS.
const WITH_SBAS: bool = false;
const WITHOUT_SBAS: bool = true;

#[test]
fn approx_case_none_without_an_approximate_only_file() {
    let files = [
        (WITH_SBAS, FileMatch::Equal),
        (WITHOUT_SBAS, FileMatch::Equal),
    ];
    assert!(approx_case(&files, 5) == ApproxCase::None);
}

#[test]
fn approx_case_known_difference_with_sbas_records_and_an_equal_run_without_sbas() {
    let files = [
        (WITH_SBAS, FileMatch::ApproxOnly),
        (WITH_SBAS, FileMatch::Equal),
        (WITHOUT_SBAS, FileMatch::Equal),
    ];
    assert!(approx_case(&files, 5) == ApproxCase::KnownDifference);
}

#[test]
fn approx_case_needs_every_file_without_sbas_equal() {
    let approx = [
        (WITH_SBAS, FileMatch::ApproxOnly),
        (WITHOUT_SBAS, FileMatch::ApproxOnly),
    ];
    assert!(approx_case(&approx, 5) == ApproxCase::Unexplained);
    let differs = [
        (WITH_SBAS, FileMatch::ApproxOnly),
        (
            WITHOUT_SBAS,
            FileMatch::Differs("differs in another header line"),
        ),
    ];
    assert!(approx_case(&differs, 5) == ApproxCase::Unexplained);
}

#[test]
fn approx_case_needs_sbas_records() {
    let files = [
        (WITH_SBAS, FileMatch::ApproxOnly),
        (WITHOUT_SBAS, FileMatch::Equal),
    ];
    assert!(approx_case(&files, 0) == ApproxCase::Unexplained);
}

#[test]
fn approx_case_needs_a_run_without_sbas() {
    let files = [
        (WITH_SBAS, FileMatch::ApproxOnly),
        (WITH_SBAS, FileMatch::Equal),
    ];
    assert!(approx_case(&files, 5) == ApproxCase::Unexplained);
}

/// One local run: its name, the RINEX version, the receiver options, whether SBAS is out
/// of the run, and the C files with the kind of navigation file that each one is.
struct LocalRun {
    name: &'static str,
    version: u16,
    receiver_options: &'static str,
    without_sbas: bool,
    obs_file: Option<String>,
    nav_files: Vec<(NavFileKind, String)>,
}

/// The local runs of `convbin` on the local UBX log of the data set `set`, all with
/// `-od -os -oi`:
/// - run 1: 2.11, `-ro -MULTICODE`, a GPS and a GLONASS navigation file;
/// - run 2: 3.04, `-ro -MULTICODE`;
/// - run 6: 3.05, `-ro -MULTICODE`, navigation file only;
/// - run 9: 3.04, no receiver option, so the combined codes of C;
/// - run 11: run 2 with `-y S`, so no SBAS satellite is in the run.
fn local_runs(set: &str) -> Vec<LocalRun> {
    vec![
        LocalRun {
            name: "run 1",
            version: 211,
            receiver_options: "-MULTICODE",
            without_sbas: false,
            obs_file: Some(rinex2_obs_relative(set)),
            nav_files: vec![
                (NavFileKind::Mixed, rinex2_nav_relative(set)),
                (NavFileKind::Glonass, rinex2_gnav_relative(set)),
            ],
        },
        LocalRun {
            name: "run 2",
            version: 304,
            receiver_options: "-MULTICODE",
            without_sbas: false,
            obs_file: Some(rinex3_obs_relative(set)),
            nav_files: vec![(NavFileKind::Mixed, rinex3_nav_relative(set))],
        },
        LocalRun {
            name: "run 6",
            version: 305,
            receiver_options: "-MULTICODE",
            without_sbas: false,
            obs_file: None,
            nav_files: vec![(NavFileKind::Mixed, rinex305_nav_relative(set))],
        },
        LocalRun {
            name: "run 9",
            version: 304,
            receiver_options: "",
            without_sbas: false,
            obs_file: Some(rinex3_obs_combined_relative(set)),
            nav_files: vec![(NavFileKind::Mixed, rinex3_nav_combined_relative(set))],
        },
        LocalRun {
            name: "run 11",
            version: 304,
            receiver_options: "-MULTICODE",
            without_sbas: true,
            obs_file: Some(rinex3_obs_no_sbas_relative(set)),
            nav_files: vec![(NavFileKind::Mixed, rinex3_nav_no_sbas_relative(set))],
        },
    ]
}

/// The text after `log: ` of the first comment line of a C header that has it.
fn log_name(text: &str) -> Option<String> {
    text.lines()
        .take_while(|line| !line.contains("END OF HEADER"))
        .filter(|line| {
            line.get(LABEL_AT..)
                .is_some_and(|label| label.starts_with("COMMENT"))
        })
        .find_map(|line| {
            line[..LABEL_AT]
                .trim_end()
                .strip_prefix("log: ")
                .map(str::to_string)
        })
}

/// The text of a local C file; `None` when it cannot be read.
fn local_text(set: &LocalSet, relative: &str) -> Option<String> {
    let bytes = std::fs::read(set.file(relative)).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The input and the pass 1 result of one local run. The C files hold the text of the
/// path that the C run was given for the log, in the comment `log: ...`; the input gets
/// that text as its name. A run without SBAS leaves SBAS out of the systems. `None` when
/// a step fails.
fn local_scan(set: &LocalSet, log_path: &Path, run: &LocalRun) -> Option<(FileInput, ScanResult)> {
    let first_file = run
        .obs_file
        .as_ref()
        .or(run.nav_files.first().map(|(_, file)| file));
    let name = first_file
        .and_then(|file| local_text(set, file))
        .and_then(|text| log_name(&text))?;
    let log = FileInput {
        name,
        path: log_path.to_path_buf(),
    };
    let mut options = run_options(run.version);
    options.receiver_options = run.receiver_options.to_string();
    if run.without_sbas {
        options.systems.retain(|system| *system != System::Sbas);
    }
    let inputs: [&dyn ConvertInput; 1] = [&log];
    let result = scan(&inputs, InputFormat::Ubx, &options).ok()?;
    Some((log, result))
}

/// The written texts of one local run, in the order of its files (the observation file
/// first): the headers that pass 1 gives, or with `full` the files that pass 2 writes.
/// `None` when a step fails.
fn local_written(
    set: &LocalSet,
    log_path: &Path,
    run: &LocalRun,
    full: bool,
) -> Option<Vec<String>> {
    let (log, result) = local_scan(set, log_path, run)?;
    if !full {
        let mut texts = Vec::new();
        if run.obs_file.is_some() {
            let mut text = String::new();
            write_obs_header(&mut text, &result.obs_header).ok()?;
            texts.push(text);
        }
        for (kind, _) in &run.nav_files {
            let mut text = String::new();
            write_nav_header(&mut text, &result.nav_header(*kind)).ok()?;
            texts.push(text);
        }
        return Some(texts);
    }
    let inputs: [&dyn ConvertInput; 1] = [&log];
    let mut obs = Vec::new();
    let mut navs: Vec<Vec<u8>> = run.nav_files.iter().map(|_| Vec::new()).collect();
    let mut outputs = RinexOutputs::new();
    if run.obs_file.is_some() {
        outputs.observation = Some(&mut obs);
    }
    for ((kind, _), nav) in run.nav_files.iter().zip(navs.iter_mut()) {
        outputs.navigation.push((*kind, nav));
    }
    write_rinex(&inputs, &result, &mut outputs).ok()?;
    drop(outputs);
    let mut texts = Vec::new();
    if run.obs_file.is_some() {
        texts.push(String::from_utf8(obs).ok()?);
    }
    for nav in navs {
        texts.push(String::from_utf8(nav).ok()?);
    }
    Some(texts)
}

/// How each file of one local run compares with its C file, with the name of the file
/// (`observation file`, `navigation file 1`, `navigation file 2`). The headers by
/// `header_difference`, or with `full` the files by `obs_file_difference` and
/// `nav_file_difference`. A step that fails gives `StepFailed`; nothing shows a value.
fn local_run_matches(
    set: &LocalSet,
    log_path: &Path,
    run: &LocalRun,
    full: bool,
) -> Vec<(&'static str, FileMatch)> {
    let mut files: Vec<(&'static str, &String, Compare)> = Vec::new();
    if let Some(file) = &run.obs_file {
        let compare: Compare = if full {
            obs_file_difference
        } else {
            header_difference
        };
        files.push(("observation file", file, compare));
    }
    let nav_compare: Compare = if full {
        nav_file_difference
    } else {
        header_difference
    };
    let nav_labels = ["navigation file 1", "navigation file 2"];
    for ((_, file), label) in run.nav_files.iter().zip(nav_labels) {
        files.push((label, file, nav_compare));
    }
    let texts = local_written(set, log_path, run, full);
    files
        .into_iter()
        .enumerate()
        .map(|(index, (label, file, compare))| {
            let matched = texts
                .as_ref()
                .and_then(|texts| texts.get(index))
                .zip(local_text(set, file))
                .map_or(FileMatch::StepFailed, |(written, stored)| {
                    file_match(written, &stored, compare)
                });
            (label, matched)
        })
        .collect()
}

/// The class text of one comparison, for the status line.
fn class_text(matched: FileMatch) -> &'static str {
    match matched {
        FileMatch::Equal => "equal",
        FileMatch::ApproxOnly => "differs only in the approximate position",
        FileMatch::Differs(text) => text,
        FileMatch::StepFailed => "a step failed",
    }
}

/// Compares every local run of the data set with its C files (`full` as in
/// `local_run_matches`) and prints one `local run` line for each file. Every file must be
/// equal or differ only in the approximate position. A difference only in the
/// approximate position is the known difference KD-CS2 (`rtklib2_formats::convert::scan`)
/// when `approx_case` says so: then the check stops with a premise that names it.
fn check_local_runs(set: &LocalSet, full: bool) -> Checked {
    let log_path = set.file(&ubx_log_relative(set.name()));
    let mut files: Vec<(bool, FileMatch)> = Vec::new();
    for run in local_runs(set.name()) {
        for (label, matched) in local_run_matches(set, &log_path, &run, full) {
            println!(
                "local run {} {label} set {}: {}",
                run.name,
                set.name(),
                class_text(matched)
            );
            files.push((run.without_sbas, matched));
        }
    }
    assert!(
        files
            .iter()
            .all(|(_, matched)| matches!(matched, FileMatch::Equal | FileMatch::ApproxOnly)),
        "a file of a local run differs from C"
    );
    let sbas_at = RECORD_SYSTEM_ORDER
        .iter()
        .position(|system| *system == System::Sbas)
        .unwrap_or_default();
    let sbas_records = set.record().count("N08")[sbas_at];
    match approx_case(&files, sbas_records) {
        ApproxCase::None => Ok(()),
        ApproxCase::KnownDifference => premise(
            false,
            "KD-CS2 the approximate position differs only with SBAS",
        ),
        ApproxCase::Unexplained => panic!("an approximate position differs from C"),
    }
}

/// The headers that pass 1 gives for the local UBX log equal the headers of the local C
/// files of runs 1, 2, 6, 9 and 11 (see `local_runs`), up to `END OF HEADER` and without
/// the run date. This holds the comment lines (`format:`, `options:`, `log:`), the types,
/// the first and last time, the GLONASS slots, the ionosphere lines and the approximate
/// position (exact on the host of the stored output in a release build, else within the
/// bound of `header_difference`). Each run and file has a status line with a fixed class
/// text, and no assert or helper shows a value.
#[test]
#[ignore = "local data"]
fn local_convert_scan() {
    run_sets(&common::local_testdata_dir(), check_convert_scan);
}

/// The check of `local_convert_scan` on one data set.
fn check_convert_scan(set: &LocalSet) -> Checked {
    check_local_runs(set, false)
}

/// The files that pass 2 writes for the local UBX log equal the local C files of runs 1,
/// 2, 6, 9 and 11 (see `local_runs`): the observation file by `obs_file_difference`, the
/// navigation files by `nav_file_difference`. Each run and file has a status line with a
/// fixed class text, and no assert or helper shows a value.
#[test]
#[ignore = "local data"]
fn local_convert_write() {
    run_sets(&common::local_testdata_dir(), check_convert_write);
}

/// The check of `local_convert_write` on one data set.
fn check_convert_write(set: &LocalSet) -> Checked {
    check_local_runs(set, true)
}
