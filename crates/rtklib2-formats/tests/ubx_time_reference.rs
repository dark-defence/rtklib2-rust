//! Tests of the NAV-SOL and NAV-TIMEGPS time messages through the converter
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
//! of the single rules are in `src/ubx/nav_time.rs` and `src/ubx/decoder.rs`; they are no
//! check against C output.

mod common;
mod convbin;

use convbin::{
    Bytes, FileInput, at, line_of, log_difference, nav_file_difference, obs_file_difference,
    run_options, stored_text, written_files_of,
};
use rtklib2_formats::convert::options::{ConvertInput, ConvertOptions};
use rtklib2_formats::rinex::NavFileKind;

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

    let written = written_files_of(&inputs, &run_options(304), &mixed, true);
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
    let written = written_files_of(&inputs, &options, &mixed, true);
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
        let written = written_files_of(&inputs, &run_options(304), &mixed, true);
        assert_log_equal(run, file, written.log.as_deref().unwrap());
        assert_counts(run, &written, (79, 20, log_lines));
    }
}
