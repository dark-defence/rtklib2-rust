//! Tests of the NAV-SOL, NAV-TIMEGPS and TIM-TM2 time messages through the converter
//! (`rtklib2_formats::convert`), against the C program `convbin`.
//!
//! Source of expected values: the files and the status lines of the C runs n1 to n4 on a
//! changed copy of the public UBX log, `testdata/raw/ubx_20080526_nav.ubx`: its first 80
//! epochs with NAV-SOL and NAV-TIMEGPS frames put in
//! (`testdata/reference/ubx_20080526_nav*`; the script, the commands, the status lines
//! and the facts of each run are in section 25 of `testdata/reference/commands.txt`). The
//! tests give the library the options of each run; pass 1 and pass 2 write whole files
//! and the SBAS message log, and they are compared with the stored ones. Each assert
//! message starts with the id of its check; search the id in this file to find the check.
//! The data is public: a failure message names the line of the two texts. The unit tests
//! of the single rules are in `src/ubx/nav_time.rs`, `src/ubx/tim.rs`,
//! `src/ubx/decoder.rs` and `src/rinex/write_obs.rs`; they are no check against C output.
//!
//! The time mark tests use the second changed copy, `testdata/raw/ubx_20080526_tm2.ubx`:
//! its first 24 epochs with UBX-TIM-TM2 frames put in (files
//! `testdata/reference/ubx_20080526_tm2_304.obs`, `_211.obs`, `_ti.obs`, `_sort.obs`; runs
//! t1 to t6 in section 25 of `testdata/reference/commands.txt`). The options are those of
//! `convbin` with no option but `-v`: code and phase, no ionosphere lines.
//! One test reads the stored C files with time mark records through the RINEX observation
//! reader of the library.

mod common;
mod convbin;

use convbin::{
    Bytes, FileInput, at, line_of, log_difference, nav_file_difference, obs_file_difference,
    run_options, stored_text, with_marks_of, written_files_of,
};
use rtklib2_formats::convert::options::{ConvertInput, ConvertOptions, InputFormat};
use rtklib2_formats::rinex::{NavFileKind, read_obs_file};

/// The path text of the input of the C runs, as the header comment `log:` has it.
const LOG_NAME: &str = "testdata/raw/ubx_20080526_nav.ubx";

/// The byte of the copy where the input of run n3 starts: the first UBX-RXM-SFRB frame
/// (SBAS PRN 129), followed by a NAV-TIMEGPS frame and then by the second SBAS frame
/// (`tail -c +917`, section 25 of `commands.txt`, counted from 1), so that two SBAS
/// messages come before the first epoch, with a NAV-TIMEGPS frame between them.
const N3_START: usize = 916;

/// The byte of the copy where the input of run n4 starts: the second UBX-RXM-SFRB frame
/// (SBAS PRN 137), followed by a NAV-SOL frame and then by no message of type 1 or more
/// before the next epoch (`tail -c +991`, section 25 of `commands.txt`, counted from 1).
const N4_START: usize = 990;

/// The changed copy of the public log as the input of the C runs.
fn nav_copy() -> FileInput {
    FileInput {
        name: LOG_NAME.to_string(),
        path: common::testdata("raw/ubx_20080526_nav.ubx"),
    }
}

/// Compares the SBAS message log that pass 2 wrote with a stored C log.
fn assert_log_equal(run: &str, file: &str, log: &str) {
    let c_log = stored_text(file);
    if let Some(line) = log_difference(log, &c_log) {
        panic!(
            "{run} {file}: line {line} (0: length)\nwritten: {}\nC:       {}",
            line_of(log, line),
            line_of(&c_log, line)
        );
    }
}

/// The counts of a run, as the status line of `convbin` has them: `O=`, `N=` (one
/// navigation output) and `S=`.
fn assert_counts(run: &str, counts: &convbin::Written, expected: (usize, usize, usize)) {
    let counts = &counts.counts;
    assert_eq!(counts.observation, expected.0, "{run} observation count");
    assert_eq!(
        counts.navigation,
        vec![expected.1],
        "{run} navigation count"
    );
    assert_eq!(counts.sbas_log, expected.2, "{run} SBAS log count");
}

/// Check against C, runs n1 and n2 on the copy with the NAV frames.
///
/// n1: the observation file, the navigation file and the SBAS message log equal the
/// stored C files, and the counts are the ones of the status line: `O=80 N=20 S=156`. The
/// NAV frames change no observation. NAV-TIMEGPS with `valid` 0x01 or 0x02 and NAV-SOL
/// with `flags` 0x04 or 0x08 set no time, 0x03, 0x07, 0x0C and 0x0D set it
/// (`src/rcv/ublox.c:562-563`, `581-582`); the SBAS messages after such a frame take its
/// time and C cuts it to whole seconds (`src/sbas.c:914`), so the time of week of the log
/// lines follows the `fTOW` and the week of the frames.
///
/// n2: the end time 05:59:49 (`-te`). The NAV-SOL frame after the epoch 05:59:47.999 gives
/// the time 05:59:49.000; the next message of type 1 or more, a GPS ephemeris, sets the
/// stream time to it (`src/convrnx.c:283-284`), and the end test (`src/convrnx.c:1408`)
/// stops pass 2 before the navigation record: `O=24 S=44` and no record.
#[test]
fn public_nav_time_files_equal_c() {
    let copy = nav_copy();
    let inputs: [&dyn ConvertInput; 1] = [&copy];
    let mixed = [NavFileKind::Mixed];

    let written = written_files_of(&inputs, InputFormat::Ubx, &run_options(304), &mixed, true);
    let stored_obs = stored_text("ubx_20080526_nav.obs");
    if let Some((line, what)) = obs_file_difference(&written.observation, &stored_obs) {
        panic!(
            "n1 obs file: {what}, line {line}\nwritten: {}\nstored:  {}",
            line_of(&written.observation, line),
            line_of(&stored_obs, line)
        );
    }
    let c_nav = stored_text("ubx_20080526_nav.nav");
    if let Some((line, what)) = nav_file_difference(&written.navigation[0], &c_nav) {
        panic!(
            "n1 nav file: {what}, line {line}\nwritten: {}\nC:       {}",
            line_of(&written.navigation[0], line),
            line_of(&c_nav, line)
        );
    }
    assert_log_equal(
        "n1",
        "ubx_20080526_nav.sbs",
        written.log.as_deref().unwrap(),
    );
    assert_counts("n1", &written, (80, 20, 156));

    let mut options: ConvertOptions = run_options(304);
    options.end = Some(at(5.0, 59.0, 49.0));
    let written = written_files_of(&inputs, InputFormat::Ubx, &options, &mixed, true);
    assert_log_equal(
        "n2",
        "ubx_20080526_nav_n2.sbs",
        written.log.as_deref().unwrap(),
    );
    assert_counts("n2", &written, (24, 0, 44));
}

/// Check against C, runs n3 and n4: the input starts at an SBAS RXM-SFRB frame, before the
/// first epoch.
///
/// n3 starts at the first RXM-SFRB frame. C has no time yet and gives no SBAS message
/// (`src/sbas.c:912`). The next frame, a NAV-TIMEGPS frame, gives the time 05:59:27.000;
/// the next SBAS message has it, sets the stream time and so the start time of pass 2
/// (`src/convrnx.c:283-284`, `298-300`), which gives it to the first SBAS frame at the
/// file open (`src/convrnx.c:322`): the log has 156 lines, the first two of second
/// 107967.
///
/// n4 starts at the second RXM-SFRB frame. The NAV-SOL frame after it sets the decoder
/// time, but no message of type 1 or more follows before the next epoch, so the start
/// time of pass 2 is that epoch: the log has 157 lines, the first of second 107966.
#[test]
fn public_nav_time_before_the_first_epoch_equals_c() {
    let bytes = std::fs::read(common::testdata("raw/ubx_20080526_nav.ubx")).expect("the copy");
    let mixed = [NavFileKind::Mixed];
    for (run, start, file, log_lines) in [
        ("n3", N3_START, "ubx_20080526_nav_n3.sbs", 156),
        ("n4", N4_START, "ubx_20080526_nav_n4.sbs", 157),
    ] {
        let input = Bytes(bytes[start..].to_vec());
        let inputs: [&dyn ConvertInput; 1] = [&input];
        let written = written_files_of(&inputs, InputFormat::Ubx, &run_options(304), &mixed, true);
        assert_log_equal(run, file, written.log.as_deref().unwrap());
        assert_counts(run, &written, (79, 20, log_lines));
    }
}

/// The path text of the input of the runs t1 to t6, as the header comment `log:` has it.
const TM2_LOG_NAME: &str = "testdata/raw/ubx_20080526_tm2.ubx";

/// The changed copy of the public log with the time marks, as the input of the runs t1 to
/// t6.
fn tm2_copy() -> FileInput {
    FileInput {
        name: TM2_LOG_NAME.to_string(),
        path: common::testdata("raw/ubx_20080526_tm2.ubx"),
    }
}

/// The options of the runs t1 to t6: the default ones of `convbin` with a version.
fn tm2_options(version: u16) -> ConvertOptions {
    let mut options = ConvertOptions::default();
    options.version = version;
    options.program = convbin::PROGRAM.to_string();
    options
}

/// Pass 1 and pass 2 on the copy with the time marks: one navigation output, no SBAS log.
fn tm2_run(options: &ConvertOptions) -> convbin::Written {
    let copy = tm2_copy();
    let inputs: [&dyn ConvertInput; 1] = [&copy];
    written_files_of(
        &inputs,
        InputFormat::Ubx,
        options,
        &[NavFileKind::Mixed],
        false,
    )
}

/// The observation file of a run against the stored C file; a failure names the run and
/// the line of the two texts (public data).
fn assert_obs_equal(run: &str, written: &convbin::Written, file: &str) {
    let stored = stored_text(file);
    if let Some((line, what)) = obs_file_difference(&written.observation, &stored) {
        panic!(
            "{run} obs file: {what}, line {line}\nwritten: {}\nC:       {}",
            line_of(&written.observation, line),
            line_of(&stored, line)
        );
    }
}

/// The counts of a run as the status line has them: `O=`, `N=` (one navigation output)
/// and `T=`.
fn assert_mark_counts(run: &str, written: &convbin::Written, expected: (usize, usize, usize)) {
    let counts = &written.counts;
    assert_eq!(counts.observation, expected.0, "{run} observation count");
    assert_eq!(
        counts.navigation,
        vec![expected.1],
        "{run} navigation count"
    );
    assert_eq!(counts.time_marks, expected.2, "{run} time mark count");
}

/// Check against C, runs t1, t2, t3, t5 and t6 on the copy with the UBX-TIM-TM2 frames
/// (the frames are made up; section 25 of `testdata/reference/commands.txt` gives the
/// facts of each run).
///
/// t1 (3.04), t2 (2.11) and t3 (3.04, interval 2 s): the observation file equals the
/// stored C file, the mark records included, and the counts are the ones of the status
/// line. A mark stands before the epoch line when the epoch is not before the mark
/// (`src/rinex.c:2509`), else after the records (`2588`); a mark more than 60 s away
/// writes no record (`2445`); a mark that is not valid has the comment line (`2461`); in
/// 2.11 after the last records the comment joins the mark line and an empty line follows
/// (`2453`, `2593`). The time base 2 goes to GPS time (`src/rcv/ublox.c:1349-1350`); a
/// message with no new falling edge drops the mark (`1357`); of two marks between two
/// epochs the second wins (`1352`). t3 keeps a mark over the epochs that the screen drops
/// (`src/convrnx.c:1057`). Pass 1 leaves the flag of its last message, and pass 2 starts
/// with it (`src/convrnx.c:1371-1372`).
///
/// t5 (end 05:59:41) and t6 (end 05:59:38): no output but the counts, 16, 0, 4 and
/// 13, 0, 5. The last message of pass 1 has no new falling edge in t5 and a new one in t6.
#[test]
fn public_time_marks_equal_c() {
    for (run, version, file, counts) in [
        ("t1", 304, "ubx_20080526_tm2_304.obs", (24, 9, 8)),
        ("t2", 211, "ubx_20080526_tm2_211.obs", (24, 9, 8)),
    ] {
        let written = tm2_run(&tm2_options(version));
        assert_obs_equal(run, &written, file);
        assert_mark_counts(run, &written, counts);
    }
    let mut options = tm2_options(304);
    options.interval = Some(2.0);
    let written = tm2_run(&options);
    assert_obs_equal("t3", &written, "ubx_20080526_tm2_ti.obs");
    assert_mark_counts("t3", &written, (12, 9, 8));
    for (run, second, counts) in [("t5", 41.0, (16, 0, 4)), ("t6", 38.0, (13, 0, 5))] {
        let mut options = tm2_options(304);
        options.end = Some(at(5.0, 59.0, second));
        assert_mark_counts(run, &tm2_run(&options), counts);
    }
}

/// Check of the time mark of run t4 (`-sortsats`), from two C runs.
///
/// C moves the time mark with the first satellite at the sort, so its file of t4 holds the
/// mark of an older message (`src/rcv/ublox.c:1351-1355`, `src/convrnx.c:1083-1085`). The
/// library writes the mark of the last UBX-TIM-TM2 message, as without the option (known
/// difference KD-CW3 of `rtklib2_formats::convert::write`). Expected text: the C file of
/// t4 with the time mark records of the C file of t1 in their place (`with_marks_of`); the
/// two runs differ only in the sort. The counts are those of the status line of t4.
#[test]
fn public_time_marks_with_sorted_satellites_keep_the_mark() {
    let c_t4 = stored_text("ubx_20080526_tm2_sort.obs");
    let c_t1 = stored_text("ubx_20080526_tm2_304.obs");
    let expected = with_marks_of(&c_t4, &c_t1).expect("TS0 the C files of t4 and t1 pair up");
    assert!(
        obs_file_difference(&expected, &c_t4).is_some(),
        "TS1 the expected text differs from the C file of t4"
    );
    let mut options = tm2_options(304);
    options.sort_satellites = true;
    let written = tm2_run(&options);
    if let Some((line, what)) = obs_file_difference(&written.observation, &expected) {
        panic!(
            "TS2 t4 obs file: {what}, line {line}\nwritten: {}\nexpected: {}",
            line_of(&written.observation, line),
            line_of(&expected, line)
        );
    }
    assert_mark_counts("TS2 t4", &written, (24, 9, 8));
}

/// The library RINEX reader reads the stored C files of runs t1, t2 and t3, which hold
/// time mark records: it skips the records and keeps every epoch.
///
/// The files are RINEX 3.04 (t1 and t3) and RINEX 2.11 (t2), with the mark lines, the
/// comment line of a mark that is not valid and the empty line that ends a 2.11 file
/// after a mark. The epoch counts are the `O=` values of the C status lines of the three
/// runs in section 25 of `testdata/reference/commands.txt`: 24, 24 and 12.
#[test]
fn library_reader_keeps_every_epoch_of_the_c_files_with_time_marks() {
    for (name, epochs) in [
        ("ubx_20080526_tm2_304.obs", 24),
        ("ubx_20080526_tm2_211.obs", 24),
        ("ubx_20080526_tm2_ti.obs", 12),
    ] {
        let obs = read_obs_file(common::testdata(&format!("reference/{name}")))
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(obs.epochs.len(), epochs, "{name}");
    }
}
