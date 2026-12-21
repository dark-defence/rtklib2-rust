// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD
// 2-Clause license, see LICENSE.

//! The command `convbin`: converts a receiver raw data log to RINEX files and an SBAS
//! message log, as the C program `convbin` (`app/consapp/convbin/convbin.c`).
//!
//! # Known differences from C
//!
//! - KD-CB1: an option error stops the program with exit code 2 and a message before
//!   any file is read or written: an unknown option (also `-` alone), an option with
//!   no value, a value that is not a number (C reads with `atof`, `atoi` or `sscanf`
//!   and takes the leading part or 0), `-f 0`, a version other than 2.10 to 2.12 and
//!   3.00 to 3.05 (C writes any number), a satellite of `-x` or a system of `-y` that
//!   C does not know (C ignores it, lines 562 and 565-572), a token of `-mask` or
//!   `-nomask` that C skips (KD-OT1 of `rtklib2_formats::convert::obstypes`), more
//!   comments than a header holds (C drops the rest), a second input file (C takes
//!   the last, line 601), a receiver option word that the decoder does not have
//!   (KD-CS4 of `rtklib2_formats::convert::options`), the C options that this program
//!   does not have (`-ot`, `-ol`, `-trace`) and a C format other than `ubx` or
//!   `rtcm3`, by `-r` or by the file extension. C prints the help and exits 0 for an
//!   unknown option and an option with no value (lines 599, 178-183). Texts have no
//!   length limit; C copies `-ro`, `-hm`, `-hn`, `-ht`, `-c` and the pieces of `-ho`
//!   to `-hd` into fixed buffers with no length check (lines 472-523, 581), and cuts
//!   `--glofcn` at 1023 bytes (lines 347-348). A `--glofcn` number that does not fit
//!   a C `int` is invalid here; C has no defined result.
//! - KD-CB2: `--version` prints `rtklib2 <version>`; C prints
//!   `convbin RTKLIB EX 2.5.1` (line 596). Help names only options and format of
//!   this program. Program text of header line `PGM / RUN BY / DATE` is
//!   `rtklib2 <version>`; C writes `CONVBIN EX 2.5.1` (line 692).
//! - KD-CB3: no `scanning:` lines and no status lines while inputs are read
//!   (`src/convrnx.c` lines 817-824, 1407). Last status line has no `E=` count:
//!   converter returns no decoder error count (C `n[NOUTFILE]`, line 1415). Messages
//!   C does not have: `input format not supported: <name>`,
//!   `input file name is not UTF-8 text: <path>`,
//!   `output names an input file: <path>`,
//!   `two outputs name one file: <path> <path>`,
//!   `file identity error: <path>: <error>`, `file cleanup error: <path>`,
//!   `file write error: <path>: <error>`, `file remove error: <path>`, library
//!   errors, and option errors of KD-CB1.
//! - KD-CB4: input files follow C on Linux and macOS (`expath`, `src/rtkcmn.c`
//!   lines 3366-3401) on every system: ASCII case folded, leading dots skipped,
//!   sorted by bytes. C on Windows (lines 3346-3365, read, not run; Win32
//!   `FindFirstFile`) keeps leading dots, takes the folder only up to a backslash,
//!   and gives the pattern itself when nothing matches. Entries that are not
//!   regular files are skipped here; C keeps them and reads no data from them.
//!   A matched file name that is not UTF-8 is an error. All matches are kept; C
//!   drops matches above 1024 without a message (`MAXEXFILE`, `src/rtklib.h` line
//!   275). Without `-r`, first file in byte order gives format; C takes first file
//!   in system order (`app/consapp/convbin/convbin.c` line 644, `expath` with `nmax`
//!   1).
//! - KD-CB5: absent outputs and missing original-path parents are reserved before
//!   writes by `rtklib2_stream::file::create_distinct_outputs`. Inputs are scanned
//!   first. No data is written and no existing output is truncated until identities
//!   pass. An output naming an input or another output, including filesystem case
//!   and Unicode aliases, is refused with exit 1. C compares output/input text only
//!   (`src/convrnx.c` line 901), so empties aliased inputs or shares output files.
//!   Conflicts remove only this run's reservations and new empty parents. Cleanup
//!   failure reports each remaining path; crash can leave these visible objects.
//!   Ordinary open failure keeps earlier new outputs empty and removes later
//!   reservations. Existing outputs stay unchanged while identity is unproved; after
//!   it passes, an ordinary open failure can leave earlier existing outputs empty.
//!   C wrote headers before an open failure (lines 906-912). Existing Windows hard
//!   links, cross-filesystem views and external namespace races remain limits of the
//!   shared identity owner. Stream server behavior stays unchanged.
//!   A write error stops the run with exit code 1 (KD-CW2 of
//!   `rtklib2_formats::convert::write`); C ends with exit code 0. A failed removal of
//!   an empty output prints a line and the run goes on; C ignores it (line 1430).
//! - KD-CB6: an output with no record is removed by the name of the file that was
//!   written, after keywords and the `_`; input is never removed. C removes the
//!   name text before keywords (`src/convrnx.c` lines 1429-1431): it leaves empty
//!   files whose names have keywords (with `-c` and version 2: GLONASS, QZSS,
//!   Galileo, BeiDou and NavIC files), and removes input when an empty output took
//!   input name with `_`.
//! - KD-CB7: RTCM reference time uses `-tr`, `-ts`, `-te`, usable tag, then UTC
//!   modification time of first byte-sorted expanded input, on every platform.
//!   Zero tag time falls through; C accepts it and may use CPU time. C file-time
//!   expansion keeps one directory match before sorting, which can differ even
//!   on POSIX (`app/consapp/convbin/convbin.c:388`, `614-618`). The MSVC condition
//!   `gmtime_s != 0` skips successful mtime conversion (same file, 407-418;
//!   source read only). Unusable sources give an error requesting `-tr` before
//!   output preparation; no current-week fallback. Copied archives with changed
//!   mtime can need explicit `-tr`.

mod args;
mod paths;

#[cfg(test)]
#[path = "../../tests/shared/temp_dir.rs"]
mod temp_dir;

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rtklib2_core::time::Time;
use rtklib2_formats::convert::options::ConvertInput;
use rtklib2_formats::convert::options::InputFormat;
use rtklib2_formats::convert::scan::scan;
use rtklib2_formats::convert::write::{RinexOutputs, WriteCounts, write_rinex};
use rtklib2_formats::keywords::{KeywordValues, replace_keywords};
use rtklib2_formats::rinex::{NavFileKind, run_date_text};
use rtklib2_formats::timetag::{FILE_TIME_HEADER_LEN, decode_file_time};
use rtklib2_stream::clock::system_time;
use rtklib2_stream::file::{OutputError, OutputFailure, create_distinct_outputs};

use args::{Command, Format, FormatError, OUTPUT_COUNT};

/// The label of each output in the lines of the output names (C `convbin`, lines
/// 303-311).
const LABELS: [&str; OUTPUT_COUNT] = [
    "->rinex obs : ",
    "->rinex nav : ",
    "->rinex gnav: ",
    "->rinex hnav: ",
    "->rinex qnav: ",
    "->rinex lnav: ",
    "->rinex cnav: ",
    "->rinex inav: ",
    "->sbas log  : ",
];

/// The kind of the navigation file at the outputs 1 to 7 (C `ofile[1]` to `ofile[7]`,
/// `app/consapp/convbin/convbin.c` lines 220-283).
const NAVIGATION_KINDS: [NavFileKind; 7] = [
    NavFileKind::Mixed,
    NavFileKind::Glonass,
    NavFileKind::Sbas,
    NavFileKind::Qzss,
    NavFileKind::Galileo,
    NavFileKind::BeiDou,
    NavFileKind::NavIc,
];

/// The letter of each output in the status line (C `type`, `src/convrnx.c` line 1262:
/// `ONGHQLCISET`, without the letters `E` and `T`).
const STATUS_LETTERS: [char; OUTPUT_COUNT] = ['O', 'N', 'G', 'H', 'Q', 'L', 'C', 'I', 'S'];

/// The letter of the time marks in the status line (C `type`, `T`).
const TIME_MARK_LETTER: char = 'T';

/// Exit code of an input that cannot be read or written (C `EXIT_FAILURE`).
const EXIT_FAILURE: u8 = 1;

/// The status line shows the end time when it is more than this many seconds after the
/// start time (C `showstat`, `src/convrnx.c` line 1273).
const MIN_SPAN_S: f64 = 0.9;

/// Characters of the start time that the end time leaves out: `yyyy/` (C `s+5`, line
/// 1275).
const YEAR_TEXT_LEN: usize = 5;

/// Writes a message as C `showmsg` does (`app/consapp/convbin/convbin.c` lines
/// 185-191): the text, then a CR, or a LF when the text is empty. A failed write is no
/// error of the program.
fn show(text: &str) {
    let end = if text.is_empty() { "\n" } else { "\r" };
    let _ = write!(std::io::stderr(), "{text}{end}");
}

/// Shows a message, ends the line and gives the exit code of a failed run (C
/// `convbin` lines 313-315).
fn fail(text: &str) -> ExitCode {
    show(text);
    crate::say("");
    ExitCode::from(EXIT_FAILURE)
}

/// Prints a message to standard error and gives the exit code of a bad option.
fn usage_error(text: &str) -> ExitCode {
    crate::say(text);
    ExitCode::from(crate::EXIT_USAGE)
}

/// An input file: its path text and its path.
struct FileInput {
    name: String,
    path: PathBuf,
}

impl ConvertInput for FileInput {
    fn name(&self) -> &str {
        &self.name
    }

    fn open(&self) -> std::io::Result<Box<dyn Read + '_>> {
        Ok(Box::new(BufReader::new(File::open(&self.path)?)))
    }
}

/// C tag prefix first, then whole-second UTC mtime converted to GPST. Optional
/// tag I/O failure falls through. No clock and no output access.
fn file_reference_time(path: &Path) -> Option<Time> {
    let mut tag = path.as_os_str().to_os_string();
    tag.push(".tag");
    let mut prefix = [0; FILE_TIME_HEADER_LEN];
    if let Ok(mut file) = File::open(PathBuf::from(tag))
        && file.read_exact(&mut prefix).is_ok()
        && let Ok(time) = decode_file_time(&prefix)
        && time.secs() != 0
    {
        return Some(time);
    }
    let modified = path.metadata().ok()?.modified().ok()?;
    let seconds = i64::try_from(
        modified
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs(),
    )
    .ok()?;
    let utc = Time::from_parts(seconds, 0.0).ok()?;
    // Validate calendar range too: C epoch2time accepts 1970..2099.
    let utc = Time::from_calendar(utc.to_calendar()).ok()?;
    let time = utc.utc_to_gps();
    (time.secs() != 0).then_some(time)
}

/// Keeps C output slot order and buffered writers (`openfile`, `src/convrnx.c`
/// lines 886-915), with identity preparation of KD-CB5 before writing.
fn open_outputs(
    names: &[String],
    inputs: &[&dyn ConvertInput],
) -> Result<Vec<Option<BufWriter<File>>>, OutputError> {
    let inputs: Vec<_> = inputs.iter().map(|input| input.name()).collect();
    let outputs: Vec<_> = names.iter().map(String::as_str).collect();
    create_distinct_outputs(&inputs, &outputs).map(|files| {
        files
            .into_iter()
            .map(|file| file.map(BufWriter::new))
            .collect()
    })
}

fn output_error(error: OutputError, names: &[String]) -> ExitCode {
    let text = match &error.failure {
        OutputFailure::InputAlias { output, .. } => {
            format!("output names an input file: {}", names[*output])
        }
        OutputFailure::OutputAlias { first, second } => {
            format!(
                "two outputs name one file: {} {}",
                names[*first], names[*second]
            )
        }
        OutputFailure::Open { output, .. } => format!("file open error: {}", names[*output]),
        OutputFailure::Identity { path, error } => {
            format!("file identity error: {}: {error}", path.display())
        }
        _ => error.to_string(),
    };
    let exit = fail(&text);
    for path in error.cleanup {
        crate::say(&format!("file cleanup error: {}", path.display()));
    }
    exit
}

/// The records written to each output, in the order of the outputs. An output that is
/// not open has 0.
fn counts_by_output(counts: &WriteCounts, open: &[bool]) -> [usize; OUTPUT_COUNT] {
    let mut result = [0; OUTPUT_COUNT];
    let mut navigation = counts.navigation.iter();
    for (index, is_open) in open.iter().enumerate() {
        if !is_open {
            continue;
        }
        result[index] = match index {
            0 => counts.observation,
            1..=7 => navigation.next().copied().unwrap_or(0),
            _ => counts.sbas_log,
        };
    }
    result
}

/// The status line (C `showstat`, `src/convrnx.c` lines 1260-1285): the first and the
/// last time of the observations when there are some, `: `, then each count above 0
/// with its letter. C writes a blank after each count except the last letter, `T`.
fn status_line(
    span: Option<(Time, Time)>,
    counts: &[usize; OUTPUT_COUNT],
    time_marks: usize,
) -> String {
    let mut text = String::new();
    if let Some((first, last)) = span {
        text.push_str(&first.format(0));
        if last - first > MIN_SPAN_S {
            text.push('-');
            text.push_str(last.format(0).get(YEAR_TEXT_LEN..).unwrap_or(""));
        }
    }
    text.push_str(": ");
    for (letter, count) in STATUS_LETTERS.iter().zip(counts) {
        if *count > 0 {
            text.push_str(&format!("{letter}={count} "));
        }
    }
    if time_marks > 0 {
        text.push_str(&format!("{TIME_MARK_LETTER}={time_marks}"));
    }
    text
}

/// Runs the command with the arguments after its name. Gives the exit code: 0 after a
/// conversion and for the help and the version, 1 for a run that fails, 2 for an
/// option error.
pub(crate) fn run(args: &[String]) -> ExitCode {
    let mut warnings = Vec::new();
    let parsed = args::parse(args, &mut warnings);
    for warning in &warnings {
        crate::say(warning);
    }
    let mut config = match parsed {
        Err(error) => return usage_error(&error.to_string()),
        Ok(Command::Help) => {
            let _ = write!(std::io::stderr(), "{}", args::HELP_TEXT);
            return ExitCode::SUCCESS;
        }
        Ok(Command::Version) => {
            crate::say(&crate::version_text());
            return ExitCode::SUCCESS;
        }
        Ok(Command::Run(config)) => *config,
    };
    if config.input.is_empty() {
        crate::say("no input file");
        return ExitCode::from(EXIT_FAILURE);
    }
    let chosen = if config.format.is_empty() {
        match paths::expand(&config.input) {
            Ok(paths) => paths
                .first()
                .ok_or(FormatError::Unknown)
                .and_then(|path| args::format_of_path(path)),
            Err(error) => return fail(&format!("input file name is not UTF-8 text: {}", error.0)),
        }
    } else {
        args::format_of_name(&config.format)
    };
    let format: Format = match chosen {
        Ok(format) => format,
        Err(FormatError::Unknown) => {
            crate::say("input format can not be recognized");
            return ExitCode::from(EXIT_FAILURE);
        }
        Err(FormatError::NotSupported(name)) => {
            return usage_error(&format!("input format not supported: {name}"));
        }
    };
    if let Err(error) = format
        .library
        .check_receiver_options(&config.options.receiver_options)
    {
        return usage_error(&error.to_string());
    }
    config.options.program = crate::version_text();
    config.options.date = run_date_text(system_time());
    let mut names = paths::output_names(
        &config.input,
        &config.outputs,
        &config.station,
        &config.folder,
        config.options.version,
        &config.options.systems,
    );
    crate::say(&format!("input file  : {} ({})", config.input, format.text));
    for (label, name) in LABELS.iter().zip(&names) {
        if !name.is_empty() {
            crate::say(&format!("{label}{name}"));
        }
    }
    show("");
    let mut keywords = KeywordValues::default();
    keywords.time = config.options.start;
    keywords.rover = if config.station.is_empty() {
        "0000".to_owned()
    } else {
        config.station.clone()
    };
    // C `convrnx_s` replaces input keywords before expansion (lines 1302-1314).
    let input_path = match replace_keywords(&config.input, &keywords) {
        Ok(path) => path,
        Err(_) => return fail(&format!("no time for input file: {}", config.input)),
    };
    let expanded = match paths::expand(&input_path) {
        Ok(paths) if !paths.is_empty() => paths,
        Ok(_) => return fail(&format!("no input file: {input_path}")),
        Err(error) => return fail(&format!("input file name is not UTF-8 text: {}", error.0)),
    };
    let inputs: Vec<_> = expanded
        .into_iter()
        .map(|name| FileInput {
            path: PathBuf::from(&name),
            name,
        })
        .collect();
    if format.library == InputFormat::Rtcm3 {
        config.options.rtcm_time = config
            .options
            .rtcm_time
            .filter(|time| time.secs() != 0)
            .or(config.options.start.filter(|time| time.secs() != 0))
            .or(config.options.end.filter(|time| time.secs() != 0))
            .or_else(|| {
                inputs
                    .first()
                    .and_then(|input| file_reference_time(&input.path))
            });
        if config.options.rtcm_time.is_none() {
            return fail("no time for RTCM 3 data: give -tr");
        }
    }
    let inputs: Vec<&dyn ConvertInput> = inputs
        .iter()
        .map(|input| input as &dyn ConvertInput)
        .collect();
    let scanned = match scan(&inputs, format.library, &config.options) {
        Ok(scanned) => scanned,
        Err(error) => return fail(&error.to_string()),
    };
    show("");
    // Output keywords use the start option or the first decoded time (lines
    // 1341-1349).
    keywords.time = config.options.start.or(scanned.first_time());
    for name in &mut names {
        match replace_keywords(name, &keywords) {
            Ok(path) => *name = paths::with_suffix(&path, &input_path),
            Err(_) => return fail(&format!("no time for output path: {name}")),
        }
    }
    let mut files = match open_outputs(&names, &inputs) {
        Ok(files) => files,
        Err(error) => return output_error(error, &names),
    };
    let open: Vec<bool> = files.iter().map(Option::is_some).collect();
    let counts = {
        let mut outputs = RinexOutputs::new();
        for (index, file) in files.iter_mut().enumerate() {
            let Some(file) = file else { continue };
            match index {
                0 => outputs.observation = Some(file),
                1..=7 => outputs.navigation.push((NAVIGATION_KINDS[index - 1], file)),
                _ => outputs.sbas_log = Some(file),
            }
        }
        match write_rinex(&inputs, &scanned, &mut outputs) {
            Ok(counts) => counts,
            Err(error) => return fail(&error.to_string()),
        }
    };
    for (name, file) in names.iter().zip(files.iter_mut()) {
        if let Some(Err(error)) = file.as_mut().map(Write::flush) {
            return fail(&format!("file write error: {name}: {error}"));
        }
    }
    // Closes the files before they are removed.
    drop(files);
    let by_output = counts_by_output(&counts, &open);
    // Only opened outputs are removed, with their final keyword and suffix text.
    for (index, name) in names.iter().enumerate() {
        if open[index] && by_output[index] == 0 && std::fs::remove_file(name).is_err() {
            crate::say(&format!("file remove error: {name}"));
        }
    }
    let span = (open[0] && by_output[0] > 0)
        .then_some((scanned.obs_header.first, scanned.obs_header.last));
    let marks = if open[0] { counts.time_marks } else { 0 };
    show(&status_line(span, &by_output, marks));
    crate::say("");
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtklib2_core::time::CalendarFields;

    fn time(calendar: [f64; 6]) -> Time {
        Time::from_calendar(CalendarFields::from_raw(calendar)).unwrap()
    }

    #[test]
    fn file_time_matches_c_start() {
        use rtklib2_formats::timetag::{TagHeader, encode_header};
        use std::fs::FileTimes;
        use std::time::{Duration, UNIX_EPOCH};
        let rows = include_str!("../../../../testdata/reference/rtcm3_file_time_cases.tsv");
        let row: Vec<_> = rows
            .lines()
            .find(|line| line.starts_with("tag_normal\t"))
            .unwrap()
            .split('\t')
            .collect();
        let parsed = |text: &str| {
            let values: Vec<f64> = text
                .split(['/', ' ', ':'])
                .map(|v| v.parse().unwrap())
                .collect();
            Time::from_calendar(CalendarFields::from_raw(values.try_into().unwrap())).unwrap()
        };
        let expected = parsed(row[5]);
        let dir = temp_dir::TempDir::new("rtcm-file-time");
        let input = dir.file("input.rtcm3");
        std::fs::write(&input, b"input").unwrap();
        let tag_time = Time::from_parts(row[2].parse().unwrap(), 0.75).unwrap();
        std::fs::write(
            dir.file("input.rtcm3.tag"),
            encode_header(&TagHeader::new("test".into(), 0, tag_time)),
        )
        .unwrap();
        assert_eq!(
            file_reference_time(&input),
            Some(expected),
            "stored C first stream time"
        );
        let mtime = parsed(row[4]);
        let file = File::options().write(true).open(&input).unwrap();
        file.set_times(FileTimes::new().set_modified(
            UNIX_EPOCH + Duration::new(mtime.secs().try_into().unwrap(), 500_000_000),
        ))
        .unwrap();
        std::fs::write(dir.file("input.rtcm3.tag"), b"bad tag").unwrap();
        let row: Vec<_> = rows
            .lines()
            .find(|line| line.starts_with("mtime_only\t"))
            .unwrap()
            .split('\t')
            .collect();
        assert_eq!(
            file_reference_time(&input),
            Some(parsed(row[5])),
            "stored C mtime control"
        );
        let zero = Time::from_parts(0, 0.0).unwrap();
        std::fs::write(
            dir.file("input.rtcm3.tag"),
            encode_header(&TagHeader::new("test".into(), 0, zero)),
        )
        .unwrap();
        assert_eq!(
            file_reference_time(&input),
            Some(parsed(row[5])),
            "zero tag uses valid mtime policy"
        );
        file.set_times(FileTimes::new().set_modified(UNIX_EPOCH))
            .unwrap();
        assert_eq!(file_reference_time(&input), None, "no usable seed");
    }

    /// Status lines of the public runs of C (section 19 of
    /// `testdata/reference/commands.txt` without the last blank, which C prints:
    /// `src/convrnx.c` line 1282).
    #[test]
    fn status_line_is_that_of_c() {
        let first = time([2008.0, 5.0, 26.0, 5.0, 59.0, 25.0]);
        let last = time([2008.0, 5.0, 26.0, 6.0, 3.0, 26.0]);
        let mut counts = [0; OUTPUT_COUNT];
        counts[0] = 242;
        counts[1] = 22;
        assert_eq!(
            status_line(Some((first, last)), &counts, 0),
            "2008/05/26 05:59:25-05/26 06:03:26: O=242 N=22 "
        );
        counts[3] = 4;
        counts[8] = 482;
        assert_eq!(
            status_line(Some((first, last)), &counts, 8),
            "2008/05/26 05:59:25-05/26 06:03:26: O=242 N=22 H=4 S=482 T=8"
        );
        // No observation record: no times (run ei2 of section 27).
        assert_eq!(status_line(None, &[0; OUTPUT_COUNT], 0), ": ");
        // An end time within 0.9 s of the start time is not shown.
        assert_eq!(
            status_line(Some((first, first + 0.5)), &counts, 0),
            "2008/05/26 05:59:25: O=242 N=22 H=4 S=482 "
        );
    }

    #[test]
    fn counts_follow_the_open_outputs() {
        let mut counts = WriteCounts::default();
        counts.observation = 5;
        counts.navigation = vec![7, 9];
        counts.sbas_log = 3;
        let open = [true, true, false, false, false, true, false, false, true];
        assert_eq!(
            counts_by_output(&counts, &open),
            [5, 7, 0, 0, 0, 9, 0, 0, 3]
        );
    }
}
