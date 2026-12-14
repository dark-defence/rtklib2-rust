//! Tests of pass 1 of the converter (`rtklib2_formats::convert::scan`).
//!
//! Source of expected values: the headers of the 8 files that the C program `convbin`
//! wrote for the public UBX log, runs u1 to u4 (`testdata/reference/ubx_20080526_*`; the
//! commands are in section 19 of `testdata/reference/commands.txt`). The test gives the
//! library the options of each run and compares the written headers with the stored
//! ones. The unit tests of the single rules are in `src/convert/screen.rs`,
//! `src/convert/options.rs` and `src/ubx/rawx.rs`; they are no check against C output.
//!
//! The local test reads files of the local data set and prints nothing. It compares with
//! `assert!`, never with a macro that shows a value.

mod common;
mod convbin;
mod local_record;

use std::fs::File;
use std::io::{self, Read};
use std::path::PathBuf;

use convbin::{ALL_SYSTEMS, assert_c_header, stored_text};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;
use rtklib2_formats::convert::obstypes::{ObsKinds, SignalMask};
use rtklib2_formats::convert::options::{
    ConvertInput, ConvertOptions, HeaderFields, InputFormat, add_comment,
};
use rtklib2_formats::convert::scan::{ScanResult, scan};
use rtklib2_formats::rinex::{NavFileKind, write_nav_header, write_obs_header};

/// The path text of the input of the C runs, as the header comment `log:` has it.
const LOG_NAME: &str = "testdata/raw/ubx_20080526.ubx";

/// The program text of the stored C files (`PRGNAME`, `VER_RTKLIB`, `PATCH_LEVEL`).
const PROGRAM: &str = "CONVBIN EX 2.5.1";

/// An input that is a file and has a name for the header.
struct FileInput {
    name: String,
    path: PathBuf,
}

impl ConvertInput for FileInput {
    fn name(&self) -> &str {
        &self.name
    }

    fn open(&self) -> io::Result<Box<dyn Read + '_>> {
        Ok(Box::new(File::open(&self.path)?))
    }
}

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
    assert!(add_comment(&mut options.header.comments, "RTKLIB2_TEST"));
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
