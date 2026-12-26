// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD
// 2-Clause license, see LICENSE.

//! The command `rnx2rtkp`: computes receiver positions from RINEX files, as the
//! program `rnx2rtkp` of RTKLIB-EX does.
//!
//! # Known differences from C
//!
//! - KD-RX1: an option value that RTKLIB-EX cuts, guesses or skips is an option
//!   error: text after a number, a system letter that is not known or a list with
//!   no comma, a frequency count outside 1 to 4, a date or a time of day that the
//!   calendar does not have and a step below 0. An end of the span before its
//!   start is an option error too; RTKLIB-EX prints an error text and exits with
//!   code 0. `-p` also takes the word of a mode, which RTKLIB-EX reads as 0. A
//!   `-te` date with no day is the last day of its month; RTKLIB-EX takes day 31,
//!   so for a shorter month the end falls in the next one.
//! - KD-RX2: a wrong command line ends with exit code 2 before any file is opened,
//!   another error with exit code 1. RTKLIB-EX ends with exit code 0 after most
//!   errors.
//! - KD-RX3: `--help` and `-h` as the only argument print the help. `--version`
//!   prints `rtklib2 <version>`. The help names the options of this program only.
//!   An unknown option and an option with no value are option errors; RTKLIB-EX
//!   prints the help and exits 0. The trace option `-x` is not supported.
//! - KD-RX4: no status line for each epoch. Each note of the option file reader
//!   goes to standard error as `<file>: <note>`, and one line at the end says how
//!   many epochs have a solution: `solutions: <n> of <m> epochs`. A run with
//!   time marks that is not stopped ends with `time marks: <n>`, the lines of the
//!   events file of `rtklib2_stream::post_files`; without `-o` no such file is
//!   made. A run without a mark names an events file of an earlier run that is
//!   at its place.
//! - KD-RX5: `SIGINT` and `SIGTERM` stop a run cleanly once its inputs are read:
//!   the solutions of the epochs before the stop are written, the last line is
//!   `stopped: <n> of <m> epochs` and the exit code is 1. A combined run that is
//!   stopped has no solution line; it solves each epoch twice, so `<m>` is twice
//!   the count of rover epochs there. RTKLIB-EX has no handler: the program ends
//!   at once and its file can end inside a line. Before the inputs are read, a
//!   signal ends the program as in RTKLIB-EX. `SIGHUP` keeps its action.
//! - KD-RX6: all input files are used. RTKLIB-EX drops the files after the 16th
//!   with no message.
//! - KD-RX7: an antenna type of `ant1-anttype` or `ant2-anttype` with no entry in
//!   the antenna file is named on standard error; the run goes on with the
//!   antenna delta only. RTKLIB-EX goes on with no message. Entries of the file
//!   that the reader leaves out are named as `<file>: <note>`. The file of
//!   `file-rcvantfile` is read only by a relative run that names a type;
//!   RTKLIB-EX ends with an error when it cannot open the file, also when no type
//!   is named.
//! - KD-RX8: a status level above 0, from `-y` or from `out-outstat`, with no `-o`
//!   is an error. RTKLIB-EX writes a file `.stat` in the working folder.
//! - KD-ST6: the status file has the name of the solution file plus `.stat`. This
//!   command refuses time key words in `-o`. RTKLIB-EX replaces such words in the
//!   name of the status file with the time of the computer clock and then starts
//!   a new file at midnight; when the new name is the same, the earlier lines are
//!   lost. A status file that cannot be opened is an error here, and no output is
//!   made or changed. RTKLIB-EX goes on without it, with no message.
//!
//! An output that names an input, and the other inputs that the run refuses, have
//! their labels in `rtklib2_stream::post_files`.

mod args;
mod setup;
#[cfg(test)]
mod tests;

use std::io::{self, BufWriter, Write};
use std::ops::ControlFlow;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use args::{Command, Config, HELP_TEXT};
use rtklib2_core::post::{Direction, PostMethod, PostStep};
use rtklib2_formats::keywords::has_time_keyword;
use rtklib2_formats::options::{OptionSet, read_options_file};
use rtklib2_formats::pos::{PosForm, PosOptions};
use rtklib2_stream::file::OutputFailure;
use rtklib2_stream::post_files::{
    PostData, PostError, PostFiles, PostReport, PostSpan, run_to_files, run_to_writer,
};

use crate::options::OptionError;
use crate::signals::stop_on_signals;
use crate::{EXIT_USAGE, version_text};

/// Exit code of an error that is not one of the command line.
const EXIT_FAILURE: u8 = 1;

/// The names of the receivers in a file name, which this command does not replace.
const RECEIVER_KEYWORDS: [&str; 2] = ["%r", "%b"];

/// Reads the arguments after the command name. Gives the arguments of a run, or
/// the exit code of a program that is done: the help, the version or an error,
/// with its text written to `messages`. A failed write is no error of the program.
pub(crate) fn front(args: &[String], messages: &mut dyn Write) -> Result<Box<Config>, u8> {
    match args::parse(args) {
        Ok(Command::Help) => {
            let _ = write!(messages, "{HELP_TEXT}");
            Err(0)
        }
        Ok(Command::Version) => {
            let _ = writeln!(messages, "{}", version_text());
            Err(0)
        }
        Ok(Command::Run(config)) if config.inputs.is_empty() => {
            let _ = writeln!(messages, "error : no input file");
            Err(EXIT_FAILURE)
        }
        Ok(Command::Run(config)) => Ok(config),
        Err(error) => {
            let _ = writeln!(messages, "{error}");
            Err(EXIT_USAGE)
        }
    }
}

/// How a run is stopped from outside.
struct Stop<'a> {
    /// Set when the run is to end.
    flag: Arc<AtomicBool>,
    /// Called once, after the inputs are read and before an output is made: it
    /// sets the flag on a signal.
    listen: &'a mut dyn FnMut(&Arc<AtomicBool>) -> io::Result<()>,
    /// Called after each epoch with the count of epochs so far.
    epoch: &'a mut dyn FnMut(usize),
}

/// The option set of the run; the notes of the reader of each file go to
/// `messages`.
fn option_set(config: &Config, messages: &mut dyn Write) -> Result<OptionSet, OptionError> {
    config.option_set(|path| {
        let (set, notes) = read_options_file(path)
            .map_err(|error| OptionError(format!("file open error: {path}: {error}")))?;
        for note in notes {
            let _ = writeln!(messages, "{path}: {note}");
        }
        Ok(set)
    })
}

/// The text of an error of the run.
fn error_text(error: &PostError) -> String {
    match error {
        PostError::Output { name, error } => match &error.failure {
            OutputFailure::InputAlias { .. } => format!("output names an input file: {name}"),
            OutputFailure::Open { error, .. } => format!("file open error: {name}: {error}"),
            _ => format!("output {name}: {error}"),
        },
        PostError::Write { name: None, error } => {
            format!("cannot write to standard output: {error}")
        }
        error => error.to_string(),
    }
}

/// Runs the parsed command: the options, the checks of the options and the run
/// over the files. The `.pos` text goes to `out` when `-o` names no file. Gives
/// the count of epochs that the observer saw, the count of passes of the run over
/// the rover epochs and the report.
///
/// # Errors
///
/// The text of an error of exit code 1.
fn attempt(
    config: &Config,
    out: &mut dyn Write,
    messages: &mut dyn Write,
    stop: Stop<'_>,
) -> Result<(usize, usize, PostReport), String> {
    let set = option_set(config, messages).map_err(|error| error.to_string())?;
    // The antenna types are not refused here: `setup::set_antennas` takes them.
    let refused: Vec<String> = set
        .unsupported()
        .iter()
        .filter(|value| !setup::ANTENNA_TYPE_KEYS.contains(&value.key))
        .map(ToString::to_string)
        .collect();
    if !refused.is_empty() {
        let lines: Vec<String> = refused
            .iter()
            .map(|value| format!("option not supported: {value}"))
            .collect();
        return Err(lines.join("\n"));
    }
    config.check_status_output(&set)?;
    let (options, _) = set.post_options();
    let single = matches!(options.method, PostMethod::Single(_));
    let passes = match options.direction {
        Direction::Combined | Direction::CombinedKeepFilter => 2,
        _ => 1,
    };
    if single && set.pos_options().0.form == PosForm::Baseline {
        return Err("east, north, up needs a base station".to_owned());
    }
    if let Some(name) = &config.output
        && (has_time_keyword(name) || RECEIVER_KEYWORDS.iter().any(|key| name.contains(key)))
    {
        return Err(format!("key words in names are not supported: {name}"));
    }
    let base = setup::base_position(&set, single)?;
    let antennas = match single {
        true => None,
        false => setup::antenna_file(&set, messages)?,
    };
    let mut files =
        PostFiles::from_arguments(&config.inputs).map_err(|error| error_text(&error))?;
    files.protected = setup::protected(config, &set);
    let mut span = PostSpan::default();
    span.start = config.start;
    span.end = config.end;
    span.interval = (config.interval > 0.0).then_some(config.interval);
    let output = setup::output(&set, config.separator.as_deref());

    let Stop {
        flag,
        listen,
        epoch,
    } = stop;
    let mut prepare = |data: &PostData, pos: &mut PosOptions| {
        listen(&flag)
            .map_err(|error| PostError::Refused(format!("signal handler error: {error}")))?;
        let mut options = options.clone();
        let setups = antennas
            .as_ref()
            .and_then(|file| setup::set_antennas(&set, data, file, &mut options, messages));
        if set.writes_option_lines() {
            pos.option_lines = set.option_lines(setups.as_ref());
        }
        Ok(options)
    };
    let mut seen = 0;
    let mut observer = |_: &PostStep<'_>| {
        seen += 1;
        epoch(seen);
        if flag.load(Ordering::SeqCst) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let report = match &config.output {
        Some(name) => run_to_files(
            &files,
            &span,
            &base,
            &output,
            name,
            &mut prepare,
            &mut observer,
        ),
        None => run_to_writer(
            &files,
            &span,
            &base,
            &output,
            &mut BufWriter::new(out),
            &mut prepare,
            &mut observer,
        ),
    }
    .map_err(|error| error_text(&error))?;
    if let Some(name) = &report.earlier_events_file {
        let _ = writeln!(
            messages,
            "events file of an earlier run, not changed: {name}"
        );
    }
    Ok((seen, passes, report))
}

/// Runs the parsed command and gives the exit code; the last lines go to
/// `messages`.
fn execute(config: &Config, out: &mut dyn Write, messages: &mut dyn Write, stop: Stop<'_>) -> u8 {
    let (text, code) = match attempt(config, out, messages, stop) {
        Ok((seen, passes, report)) if report.stopped => (
            format!("stopped: {seen} of {} epochs", passes * report.rover_epochs),
            EXIT_FAILURE,
        ),
        Ok((_, _, report)) => {
            let mut text = format!(
                "solutions: {} of {} epochs",
                report.solutions, report.rover_epochs
            );
            if report.marks > 0 {
                text.push_str(&format!("\ntime marks: {}", report.marks));
            }
            (text, 0)
        }
        Err(text) => (text, EXIT_FAILURE),
    };
    let _ = writeln!(messages, "{text}");
    code
}

/// Runs the command with the arguments after its name. Gives exit code: 0 after a
/// run, help or version, 1 for an error of the options, the files or the run and
/// for a stop, 2 for a wrong command line.
pub(crate) fn run(args: &[String]) -> ExitCode {
    let mut messages = io::stderr();
    let config = match front(args, &mut messages) {
        Ok(config) => config,
        Err(code) => return ExitCode::from(code),
    };
    let stop = Stop {
        flag: Arc::new(AtomicBool::new(false)),
        listen: &mut stop_on_signals,
        epoch: &mut |_| {},
    };
    ExitCode::from(execute(
        &config,
        &mut io::stdout().lock(),
        &mut messages,
        stop,
    ))
}
