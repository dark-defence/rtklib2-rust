//! Shared helpers of the tests of `rtklib2-formats`: the path of the test data, the
//! parser of the stored extract of the C trace, and the parser and the comparison of
//! the solution lines of the stored `.pos` file.
//!
//! The format of the extract is owned by `testdata/reference/commands.txt` (the
//! section "Run spp_gps_0759_trace", "Kept line kinds"). This file is the one parser
//! of it; tests of other files use it and extend it.

#![allow(dead_code, reason = "each test crate uses a part of this module")]

use rtklib2_core::Error;
use rtklib2_core::consts::RE_WGS84;
use rtklib2_core::coord::{EcefPosition, Geodetic, ecef_to_geodetic, geodetic_to_ecef};
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::rtk::{Rtk, RtkOptions};
use rtklib2_core::spp::{Solution, SolutionStatus, SppOptions};
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::pos::PosHeader;
use rtklib2_formats::rinex::{read_nav_file, read_obs_file};
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Frame, Rtcm3Options, Rtcm3Reader};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// End of the line of a time mark that has no position in a stored `.pos` file.
/// RTKLIB-EX value. The writer does not write these lines.
pub const NO_POSITION_MARK: &str = "Q=0, Time mark is not valid";

/// The `.pos` files below `folder`, sorted.
pub fn stored_pos_files(folder: &std::path::Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            stored_pos_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "pos") {
            out.push(path);
        }
    }
    out.sort();
}

/// The time of the line `obs start` or `obs end`, from its week and time of week.
fn header_time(line: &str) -> Time {
    let after = line.split("(week").nth(1).unwrap();
    let mut words = after.trim_end_matches("s)").split_whitespace();
    let week = words.next().unwrap().parse().unwrap();
    let tow = words.next().unwrap().parse().unwrap();
    Time::from_gps_week(week, tow).unwrap()
}

/// The header of a stored file, when it has one.
pub fn header_of(text: &str) -> Option<PosHeader> {
    let value = |line: &str, label: &str| line.strip_prefix(label).map(str::to_string);
    let mut lines = text.split('\n');
    let program = value(lines.next()?, "% program   : ")?;
    let inputs = lines
        .clone()
        .filter_map(|line| value(line, "% inp file  : "))
        .collect();
    let time = |label: &str| header_time(text.split('\n').find(|l| l.starts_with(label)).unwrap());
    Some(PosHeader {
        program,
        inputs,
        first_epoch: time("% obs start :"),
        last_epoch: time("% obs end   :"),
    })
}

/// The option lines of a stored file: header lines with CR LF that are not the legend
/// or the column line.
pub fn option_lines_of(text: &str) -> Vec<String> {
    text.split('\n')
        .filter(|line| line.starts_with("% ") && !line.starts_with("% (") && line.ends_with('\r'))
        .filter(|line| !line.starts_with("%  "))
        .map(|line| line[2..].trim_end_matches('\r').to_string())
        .collect()
}

/// The path of a file in the folder `testdata/` of the workspace root.
pub fn testdata(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("testdata")
        .join(relative)
}

/// The bytes of a file in the folder `testdata/` of the workspace root.
pub fn read_bytes(relative: &str) -> Vec<u8> {
    std::fs::read(testdata(relative)).expect("test file")
}

/// Artificial RXM-RAW input: valid framing and finite measurements, with legacy
/// ambiguity outside signed encoder range. Expected output and errors stay in callers.
pub fn legacy_ambiguity_overflow_ubx() -> Vec<u8> {
    let mut payload = vec![0; 32];
    payload[..4].copy_from_slice(&100_000_i32.to_le_bytes());
    payload[4..6].copy_from_slice(&2400_i16.to_le_bytes());
    payload[6] = 1;
    payload[8..16].copy_from_slice(&100_f64.to_le_bytes());
    payload[16..24].copy_from_slice(&1e15_f64.to_le_bytes());
    payload[28] = 1;
    payload[30] = 45;
    rtklib2_formats::ubx::Frame::new(2, 0x10, payload)
        .expect("valid artificial RXM-RAW frame")
        .to_bytes()
}

/// The bit `index` of a byte slice, bit 0 first (the most significant bit of byte 0).
pub fn bit_of(bytes: &[u8], index: usize) -> u8 {
    bytes[index / 8] >> (7 - index % 8) & 1
}

/// The time of the option `-tr` of the C runs on the public file `GMSD7_20121014` and its
/// copy with BeiDou time: year, month, day, hour, minute, second.
pub const GMSD7_START_TIME: [f64; 6] = [2012.0, 10.0, 13.0, 23.0, 59.0, 44.0];

/// A decoder with the time of the C runs on the file `GMSD7_20121014` and the receiver
/// options `options` (the text of the C option `-ro`).
pub fn gmsd7_decoder(options: &str) -> Rtcm3Decoder {
    let mut decoder = Rtcm3Decoder::new();
    decoder
        .set_time(Time::from_calendar(CalendarFields::from_raw(GMSD7_START_TIME)).expect("time"));
    decoder.set_options(Rtcm3Options::from_options(options).expect("options"));
    decoder
}

/// Existing public navigation of GMSD7, GPS and GLONASS together.
pub fn gmsd7_navigation() -> Navigation {
    let mut navigation = read_nav_file(testdata("reference/GMSD7_20121014_211.nav")).unwrap();
    navigation.merge(read_nav_file(testdata("reference/GMSD7_20121014_211.gnav")).unwrap());
    navigation
}

/// All RTCM 3 frames of a byte stream, pushed in pieces of `piece` bytes, and the reader.
pub fn read_rtcm3_frames(bytes: &[u8], piece: usize) -> (Vec<Rtcm3Frame>, Rtcm3Reader) {
    let mut reader = Rtcm3Reader::new();
    let mut frames = Vec::new();
    for chunk in bytes.chunks(piece) {
        reader.push(chunk);
        while let Some(frame) = reader.next_frame() {
            frames.push(frame);
        }
    }
    (frames, reader)
}

/// One line `4 satposs: ...`: the pseudorange and the satellite data of one satellite.
#[derive(Clone, Debug, PartialEq)]
pub struct TraceSat {
    /// Satellite number of RTKLIB (for GPS the PRN).
    pub sat: u8,
    /// Fraction of the second of the signal transmission time (s).
    pub time: f64,
    /// Satellite clock correction (s).
    pub dt: f64,
    /// First non-zero pseudorange of the satellite (m).
    pub pr: f64,
    /// Satellite position in ECEF (m).
    pub rs: [f64; 3],
    /// Satellite clock bias with relativity (ns).
    pub dts: f64,
    /// Variance of the satellite position and clock (m2).
    pub var: f64,
}

/// One block: the line `3 satposs : ...` and the satellite lines after it.
#[derive(Clone, Debug, PartialEq)]
pub struct TraceEpoch {
    /// Time of the first observation of the epoch, `yyyy/mm/dd hh:mm:ss.sss`.
    pub teph: String,
    /// Number of satellite records of the epoch.
    pub n: usize,
    /// Ephemeris option (0 is broadcast).
    pub ephopt: i32,
    /// The satellite lines, in the order of the file.
    pub satellites: Vec<TraceSat>,
}

/// One line `2 hh:mm:ss.ss: point pos error (gdop error nv=.. gdop=..)`.
#[derive(Clone, Debug, PartialEq)]
pub struct TracePointError {
    /// Index in `epochs` of the block that stands before the line.
    pub after_epoch: usize,
    /// Time of the solution, `hh:mm:ss.ss`.
    pub time: String,
    /// Number of rows of the least squares system.
    pub nv: usize,
    /// GDOP.
    pub gdop: f64,
}

/// The whole extract.
#[derive(Clone, Debug, PartialEq)]
pub struct TraceExtract {
    /// `nobs` of the line `4 readrnxobs`: satellite records of the whole file.
    pub nobs: usize,
    /// `stat` of the line `4 readrnxobs`.
    pub stat: i32,
    /// `n` of the line `4 uniqeph`.
    pub uniqeph: usize,
    /// The blocks, one per epoch.
    pub epochs: Vec<TraceEpoch>,
    /// The lines `2 ...: point pos error`.
    pub point_errors: Vec<TracePointError>,
}

/// The text after `key` up to the next blank (or the end of the line).
fn value_after<'a>(line: &'a str, key: &str) -> &'a str {
    let rest = line
        .split_once(key)
        .unwrap_or_else(|| panic!("no {key:?} in {line:?}"))
        .1
        .trim_start();
    rest.split_whitespace().next().unwrap_or("")
}

fn number<T: std::str::FromStr>(text: &str) -> T {
    text.trim()
        .parse()
        .unwrap_or_else(|_| panic!("not a number: {text:?}"))
}

fn parse_sat(line: &str) -> TraceSat {
    // 4 satposs: 3,time=0.917287160 dt=0.000096731 pr=24767686.375 rs=-24595184.341 -10320589.582   1244218.674 dts=   96721.355 var=  5.760
    let sat = line
        .strip_prefix("4 satposs:")
        .and_then(|rest| rest.split_once(','))
        .unwrap_or_else(|| panic!("bad satellite line {line:?}"))
        .0;
    let (_, after_rs) = line.split_once(" rs=").expect("rs=");
    let (rs_text, after_dts) = after_rs.split_once(" dts=").expect("dts=");
    let (dts_text, var_text) = after_dts.split_once(" var=").expect("var=");
    let rs: Vec<f64> = rs_text.split_whitespace().map(number).collect();
    TraceSat {
        sat: number(sat),
        time: number(value_after(line, ",time=")),
        dt: number(value_after(line, " dt=")),
        pr: number(value_after(line, " pr=")),
        rs: [rs[0], rs[1], rs[2]],
        dts: number(dts_text),
        var: number(var_text),
    }
}

fn parse_point_error(line: &str, after_epoch: usize) -> TracePointError {
    // 2 00:57:30.00: point pos error (gdop error nv=10 gdop=31.7)
    let (time, message) = split_point_error(line);
    let PointErrorMessage::GdopError { nv, gdop } = parse_point_error_message(message) else {
        panic!("not a gdop error: {line:?}");
    };
    TracePointError {
        after_epoch,
        time: time.to_string(),
        nv,
        gdop,
    }
}

/// The time text and the message of a line `2 hh:mm:ss.ss: point pos error (<message>)`.
fn split_point_error(line: &str) -> (&str, &str) {
    let rest = line.strip_prefix("2 ").expect("level 2");
    let (time, message) = rest
        .split_once(": point pos error (")
        .unwrap_or_else(|| panic!("no point pos error in {line:?}"));
    (time, message.trim_end().trim_end_matches(')'))
}

/// Parses the text of the extract (`testdata/reference/spp_gps_0759_trace.txt`).
pub fn parse_trace_extract(text: &str) -> TraceExtract {
    let mut nobs = None;
    let mut stat = None;
    let mut uniqeph = None;
    let mut epochs: Vec<TraceEpoch> = Vec::new();
    let mut point_errors = Vec::new();
    for line in text.lines() {
        if line.starts_with("4 readrnxobs:") {
            nobs = Some(number(value_after(line, "nobs=")));
            stat = Some(number(value_after(line, "stat=")));
        } else if line.starts_with("4 uniqeph:") {
            uniqeph = Some(number(value_after(line, "n=")));
        } else if line.starts_with("3 satposs :") {
            epochs.push(TraceEpoch {
                // The time text has a blank inside: "yyyy/mm/dd hh:mm:ss.sss".
                teph: line
                    .split_once("teph=")
                    .and_then(|(_, rest)| rest.split_once(" n="))
                    .expect("teph")
                    .0
                    .to_string(),
                n: number(value_after(line, " n=")),
                ephopt: number(value_after(line, "ephopt=")),
                satellites: Vec::new(),
            });
        } else if line.starts_with("4 satposs:") {
            epochs
                .last_mut()
                .expect("a satellite line before a block line")
                .satellites
                .push(parse_sat(line));
        } else if line.starts_with("2 ") {
            point_errors.push(parse_point_error(line, epochs.len().saturating_sub(1)));
        } else {
            panic!("unknown line in the trace extract: {line:?}");
        }
    }
    TraceExtract {
        nobs: nobs.expect("readrnxobs line"),
        stat: stat.expect("stat"),
        uniqeph: uniqeph.expect("uniqeph line"),
        epochs,
        point_errors,
    }
}

/// Reads `testdata/reference/spp_gps_0759_trace.txt` and parses it.
pub fn read_trace_extract() -> TraceExtract {
    let path = testdata("reference").join("spp_gps_0759_trace.txt");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    parse_trace_extract(&text)
}

/// One solution line of a `.pos` file in the default format of `rnx2rtkp` (latitude,
/// longitude, height): the 15 columns of the C solution line.
#[derive(Clone, Debug, PartialEq)]
pub struct PosLine {
    /// GPS week.
    pub week: i32,
    /// Time of week (s), 3 decimals.
    pub tow: f64,
    /// Latitude (deg), 9 decimals.
    pub latitude: f64,
    /// Longitude (deg), 9 decimals.
    pub longitude: f64,
    /// Ellipsoidal height (m), 4 decimals.
    pub height: f64,
    /// Solution status Q.
    pub q: u8,
    /// Number of satellites.
    pub ns: usize,
    /// Standard deviation of north (m).
    pub sdn: f64,
    /// Standard deviation of east (m).
    pub sde: f64,
    /// Standard deviation of up (m).
    pub sdu: f64,
    /// Signed root of the north-east covariance (m).
    pub sdne: f64,
    /// Signed root of the east-up covariance (m).
    pub sdeu: f64,
    /// Signed root of the up-north covariance (m).
    pub sdun: f64,
    /// Age of the differential correction (s).
    pub age: f64,
    /// Ratio of the ambiguity test.
    pub ratio: f64,
}

/// Number of columns of a solution line.
const POS_COLUMNS: usize = 15;

/// The names of the 15 columns of a solution line, in the order of the line.
pub const POS_COLUMN_NAMES: [&str; POS_COLUMNS] = [
    "week",
    "tow",
    "latitude",
    "longitude",
    "height",
    "Q",
    "ns",
    "sdn",
    "sde",
    "sdu",
    "sdne",
    "sdeu",
    "sdun",
    "age",
    "ratio",
];

/// The columns of the six standard deviations (`sdn` to `sdun`) in a solution line.
pub const POS_DEVIATION_COLUMNS: std::ops::Range<usize> = 7..13;

/// Bound of a standard deviation (m): the `.pos` file prints 4 decimals (one print step is
/// 0.0001 m); the margin covers the `float` storage of C (K10 of `rtklib2_formats::pos`).
/// `untested`.
pub const DEVIATION_BOUND: f64 = 0.0001 + 1e-9;

/// The 15 whitespace separated fields of a solution line, as text.
pub fn split_pos_fields(line: &str) -> Vec<&str> {
    let fields: Vec<&str> = line.split_whitespace().collect();
    assert_eq!(fields.len(), POS_COLUMNS, "not 15 columns: {line:?}");
    fields
}

/// One field that has another text in two solution lines.
#[derive(Clone, Debug, PartialEq)]
pub struct PosFieldDifference {
    /// Index of the column, 0 to 14 (see `POS_COLUMN_NAMES`).
    pub column: usize,
    /// The text of the first line.
    pub first: String,
    /// The text of the second line.
    pub second: String,
}

/// Compares two solution lines field by field as text and returns the fields that
/// differ. The widths of the fields are not compared, only the text of each field.
pub fn pos_field_differences(first: &str, second: &str) -> Vec<PosFieldDifference> {
    split_pos_fields(first)
        .into_iter()
        .zip(split_pos_fields(second))
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .map(|(column, (a, b))| PosFieldDifference {
            column,
            first: a.to_string(),
            second: b.to_string(),
        })
        .collect()
}

fn parse_pos_line(line: &str) -> PosLine {
    let fields = split_pos_fields(line);
    PosLine {
        week: number(fields[0]),
        tow: number(fields[1]),
        latitude: number(fields[2]),
        longitude: number(fields[3]),
        height: number(fields[4]),
        q: number(fields[5]),
        ns: number(fields[6]),
        sdn: number(fields[7]),
        sde: number(fields[8]),
        sdu: number(fields[9]),
        sdne: number(fields[10]),
        sdeu: number(fields[11]),
        sdun: number(fields[12]),
        age: number(fields[13]),
        ratio: number(fields[14]),
    }
}

/// Parses the solution lines of a `.pos` text: lines that start with `%` are skipped;
/// a line end of CR LF is accepted.
pub fn parse_pos_lines(text: &str) -> Vec<PosLine> {
    text.lines()
        .map(|line| line.trim_end_matches('\r'))
        .filter(|line| !line.starts_with('%') && !line.trim().is_empty())
        .map(parse_pos_line)
        .collect()
}

/// The text of the stored C output or option file `testdata/reference/<name>`.
pub fn read_reference_text(name: &str) -> String {
    let path = testdata("reference").join(name);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}

/// The text of the file that the unchanged C program wrote for the run `run`:
/// `testdata/reference/rtk_<run><suffix>`.
pub fn read_original_run_file(run: &str, suffix: &str) -> String {
    read_reference_text(&format!("rtk_{run}{suffix}"))
}

/// The text of `testdata/reference/stable/<name>` when that file is there, else of
/// `testdata/reference/<name>`. The folder `stable` holds the files of the C program with one
/// changed function, only where they differ (`testdata/reference/commands.txt`, "Runs of
/// rnx2rtkp with a stable covariance update").
pub fn read_stable_or_original_text(name: &str) -> String {
    let stable = format!("stable/{name}");
    if testdata("reference").join(&stable).exists() {
        read_reference_text(&stable)
    } else {
        read_reference_text(name)
    }
}

/// The names of the files of `testdata/reference/stable`, without the patch of the C program.
pub fn stable_file_names() -> BTreeSet<String> {
    std::fs::read_dir(testdata("reference").join("stable"))
        .expect("stable folder")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .into_string()
                .expect("name")
        })
        .filter(|name| !name.ends_with(".patch"))
        .collect()
}

/// The print step of a deviation of a solution line (m).
const DEVIATION_PRINT_STEP: f64 = 1e-4;

/// The number of lines with a deviation that is printed as 0, and the number of lines with a
/// covariance above the product of its two deviations, each one step larger. A sound file gives
/// 0 and 0.
pub fn soundness_counts(lines: &[PosLine]) -> [usize; 2] {
    let zero = lines
        .iter()
        .filter(|l| l.sdn == 0.0 || l.sde == 0.0 || l.sdu == 0.0)
        .count();
    let over = lines
        .iter()
        .filter(|l| {
            let [n, e, u] = [l.sdn, l.sde, l.sdu].map(|sd| sd + DEVIATION_PRINT_STEP);
            l.sdne * l.sdne > n * e || l.sdeu * l.sdeu > e * u || l.sdun * l.sdun > u * n
        })
        .count();
    [zero, over]
}

/// The position of the mark `code` in the block `SOLUTION/ESTIMATE` of
/// `testdata/station/igs20P2131_cut.snx` (m, ECEF), the weekly station solution of the IGS.
pub fn station_mark(code: &str) -> [f64; 3] {
    let text = String::from_utf8(read_bytes("station/igs20P2131_cut.snx")).expect("text");
    let block: Vec<Vec<&str>> = text
        .lines()
        .skip_while(|line| *line != "+SOLUTION/ESTIMATE")
        .take_while(|line| *line != "-SOLUTION/ESTIMATE")
        .map(|line| line.split_whitespace().collect())
        .collect();
    ["STAX", "STAY", "STAZ"].map(|kind| {
        let words = block
            .iter()
            .find(|words| words.get(1..3) == Some(&[kind, code]))
            .unwrap_or_else(|| panic!("no {kind} of {code}"));
        number(words[8])
    })
}

/// The distance (m) of each line from the position that the surveyed marks give: STR1 plus the
/// base position `base` of the run (m, ECEF) minus STR2.
pub fn vector_errors(lines: &[PosLine], base: [f64; 3]) -> Vec<f64> {
    let (rover_mark, base_mark) = (station_mark("STR1"), station_mark("STR2"));
    let expected: [f64; 3] = std::array::from_fn(|i| rover_mark[i] + base[i] - base_mark[i]);
    lines
        .iter()
        .map(|line| {
            let position = Geodetic::try_new(
                line.latitude.to_radians(),
                line.longitude.to_radians(),
                line.height,
            )
            .expect("position");
            let got = geodetic_to_ecef(&position).into_array();
            got.iter()
                .zip(expected)
                .map(|(a, b)| (a - b) * (a - b))
                .sum::<f64>()
                .sqrt()
        })
        .collect()
}

/// Reads `testdata/reference/spp_gps_0759.pos` and parses its solution lines.
pub fn read_pos_lines() -> Vec<PosLine> {
    parse_pos_lines(&read_reference_text("spp_gps_0759.pos"))
}

/// Epochs of the observation file of station STR1 (`testdata/reference/commands.txt`,
/// run `spp_multi_str1`).
pub fn str1_epochs() -> Vec<ObsEpoch> {
    read_obs_file(testdata("rinex").join("STR100AUS_R_20263000000_01H_30S_MO.rnx"))
        .expect("stored observation file")
        .epochs
}

/// Navigation data of the navigation file of station STR1.
pub fn str1_nav() -> Navigation {
    read_nav_file(testdata("rinex").join("STR100AUS_R_20263000000_01D_MN.rnx"))
        .expect("stored navigation file")
}

/// Epochs of the observation file of run `spp_gps_0759` (`testdata/reference/commands.txt`).
pub fn spp_gps_0759_epochs() -> Vec<ObsEpoch> {
    read_obs_file(testdata("rinex").join("07590920.05o"))
        .expect("stored observation file")
        .epochs
}

/// Navigation data of the navigation file of run `spp_gps_0759`.
pub fn spp_gps_0759_nav() -> Navigation {
    read_nav_file(testdata("rinex").join("07590920.05n")).expect("stored navigation file")
}

/// Solutions that C writes: an epoch without a solution gives no line, as in C (the RTK step
/// fails and the loop continues before the solution is written).
pub fn written_solutions(results: Vec<Result<Solution, Error>>) -> Vec<Solution> {
    results.into_iter().filter_map(Result::ok).collect()
}

/// The differences between a solution and a line of a `.pos` file. A value is an
/// absolute difference.
#[derive(Clone, Debug, PartialEq)]
pub struct PosDifference {
    /// The weeks are equal.
    pub same_week: bool,
    /// Time of week (s).
    pub time: f64,
    /// North, east and up position (m), in the local frame of the line.
    pub position: [f64; 3],
    /// The Q of the solution equals the Q of the line.
    pub same_q: bool,
    /// The number of satellites equals `ns` of the line.
    pub same_satellites: bool,
    /// The six standard deviations, in the order of the columns `sdn` to `sdun` (m).
    pub deviations: [f64; 6],
    /// `age` and `ratio` of the solution are `None` and the line prints 0.
    pub age_ratio_none: bool,
}

/// Compares a solution with a line of the `.pos` file. The position difference is
/// in local metres: `dN = dlat * RE_WGS84`, `dE = dlon * RE_WGS84 * cos(lat)` and
/// `dU = dh`, at the latitude of the line.
pub fn compare_pos_line(solution: &Solution, line: &PosLine) -> PosDifference {
    let (week, tow) = solution.time.to_gps_week();
    let pos = ecef_to_geodetic(&solution.position);
    let lat = line.latitude.to_radians();
    let d = solution.enu_deviations();
    let wanted = [
        line.sdn, line.sde, line.sdu, line.sdne, line.sdeu, line.sdun,
    ];
    let got = [d.north, d.east, d.up, d.north_east, d.east_up, d.up_north];
    let mut deviations = [0.0; 6];
    for (out, (a, b)) in deviations.iter_mut().zip(got.iter().zip(&wanted)) {
        *out = (a - b).abs();
    }
    PosDifference {
        same_week: week == line.week,
        time: (tow - line.tow).abs(),
        position: [
            ((pos.latitude_rad() - lat) * RE_WGS84).abs(),
            ((pos.longitude_rad() - line.longitude.to_radians()) * RE_WGS84 * lat.cos()).abs(),
            (pos.height_m() - line.height).abs(),
        ],
        same_q: solution.status.q() == line.q,
        same_satellites: solution.satellites == line.ns,
        deviations,
        age_ratio_none: solution.age.is_none()
            && solution.ratio.is_none()
            && line.age == 0.0
            && line.ratio == 0.0,
    }
}

// Helpers of the multi-system data set STR1. The format of the extract
// `testdata/reference/spp_multi_str1_trace.txt` is the one of `parse_trace_extract` and
// the extra line `4 uniqgeph: ng=`; see `testdata/reference/commands.txt`, section 9.

/// First C satellite number of each system, minus one: the number of the satellite with the
/// first PRN of the system is this value plus one (the satellite number rule of RTKLIB-EX).
const C_NUMBER_GLONASS_BASE: u8 = 32;
const C_NUMBER_GALILEO_BASE: u8 = 59;
const C_NUMBER_QZSS_BASE: u8 = 95;
const C_NUMBER_BEIDOU_BASE: u8 = 105;
const C_NUMBER_NAVIC_BASE: u8 = 155;
/// The number of an SBAS satellite is its PRN plus this value.
const C_NUMBER_SBAS_OFFSET: u8 = 50;
/// The C number of the last NavIC satellite (the satellite counts of all systems summed).
const C_NUMBER_LAST_NAVIC: u8 = 169;
/// The PRN that the library gives to the first QZSS satellite (193).
const QZSS_PRN_BASE: u8 = 192;

/// The satellite of a C satellite number (the number in the lines `4 satposs`), or `None`
/// for a number without a satellite. The numbers follow the satellite number rule of C: GPS
/// PRN; GLONASS 32 plus slot; Galileo 59 plus PRN; QZSS 95 plus the number of `Jnn` (J01 is
/// 96); BeiDou 105 plus PRN; NavIC 155 plus PRN; SBAS 50 plus PRN.
pub fn satellite_of_c_number(number: u8) -> Option<rtklib2_core::sat::Satellite> {
    use rtklib2_core::sat::{Satellite, System};
    let (system, prn) = match number {
        0 => return None,
        1..=32 => (System::Gps, number),
        33..=59 => (System::Glonass, number - C_NUMBER_GLONASS_BASE),
        60..=95 => (System::Galileo, number - C_NUMBER_GALILEO_BASE),
        96..=105 => (System::Qzss, QZSS_PRN_BASE + (number - C_NUMBER_QZSS_BASE)),
        106..=155 => (System::BeiDou, number - C_NUMBER_BEIDOU_BASE),
        156..=C_NUMBER_LAST_NAVIC => (System::Navic, number - C_NUMBER_NAVIC_BASE),
        _ => (System::Sbas, number.checked_sub(C_NUMBER_SBAS_OFFSET)?),
    };
    Satellite::new(system, prn).ok()
}

/// The extract of the trace of a multi-system run: the lines of `TraceExtract` and the
/// number `ng` of the line `4 uniqgeph`.
#[derive(Clone, Debug, PartialEq)]
pub struct MultiTraceExtract {
    /// The lines that `parse_trace_extract` reads.
    pub extract: TraceExtract,
    /// `ng` of the line `4 uniqgeph`.
    pub uniqgeph: usize,
}

/// Parses the text of `testdata/reference/spp_multi_str1_trace.txt`.
pub fn parse_multi_trace_extract(text: &str) -> MultiTraceExtract {
    let mut uniqgeph = None;
    let mut rest = String::new();
    for line in text.lines() {
        if line.starts_with("4 uniqgeph:") {
            uniqgeph = Some(uniqgeph_of_line(line));
        } else {
            rest.push_str(line);
            rest.push('\n');
        }
    }
    MultiTraceExtract {
        extract: parse_trace_extract(&rest),
        uniqgeph: uniqgeph.expect("uniqgeph line"),
    }
}

/// Reads `testdata/reference/spp_multi_str1_trace.txt` and parses it.
pub fn read_multi_trace_extract() -> MultiTraceExtract {
    let path = testdata("reference").join("spp_multi_str1_trace.txt");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    parse_multi_trace_extract(&text)
}

/// Name of the environment variable with the absolute path of the local test data
/// folder (receiver logs stay local).
pub const LOCAL_TESTDATA_VARIABLE: &str = "RTKLIB2_LOCAL_TESTDATA";

/// The folder of the local test data, from the value of the variable
/// `RTKLIB2_LOCAL_TESTDATA`. Panics when the value is missing or is not a folder.
///
/// Receiver logs and the C output made from them are local and not in Git.
pub fn local_testdata_dir_from(value: Option<std::ffi::OsString>) -> PathBuf {
    let value = value.unwrap_or_else(|| {
        panic!(
            "set the variable {LOCAL_TESTDATA_VARIABLE} to the absolute path of the local \
             test data folder (receiver logs stay local, not in Git)"
        )
    });
    let dir = PathBuf::from(value);
    assert!(
        dir.is_dir(),
        "the variable {LOCAL_TESTDATA_VARIABLE} is {} and that is not a folder",
        dir.display()
    );
    dir
}

/// The folder of the local test data, read from the environment.
pub fn local_testdata_dir() -> PathBuf {
    local_testdata_dir_from(std::env::var_os(LOCAL_TESTDATA_VARIABLE))
}

/// The path of a file in the local test data folder. Panics, and names the path, when
/// the file does not exist.
pub fn local_testdata(relative: &str) -> PathBuf {
    let path = local_testdata_dir().join(relative);
    assert!(
        path.is_file(),
        "the local test data file {} does not exist",
        path.display()
    );
    path
}

/// The number `ng` of a line `4 uniqgeph: ng=<int>` of a stored trace. The one owner of
/// this parse.
fn uniqgeph_of_line(line: &str) -> usize {
    number(value_after(line, "ng="))
}

/// Reads the number `ng` of the single line `4 uniqgeph: ng=<int>` of a stored trace file
/// of the folder `testdata/reference/` (for example `glo2_brdc0910_trace.txt`). Panics
/// when the file or the line is missing.
pub fn read_uniqgeph_count(relative: &str) -> usize {
    let path = testdata("reference").join(relative);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    let line = text
        .lines()
        .find(|line| line.starts_with("4 uniqgeph:"))
        .unwrap_or_else(|| panic!("no uniqgeph line in {}", path.display()));
    uniqgeph_of_line(line)
}

/// Start value of the bound of the time of week (s): the `.pos` file prints 3 decimals
/// (at most 0.0005); 1e-6 is a float margin. `untested`.
pub const TIME_BOUND: f64 = 0.0005 + 1e-6;

/// Bound of one position axis in local metres (m). The `.pos` file prints the latitude
/// and longitude with 9 decimals and the height with 4 decimals, so a printed value is
/// off by at most half a print step: 5e-10 deg of latitude is 5.57e-5 m (5e-10 *
/// PI/180 * RE_WGS84), 5e-10 deg of longitude is 4.55e-5 m at the latitude 35.16 deg
/// (times its cosine), and 5e-5 m of height. The measured largest differences are
/// 5.55e-5, 4.53e-5 and 4.98e-5 m (north, east, up), that is the print rounding. The
/// bound is 1e-4 m, a little below twice the largest print rounding. `untested`.
pub const POSITION_BOUND: f64 = 1e-4;

/// Largest difference of a position column between two printed `.pos` lines, in steps of its
/// last printed digit. One step of a latitude (1e-9 deg) is 1.11e-4 m, above
/// [`POSITION_BOUND`], which bounds a value of the engine: two right results of two systems
/// can round to the two sides of one digit.
pub const PRINTED_POSITION_STEPS: i64 = 1;

/// The digits of a printed number as a whole number, and the count of its decimals.
fn printed_digits(word: &str) -> (i64, u32) {
    let (whole, decimals) = word.split_once('.').unwrap_or((word, ""));
    let digits = format!("{whole}{decimals}");
    let number = digits
        .parse()
        .unwrap_or_else(|_| panic!("not a number: {word}"));
    (number, decimals.len() as u32)
}

/// The position columns of the words of a solution line, each as a whole number of its last
/// printed digit with the count of its decimals. An angle in degrees, minutes and seconds is
/// one number of the last digit of the seconds.
fn printed_position(words: &[&str]) -> Vec<(i64, u32)> {
    // Two words of time come first. Degrees without decimals start an angle of three words.
    if words[2].contains('.') {
        return words[2..5]
            .iter()
            .map(|word| printed_digits(word))
            .collect();
    }
    let angle = |at: usize| {
        let [degrees, minutes] =
            [words[at], words[at + 1]].map(|word| printed_digits(word).0.abs());
        let (seconds, decimals) = printed_digits(words[at + 2]);
        let total = (degrees * 60 + minutes) * 60 * 10_i64.pow(decimals) + seconds;
        // The sign of the degrees is that of the angle, also of `-0`.
        let sign = if words[at].starts_with('-') { -1 } else { 1 };
        (sign * total, decimals)
    };
    vec![angle(2), angle(5), printed_digits(words[8])]
}

/// Compares the position columns of the words of two printed solution lines of one form:
/// each differs by at most [`PRINTED_POSITION_STEPS`]. Gives the count of words of the
/// position: 3, or 7 with angles in degrees, minutes and seconds.
pub fn assert_printed_position(context: &str, port: &[&str], c: &[&str]) -> usize {
    let (own, theirs) = (printed_position(port), printed_position(c));
    for (axis, (own, theirs)) in own.iter().zip(&theirs).enumerate() {
        assert_eq!(own.1, theirs.1, "{context}: position {axis}: decimals");
        assert!(
            (own.0 - theirs.0).abs() <= PRINTED_POSITION_STEPS,
            "{context}: position {axis} differs by more than one printed step"
        );
    }
    if c[2].contains('.') { 3 } else { 7 }
}

/// Largest difference of a deviation between the files of the unchanged and of the changed C
/// program (m). Largest measured: 0.0054 (RTK runs), 0.0033 (post-processing runs).
pub const BASE_LINE_DEVIATION_BOUND: f64 = 6e-3 + 1e-9;

/// Start value of the bound of the GDOP of a rejected epoch: the trace prints 1
/// decimal (at most 0.05). `untested`.
pub const GDOP_BOUND: f64 = 0.05 + 1e-6;

/// Start value of the bound of the time of day of a rejected epoch (s): the trace
/// prints the time of the solution with 2 decimals; the receiver clock bias of this
/// data set is about 5 ms. `untested`.
pub const TRACE_TIME_BOUND: f64 = 0.02;

/// Start value of the bound of the transmit time fraction of a line `4 satposs` (s): the
/// trace prints 9 decimals, so the rounding error is at most 5e-10; 1e-12 is a float margin.
/// `untested`: the measured difference is printed by the reference test.
pub const SATPOSS_TIME_BOUND: f64 = 5e-10 + 1e-12;

/// Start value of the bound of a satellite position axis of a line `4 satposs` (m): the
/// trace prints 3 decimals (at most 0.0005); 1e-6 is a float margin. `untested`.
pub const SATPOSS_POSITION_BOUND: f64 = 0.0005 + 1e-6;

/// Start value of the bound of the clock bias times 1e9 of a line `4 satposs` (ns): 3
/// decimals. `untested`.
pub const SATPOSS_CLOCK_BOUND: f64 = 0.0005 + 1e-6;

/// Start value of the bound of the variance of a line `4 satposs` (m2): 3 decimals.
/// `untested`.
pub const SATPOSS_VARIANCE_BOUND: f64 = 0.0005 + 1e-9;

/// Start value of the bound of the clock correction `dt` of a line `4 satposs` (s): 9
/// decimals. `untested`.
pub const SATPOSS_DT_BOUND: f64 = 5e-10 + 1e-15;

/// Seconds to nanoseconds (the trace prints `dts` in ns).
pub const NANO: f64 = 1e9;

/// Bound of the pseudorange difference of a line `4 satposs` (m): the trace prints 3
/// decimals, so the rounding error is at most 0.0005; 1e-9 is a float margin. `untested`:
/// the measured difference is printed by the test.
pub const SATPOSS_PSEUDORANGE_BOUND: f64 = 0.0005 + 1e-9;

// Helpers of the comparison of a run with a stored `.pos` file (moved here from
// `spp_reference.rs` and `spp_multi_reference.rs`) and of the trace of a run with RAIM. The
// format of the RAIM lines is in `testdata/reference/commands.txt`, section 11.

/// Time of day (s) of a trace time text `hh:mm:ss.ss`.
pub fn trace_seconds(text: &str) -> f64 {
    let parts: Vec<f64> = text
        .split(':')
        .map(|p| p.parse().expect("number in the time text"))
        .collect();
    parts[0] * 3600.0 + parts[1] * 60.0 + parts[2]
}

/// Largest difference of each column, for the print.
#[derive(Default)]
pub struct Largest {
    pub time: f64,
    pub position: [f64; 3],
    pub deviations: [f64; 6],
}

impl Largest {
    pub fn add(&mut self, d: &PosDifference) {
        self.time = self.time.max(d.time);
        for (m, v) in self.position.iter_mut().zip(&d.position) {
            *m = m.max(*v);
        }
        for (m, v) in self.deviations.iter_mut().zip(&d.deviations) {
            *m = m.max(*v);
        }
    }
}

/// The asserts of the values of one solution and its line of the `.pos` file: the same week,
/// time, position, Q, ns and deviations, within the bounds above (`position_bound` for each
/// position axis, `deviation_bound` for each deviation). `context` is written before `epoch` in
/// each message; the difference is added to `largest`. It does not look at `age` and `ratio`.
pub fn assert_pos_values(
    context: &str,
    index: usize,
    solution: &Solution,
    line: &PosLine,
    largest: &mut Largest,
    position_bound: f64,
    deviation_bound: f64,
) -> PosDifference {
    let d = compare_pos_line(solution, line);
    largest.add(&d);
    assert!(d.same_week, "{context}epoch {index}: week");
    assert!(
        d.time <= TIME_BOUND,
        "{context}epoch {index}: time {}",
        d.time
    );
    for (axis, value) in d.position.iter().enumerate() {
        assert!(
            *value <= position_bound,
            "{context}epoch {index}: position axis {axis} differs by {value}"
        );
    }
    assert!(d.same_q, "{context}epoch {index}: Q {:?}", solution.status);
    assert!(
        d.same_satellites,
        "{context}epoch {index}: ns {} against {}",
        solution.satellites, line.ns
    );
    for (column, value) in d.deviations.iter().enumerate() {
        assert!(
            *value <= deviation_bound,
            "{context}epoch {index}: deviation {column} differs by {value}"
        );
    }
    d
}

/// The asserts for one single point solution and its line of the `.pos` file: the values of
/// [`assert_pos_values`], and `age` and `ratio` as in the file.
pub fn assert_pos_line(
    context: &str,
    index: usize,
    solution: &Solution,
    line: &PosLine,
    largest: &mut Largest,
) {
    let d = assert_pos_values(
        context,
        index,
        solution,
        line,
        largest,
        POSITION_BOUND,
        DEVIATION_BOUND,
    );
    assert!(d.age_ratio_none, "{context}epoch {index}: age and ratio");
}

/// The asserts for one RTK solution and its line of the `.pos` file: the values of
/// [`assert_pos_values`] with the bounds `position_bound` of each position axis and
/// `deviation_bound` of the six deviations; the age text (`%.2f`, the width of `%6.2f` left
/// out) equals the text of the file; `ratio` is `None` and the line prints 0.0. It gives the
/// difference of the line.
pub fn assert_rtk_pos_line(
    context: &str,
    index: usize,
    solution: &Solution,
    line: &PosLine,
    largest: &mut Largest,
    position_bound: f64,
    deviation_bound: f64,
) -> PosDifference {
    let d = assert_pos_values(
        context,
        index,
        solution,
        line,
        largest,
        position_bound,
        deviation_bound,
    );
    let age = solution.age.expect("an RTK solution has an age");
    assert_eq!(
        format!("{age:.2}"),
        format!("{:.2}", line.age),
        "{context}epoch {index}: age text"
    );
    assert!(
        solution.ratio.is_none() && line.ratio == 0.0,
        "{context}epoch {index}: ratio"
    );
    d
}

/// Prints the largest differences of a comparison.
pub fn print_largest(largest: &Largest) {
    println!("largest time of week difference: {:.3e} s", largest.time);
    println!(
        "largest position difference north, east, up: {:.3e} {:.3e} {:.3e} m",
        largest.position[0], largest.position[1], largest.position[2]
    );
    println!(
        "largest deviation difference sdn, sde, sdu, sdne, sdeu, sdun: \
         {:.3e} {:.3e} {:.3e} {:.3e} {:.3e} {:.3e} m",
        largest.deviations[0],
        largest.deviations[1],
        largest.deviations[2],
        largest.deviations[3],
        largest.deviations[4],
        largest.deviations[5]
    );
}

/// The message of a line `2 <time>: point pos error (<message>)` of C after a failed single
/// point position.
#[derive(Clone, Debug, PartialEq)]
pub enum PointErrorMessage {
    /// `lack of valid sats ns=<nv>`.
    LackOfValidSats { nv: usize },
    /// `iteration divergent i=<i>`.
    IterationDivergent { iterations: usize },
    /// `lsq error info=<info>`.
    LsqError { info: i32 },
    /// `gdop error nv=<nv> gdop=<gdop>`.
    GdopError { nv: usize, gdop: f64 },
}

/// Parses the text of the message in the brackets of a line `point pos error`.
pub fn parse_point_error_message(message: &str) -> PointErrorMessage {
    if message.starts_with("lack of valid sats") {
        PointErrorMessage::LackOfValidSats {
            nv: number(value_after(message, "ns=")),
        }
    } else if message.starts_with("iteration divergent") {
        PointErrorMessage::IterationDivergent {
            iterations: number(value_after(message, "i=")),
        }
    } else if message.starts_with("lsq error") {
        PointErrorMessage::LsqError {
            info: number(value_after(message, "info=")),
        }
    } else if message.starts_with("gdop error") {
        PointErrorMessage::GdopError {
            nv: number(value_after(message, " nv=")),
            gdop: number(value_after(message, " gdop=")),
        }
    } else {
        panic!("unknown point pos error message {message:?}")
    }
}

/// What one RAIM trial printed: the line (r2), (r3) or (r4) of the section 11 of
/// `testdata/reference/commands.txt`.
#[derive(Clone, Debug, PartialEq)]
pub enum RaimTrialOutcome {
    /// (r2): the least squares position of the trial failed.
    Failed,
    /// (r3): fewer than 5 used satellites; the number that C printed.
    TooFewSatellites { nvsat: usize },
    /// (r4): the rms of the residuals (m).
    Rms(f64),
}

/// One line (r2), (r3) or (r4): the trial that left out the record of the satellite
/// `exsat` (the C number).
#[derive(Clone, Debug, PartialEq)]
pub struct RaimTrial {
    pub exsat: u8,
    pub outcome: RaimTrialOutcome,
}

/// The block of one epoch of a trace extract of a run with RAIM options: the line
/// `3 satposs :`, and the lines after it up to the next one.
#[derive(Clone, Debug, PartialEq)]
pub struct RaimEpochBlock {
    /// `teph` of the line `3 satposs :`, `yyyy/mm/dd hh:mm:ss.sss`.
    pub teph: String,
    /// `n` of the line `3 satposs :`.
    pub records: usize,
    /// (r1): the records `n` of the line `3 raim_fde:` with the time; `None` when RAIM did not
    /// run.
    pub raim_records: Option<usize>,
    /// The time text of the line (r1), `yyyy/mm/dd hh:mm:ss`.
    pub raim_time: Option<String>,
    /// The lines (r2), (r3) and (r4) in the order of the file.
    pub trials: Vec<RaimTrial>,
    /// (r5): the time text `hh:mm:ss.ss` and the satellite of the line `excluded by raim`.
    pub excluded: Option<(String, rtklib2_core::sat::Satellite)>,
    /// (e): the time text `hh:mm:ss.ss` and the message of the line `point pos error`.
    pub error: Option<(String, PointErrorMessage)>,
}

/// Parses a trace extract of a run with the filter of section 11 of
/// `testdata/reference/commands.txt`: the lines `3 satposs :`, `3 raim_fde: `, `2 ...:
/// excluded by raim` and `2 ...: point pos error`.
pub fn parse_raim_trace_extract(text: &str) -> Vec<RaimEpochBlock> {
    let mut blocks: Vec<RaimEpochBlock> = Vec::new();
    for line in text.lines() {
        if line.starts_with("3 satposs :") {
            blocks.push(RaimEpochBlock {
                teph: line
                    .split_once("teph=")
                    .and_then(|(_, rest)| rest.split_once(" n="))
                    .expect("teph")
                    .0
                    .to_string(),
                records: number(value_after(line, " n=")),
                raim_records: None,
                raim_time: None,
                trials: Vec::new(),
                excluded: None,
                error: None,
            });
            continue;
        }
        let block = blocks.last_mut().expect("a block line first");
        if let Some(rest) = line.strip_prefix("3 raim_fde: ") {
            if rest.starts_with("exsat=") {
                let exsat = number(value_after(rest, "exsat="));
                let outcome = if rest.contains(" rms=") {
                    RaimTrialOutcome::Rms(number(value_after(rest, " rms=")))
                } else if rest.contains("lack of satellites nvsat=") {
                    RaimTrialOutcome::TooFewSatellites {
                        nvsat: number(value_after(rest, "nvsat=")),
                    }
                } else {
                    assert!(rest.contains('('), "{line:?}");
                    RaimTrialOutcome::Failed
                };
                block.trials.push(RaimTrial { exsat, outcome });
            } else {
                // (r1): `yyyy/mm/dd hh:mm:ss n=<%2d>`
                assert!(block.raim_records.is_none(), "two lines (r1): {line:?}");
                let (time, _) = rest.split_once(" n=").expect("n=");
                block.raim_time = Some(time.to_string());
                block.raim_records = Some(number(value_after(rest, " n=")));
            }
        } else if let Some(rest) = line.strip_prefix("2 ") {
            if let Some((time, id)) = rest.split_once(": ").and_then(|(time, tail)| {
                tail.strip_suffix(" excluded by raim").map(|id| (time, id))
            }) {
                assert!(block.excluded.is_none(), "two lines (r5): {line:?}");
                let satellite = id
                    .parse()
                    .unwrap_or_else(|_| panic!("not a satellite id: {line:?}"));
                block.excluded = Some((time.to_string(), satellite));
            } else {
                assert!(block.error.is_none(), "two lines (e): {line:?}");
                let (time, message) = split_point_error(line);
                block.error = Some((time.to_string(), parse_point_error_message(message)));
            }
        } else {
            panic!("unknown line in the trace extract: {line:?}");
        }
    }
    blocks
}

/// Reads a trace extract of a run with RAIM options from the folder `testdata/reference/`
/// and parses it.
pub fn read_raim_trace_extract(name: &str) -> Vec<RaimEpochBlock> {
    let path = testdata("reference").join(name);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    parse_raim_trace_extract(&text)
}

// Helpers of the comparison of the receiver velocity with the velocity columns of a `.pos` file
// made with `out-outvel=on`. The columns are in `testdata/reference/commands.txt`, section 9,
// run `spp_vel_str1`, and section 12.

/// One print step of the velocity columns of the `.pos` file (m/s): 5 decimals. RTKLIB-EX
/// prints the three velocities with the format `%10.5f`.
pub const VELOCITY_PRINT_STEP: f64 = 1e-5;

/// Float margin that is added to a bound of the velocity columns (m/s).
const VELOCITY_FLOAT_MARGIN: f64 = 1e-9;

/// Bound of one east, north or up component of the velocity (m/s): one print step of the `.pos`
/// file, as `DEVIATION_BOUND`, and a float margin. Half a step is not enough because of the known
/// difference K14 of `rtklib2_core::spp`: the satellite velocity is a difference over 1 ms, so a
/// last-bit difference of a satellite position is divided by 1 ms there. Measured on the stored
/// hour (`spp_vel_str1.pos`), the largest differences are 5.132e-6 (north, epoch 45), 4.980e-6
/// (east, epoch 13) and 5.047e-6 m/s (up, epoch 42). Rounded to 5 decimals, 357 of the 360 values
/// equal the printed C value and 3 are one print step away (none more); all 60 values of the RAIM
/// run equal it. Not proven directly: the satellite velocities of C are in no stored output.
/// `untested` on other data.
pub const VELOCITY_BOUND: f64 = VELOCITY_PRINT_STEP + VELOCITY_FLOAT_MARGIN;

/// Start value of the bound of a standard deviation of the velocity (m/s): one print step,
/// 1e-5 m/s (`%9.5f` and `%8.5f`), as `DEVIATION_BOUND` for the position; the margin covers
/// the `float` storage of C (K10 extended). The measured largest difference is 5.006e-6 m/s
/// (`sdvne`, epoch 14 of the stored hour). `untested` on other data.
pub const VELOCITY_DEVIATION_BOUND: f64 = VELOCITY_PRINT_STEP + VELOCITY_FLOAT_MARGIN;

/// Number of velocity columns after the 15 fields of a solution line.
const VELOCITY_COLUMNS: usize = 9;

/// The 9 velocity columns of a solution line made with `out-outvel=on`.
#[derive(Clone, Debug, PartialEq)]
pub struct VelocityLine {
    /// North velocity (m/s).
    pub vn: f64,
    /// East velocity (m/s).
    pub ve: f64,
    /// Up velocity (m/s).
    pub vu: f64,
    /// Standard deviation of the north velocity (m/s).
    pub sdvn: f64,
    /// Standard deviation of the east velocity (m/s).
    pub sdve: f64,
    /// Standard deviation of the up velocity (m/s).
    pub sdvu: f64,
    /// Signed root of the north-east covariance of the velocity (m/s).
    pub sdvne: f64,
    /// Signed root of the east-up covariance of the velocity (m/s).
    pub sdveu: f64,
    /// Signed root of the up-north covariance of the velocity (m/s).
    pub sdvun: f64,
}

/// Parses the solution lines of a `.pos` text with the 9 velocity columns: 24 fields in each
/// line. The first 15 fields are parsed by [`parse_pos_lines`]'s parser (one owner).
pub fn parse_velocity_lines(text: &str) -> Vec<(PosLine, VelocityLine)> {
    text.lines()
        .map(|line| line.trim_end_matches('\r'))
        .filter(|line| !line.starts_with('%') && !line.trim().is_empty())
        .map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            assert_eq!(
                fields.len(),
                POS_COLUMNS + VELOCITY_COLUMNS,
                "not 24 columns: {line:?}"
            );
            let (first, velocity) = fields.split_at(POS_COLUMNS);
            let v: Vec<f64> = velocity.iter().map(|text| number(text)).collect();
            (
                parse_pos_line(&first.join(" ")),
                VelocityLine {
                    vn: v[0],
                    ve: v[1],
                    vu: v[2],
                    sdvn: v[3],
                    sdve: v[4],
                    sdvu: v[5],
                    sdvne: v[6],
                    sdveu: v[7],
                    sdvun: v[8],
                },
            )
        })
        .collect()
}

/// Reads a `.pos` file of `testdata/reference/` with the velocity columns and parses it.
pub fn read_velocity_lines(name: &str) -> Vec<(PosLine, VelocityLine)> {
    let path = testdata("reference").join(name);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    parse_velocity_lines(&text)
}

/// The absolute differences between the velocity of a solution and the velocity columns of a
/// line (m/s).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VelocityDifference {
    /// North, east and up velocity.
    pub velocity: [f64; 3],
    /// The six standard deviations, in the order of the columns `sdvn` to `sdvun`.
    pub deviations: [f64; 6],
}

/// Compares the velocity of a solution with the columns of a line; `None` when the solution
/// has no velocity. `Solution::velocity_enu` gives east, north, up; the line has north, east,
/// up.
pub fn compare_velocity_line(
    solution: &Solution,
    line: &VelocityLine,
) -> Option<VelocityDifference> {
    let [east, north, up] = solution.velocity_enu()?;
    let d = solution.velocity_enu_deviations()?;
    let wanted_velocity = [line.vn, line.ve, line.vu];
    let got_velocity = [north, east, up];
    let wanted = [
        line.sdvn, line.sdve, line.sdvu, line.sdvne, line.sdveu, line.sdvun,
    ];
    let got = [d.north, d.east, d.up, d.north_east, d.east_up, d.up_north];
    let mut difference = VelocityDifference::default();
    for (out, (a, b)) in difference
        .velocity
        .iter_mut()
        .zip(got_velocity.iter().zip(&wanted_velocity))
    {
        *out = (a - b).abs();
    }
    for (out, (a, b)) in difference
        .deviations
        .iter_mut()
        .zip(got.iter().zip(&wanted))
    {
        *out = (a - b).abs();
    }
    Some(difference)
}

/// The largest differences of a velocity comparison and where they are.
#[derive(Clone, Debug, Default)]
pub struct VelocityLargest {
    /// The largest difference of north, east and up and its epoch (0 based index).
    pub velocity: [(f64, usize); 3],
    /// The largest difference of each of the six deviations and its epoch.
    pub deviations: [(f64, usize); 6],
}

impl VelocityLargest {
    pub fn add(&mut self, index: usize, d: &VelocityDifference) {
        for (largest, value) in self.velocity.iter_mut().zip(&d.velocity) {
            if *value > largest.0 {
                *largest = (*value, index);
            }
        }
        for (largest, value) in self.deviations.iter_mut().zip(&d.deviations) {
            if *value > largest.0 {
                *largest = (*value, index);
            }
        }
    }

    /// Prints the largest differences with the epoch (1 based, as the C epoch numbers).
    pub fn print(&self) {
        for (name, (value, index)) in ["north", "east", "up"].iter().zip(&self.velocity) {
            println!(
                "largest velocity difference {name}: {value:.3e} m/s, epoch {}",
                index + 1
            );
        }
        let names = ["sdvn", "sdve", "sdvu", "sdvne", "sdveu", "sdvun"];
        for (name, (value, index)) in names.iter().zip(&self.deviations) {
            println!(
                "largest difference {name}: {value:.3e} m/s, epoch {}",
                index + 1
            );
        }
    }
}

/// For one solution, the number of print steps between the velocity rounded to 5 decimals and
/// the printed C value, for north, east and up. The rounding is half away from zero, as C
/// `%10.5f` of a double does for these sizes; a tie is not expected. `None` when the solution
/// has no velocity. The result is information, not a rule: the rule is `VELOCITY_BOUND`.
pub fn rounding_steps(solution: &Solution, line: &VelocityLine) -> Option<[usize; 3]> {
    let [east, north, up] = solution.velocity_enu()?;
    let mut steps = [0; 3];
    for (out, (got, printed)) in steps
        .iter_mut()
        .zip([north, east, up].iter().zip([line.vn, line.ve, line.vu]))
    {
        let rounded = (got / VELOCITY_PRINT_STEP).round();
        let wanted = (printed / VELOCITY_PRINT_STEP).round();
        *out = (rounded - wanted).abs() as usize;
    }
    Some(steps)
}

// Helpers and bounds of the checks of the RTK engine. The files, the runs and the
// formats of the lines are in `testdata/reference/commands.txt`, sections 13 to 15. The
// bounds below are start values.

/// Largest difference of the age of differential (s): one print step of `%6.2f`, 0.01 s, plus
/// a margin. C stores the age as `float` (K10 extended).
pub const RTK_AGE_BOUND: f64 = 0.01 + 1e-9;

/// `$POS`: one print step of `%.4f` (m), plus a margin.
pub const STAT_POSITION_BOUND: f64 = 1e-4 + 1e-9;

/// `$VELACC` velocity: one print step of `%.4f` (m/s), plus a margin.
pub const STAT_VELOCITY_BOUND: f64 = 1e-4 + 1e-9;

/// `$VELACC` acceleration: one print step of `%.5f`, plus a margin.
pub const STAT_ACCELERATION_BOUND: f64 = 1e-5 + 1e-9;

/// Azimuth and elevation of `$SAT` and `$ION` (deg): one print step of `%.1f`, plus a margin.
pub const STAT_ANGLE_BOUND: f64 = 0.1 + 1e-9;

/// `resp` and `resc` of `$SAT` (m): one print step of `%.4f`, plus a margin.
pub const STAT_RESIDUAL_BOUND: f64 = 1e-4 + 1e-9;

/// Phase bias of `$SAT`: one print step of `%.2f`, plus a margin.
pub const STAT_BIAS_BOUND: f64 = 0.01 + 1e-9;

/// Variance of the phase bias of `$SAT`: one print step of `%.6f`, plus a margin.
pub const STAT_VARIANCE_BOUND: f64 = 1e-6 + 1e-12;

/// Receiver clock of `$CLK` (ns): one print step of `%.3f`, plus a margin.
pub const STAT_CLOCK_BOUND: f64 = 0.001 + 1e-9;

/// Ionosphere and troposphere states of `$ION` and `$TROP` (m): one print step of `%.4f`,
/// plus a margin.
pub const STAT_ATMOSPHERE_BOUND: f64 = 1e-4 + 1e-9;

/// Residuals `v` of the trace lines (m): one print step of `%.3f`, plus a margin.
pub const TRACE_RESIDUAL_BOUND: f64 = 1e-3 + 1e-9;

/// Measurement variances `R` of the trace lines: one print step of `%9.6f`, plus a margin.
pub const TRACE_VARIANCE_BOUND: f64 = 1e-6 + 1e-12;

/// The values `x=` and `P=` of the trace lines: one print step of `%9.3f` and `%.3f`, plus a
/// margin.
pub const TRACE_STATE_BOUND: f64 = 1e-3 + 1e-9;

/// The names of the 20 runs of `testdata/reference/commands.txt`, section 14. The files of a
/// run are `rtk_<run>.conf`, `.pos`, `.pos.stat` and `rtk_<run>_trace.txt`.
pub const RTK_RUNS: [&str; 20] = [
    "gps_kin",
    "gps_static",
    "gps_nodyn",
    "gps_l1",
    "gps_age",
    "gps_outage",
    "gps_reject",
    "gps_gf",
    "gps_mask",
    "gps_niter",
    "gps_iono",
    "gps_ztd",
    "gps_ztdgrad",
    "gps_iflc",
    "gps_baselen",
    "gps_intp",
    "multi_kin",
    "multi_static",
    "multi_dop",
    "multi_l3",
];

/// Reads a stored file of a run: `suffix` is `.conf`, `.pos`, `.pos.stat` or `_trace.txt`.
/// It is the file of the C program with one changed function where the folder `stable` has it
/// ([`read_stable_or_original_text`]); [`read_original_run_file`] gives the unchanged one.
pub fn read_rtk_run_file(run: &str, suffix: &str) -> String {
    read_stable_or_original_text(&format!("rtk_{run}{suffix}"))
}

/// Reads the satellite id of a line `$ION` or `$SAT`: the text of the satellite id of C
/// (`Gnn`, `Rnn`, `Enn`, `Jnn`, `Cnn`, `Inn`).
fn parse_satellite_id(text: &str) -> rtklib2_core::sat::Satellite {
    text.parse()
        .unwrap_or_else(|_| panic!("not a satellite id: {text:?}"))
}

/// `$ION`: the ionosphere state of one satellite.
#[derive(Clone, Debug, PartialEq)]
pub struct StatIonosphere {
    pub satellite: rtklib2_core::sat::Satellite,
    /// Azimuth (deg).
    pub azimuth: f64,
    /// Elevation (deg).
    pub elevation: f64,
    /// The state `x[II]` (m).
    pub delay: f64,
    /// The state of the fixed solution (m).
    pub fixed_delay: f64,
}

/// `$TROP`: the troposphere state of one receiver.
#[derive(Clone, Debug, PartialEq)]
pub struct StatTroposphere {
    /// 1 for the rover, 2 for the base.
    pub receiver: u8,
    /// The zenith delay state (m).
    pub delay: f64,
    /// The state of the fixed solution (m).
    pub fixed_delay: f64,
}

/// `$SAT`: the status of one satellite and frequency.
#[derive(Clone, Debug, PartialEq)]
pub struct StatSatellite {
    pub satellite: rtklib2_core::sat::Satellite,
    /// Frequency, 1 based.
    pub frequency: u8,
    /// Azimuth (deg).
    pub azimuth: f64,
    /// Elevation (deg).
    pub elevation: f64,
    /// Double-difference residual of the pseudorange (m); the field `resp` of C. In an
    /// epoch that stops before the double difference step (run `gps_age`, epochs of Q5) the
    /// value of the first frequency is the single point pseudorange residual and the value
    /// of the second frequency is the one that the last double difference step of an
    /// earlier epoch left (C does not clear it). See section 15, line kind `$SAT`.
    pub code_residual: f64,
    /// Double-difference residual of the carrier phase (m); the field `resc` of C. In an
    /// epoch that stops before the double difference step: 0 for the first frequency, the
    /// value of an earlier epoch for the second.
    pub phase_residual: f64,
    /// The satellite and frequency was used.
    pub valid: bool,
    /// Signal strength of the rover (dB-Hz), 0 decimals.
    pub snr: f64,
    /// Ambiguity flag.
    pub fix: u8,
    /// Slip flags (`slip & 3`).
    pub slip: u8,
    /// Lock count.
    pub lock: i32,
    /// Outage counter.
    pub outage: u32,
    /// Count of cycle slips.
    pub slip_count: u32,
    /// Count of rejected double differences.
    pub reject_count: u32,
    /// The phase bias state (cycles, m for the ionosphere-free combination).
    pub bias: f64,
    /// The variance of the phase bias state.
    pub bias_variance: f64,
    /// Inter-channel bias.
    pub icbias: f64,
}

/// The lines of one epoch of a status file (`rtk_<run>.pos.stat`), from one `$POS` to the
/// next.
#[derive(Clone, Debug, PartialEq)]
pub struct StatEpoch {
    pub week: i32,
    /// Time of week (s), 3 decimals.
    pub tow: f64,
    /// Solution status, the Q of the `.pos` file.
    pub stat: u8,
    /// `$POS`: the position state (ECEF, m). In an epoch that stops before the state copy
    /// (run `gps_age`, epochs of Q5) it is the state that the last earlier epoch left.
    pub position: [f64; 3],
    /// `$POS`: the position of the fixed solution.
    pub fixed_position: [f64; 3],
    /// `$VELACC`: velocity east, north, up (m/s).
    pub velocity: [f64; 3],
    /// `$VELACC`: acceleration east, north, up.
    pub acceleration: [f64; 3],
    /// `$VELACC`: the velocity of the fixed solution.
    pub fixed_velocity: [f64; 3],
    /// `$VELACC`: the acceleration of the fixed solution.
    pub fixed_acceleration: [f64; 3],
    /// `$CLK`: the six clock values `dtr[0..5]` in ns.
    pub clock: [f64; 6],
    pub ionosphere: Vec<StatIonosphere>,
    pub troposphere: Vec<StatTroposphere>,
    /// `$HWBIAS`: the receiver bias between the GLONASS channels, one line for each frequency.
    pub hardware_bias: Vec<StatHardwareBias>,
    pub satellites: Vec<StatSatellite>,
}

/// `$HWBIAS`: the frequency (from 1), the bias and the bias with the fixed integers (m for
/// each step of the channel number).
#[derive(Clone, Debug, PartialEq)]
pub struct StatHardwareBias {
    pub frequency: usize,
    pub bias: f64,
    pub fixed_bias: f64,
}

fn csv_numbers<T: std::str::FromStr, const N: usize>(fields: &[&str], first: usize) -> [T; N] {
    let values: Vec<T> = fields[first..first + N].iter().map(|f| number(f)).collect();
    values
        .try_into()
        .unwrap_or_else(|_| panic!("{N} values expected in {fields:?}"))
}

/// Parses a status file. A line `$POS` starts an epoch, and `$VELACC` and `$CLK` follow it;
/// the lines `$ION`, `$TROP`, `$HWBIAS` and `$SAT` follow. Every line of an epoch has the
/// week, the time of week and the status of its `$POS`. Panics on any other line, a missing
/// line or a wrong number of fields.
pub fn parse_stat(text: &str) -> Vec<StatEpoch> {
    struct Partial {
        epoch: StatEpoch,
        velocity_seen: bool,
        clock_seen: bool,
    }
    fn finish(partial: Partial, epochs: &mut Vec<StatEpoch>) {
        assert!(
            partial.velocity_seen && partial.clock_seen,
            "epoch without $VELACC or $CLK"
        );
        epochs.push(partial.epoch);
    }
    let mut epochs = Vec::new();
    let mut current: Option<Partial> = None;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(',').collect();
        let tag = fields[0];
        // The number of comma-separated fields of each record, from the C formats of the
        // status output: `$POS` (tag, week, tow, stat, 3 position values, 3 fixed position
        // values), `$VELACC` (tag, week, tow, stat, 12 values), `$CLK` (tag, week, tow,
        // stat, the constant 1, 6 clock values), `$ION` (tag, week, tow, stat, id, az, el,
        // x, xa), `$TROP` (tag, week, tow, stat, receiver, x, xa), `$HWBIAS` (tag, week,
        // tow, stat, frequency, x, xa), `$SAT` (tag, week, tow, id and 16 more fields: no
        // stat). The offsets of `csv_numbers` below follow the same formats.
        let expected = match tag {
            "$POS" => 10,
            "$VELACC" => 16,
            "$CLK" => 11,
            "$ION" => 9,
            "$TROP" => 7,
            "$HWBIAS" => 7,
            "$SAT" => 20,
            _ => panic!("unknown line in the status file: {line:?}"),
        };
        assert_eq!(fields.len(), expected, "wrong number of fields: {line:?}");
        let week: i32 = number(fields[1]);
        let tow: f64 = number(fields[2]);
        if tag == "$POS" {
            if let Some(partial) = current.take() {
                finish(partial, &mut epochs);
            }
            current = Some(Partial {
                epoch: StatEpoch {
                    week,
                    tow,
                    stat: number(fields[3]),
                    position: csv_numbers(&fields, 4),
                    fixed_position: csv_numbers(&fields, 7),
                    velocity: [0.0; 3],
                    acceleration: [0.0; 3],
                    fixed_velocity: [0.0; 3],
                    fixed_acceleration: [0.0; 3],
                    clock: [0.0; 6],
                    ionosphere: Vec::new(),
                    troposphere: Vec::new(),
                    hardware_bias: Vec::new(),
                    satellites: Vec::new(),
                },
                velocity_seen: false,
                clock_seen: false,
            });
            continue;
        }
        let partial = current.as_mut().expect("a line $POS first");
        let epoch = &mut partial.epoch;
        assert_eq!((week, tow), (epoch.week, epoch.tow), "time of {line:?}");
        if tag != "$SAT" {
            assert_eq!(number::<u8>(fields[3]), epoch.stat, "status of {line:?}");
        }
        match tag {
            "$VELACC" => {
                epoch.velocity = csv_numbers(&fields, 4);
                epoch.acceleration = csv_numbers(&fields, 7);
                epoch.fixed_velocity = csv_numbers(&fields, 10);
                epoch.fixed_acceleration = csv_numbers(&fields, 13);
                partial.velocity_seen = true;
            }
            "$CLK" => {
                assert_eq!(fields[4], "1", "receiver of {line:?}");
                epoch.clock = csv_numbers(&fields, 5);
                partial.clock_seen = true;
            }
            "$ION" => epoch.ionosphere.push(StatIonosphere {
                satellite: parse_satellite_id(fields[4]),
                azimuth: number(fields[5]),
                elevation: number(fields[6]),
                delay: number(fields[7]),
                fixed_delay: number(fields[8]),
            }),
            "$TROP" => epoch.troposphere.push(StatTroposphere {
                receiver: number(fields[4]),
                delay: number(fields[5]),
                fixed_delay: number(fields[6]),
            }),
            "$HWBIAS" => epoch.hardware_bias.push(StatHardwareBias {
                frequency: number(fields[4]),
                bias: number(fields[5]),
                fixed_bias: number(fields[6]),
            }),
            // `$SAT` has no status field: the 4th field is the satellite id.
            _ => epoch.satellites.push(StatSatellite {
                satellite: parse_satellite_id(fields[3]),
                frequency: number(fields[4]),
                azimuth: number(fields[5]),
                elevation: number(fields[6]),
                code_residual: number(fields[7]),
                phase_residual: number(fields[8]),
                valid: number::<u8>(fields[9]) != 0,
                snr: number(fields[10]),
                fix: number(fields[11]),
                slip: number(fields[12]),
                lock: number(fields[13]),
                outage: number(fields[14]),
                slip_count: number(fields[15]),
                reject_count: number(fields[16]),
                bias: number(fields[17]),
                bias_variance: number(fields[18]),
                icbias: number(fields[19]),
            }),
        }
    }
    if let Some(partial) = current.take() {
        finish(partial, &mut epochs);
    }
    epochs
}

/// The kind of a message of a trace extract: one for each template of
/// `testdata/reference/commands.txt`, section 15, line kind (b), in the order of the C
/// message lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RtkMessageKind {
    CodeChange,
    SlipForward,
    SlipBackward,
    SlipHalfCycle,
    SlipGeometryFree,
    SlipDoppler,
    OutlierRejected,
    LargeResidual,
    BaseStationPositionError,
    AgeOfDifferentialError,
    NoCommonSatellite,
    RoverPositionError,
    NotEnoughDoubleDifferences,
    FilterError,
    PointPositionError,
    NoBaseObservations,
}

/// The number of message kinds.
pub const RTK_MESSAGE_KINDS: usize = 16;

/// The length of the time text `hh:mm:ss.ss` of a line `2 <time>: <message>`: RTKLIB-EX
/// prints the time of the solution without its first 11 characters, the date.
pub const RTK_MESSAGE_TIME_LENGTH: usize = 11;

/// A message of a trace extract (line kind (b)) with its numbers. Satellites are C satellite
/// numbers; `receiver` is 1 for the rover and 2 for the base.
///
/// The frequency numbers are the numbers that C prints, and C does not count in the same way
/// in every message (`testdata/reference/commands.txt`, section 15, line kind (b)). The parser
/// stores the printed number and does not change it. Counted from 0: `CodeChange`. Counted from
/// 1: `SlipForward`, `SlipBackward`, `SlipHalfCycle`, `SlipDoppler`, `OutlierRejected` and
/// `LargeResidual`. `SlipGeometryFree` stores the number after the second `L` of `L1-L<k>`:
/// the second frequency of the pair, counted from 1.
#[derive(Clone, Debug, PartialEq)]
pub enum RtkMessage {
    /// `slip detected, code change (sat=%3d rcv=%d F=%d code=%2d %2s to %2d %2s)`.
    CodeChange {
        satellite: u8,
        receiver: u8,
        /// Frequency counted from 0 (C passes it as is).
        frequency: u8,
        /// The code number before the change, and its name (`%2s`).
        old_code: u8,
        old_code_name: String,
        /// The code number after the change, and its name.
        new_code: u8,
        new_code_name: String,
    },
    /// `slip detected forward (sat=%2d rcv=%d F=%d LLI=%x)`.
    SlipForward {
        satellite: u8,
        receiver: u8,
        /// Frequency counted from 1 (C prints it plus 1).
        frequency: u8,
        /// The LLI byte of the observation (printed in hex).
        lli: u8,
    },
    /// `slip detected backward (sat=%2d rcv=%d F=%d LLI=%x)`.
    SlipBackward {
        satellite: u8,
        receiver: u8,
        /// Frequency counted from 1 (C prints it plus 1).
        frequency: u8,
        /// The 2 bits of LLI that C kept from the last epoch for this receiver, printed in
        /// hex. They stand in the slip state in the bits 8 and 7 (rover) or 6 and 5 (base),
        /// counted from 1 at the lowest bit: C counts bits from the high bit. The bits 2 and
        /// 1 are the slip flags of `$SAT`.
        lli: u8,
    },
    /// `slip detected half-cyc (sat=%2d rcv=%d F=%d LLI=%x->%x)`.
    SlipHalfCycle {
        satellite: u8,
        receiver: u8,
        /// Frequency counted from 1 (C prints it plus 1).
        frequency: u8,
        /// The 2 bits of LLI that C kept from the last epoch for this receiver (hex); see
        /// `SlipBackward` for their place in the slip state.
        old_lli: u8,
        /// The LLI byte of the observation (hex).
        new_lli: u8,
    },
    /// `slip detected GF jump (sat=%2d L1-L%d dGF=%.3f)`.
    SlipGeometryFree {
        satellite: u8,
        /// The second frequency of the pair, counted from 1 (the printed `k+1`; the first is
        /// always `L1`).
        frequency: u8,
        /// The old geometry-free phase minus the new one, `gf0-gf1` (m).
        jump: f64,
    },
    /// `slip detected doppler (sat=%2d rcv=%d dL%d=%.3f off=%.3f tt=%.2f)`.
    SlipDoppler {
        satellite: u8,
        receiver: u8,
        /// Frequency counted from 1 (C prints it plus 1).
        frequency: u8,
        /// The Doppler-phase difference minus the mean of the epoch (cycles/s).
        difference: f64,
        /// The mean of the epoch (cycles/s).
        offset: f64,
        /// The time since the last phase of this receiver, satellite and frequency (s).
        interval: f64,
    },
    /// `outlier rejected (sat=%3d-%3d %s%d v=%.3f)`.
    OutlierRejected {
        /// The reference satellite.
        reference: u8,
        satellite: u8,
        /// A pseudorange (`P`) and not a carrier phase (`L`).
        code: bool,
        /// Frequency counted from 1 (C prints it plus 1).
        frequency: u8,
        /// The double-difference residual (m).
        residual: f64,
    },
    /// `large residual (sat=%2d-%2d %s%d v=%6.3f sig=%.3f)`.
    LargeResidual {
        reference: u8,
        satellite: u8,
        /// `L` (phase), `P` (code) or `C` (the baseline constraint row, printed as
        /// `sat= 0- 0 C1`).
        kind: char,
        /// Frequency counted from 1 (C prints it plus 1).
        frequency: u8,
        /// The residual (m).
        residual: f64,
        /// The square root of the variance of the residual (m).
        sigma: f64,
    },
    /// `initial base station position error`.
    BaseStationPositionError,
    /// `age of differential error (age=%.1f)`.
    AgeOfDifferentialError { age: f64 },
    /// `no common satellite`.
    NoCommonSatellite,
    /// `rover initial position error`.
    RoverPositionError,
    /// `not enough double-differenced residual, n=%d`.
    NotEnoughDoubleDifferences { count: usize },
    /// `filter error (info=%d)`.
    FilterError { info: i32 },
    /// `point pos error (%s)`.
    PointPositionError(PointErrorMessage),
    /// `no base station observation data for rtk`.
    NoBaseObservations,
}

impl RtkMessage {
    /// The kind of the message.
    pub fn kind(&self) -> RtkMessageKind {
        match self {
            RtkMessage::CodeChange { .. } => RtkMessageKind::CodeChange,
            RtkMessage::SlipForward { .. } => RtkMessageKind::SlipForward,
            RtkMessage::SlipBackward { .. } => RtkMessageKind::SlipBackward,
            RtkMessage::SlipHalfCycle { .. } => RtkMessageKind::SlipHalfCycle,
            RtkMessage::SlipGeometryFree { .. } => RtkMessageKind::SlipGeometryFree,
            RtkMessage::SlipDoppler { .. } => RtkMessageKind::SlipDoppler,
            RtkMessage::OutlierRejected { .. } => RtkMessageKind::OutlierRejected,
            RtkMessage::LargeResidual { .. } => RtkMessageKind::LargeResidual,
            RtkMessage::BaseStationPositionError => RtkMessageKind::BaseStationPositionError,
            RtkMessage::AgeOfDifferentialError { .. } => RtkMessageKind::AgeOfDifferentialError,
            RtkMessage::NoCommonSatellite => RtkMessageKind::NoCommonSatellite,
            RtkMessage::RoverPositionError => RtkMessageKind::RoverPositionError,
            RtkMessage::NotEnoughDoubleDifferences { .. } => {
                RtkMessageKind::NotEnoughDoubleDifferences
            }
            RtkMessage::FilterError { .. } => RtkMessageKind::FilterError,
            RtkMessage::PointPositionError(_) => RtkMessageKind::PointPositionError,
            RtkMessage::NoBaseObservations => RtkMessageKind::NoBaseObservations,
        }
    }
}

/// The text of a number or a word after `key`, up to a blank, a bracket or a comma.
fn token_after<'a>(text: &'a str, key: &str) -> &'a str {
    let rest = text
        .split_once(key)
        .unwrap_or_else(|| panic!("no {key:?} in {text:?}"))
        .1
        .trim_start();
    let end = rest
        .find(|c: char| c.is_whitespace() || c == ')' || c == ',')
        .unwrap_or(rest.len());
    &rest[..end]
}

fn hex_after(text: &str, key: &str) -> u8 {
    u8::from_str_radix(token_after(text, key).split("->").next().unwrap_or(""), 16)
        .unwrap_or_else(|_| panic!("not a hex number after {key:?} in {text:?}"))
}

/// The two satellite numbers and the type and frequency of `sat=%3d-%3d %s%d` or
/// `sat=%2d-%2d %s%d`: `(reference, satellite, kind, frequency)`.
fn parse_double_difference_head(text: &str) -> (u8, u8, char, u8) {
    let rest = text
        .split_once("sat=")
        .unwrap_or_else(|| panic!("no sat= in {text:?}"))
        .1;
    let (reference, rest) = rest
        .split_once('-')
        .unwrap_or_else(|| panic!("no '-' in {text:?}"));
    let mut words = rest.split_whitespace();
    let satellite = words.next().unwrap_or("");
    let kind_text = words.next().unwrap_or("");
    let mut chars = kind_text.chars();
    let kind = chars
        .next()
        .unwrap_or_else(|| panic!("no type in {text:?}"));
    (
        number(reference),
        number(satellite),
        kind,
        number(chars.as_str()),
    )
}

/// Parses the text of a line `2 <hh:mm:ss.ss>: <message>` after the colon and the blank.
pub fn parse_rtk_message(text: &str) -> RtkMessage {
    if text.starts_with("slip detected, code change") {
        // `code=%2d %2s to %2d %2s`: a number and a name; the name can be blank.
        let (old_text, new_text) = text
            .split_once(" code=")
            .expect("code=")
            .1
            .split_once(" to ")
            .expect("to");
        let code_and_name = |part: &str| -> (u8, String) {
            let part = part.trim_end_matches(')');
            let mut words = part.split_whitespace();
            let code = number(words.next().unwrap_or(""));
            (code, words.collect::<Vec<&str>>().join(" "))
        };
        let (old_code, old_code_name) = code_and_name(old_text);
        let (new_code, new_code_name) = code_and_name(new_text);
        RtkMessage::CodeChange {
            satellite: number(token_after(text, "sat=")),
            receiver: number(token_after(text, "rcv=")),
            frequency: number(token_after(text, "F=")),
            old_code,
            old_code_name,
            new_code,
            new_code_name,
        }
    } else if text.starts_with("slip detected forward") {
        RtkMessage::SlipForward {
            satellite: number(token_after(text, "sat=")),
            receiver: number(token_after(text, "rcv=")),
            frequency: number(token_after(text, "F=")),
            lli: hex_after(text, "LLI="),
        }
    } else if text.starts_with("slip detected backward") {
        RtkMessage::SlipBackward {
            satellite: number(token_after(text, "sat=")),
            receiver: number(token_after(text, "rcv=")),
            frequency: number(token_after(text, "F=")),
            lli: hex_after(text, "LLI="),
        }
    } else if text.starts_with("slip detected half-cyc") {
        let new_text = text.split_once("->").expect("->").1;
        RtkMessage::SlipHalfCycle {
            satellite: number(token_after(text, "sat=")),
            receiver: number(token_after(text, "rcv=")),
            frequency: number(token_after(text, "F=")),
            old_lli: hex_after(text, "LLI="),
            new_lli: u8::from_str_radix(new_text.trim_end_matches(')'), 16)
                .unwrap_or_else(|_| panic!("not a hex number in {text:?}")),
        }
    } else if text.starts_with("slip detected GF jump") {
        RtkMessage::SlipGeometryFree {
            satellite: number(token_after(text, "sat=")),
            frequency: number(token_after(text, " L1-L")),
            jump: number(token_after(text, "dGF=")),
        }
    } else if text.starts_with("slip detected doppler") {
        let (frequency, rest) = text
            .split_once(" dL")
            .and_then(|(_, tail)| tail.split_once('='))
            .expect("dL<f>=");
        RtkMessage::SlipDoppler {
            satellite: number(token_after(text, "sat=")),
            receiver: number(token_after(text, "rcv=")),
            frequency: number(frequency),
            difference: number(rest.split_whitespace().next().unwrap_or("")),
            offset: number(token_after(text, "off=")),
            interval: number(token_after(text, "tt=")),
        }
    } else if text.starts_with("outlier rejected") {
        let (reference, satellite, kind, frequency) = parse_double_difference_head(text);
        RtkMessage::OutlierRejected {
            reference,
            satellite,
            code: kind == 'P',
            frequency,
            residual: number(token_after(text, "v=")),
        }
    } else if text.starts_with("large residual") {
        let (reference, satellite, kind, frequency) = parse_double_difference_head(text);
        RtkMessage::LargeResidual {
            reference,
            satellite,
            kind,
            frequency,
            residual: number(token_after(text, "v=")),
            sigma: number(token_after(text, "sig=")),
        }
    } else if text.starts_with("initial base station position error") {
        RtkMessage::BaseStationPositionError
    } else if text.starts_with("age of differential error") {
        RtkMessage::AgeOfDifferentialError {
            age: number(token_after(text, "age=")),
        }
    } else if text.starts_with("no common satellite") {
        RtkMessage::NoCommonSatellite
    } else if text.starts_with("rover initial position error") {
        RtkMessage::RoverPositionError
    } else if text.starts_with("not enough double-differenced residual") {
        RtkMessage::NotEnoughDoubleDifferences {
            count: number(token_after(text, "n=")),
        }
    } else if text.starts_with("filter error") {
        RtkMessage::FilterError {
            info: number(token_after(text, "info=")),
        }
    } else if let Some(rest) = text.strip_prefix("point pos error (") {
        RtkMessage::PointPositionError(parse_point_error_message(
            rest.trim_end().trim_end_matches(')'),
        ))
    } else if text.starts_with("no base station observation data for rtk") {
        RtkMessage::NoBaseObservations
    } else {
        panic!("unknown message in the trace extract: {text:?}")
    }
}

/// One line `3 sat=...` of a trace extract (line kind (e)): one double difference that
/// passed the outlier test, in one pass of the double difference step.
#[derive(Clone, Debug, PartialEq)]
pub struct RtkDoubleDifference {
    /// The reference satellite (the C satellite number).
    pub reference: u8,
    /// The other satellite (the C satellite number).
    pub satellite: u8,
    /// A pseudorange (`P`) and not a carrier phase (`L`).
    pub code: bool,
    /// Frequency, 1 based.
    pub frequency: u8,
    /// The double-difference residual `v` (m).
    pub residual: f64,
    /// Variance `R` of the reference satellite (m2).
    pub reference_variance: f64,
    /// Variance `R` of the other satellite (m2).
    pub satellite_variance: f64,
    /// Inter-channel bias term `icb` (m).
    pub icbias: f64,
    /// Lock count of the other satellite.
    pub lock: i32,
    /// The phase bias state `x` of the other satellite and frequency.
    pub bias: f64,
    /// Its variance `P`.
    pub bias_variance: f64,
}

/// One line of an epoch of a trace extract, after the line `3 rtkpos`.
#[derive(Clone, Debug, PartialEq)]
pub enum RtkTraceLine {
    /// (b) `2 <hh:mm:ss.ss>: <message>`: the time text and the message.
    Message { time: String, message: RtkMessage },
    /// (c) `2 reset rtk position due to large variance: var=<f>`.
    PositionReset { variance: f64 },
    /// (d) `3 udbias : obs outage counter overflow (sat=<n> L<k> n=<count>)`.
    OutageReset {
        satellite: u8,
        frequency: u8,
        count: u32,
    },
    /// (e) a double difference.
    DoubleDifference(RtkDoubleDifference),
    /// (f) `3 constbl : baseline len   v=<f> R=<f>`.
    BaselineConstraint { residual: f64, variance: f64 },
}

/// One epoch of a trace extract: the line `3 rtkpos` and the lines up to the next one.
#[derive(Clone, Debug, PartialEq)]
pub struct RtkTraceEpoch {
    /// The time text `yyyy/mm/dd hh:mm:ss.sss` of the first rover record.
    pub time: String,
    /// The number of records (rover and base) that `rtkpos` got.
    pub records: usize,
    /// The lines of the epoch in the order of the file.
    pub lines: Vec<RtkTraceLine>,
}

fn parse_double_difference_line(line: &str) -> RtkDoubleDifference {
    let (reference, satellite, kind, frequency) = parse_double_difference_head(line);
    let variances = line
        .split_once("R=")
        .expect("R=")
        .1
        .split("icb=")
        .next()
        .unwrap_or("");
    let mut variances = variances.split_whitespace();
    RtkDoubleDifference {
        reference,
        satellite,
        code: kind == 'P',
        frequency,
        residual: number(value_after(line, " v=")),
        reference_variance: number(variances.next().unwrap_or("")),
        satellite_variance: number(variances.next().unwrap_or("")),
        icbias: number(value_after(line, "icb=")),
        lock: number(value_after(line, "lock=")),
        bias: number(value_after(line, " x=")),
        bias_variance: number(value_after(line, " P=")),
    }
}

/// Parses a trace extract of a run of section 14 (filter A, B or C). The first line is a line
/// `3 rtkpos`. Panics on a line of another kind.
pub fn parse_rtk_trace_extract(text: &str) -> Vec<RtkTraceEpoch> {
    let mut epochs: Vec<RtkTraceEpoch> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("3 rtkpos  : time=") {
            let (time, _) = rest.split_once(" n=").expect("n=");
            epochs.push(RtkTraceEpoch {
                time: time.to_string(),
                records: number(value_after(rest, " n=")),
                lines: Vec::new(),
            });
            continue;
        }
        let epoch = epochs.last_mut().expect("a line 3 rtkpos first");
        let parsed = if let Some(rest) =
            line.strip_prefix("2 reset rtk position due to large variance: var=")
        {
            RtkTraceLine::PositionReset {
                variance: number(rest),
            }
        } else if let Some(rest) = line.strip_prefix("3 udbias : obs outage counter overflow (") {
            RtkTraceLine::OutageReset {
                satellite: number(token_after(rest, "sat=")),
                frequency: number(token_after(rest, " L")),
                count: number(token_after(rest, " n=")),
            }
        } else if line.starts_with("3 sat=") {
            RtkTraceLine::DoubleDifference(parse_double_difference_line(line))
        } else if line.starts_with("3 constbl : baseline len") {
            RtkTraceLine::BaselineConstraint {
                residual: number(value_after(line, " v=")),
                variance: number(value_after(line, " R=")),
            }
        } else if let Some(rest) = line.strip_prefix("2 ") {
            let (time, message) = rest
                .split_once(": ")
                .unwrap_or_else(|| panic!("bad message line: {line:?}"));
            assert_eq!(time.len(), RTK_MESSAGE_TIME_LENGTH, "time text of {line:?}");
            RtkTraceLine::Message {
                time: time.to_string(),
                message: parse_rtk_message(message),
            }
        } else {
            panic!("unknown line in the trace extract: {line:?}")
        };
        epoch.lines.push(parsed);
    }
    epochs
}

/// Width of the key column of an option file: `"%-18s =%s"` of the option writer of C.
pub const CONF_KEY_WIDTH: usize = 18;

/// Reads the text of an option file as `(key, value)` pairs, in the order of the file. It
/// asserts the key column of every line.
pub fn conf_entries(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(|line| {
            let (key, value) = line.split_once('=').expect("key=value");
            assert_eq!(key.len(), CONF_KEY_WIDTH + 1, "key column of {line:?}");
            assert!(key.ends_with(' '), "key column of {line:?}");
            (key.trim().to_string(), value.to_string())
        })
        .collect()
}

/// The value of a key of an option file; panics when the key is missing.
pub fn conf_value<'a>(entries: &'a [(String, String)], key: &str) -> &'a str {
    &entries
        .iter()
        .find(|(k, _)| k == key)
        .unwrap_or_else(|| panic!("no key {key}"))
        .1
}

/// The option keys of the SNR mask levels, by frequency index.
pub const SNR_MASK_KEYS: [&str; 4] = [
    "pos1-snrmask_L1",
    "pos1-snrmask_L2",
    "pos1-snrmask_L5",
    "pos1-snrmask_L6",
];

/// The 9 levels (dB-Hz) of a value of one of [`SNR_MASK_KEYS`]: a list with commas.
pub fn snr_mask_row(value: &str) -> [f64; 9] {
    let row: Vec<f64> = value
        .split(',')
        .map(|level| level.trim().parse().expect("a level"))
        .collect();
    row.try_into().expect("9 levels")
}

/// The excluded and the included satellites of a value of the key `pos1-exclsats`: ids with
/// blanks between them, `+` before an included one.
pub fn satellite_lists(
    value: &str,
) -> (
    Vec<rtklib2_core::sat::Satellite>,
    Vec<rtklib2_core::sat::Satellite>,
) {
    let (mut excluded, mut included) = (Vec::new(), Vec::new());
    for id in value.split_whitespace() {
        let (list, id) = match id.strip_prefix('+') {
            Some(id) => (&mut included, id),
            None => (&mut excluded, id),
        };
        list.push(id.parse().expect("a satellite id"));
    }
    (excluded, included)
}

/// The names of the runs of `testdata/reference/commands.txt`, section 37, that change one
/// option of the run `multi_static`. They have the files `rtk_<run>.conf` and `.pos` only.
pub const RTK_OPTION_RUNS: [&str; 5] = [
    "multi_snr",
    "multi_mask_rover",
    "multi_mask_base",
    "multi_exclude",
    "multi_std",
];

/// The names of the runs with integer ambiguities that the engine can run, of
/// `testdata/reference/commands.txt`, section 38.
pub const RTK_FIX_RUNS: [&str; 14] = [
    "gps_ar_cont",
    "gps_ar_iono",
    "multi_ar_cont",
    "multi_ar_part",
    "gps_ar_inst",
    "multi_ar_inst",
    "gps_ar_start",
    "gps_ar_gap",
    "gps_ar_hold",
    "multi_ar_kin",
    "multi_ar_hold",
    "multi_ar_glo",
    "multi_ar_slip",
    "multi_ar_auto",
];

/// The stored run of `commands.txt`, the section on the stable covariance update, with
/// dynamics on and 30 s between the epochs. It has no trace and no status file.
pub const RTK_DYNAMICS_RUN: &str = "multi_ar_dyn";

/// The stored run of `commands.txt`, the section on the run with dynamics and fix-and-hold
/// on the GPS pair: its mode, dynamics and integer mode are those that the C program takes
/// without an option file. It has no trace and no status file.
pub const RTK_DEFAULT_RUN: &str = "gps_ar_default";

/// The stored run of `commands.txt`, the section on the moving receiver: five minutes of a
/// receiver that drives, one epoch each second, with the default options. It has no trace and
/// no status file.
pub const RTK_MOVE_RUN: &str = "move_default";

/// Bound of the channel bias of a status file (cycles): one print step of the `%.5f` of the
/// C program.
pub const STAT_CHANNEL_BIAS_BOUND: f64 = 1e-5;

/// Bound of the receiver bias of GLONASS of a status file (m for each step of the channel
/// number): one print step of the `%.4f` of the C program.
pub const STAT_HARDWARE_BIAS_BOUND: f64 = 1e-4;

/// Bound of the printed ratio: one print step of `%6.1f` of the `.pos` file plus 1e-9.
pub const RTK_RATIO_BOUND: f64 = 0.1 + 1e-9;

/// Bound of the Doppler difference and of its mean in the trace line "slip detected doppler"
/// (cycles/s): one print step of the `%.3f` format of RTKLIB-EX plus 1e-9.
pub const TRACE_DOPPLER_BOUND: f64 = 1e-3 + 1e-9;

/// Bound of the time since the saved phase in that line (s): one print step of the `%.2f`
/// format of RTKLIB-EX plus 1e-9.
pub const TRACE_INTERVAL_BOUND: f64 = 0.01 + 1e-9;

/// Whether the tests run on the host of the stored C output: macOS on ARM64
/// (`testdata/reference/commands.txt`, section 3). Only there the port calls the same math
/// library as the C program. On another target the last bits of `sin`, `cos` and the other
/// functions of the system math library can differ.
pub const STORED_OUTPUT_HOST: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));

/// The line `resamb : validation ok` or the message "ambiguity validation failed" of one
/// search.
#[derive(Clone, Debug, PartialEq)]
pub struct FixTraceVerdict {
    pub passed: bool,
    /// The number of pairs.
    pub pairs: usize,
    /// Second squared norm over the first one, `%.2f`.
    pub ratio: f64,
    /// The threshold of the ratio, `%.2f`.
    pub threshold: f64,
    /// The squared norms of the two candidates, `%.2f`.
    pub norms: [f64; 2],
}

/// The lines of one search, from the line `3 ddidx` on. The satellites are C satellite
/// numbers. A search with too few pairs has only the two satellite lists, and none of them
/// without a pair.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FixTraceAttempt {
    pub reference: Vec<u8>,
    pub satellite: Vec<u8>,
    /// `N(0)`: the float values (cycles), `%.2f`.
    pub float: Vec<f64>,
    /// `Qb*1000`: their variances times 1000, `%.4f`.
    pub variance: Vec<f64>,
    /// `N(1)`: the best integers.
    pub best: Vec<f64>,
    pub verdict: Option<FixTraceVerdict>,
}

/// One epoch of a trace extract of a run with integer ambiguities (section 38 of
/// `testdata/reference/commands.txt`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FixTraceEpoch {
    /// The line `3 Skip AR`: no search.
    pub skipped: bool,
    pub searches: Vec<FixTraceAttempt>,
    /// The messages of the lines `2 <time>: `, without the time.
    pub messages: Vec<String>,
    /// The line `3 holdamb :`: a call of the hold, also one with too few pairs.
    pub held: bool,
    /// Lines `3 udbias : obs outage counter overflow`.
    pub outages: usize,
    /// The satellites of the lines `3 AR: exclude sat`.
    pub excluded: Vec<u8>,
    /// The satellites of the lines `3 AR: restore sat`.
    pub restored: Vec<u8>,
    /// Satellite and frequency index of the lines `3 remove sat`.
    pub delayed: Vec<(u8, usize)>,
    /// The line `3 Fix and hold complete`: the static start ends.
    pub switched: bool,
    /// The line `3 No data for > 5 min`: back to the static start.
    pub returned: bool,
}

fn parse_verdict(passed: bool, text: &str) -> FixTraceVerdict {
    let (_, norms) = text.split_once(" s=").expect("s=");
    let (first, second) = norms
        .trim_end_matches(')')
        .split_once('/')
        .expect("two norms");
    FixTraceVerdict {
        passed,
        pairs: number(token_after(text, "nb=")),
        ratio: number(token_after(text, "ratio=")),
        threshold: number(token_after(text, "thresh=")),
        norms: [number(first), number(second)],
    }
}

/// The number of values of a list line of a trace.
fn numbers<T: std::str::FromStr>(text: &str) -> Vec<T> {
    text.split_whitespace().map(number).collect()
}

/// Parses a trace extract of a run with integer ambiguities. Panics on a line of another
/// kind.
pub fn parse_fix_trace_extract(text: &str) -> Vec<FixTraceEpoch> {
    let mut epochs: Vec<FixTraceEpoch> = Vec::new();
    for line in text.lines() {
        if line.starts_with("3 rtkpos  : time=") {
            epochs.push(FixTraceEpoch::default());
            continue;
        }
        let epoch = epochs.last_mut().expect("a line 3 rtkpos first");
        let list = |key: &str| line.strip_prefix(key);
        let search = epoch.searches.last_mut();
        if line == "3 Skip AR" {
            epoch.skipped = true;
        } else if line.starts_with("3 ddidx: ") {
            epoch.searches.push(FixTraceAttempt::default());
        } else if let Some(rest) = list("3 refSats=") {
            search.expect("a search").reference = numbers(rest);
        } else if let Some(rest) = list("3 fixSats=") {
            search.expect("a search").satellite = numbers(rest);
        } else if let Some(rest) = list("3 N(0)=") {
            search.expect("a search").float = numbers(rest);
        } else if let Some(rest) = list("3 Qb*1000=") {
            search.expect("a search").variance = numbers(rest);
        } else if let Some(rest) = list("3 N(1)=") {
            search.expect("a search").best = numbers(rest);
        } else if let Some(rest) = list("3 AR: exclude sat ") {
            epoch.excluded.push(number(rest));
        } else if let Some(rest) = list("3 AR: restore sat ") {
            epoch.restored.push(number(rest));
        } else if let Some(rest) = list("3 remove sat ") {
            // 3 remove sat 18:1 lock=0
            let (satellite, rest) = rest.split_once(':').expect("a frequency");
            let (frequency, _) = rest.split_once(' ').expect("a lock");
            epoch.delayed.push((number(satellite), number(frequency)));
        } else if let Some(rest) = list("3 resamb : validation ok ") {
            search.expect("a search").verdict = Some(parse_verdict(true, rest));
        } else if let Some(rest) = list("2 ") {
            let (_, message) = rest.split_once(": ").expect("a message");
            if message.starts_with("ambiguity validation failed") {
                search.expect("a search").verdict = Some(parse_verdict(false, message));
            }
            epoch.messages.push(message.to_string());
        } else if line == "3 holdamb :" {
            epoch.held = true;
        } else if let Some(message) = list("3 holdamb: ") {
            // too few pairs: the message is a trace line, kept with the other messages
            epoch.messages.push(message.to_string());
        } else if line.starts_with("3 udbias : obs outage counter overflow") {
            epoch.outages += 1;
        } else if line.starts_with("3 Fix and hold complete") {
            epoch.switched = true;
        } else if line.starts_with("3 No data for > 5 min") {
            epoch.returned = true;
        } else {
            let known = [
                "3 posvar=",
                "3 prevRatios= ",
                "3 num ambiguities ",
                "3 N(2)=",
                "3 low ratio: ",
                "3 rerun AR ",
            ];
            assert!(
                known.iter().any(|key| line.starts_with(key)),
                "unknown line in the trace extract: {line:?}"
            );
        }
    }
    epochs
}

/// The solutions of an [`Rtk`] engine over `epochs` of the station STR1 with the error model,
/// the selection and the Doppler error of `single`, with no base record, `output_single` and
/// no dynamics: each solution is the single point position of the rover.
pub fn rtk_single_positions(
    single: SppOptions,
    epochs: &[ObsEpoch],
    context: &str,
) -> Vec<Solution> {
    let nav = str1_nav();
    let mut options = RtkOptions::default();
    options.systems = single.systems;
    options.dynamics = false;
    options.output_single = true;
    options.error_ratio[0] = single.error_ratio;
    options.phase_error = single.phase_error;
    options.phase_error_elevation = single.phase_error_elevation;
    options.snr_max = single.snr_max;
    options.snr_error = single.snr_error;
    options.receiver_error = single.receiver_error;
    options.doppler_error = single.doppler_error;
    options.snr_mask_rover = single.snr_mask.is_some();
    options.snr_mask = single.snr_mask.unwrap_or_default();
    options.excluded_satellites = single.excluded_satellites;
    options.included_satellites = single.included_satellites;
    let mut rtk = Rtk::new(options).expect("valid options");
    // Any position: there is no base record.
    let base_position = EcefPosition::from_raw([RE_WGS84, 0.0, 0.0]);
    epochs
        .iter()
        .enumerate()
        .map(|(index, rover)| {
            let base = ObsEpoch {
                time: rover.time,
                satellites: Vec::new(),
                code_selection: None,
            };
            let solution = rtk
                .solve(rover, &base, &base_position, &nav)
                .unwrap_or_else(|error| panic!("{context}: epoch {index}: {error:?}"));
            assert_eq!(solution.status, SolutionStatus::Single, "epoch {index}");
            solution
        })
        .collect()
}

/// Number of velocity fields of a line.
pub const POS_VELOCITY_FIELDS: usize = 9;

/// Whether two fields are the same zero with another sign.
pub fn same_zero(a: &str, b: &str) -> bool {
    let [a, b] = [a, b].map(|field| field.strip_prefix('-').unwrap_or(field));
    a == b && a.chars().all(|c| c == '0' || c == '.')
}

/// Whether two solution lines differ only in the sign of fields that print as zero:
/// `-0.0000` against ` 0.0000`. The sign of a value below the print step is lost in the
/// text of the stored file. Only the three covariances of the position, which stand
/// before the age and the ratio, and the nine velocity fields may differ.
pub fn only_zero_signs_differ(ours: &str, theirs: &str, separator: &str, velocity: bool) -> bool {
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
    let after = if velocity { POS_VELOCITY_FIELDS } else { 0 };
    let end = ours.len().saturating_sub(after);
    let covariances = end.saturating_sub(5)..end.saturating_sub(2);
    ours.len() == theirs.len()
        && (0..ours.len()).all(|i| {
            ours[i] == theirs[i]
                || (covariances.contains(&i) || i >= end) && same_zero(&ours[i], &theirs[i])
        })
}

/// The stored files of which the port's text differs only in the sign of covariances that
/// print as zero (known difference K10 of `rtklib2_formats::pos`): in the mode `fixed` the
/// covariances of the position are very small.
pub const ZERO_SIGN_FILES: [&str; 2] = ["post_rover_sinex.pos", "post_rover_header.pos"];

/// The rule of a whole file of [`ZERO_SIGN_FILES`] in a build that has the text of C: the
/// header lines are equal, and each solution line is equal or differs only in the sign of
/// such a covariance; at least one line differs.
pub fn assert_zero_sign_text(context: &str, port: &str, c: &str) {
    let [ours, theirs] = [port, c].map(|text| text.split_inclusive('\n').collect::<Vec<_>>());
    assert_eq!(ours.len(), theirs.len(), "{context}: lines");
    let mut differ = 0;
    for (ours, theirs) in ours.iter().zip(theirs) {
        if *ours != theirs {
            assert!(
                !theirs.starts_with('%') && only_zero_signs_differ(ours, theirs, "", false),
                "{context}:\nours   {ours:?}\ntheirs {theirs:?}"
            );
            differ += 1;
        }
    }
    assert!(
        differ > 0,
        "{context}: no line differs; take the file out of the list"
    );
}
