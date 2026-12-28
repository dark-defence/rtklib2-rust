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
//!   so for a shorter month the end falls in the next one. A name that is given
//!   twice in `--rover` or `--base` is an option error too; RTKLIB-EX does its
//!   run twice.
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
//!   at its place. With several runs each of these last lines starts with the
//!   name of its output. A file of a name over a span that is not there is named
//!   as `file not found, left out: <name>`.
//! - KD-RX5: `SIGINT` and `SIGTERM` stop a run cleanly once its inputs are read:
//!   the solutions of the epochs before the stop are written, the last line is
//!   `stopped: <n> of <m> epochs` and the exit code is 1. A combined run that is
//!   stopped has no solution line; it solves each epoch twice, so `<m>` is twice
//!   the count of rover epochs there. RTKLIB-EX has no handler: the program ends
//!   at once and its file can end inside a line. Until the inputs of one run are
//!   read, a signal ends the program as in RTKLIB-EX. While a later run reads its
//!   inputs, the call ends after the reading, and the files of that run are not
//!   made or changed. `SIGHUP` keeps its action.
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
//! - KD-RX9: a `%r` or `%b` with no name in `--rover` or `--base`, a key word of
//!   time without `-ts`, and a list of several names that no input takes are
//!   errors. RTKLIB-EX keeps such a key word in the name of the output and writes
//!   a file with that name, takes no note of such a list, and with `%r` or `%b`
//!   in an input and no name it does nothing and exits 0. One name of a list
//!   takes the place of its key word in `-o` also when no input has it;
//!   RTKLIB-EX keeps the key word then. An error of one output, for example a
//!   rover with no data or a base with no position, is named on a line of that
//!   output; the other outputs are done, the exit code is 1 and a file of an
//!   earlier call at its name stays. RTKLIB-EX goes on too and gives the exit
//!   code of the last run, which is 0 for a run with no data. Without `-o` the
//!   names must give one run; RTKLIB-EX writes the texts of all runs one after
//!   another.
//!
//! - KD-RX10: a relative run with a tide of `pos1-tidecorr` names on standard error what
//!   its files do not give, and goes on with the values that RTKLIB-EX would take: no
//!   ERP data (no `file-eopfile`, or no file or record of it), an ERP file that cannot be
//!   read, a run more than 1 day outside the dates of the ERP data, no ocean loading of
//!   the marker of rover or base in the BLQ file, and a BLQ file that cannot be read.
//!   RTKLIB-EX goes on with no message. The files are read only for a tide that is on.
//!
//! An output that names an input, two stations that would write one file, the
//! other inputs that a run refuses and the status file have their labels in
//! `rtklib2_stream::post_files`; that of the status file is KD-ST6 of
//! `rtklib2_stream::post_files`.

mod args;
mod setup;
#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::io::{self, BufWriter, Write};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use args::{Command, Config, HELP_TEXT};
use rtklib2_core::post::{Direction, PostMethod, PostStep};
use rtklib2_formats::options::{OptionSet, read_options_file};
use rtklib2_formats::pos::{PosForm, PosOptions};
use rtklib2_stream::file::OutputFailure;
use rtklib2_stream::post_files::{
    PlanTemplate, PlannedRun, PostData, PostError, PostReport, PostSpan, plan, rover_position,
    run_all, run_planned_to_writer,
};

use crate::options::OptionError;
use crate::signals::stop_on_signals;
use crate::{EXIT_USAGE, version_text};

/// Exit code of an error that is not one of the command line.
const EXIT_FAILURE: u8 = 1;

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

/// The option that lists the names of a receiver key word.
fn list_option(keyword: &str) -> &'static str {
    match keyword {
        "%r" => "--rover",
        _ => "--base",
    }
}

/// The text of the error of two stations that would write `name`: the names of
/// each list with several names, and what keeps their files apart.
fn same_output(name: &str, config: &Config) -> String {
    let (mut lists, mut keywords) = (Vec::new(), Vec::new());
    for (what, keyword, names) in [
        ("rovers", "%r", &config.rovers),
        ("base stations", "%b", &config.bases),
    ] {
        if names.len() > 1 {
            lists.push(format!("{what} {}", names.join(", ")));
            keywords.push(keyword);
        }
    }
    format!(
        "output {name}: the {} would write it; put {} into the name of -o before its \
         extension, as the events file is named without the extension",
        lists.join(" and the "),
        keywords.join(" and ")
    )
}

/// The text of an error of the run.
fn error_text(error: &PostError, several: bool) -> String {
    match error {
        PostError::NoValueForKeyword { name, keyword } => {
            format!("{name}: no name for {keyword} ({})", list_option(keyword))
        }
        PostError::KeywordNotUsed { keyword } => format!(
            "several names in {} and no input name with {keyword}",
            list_option(keyword)
        ),
        PostError::NoTimeForKeyword { name } => {
            format!("{name}: a key word of time needs -ts")
        }
        PostError::Output { name, error } => match &error.failure {
            OutputFailure::InputAlias { .. } if several => {
                format!("output names an input file or an output of an earlier run: {name}")
            }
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

/// What the runs of a call did.
struct Done {
    /// The epochs that the observer saw in the last run.
    seen: usize,
    /// The passes of a run over the rover epochs.
    passes: usize,
    /// Whether the names gave more than one run.
    several: bool,
    /// What became of each `.pos` file, in the order of the runs.
    results: Vec<Outcome>,
}

/// What became of one `.pos` file.
struct Outcome {
    /// The name of the file; empty for standard output.
    name: String,
    /// The files that this call made for it, also incomplete ones.
    files: Vec<String>,
    /// Names of input files that are not there and were left out.
    missing_files: Vec<String>,
    result: Result<PostReport, PostError>,
}

/// The names of the runs of the arguments: the inputs, which may hold `*` and key
/// words, sorted into rover, base and navigation files.
fn template(config: &Config, set: &OptionSet) -> Result<PlanTemplate, PostError> {
    let mut span = PostSpan::default();
    span.start = config.start;
    span.end = config.end;
    span.interval = (config.interval > 0.0).then_some(config.interval);
    let mut template = PlanTemplate::default();
    template.rovers.clone_from(&config.rovers);
    template.bases.clone_from(&config.bases);
    template.files.protected = setup::protected(config, set);
    template.span = span;
    template.output = config.output.clone().unwrap_or_default();
    template.sort_arguments(&config.inputs)?;
    Ok(template)
}

/// Runs the parsed command: the options, the checks of the options and the runs
/// over the files. The `.pos` text goes to `out` when `-o` names no file.
///
/// # Errors
///
/// The text of an error of exit code 1.
fn attempt(
    config: &Config,
    out: &mut dyn Write,
    messages: &mut dyn Write,
    stop: Stop<'_>,
) -> Result<Done, String> {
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
    // Before the base position, as RTKLIB-EX looks for the rover first.
    let rover = setup::rover_source(&set)?;
    let base = setup::base_position(&set, single)?;
    let antennas = match single {
        true => None,
        false => setup::antenna_file(&set, messages)?,
    };
    let planned =
        |template: &PlanTemplate| plan(template).map_err(|error| error_text(&error, false));
    let mut names = template(config, &set).map_err(|error| error_text(&error, false))?;
    let mut runs = planned(&names)?;
    let starts = runs.iter().map(|run| run.span().start);
    let tide_files = setup::tide_files(&set, &options, starts);
    if !tide_files.is_empty() {
        names.files.protected.extend(tide_files);
        runs = planned(&names)?;
    }
    let failed = |error| match error {
        PostError::SameOutput { name, .. } => same_output(&name, config),
        error => error_text(&error, false),
    };
    let output = setup::output(&set, config.separator.as_deref());

    let Stop {
        flag,
        listen,
        epoch,
    } = stop;
    let mut listening = false;
    let seen = Cell::new(0);
    // Called once for each run; the handlers are set at the first one.
    let several = runs.len() > 1;
    let mut prepare = |run: &PlannedRun, data: &PostData, pos: &mut PosOptions| {
        if !listening {
            listen(&flag)
                .map_err(|error| PostError::Refused(format!("signal handler error: {error}")))?;
            listening = true;
        }
        // A signal while the inputs of a later run were read: its outputs are not
        // made, and no further run is started.
        if flag.load(Ordering::SeqCst) {
            let epochs = passes * data.rover.len();
            return Err(PostError::Stopped(format!("stopped: 0 of {epochs} epochs")));
        }
        seen.set(0);
        let mut options = options.clone();
        if let (Some(source), PostMethod::Relative(rtk)) = (&rover, &mut options.method) {
            // The position comes from the data of this run.
            rtk.rover_position = Some(rover_position(source, run.files(), data, rtk)?);
        }
        let output = line_start(run.output(), several);
        let setups = antennas.as_ref().and_then(|file| {
            setup::set_antennas(&set, data, file, &output, &mut options, messages)
        });
        setup::set_tides(
            &set,
            run.span().start,
            data,
            &output,
            &mut options,
            messages,
        );
        if set.writes_option_lines() {
            pos.option_lines = set.option_lines(setups.as_ref());
        }
        Ok(options)
    };
    let mut observer = |_: &PostStep<'_>| {
        seen.set(seen.get() + 1);
        epoch(seen.get());
        if flag.load(Ordering::SeqCst) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let results = match (&config.output, runs.as_slice()) {
        (Some(_), _) => run_all(&runs, &base, &output, &mut prepare, &mut observer)
            .map_err(failed)?
            .into_iter()
            .map(|run| Outcome {
                name: run.output,
                files: run.files,
                missing_files: run.missing_files,
                result: run.result,
            })
            .collect(),
        (None, [run]) => {
            let mut text = BufWriter::new(out);
            let report =
                run_planned_to_writer(run, &base, &output, &mut text, &mut prepare, &mut observer)
                    .map_err(failed)?;
            vec![Outcome {
                name: String::new(),
                files: Vec::new(),
                missing_files: report.missing_files.clone(),
                result: Ok(report),
            }]
        }
        (None, _) => return Err("several runs need an output file (-o)".to_owned()),
    };
    Ok(Done {
        seen: seen.get(),
        passes,
        several,
        results,
    })
}

/// The start of a line about one output: its name, when the call has several.
fn line_start(output: &str, several: bool) -> String {
    match several {
        true => format!("{output}: "),
        false => String::new(),
    }
}

/// Whether the file at `output` is still that of an earlier call: it is there and
/// is none of `made`, the files of this call. The files themselves are compared,
/// not the texts of their names. An output that was refused as it names an input
/// may be that input, so nothing is said of it.
fn old_file_stays(output: &str, made: &[PathBuf], error: &PostError) -> bool {
    if let PostError::Output { error, .. } = error
        && matches!(error.failure, OutputFailure::InputAlias { .. })
    {
        return false;
    }
    Path::new(output).is_file()
        && std::fs::canonicalize(output).is_ok_and(|path| !made.contains(&path))
}

/// Writes the last lines of one output to `messages`; `output` is the start of
/// the lines that count. Gives whether the run was stopped.
fn report_lines(report: &PostReport, output: &str, done: &Done, messages: &mut dyn Write) -> bool {
    if let Some(name) = &report.earlier_events_file {
        let _ = writeln!(
            messages,
            "events file of an earlier run, not changed: {name}"
        );
    }
    if report.stopped {
        let (seen, epochs) = (done.seen, done.passes * report.rover_epochs);
        let _ = writeln!(messages, "{output}stopped: {seen} of {epochs} epochs");
        return true;
    }
    let _ = writeln!(
        messages,
        "{output}solutions: {} of {} epochs",
        report.solutions, report.rover_epochs
    );
    if report.marks > 0 {
        let _ = writeln!(messages, "{output}time marks: {}", report.marks);
    }
    false
}

/// Runs the parsed command and gives the exit code; the last lines go to
/// `messages`.
fn execute(config: &Config, out: &mut dyn Write, messages: &mut dyn Write, stop: Stop<'_>) -> u8 {
    let done = match attempt(config, out, messages, stop) {
        Ok(done) => done,
        Err(text) => {
            let _ = writeln!(messages, "{text}");
            return EXIT_FAILURE;
        }
    };
    let mut code = 0;
    let mut made = Vec::new();
    for Outcome {
        name,
        files,
        missing_files,
        result,
    } in &done.results
    {
        // An output can only name a file that an earlier one or itself made.
        made.extend(
            files
                .iter()
                .filter_map(|file| std::fs::canonicalize(file).ok()),
        );
        for name in missing_files {
            let _ = writeln!(messages, "file not found, left out: {name}");
        }
        let output = line_start(name, done.several);
        match result {
            Ok(report) => {
                if report_lines(report, &output, &done, messages) {
                    code = EXIT_FAILURE;
                }
            }
            Err(error) => {
                let stays = match done.several && old_file_stays(name, &made, error) {
                    true => "; the file of an earlier call stays",
                    false => "",
                };
                let text = error_text(error, done.several);
                let _ = writeln!(messages, "{output}{text}{stays}");
                code = EXIT_FAILURE;
            }
        }
    }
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
