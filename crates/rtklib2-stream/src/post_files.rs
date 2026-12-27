// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Post-processing over files: from the names of RINEX files to a solution file.
//!
//! [`read_data`] reads the observation and navigation files of a run into memory. It joins
//! the files of one receiver and keeps the epochs of the time span and of the step.
//! [`run_to_files`] does the whole run: it reads, asks the caller for the options, solves
//! with [`rtklib2_core::post::process`] and writes the `.pos` file and, when asked for, the
//! status file `<name>.stat`. When the rover files have time marks, it writes the events
//! file too. [`run_to_writer`] writes the `.pos` text into a writer and makes no file.
//!
//! # Order of a run
//!
//! 1. All inputs are read. An input that cannot be read ends the run.
//! 2. The rover must have an epoch in the span, and the navigation files a record.
//! 3. `prepare` gets the data and gives the options of the run.
//! 4. A relative run needs base epochs. A single point run does not use the base files;
//!    they are still read.
//! 5. The options are checked: those of the engine.
//! 6. The base position is found. Then the form east, north, up is checked.
//! 7. The outputs are made. An output that names an input, a protected file or another
//!    output is refused, by the identity of the files. On Windows the identity is the
//!    canonical path, so a hard link to such a file is not seen there. Old files are cut
//!    only after every output is open; a failure removes the new files.
//! 8. The header is written, the run is solved, the solutions are written, then the events
//!    file.
//!
//! An error in the steps 1 to 7 changes no file, except a system error while an old
//! output is emptied: another old output can be empty then.
//!
//! # Names, station lists and sessions
//!
//! A name of [`PostFiles`] may hold `*` in its file name part: [`read_data`] and the runs
//! read every file that it lists ([`expand`](crate::patterns::expand)), and the header
//! lines show the name as given. [`plan`] takes names with time keywords, `%r` and `%b`,
//! lists of rovers and base stations and a session length, and gives the runs of a call;
//! [`run_all`] does them. Each session starts a new filter. Of the names that one argument
//! gives over a span, one that is not there is left out and named in
//! [`PostReport::missing_files`] and [`PlannedResult::missing_files`]; when none is there,
//! the run gives an error.
//!
//! A session ends 0.025 s before the next one starts, and each takes epochs up to 0.025 s
//! outside its span. An epoch less than 0.025 s before the start of a session is solved in
//! both, and for some lengths (for example 10 minutes or 24 hours, not 1 hour) one exactly
//! at the start too. A file of both sessions has one line for it (KD-PP20). A time mark
//! there has one line in the events file: a position when one of the two sessions has one.
//!
//! # Events file
//!
//! The events file holds the position at each time mark (epoch flag 5) of the rover files
//! that lies in the time span. [`run_to_files`] makes it only when there is such a mark.
//! Its name is that of the `.pos` file with the last extension of the file name cut and
//! `_events.pos` added: `folder.1/res` gives `folder.1/res_events.pos`, and a name such as
//! `.res` is not cut. It has the header and the form of the `.pos` file and one line for
//! each mark, as [`PosWriter::write_mark`] writes it ([`rtklib2_core::post`] says how the
//! positions are found). After a stopped run it has the marks whose next epoch the run
//! took up; after a stopped combined run it has the header only. A run without a mark
//! leaves an events file of an earlier run as it is and names it in
//! [`PostReport::earlier_events_file`]. An output that is there and is no regular file,
//! for example a device or a named pipe, gets no events file.
//!
//! In [`PosForm::Nmea`] the events file holds the sentences of each mark that has a
//! position. The course that RMC keeps below 1 m/s goes on from session to session of one
//! `.pos` file. A slow mark prints the course of the `.pos` file after the line of the first
//! epoch at or after the mark, and a mark does not change the course of the `.pos` file
//! (known difference KD-NM1 of [`rtklib2_formats::nmea`]).
//!
//! # Memory
//!
//! Both receivers are in memory for the whole run. One receiver of a station with all
//! systems takes about 60 MB for a day at 30 s and about 1.8 GB for a day at 1 Hz (from
//! the layout of the types, not measured). Use a step or a time span for long data at a
//! high rate.
//!
//! # Limits
//!
//! - Each output of [`run_all`] is compared with every input of the call: a call with
//!   thousands of outputs and inputs spends time on that.
//! - One argument gives at most 100,000 names over a span, and one call at most 100,000
//!   runs.
//!
//! # Base position
//!
//! In the mode `fixed` ([`RtkMode::Fixed`](rtklib2_core::rtk::RtkMode::Fixed)) a run takes
//! the position of the rover too, with [`rover_position`] in `prepare`; its sources are
//! those of the base, read for the rover.
//!
//! A relative run takes the position of the base from [`BasePosition`]: a given one, the
//! header of the last base file, a station position file ([`rtklib2_formats::station`]), or
//! the mean of the single point solutions of the base. The mean solves the base epochs of
//! the run at whole seconds, with the single point options of the run. It has the error of
//! single point positioning, and this error shifts all positions of the rover. The antenna
//! height of the header is not added to the position of the header. The name that a station
//! file is searched for is the marker name of the last base file, or, when it has none, the
//! first 4 characters of the name of that file.
//!
//! # Differences from RTKLIB-EX
//!
//! - KD-PP8: an input that is not there, that cannot be read or that is not a RINEX file of
//!   the kind of its list is an error, and so is a third observation file of
//!   [`PostFiles::from_arguments`]. RTKLIB-EX goes on without such a file, with no message.
//!   A receiver with no epoch in the span is an error too. RTKLIB-EX takes the base as the
//!   rover when the rover has none. When the base has none, it writes a file with the
//!   header only, or with `out-outsingle` on the single point solutions of the rover.
//!   In the mode `fixed`, a rover with no position is an error too; RTKLIB-EX writes the
//!   header only. In a [`plan`], also unlike RTKLIB-EX: a keyword of an empty station
//!   list, a list of several names that no input takes and a time keyword with no start
//!   are errors (RTKLIB-EX does no run, keeps the keyword or takes the name as written,
//!   with no message); with no session length the span is one run, and a length above 100
//!   days is taken as given (RTKLIB-EX splits both at 100 days); more than 100,000 names
//!   are an error (RTKLIB-EX cuts at 1,000 files). In [`run_all`] the error of a station
//!   is that of its `.pos` file, and the other files are done, as with RTKLIB-EX.
//! - KD-PP9: an output that names an input is refused (on Windows not through a hard
//!   link). RTKLIB-EX empties the input and writes the solution over it.
//! - KD-PP14: RTKLIB-EX names the events file by cutting the output name at the last dot of
//!   the whole path, so the output `folder.1/res` gives `folder_events.pos` in another
//!   folder. Here only the file name is cut.
//! - KD-PP16: RTKLIB-EX makes the events file at every run, also with no mark and for
//!   standard output. Here there is one only with a mark, and none beside a device or a
//!   named pipe.
//! - KD-PP12: two outputs of a call that would write one file, for example two rovers and
//!   an output name with no `%r` or two base stations and no `%b`, are an error before any
//!   file is read. RTKLIB-EX writes the second result over the first, with no message.
//! - KD-PP13: sessions that write one `.pos` file write one events file with the marks of
//!   all of them, one line for each mark. RTKLIB-EX starts the events file new in each
//!   session, so the marks of earlier ones are lost, and a second rover without marks of
//!   its own gets a line of the first. Sessions whose output name has time keywords and
//!   still is one name (a name of the year only) are all in one file here; RTKLIB-EX
//!   keeps the last one. When the first session has no data, RTKLIB-EX writes the later
//!   ones with no header, also behind the text of an earlier call; here the header is
//!   that of the first session that ran. With several stations, a file for each and a
//!   status file, RTKLIB-EX writes the status lines of all later sessions into the status
//!   file of the last station; here each station has its own.
//! - KD-PP20: an epoch that two sessions of one `.pos` file solve has one line, from the
//!   filter that has run longer: that of the session that ends, and in a backward run that
//!   of the new session. When the preferred session has no line for the epoch, the line of
//!   the other one stays. The one line of a static run stays for each session. Both sessions
//!   solve the epoch, so no other line changes. A file for each session keeps its own line,
//!   and the status and events files are as without this rule. RTKLIB-EX writes both lines.
//! - KD-ST6: a `.pos` file has one status file, with its name plus `.stat`; no part of
//!   the name comes from the computer clock. RTKLIB-EX replaces time keywords that are
//!   left in the name (a run with no start of the span) with the time of the computer
//!   clock and then starts a new file at midnight; when the new name is the same, the
//!   earlier lines are lost. A status file that cannot be opened is an error here, and
//!   no output of that run is made or changed. RTKLIB-EX goes on without it.

use std::cell::Cell;
use std::error::Error as StdError;
use std::fmt;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Write};
use std::ops::ControlFlow;
use std::path::Path;

use rtklib2_core::coord::EcefPosition;
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::obs::{ObsEpoch, TimeMark};
use rtklib2_core::post::{
    Direction, MarkSolution, PostInput, PostMethod, PostOptions, PostStep, mean_position, process,
};
use rtklib2_core::rtk::{Rtk, RtkOptions};
use rtklib2_core::spp::Solution;
use rtklib2_core::time::Time;
use rtklib2_formats::pos::{PosForm, PosHeader, PosOptions, PosWriter};
use rtklib2_formats::rinex::{
    ObsReadOptions, ObsStation, RinexObs, join_obs, read_file_type, read_nav, read_obs_with,
};
use rtklib2_formats::station::find_station;
use rtklib2_formats::status::{StatusLevel, StatusWriter};

use crate::file::{OutputError, OutputFailure, create_distinct_outputs_together};

#[cfg(test)]
mod nmea_tests;
mod plan;

pub use plan::{
    PlanTemplate, PlannedPrepare, PlannedResult, PlannedRun, SkippedRun, plan, run_all,
    run_planned_to_writer,
};

/// What gives the options of a run: it gets the data that was read and may change the form
/// of the `.pos` file.
pub type Prepare<'a> = dyn FnMut(&PostData, &mut PosOptions) -> Result<PostOptions, PostError> + 'a;

/// What sees each rover epoch of a run, as the observer of [`process`] does.
pub type Observer<'a> = dyn FnMut(&PostStep<'_>) -> ControlFlow<()> + 'a;

/// The input files of a run.
///
/// Start from [`PostFiles::default`] or [`PostFiles::from_arguments`] and set the fields.
/// The header of the `.pos` file lists the rover, base and navigation files in this order;
/// after [`PostFiles::from_arguments`], in the order of the arguments.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PostFiles {
    /// Observation files of the rover.
    pub rover: Vec<String>,
    /// Observation files of the base.
    pub base: Vec<String>,
    /// Navigation files.
    pub navigation: Vec<String>,
    /// Further files that no output may name: option, antenna and station files.
    pub protected: Vec<String>,
    /// The order of the arguments of [`PostFiles::from_arguments`].
    argument_order: Vec<String>,
}

/// The part of the data that a run takes.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PostSpan {
    /// First time of the run (GPST). `None`: from the start of the rover files.
    pub start: Option<Time>,
    /// Last time of the run (GPST). `None`: to the end of the rover files.
    pub end: Option<Time>,
    /// Step of the epochs (s) of both receivers. `None`, or 0 or less: every epoch. NaN: no
    /// epoch. See [`ObsReadOptions::interval`] for a step longer than a week.
    pub interval: Option<f64>,
}

/// The data of a run, as read from the files.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct PostData {
    /// Rover epochs of the span, in time order.
    pub rover: Vec<ObsEpoch>,
    /// Base epochs from 60 s before to 60 s after the span, in time order.
    pub base: Vec<ObsEpoch>,
    /// The records of all navigation files.
    pub navigation: Navigation,
    /// Station values of the last rover file.
    pub rover_station: ObsStation,
    /// Station values of the last base file.
    pub base_station: ObsStation,
    /// Time marks of the rover, with the index of the epoch after each.
    pub marks: Vec<TimeMark>,
}

/// Where the position of the base antenna of a relative run comes from. With
/// [`rover_position`] it names the source of the rover position of the mode `fixed` too,
/// read for the rover.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum BasePosition {
    /// This position (ECEF, m).
    Given(EcefPosition),
    /// The position of the header of the last base file. The antenna height of the header
    /// is not added.
    Header,
    /// The position of the base station in a station position file ([`find_station`]). No
    /// output of a relative run or of a call of [`run_all`] may name this file.
    StationFile(String),
    /// The mean of the single point solutions of the base epochs at whole seconds
    /// ([`mean_position`]).
    MeanOfSinglePoints,
}

/// What a run writes.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct PostOutput {
    /// The form of the `.pos` file. [`PosOptions::base`] is set by the run.
    pub pos: PosOptions,
    /// The level of the status file; `None`: no status file.
    pub status: Option<StatusLevel>,
    /// The program name of the header.
    pub program: String,
    /// The header lines of the `.pos` file (program, inputs, observation times).
    pub header: bool,
}

impl Default for PostOutput {
    fn default() -> PostOutput {
        PostOutput {
            pos: PosOptions::default(),
            status: None,
            program: concat!("rtklib2 ", env!("CARGO_PKG_VERSION")).to_owned(),
            header: true,
        }
    }
}

/// What a run did.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct PostReport {
    /// Names of the files that were written; empty for a writer.
    pub files: Vec<String>,
    /// Time marks that the runs gave a result for, with or without a position: the lines of
    /// the events file. A writer gets no events file and has the count too.
    pub marks: usize,
    /// Name of a file at the place of the events file that the run did not write, as the
    /// rover files have no time mark in the span: it is not of this run.
    pub earlier_events_file: Option<String>,
    /// Rover epochs in the span.
    pub rover_epochs: usize,
    /// Solutions of the run. With several sessions in one file, a solution whose line is left
    /// out for that of the other session (KD-PP20) is not counted;
    /// [`PostReport::rover_epochs`] counts that epoch in both sessions. A solution above
    /// [`PosOptions::max_deviation`] is counted and has no line.
    pub solutions: usize,
    /// Whether the observer stopped the run.
    pub stopped: bool,
    /// Base position of a relative run; with sessions, that of the first one.
    pub base_position: Option<EcefPosition>,
    /// Names of input files that are not there and were left out, as another name of the
    /// same argument was there.
    pub missing_files: Vec<String>,
}

/// Why a run over files stops.
#[non_exhaustive]
#[derive(Debug)]
pub enum PostError {
    /// An input cannot be opened.
    Open {
        /// Name of the file.
        name: String,
        /// The error of the operating system.
        error: io::Error,
    },
    /// An input cannot be read.
    Read {
        /// Name of the file.
        name: String,
        /// Why.
        error: rtklib2_formats::Error,
    },
    /// An input is not a RINEX file of a kind that a run takes here.
    FileKind {
        /// Name of the file.
        name: String,
    },
    /// A third observation file among the arguments.
    ThirdReceiver {
        /// Name of the file.
        name: String,
    },
    /// The rover files have no epoch in the span.
    NoRoverData,
    /// A relative run has no base epoch in the span.
    NoBaseData,
    /// The navigation files have no record.
    NoNavigationData,
    /// The header of the base file has no position, or that of the rover file in the mode
    /// `fixed`.
    NoHeaderPosition {
        /// Name of that file.
        name: String,
    },
    /// The station file has no position of the base station, or of the rover in the mode
    /// `fixed`.
    NoStationPosition {
        /// Name of the station.
        station: String,
        /// Name of the station file.
        name: String,
    },
    /// No base epoch has a single point solution, so there is no mean position.
    NoSinglePoint,
    /// No rover epoch has a single point solution, so there is no mean position of the
    /// rover.
    NoRoverSinglePoint,
    /// A status file was asked with a writer in place of a name.
    StatusWithoutName,
    /// The output has an empty name.
    NoOutputName,
    /// The form east, north, up without a base station.
    NoBaseForForm,
    /// The end of a [`plan`] is before its start.
    EndBeforeStart,
    /// A session length without a start and an end of the span.
    SessionWithoutSpan,
    /// A session length that is not a number of seconds above 0.025.
    BadSessionLength,
    /// More than 100,000 names of one argument or runs of one call.
    TooMany,
    /// A name asks for a rover or a base name and the list is empty.
    NoValueForKeyword {
        /// The name with the keyword.
        name: String,
        /// The keyword.
        keyword: &'static str,
    },
    /// A name has a time keyword and the span has no start.
    NoTimeForKeyword {
        /// The name with the keyword.
        name: String,
    },
    /// A list has several names and no input name takes them.
    KeywordNotUsed {
        /// The keyword of the list.
        keyword: &'static str,
    },
    /// Two outputs of a call would write one file (known difference KD-PP12).
    SameOutput {
        /// Name of the file.
        name: String,
        /// The `.pos` name of the earlier output.
        first: String,
        /// The `.pos` name of the later output; equal to `first` for two stations with
        /// one output name.
        second: String,
    },
    /// `prepare` does not want this run. The text is that of the caller.
    Refused(String),
    /// `prepare` wants this run and all later ones of a call of [`run_all`] not to be
    /// done. The text is that of the caller.
    Stopped(String),
    /// The engine does not take the options.
    Engine(rtklib2_core::Error),
    /// An output cannot be made, or names an input or the other output.
    Output {
        /// Name of the output.
        name: String,
        /// Why.
        error: OutputError,
    },
    /// The text of a run cannot be written.
    Write {
        /// Name of the output; `None` for a writer of the caller.
        name: Option<String>,
        /// Why.
        error: rtklib2_formats::Error,
    },
}

impl fmt::Display for PostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PostError::Open { name, error } => write!(f, "cannot open {name}: {error}"),
            PostError::Read { name, error } => write!(f, "cannot read {name}: {error}"),
            PostError::FileKind { name } => {
                write!(f, "{name}: not a RINEX file of a kind that is used here")
            }
            PostError::ThirdReceiver { name } => {
                write!(
                    f,
                    "{name}: third observation file, a run takes rover and base"
                )
            }
            PostError::NoRoverData => f.write_str("no epoch in the rover observation files"),
            PostError::NoBaseData => f.write_str("no epoch in the base observation files"),
            PostError::NoNavigationData => f.write_str("no record in the navigation files"),
            PostError::NoHeaderPosition { name } => {
                write!(f, "{name}: no position in the header")
            }
            PostError::NoStationPosition { station, name } => {
                write!(f, "no position of {station} in {name}")
            }
            PostError::NoSinglePoint => {
                f.write_str("no base position: no single point solution of the base")
            }
            PostError::NoRoverSinglePoint => {
                f.write_str("no rover position: no single point solution of the rover")
            }
            PostError::StatusWithoutName => f.write_str("a status file needs an output name"),
            PostError::NoOutputName => f.write_str("no output name"),
            PostError::NoBaseForForm => {
                f.write_str("the form east, north, up needs a base station")
            }
            PostError::EndBeforeStart => f.write_str("the end of the span is before its start"),
            PostError::SessionWithoutSpan => {
                f.write_str("sessions need the start and the end of the span")
            }
            PostError::BadSessionLength => f.write_str("the session length is not usable"),
            PostError::TooMany => f.write_str("too many names or runs"),
            PostError::NoValueForKeyword { name, keyword } => {
                write!(f, "{name}: no name for {keyword}")
            }
            PostError::NoTimeForKeyword { name } => {
                write!(f, "{name}: a time keyword needs the start of the span")
            }
            PostError::KeywordNotUsed { keyword } => {
                write!(f, "several names and no input with {keyword}")
            }
            PostError::SameOutput {
                name,
                first,
                second,
            } if first == second => {
                write!(
                    f,
                    "output {name}: two stations would write it: put %r or %b into the output name"
                )
            }
            PostError::SameOutput {
                name,
                first,
                second,
            } => write!(
                f,
                "outputs {first} and {second} would both write {name}: put the keyword \
                 (for example %r) before the extension"
            ),
            PostError::Refused(text) | PostError::Stopped(text) => f.write_str(text),
            PostError::Engine(error) => write!(f, "{error}"),
            PostError::Output { name, error } => {
                if !matches!(error.failure, OutputFailure::InputAlias { .. }) {
                    return write!(f, "output {name}: {error}");
                }
                write!(
                    f,
                    "output {name}: the file is an input, or an output of an earlier run of \
                     this call"
                )?;
                for path in &error.cleanup {
                    write!(f, "; cleanup failed: {}", path.display())?;
                }
                Ok(())
            }
            PostError::Write { name, error } => {
                let name = name.as_deref().unwrap_or("the writer");
                write!(f, "cannot write to {name}: {error}")
            }
        }
    }
}

impl StdError for PostError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            PostError::Open { error, .. } => Some(error),
            PostError::Read { error, .. } | PostError::Write { error, .. } => Some(error),
            PostError::Engine(error) => Some(error),
            PostError::Output { error, .. } => Some(error),
            _ => None,
        }
    }
}

/// What is added to the name of the `.pos` file to name the status file (as RTKLIB).
const STATUS_SUFFIX: &str = ".stat";

/// What takes the place of the extension of the `.pos` name in the name of the events file
/// (as RTKLIB).
const EVENTS_SUFFIX: &str = "_events.pos";

/// The name of the events file of the output `name`.
fn events_name(name: &str) -> String {
    let stem = Path::new(name)
        .extension()
        .and_then(|extension| name.strip_suffix(extension.to_str()?)?.strip_suffix('.'));
    format!("{}{EVENTS_SUFFIX}", stem.unwrap_or(name))
}

/// Base epochs are read this long before the start and after the end of the span (s).
/// RTKLIB-EX value.
const BASE_SPAN_MARGIN: f64 = 60.0;

impl PostFiles {
    /// Sorts file names by the file type letter of their first line: the first observation
    /// file is the rover, the second the base; navigation files of the letters `N`, `G`,
    /// `H`, `J` and `L` are navigation.
    ///
    /// # Errors
    ///
    /// [`PostError::Open`] or [`PostError::Read`] for a file that cannot be read,
    /// [`PostError::FileKind`] for another kind of file, [`PostError::ThirdReceiver`] for
    /// a third observation file (known difference KD-PP8).
    pub fn from_arguments(arguments: &[String]) -> Result<PostFiles, PostError> {
        let mut files = PostFiles::default();
        for name in arguments {
            files.list_by_type(name, name)?;
        }
        files.argument_order = arguments.to_vec();
        Ok(files)
    }

    /// Puts `entry` into the list that the file type letter of the first line of `file`
    /// asks for.
    fn list_by_type(&mut self, entry: &str, file: &str) -> Result<(), PostError> {
        let letter = read_file_type(open(file)?).map_err(|error| PostError::Read {
            name: file.to_owned(),
            error: error.into(),
        })?;
        let list = match letter {
            Some('O') if self.rover.is_empty() => &mut self.rover,
            Some('O') if self.base.is_empty() => &mut self.base,
            Some('O') => {
                return Err(PostError::ThirdReceiver {
                    name: file.to_owned(),
                });
            }
            Some('N' | 'G' | 'H' | 'J' | 'L') => &mut self.navigation,
            _ => {
                return Err(PostError::FileKind {
                    name: file.to_owned(),
                });
            }
        };
        list.push(entry.to_owned());
        Ok(())
    }

    /// The input names of the header: the order of the arguments while the lists still
    /// hold those names, else rover, base and navigation.
    fn header_inputs(&self) -> Vec<String> {
        let lists: Vec<&String> = self
            .rover
            .iter()
            .chain(&self.base)
            .chain(&self.navigation)
            .collect();
        let mut sorted: Vec<&String> = lists.clone();
        let mut order: Vec<&String> = self.argument_order.iter().collect();
        sorted.sort();
        order.sort();
        if sorted == order {
            self.argument_order.clone()
        } else {
            lists.into_iter().cloned().collect()
        }
    }
}

fn open(name: &str) -> Result<BufReader<File>, PostError> {
    match File::open(name) {
        Ok(file) => Ok(BufReader::new(file)),
        Err(error) => Err(PostError::Open {
            name: name.to_owned(),
            error,
        }),
    }
}

fn read_error(name: &str, error: rtklib2_formats::Error) -> PostError {
    let name = name.to_owned();
    match error {
        rtklib2_formats::Error::WrongFileType { .. } => PostError::FileKind { name },
        error => PostError::Read { name, error },
    }
}

/// The reader options of one receiver, with the span widened by `margin` on each side.
fn obs_options(span: &PostSpan, margin: f64) -> ObsReadOptions {
    let mut options = ObsReadOptions::default();
    options.start = span.start.map(|time| time - margin);
    options.end = span.end.map(|time| time + margin);
    options.interval = span.interval;
    options.engine_signals_only = true;
    options
}

/// Reads and joins the files of one receiver.
fn read_receiver(names: &[String], options: &ObsReadOptions) -> Result<RinexObs, PostError> {
    let mut parts = Vec::with_capacity(names.len());
    for name in names {
        parts.push(read_obs_with(open(name)?, options).map_err(|error| read_error(name, error))?);
    }
    Ok(join_obs(parts))
}

/// Reads the files of a run into memory.
///
/// The files of one receiver are joined ([`join_obs`]). The rover gets the epochs of the
/// span, the base those from 60 s before to 60 s after it. The step holds for both.
/// Navigation files are read whole. The signals that the engines do not read are left out.
///
/// # Errors
///
/// [`PostError::Open`], [`PostError::Read`] or [`PostError::FileKind`] for an input,
/// [`PostError::NoRoverData`] and [`PostError::NoNavigationData`] for empty data. A base
/// with no epoch is no error here.
///
/// ```no_run
/// use rtklib2_stream::post_files::{PostFiles, PostSpan, read_data};
///
/// let names = ["rover.obs", "base.obs", "brdc.nav"].map(String::from);
/// let data = read_data(&PostFiles::from_arguments(&names)?, &PostSpan::default())?;
/// println!("{} rover epochs", data.rover.len());
/// # Ok::<(), rtklib2_stream::post_files::PostError>(())
/// ```
pub fn read_data(files: &PostFiles, span: &PostSpan) -> Result<PostData, PostError> {
    read_listed(&plan::files_of(files)?, span)
}

/// [`read_data`] of files whose names are listed: no `*`.
fn read_listed(files: &PostFiles, span: &PostSpan) -> Result<PostData, PostError> {
    let rover = read_receiver(&files.rover, &obs_options(span, 0.0))?;
    let base = read_receiver(&files.base, &obs_options(span, BASE_SPAN_MARGIN))?;
    let mut navigation = Navigation::new(Vec::new(), None);
    for name in &files.navigation {
        navigation.merge(read_nav(open(name)?).map_err(|error| read_error(name, error))?);
    }
    if rover.epochs.is_empty() {
        return Err(PostError::NoRoverData);
    }
    if navigation.ephemerides().is_empty()
        && navigation.glonass_ephemerides().is_empty()
        && navigation.sbas_ephemerides().is_empty()
    {
        return Err(PostError::NoNavigationData);
    }
    Ok(PostData {
        rover: rover.epochs,
        base: base.epochs,
        navigation,
        rover_station: rover.station,
        base_station: base.station,
        marks: rover.marks,
    })
}

/// A run whose inputs are read and whose options are checked: no output is touched yet.
struct Run {
    data: PostData,
    options: PostOptions,
    pos: PosOptions,
    header: Option<PosHeader>,
    /// The station file that gave the base position: an input of the run.
    station_file: Option<String>,
}

/// The number of characters of a file name that name a station without a marker name,
/// RTKLIB-EX value.
const NAME_FROM_FILE: usize = 4;

/// The receiver that a position is found for.
#[derive(Clone, Copy)]
enum Receiver {
    Rover,
    Base,
}

/// The position of the antenna of one receiver of a relative run, from its source.
fn locate(
    source: &BasePosition,
    receiver: Receiver,
    files: &PostFiles,
    data: &PostData,
    rtk: &RtkOptions,
) -> Result<EcefPosition, PostError> {
    let (names, station, epochs) = match receiver {
        Receiver::Rover => (&files.rover, &data.rover_station, &data.rover),
        Receiver::Base => (&files.base, &data.base_station, &data.base),
    };
    // A relative run has epochs of both receivers here, so it has a file of each.
    let last = names.last().map(String::as_str).unwrap_or_default();
    match source {
        BasePosition::Given(position) => Ok(*position),
        BasePosition::Header => station.position.ok_or_else(|| PostError::NoHeaderPosition {
            name: last.to_owned(),
        }),
        BasePosition::StationFile(name) => {
            let marker = &station.marker_name;
            let station = if marker.is_empty() {
                let file = Path::new(last).file_name().unwrap_or_default();
                file.to_string_lossy()
                    .chars()
                    .take(NAME_FROM_FILE)
                    .collect()
            } else {
                marker.clone()
            };
            find_station(open(name)?, &station)
                .map_err(|error| PostError::Read {
                    name: name.clone(),
                    error,
                })?
                .ok_or_else(|| PostError::NoStationPosition {
                    station,
                    name: name.clone(),
                })
        }
        BasePosition::MeanOfSinglePoints => {
            let options = rtk.single_point_options();
            mean_position(epochs, &data.navigation, &options).ok_or(match receiver {
                Receiver::Rover => PostError::NoRoverSinglePoint,
                Receiver::Base => PostError::NoSinglePoint,
            })
        }
    }
}

/// The position of the rover antenna (ECEF, m) of a run in the mode `fixed`
/// ([`RtkMode::Fixed`](rtklib2_core::rtk::RtkMode::Fixed)), for
/// [`RtkOptions::rover_position`]. Call it in `prepare`, so that the position comes from the
/// data of that run.
///
/// The source is read for the rover: [`BasePosition::Header`] is the header of the last
/// rover file, [`BasePosition::StationFile`] looks for the marker name of that file (or,
/// when it has none, the first 4 characters of its name) and
/// [`BasePosition::MeanOfSinglePoints`] is the mean of the single point solutions of the
/// rover epochs, with the single point options of `rtk`. `files` has the names that the
/// run takes. A run does not know of a station file that gives the rover position, so name
/// it in [`PostFiles::protected`].
///
/// # Errors
///
/// [`PostError::NoHeaderPosition`], [`PostError::NoStationPosition`],
/// [`PostError::NoRoverSinglePoint`], and [`PostError::Open`] or [`PostError::Read`] for the
/// station file.
///
/// ```no_run
/// use std::ops::ControlFlow;
/// use rtklib2_core::post::PostOptions;
/// use rtklib2_core::rtk::{RtkMode, RtkOptions};
/// use rtklib2_stream::post_files::{
///     BasePosition, PostFiles, PostOutput, PostSpan, rover_position, run_to_files,
/// };
///
/// let names = ["rover.obs", "base.obs", "brdc.nav"].map(String::from);
/// let files = PostFiles::from_arguments(&names)?;
/// run_to_files(
///     &files,
///     &PostSpan::default(),
///     &BasePosition::Header,
///     &PostOutput::default(),
///     "rover.pos",
///     &mut |data, _| {
///         let mut rtk = RtkOptions::default();
///         rtk.mode = RtkMode::Fixed;
///         rtk.rover_position = Some(rover_position(&BasePosition::Header, &files, data, &rtk)?);
///         Ok(PostOptions::relative(rtk))
///     },
///     &mut |_| ControlFlow::Continue(()),
/// )?;
/// # Ok::<(), rtklib2_stream::post_files::PostError>(())
/// ```
pub fn rover_position(
    source: &BasePosition,
    files: &PostFiles,
    data: &PostData,
    rtk: &RtkOptions,
) -> Result<EcefPosition, PostError> {
    locate(source, Receiver::Rover, files, data, rtk)
}

/// Reads the inputs, asks for the options and checks them. `files` has the names as
/// given, `listed` the files to read.
fn prepare_run(
    files: &PostFiles,
    listed: &PostFiles,
    span: &PostSpan,
    base: &BasePosition,
    output: &PostOutput,
    prepare: &mut Prepare<'_>,
) -> Result<Run, PostError> {
    let data = read_listed(listed, span)?;
    let mut pos = output.pos.clone();
    let options = prepare(&data, &mut pos)?;
    let mut station_file = None;
    pos.base = match &options.method {
        PostMethod::Relative(rtk) => {
            if data.base.is_empty() {
                return Err(PostError::NoBaseData);
            }
            Rtk::new(RtkOptions::clone(rtk)).map_err(PostError::Engine)?;
            if let BasePosition::StationFile(name) = base {
                station_file = Some(name.clone());
            }
            Some(locate(base, Receiver::Base, files, &data, rtk)?)
        }
        _ => None,
    };
    let usable = |base: EcefPosition| {
        let values = base.into_array();
        values.iter().all(|value| value.is_finite()) && values != [0.0; 3]
    };
    if pos.form == PosForm::Baseline && !pos.base.is_some_and(usable) {
        return Err(PostError::NoBaseForForm);
    }
    // `read_data` gives no run without a rover epoch.
    let (Some(first), Some(last)) = (data.rover.first(), data.rover.last()) else {
        return Err(PostError::NoRoverData);
    };
    let header = output.header.then(|| PosHeader {
        program: output.program.clone(),
        inputs: files.header_inputs(),
        first_epoch: first.time,
        last_epoch: last.time,
    });
    Ok(Run {
        data,
        options,
        pos,
        header,
        station_file,
    })
}

/// A text of a run: where it goes, and whether the lines before the solutions go too.
struct Text<'a, 'o> {
    out: &'a mut (dyn Write + 'o),
    head: bool,
}

/// The status file of a run while it is written.
struct Status<'a> {
    name: &'a str,
    writer: StatusWriter<&'a mut BufWriter<File>>,
}

/// One solution of a run that is to be written.
struct Line {
    /// The time of its rover epoch; `None` for the one line of a static run.
    epoch: Option<Time>,
    /// Whether the writer gives it a line; see [`PosWriter::leaves_out`].
    shown: bool,
    solution: Solution,
}

impl Line {
    /// The epoch of a line that the file gets.
    fn shown_epoch(&self) -> Option<Time> {
        self.epoch.filter(|_| self.shown)
    }
}

/// What [`Run::solve`] gives.
struct Solved {
    report: PostReport,
    marks: Vec<MarkSolution>,
    lines: Vec<Line>,
}

/// The lines of a backward session, kept until the next session is solved: a line of that
/// one takes the place of the line of the same epoch.
struct Held {
    /// The form of the lines; the base position can differ by session.
    pos: PosOptions,
    lines: Vec<Line>,
}

/// The course of the RMC sentences of one `.pos` file, from session to session
/// ([`PosWriter::course`]), and what the sentences of time marks take from it.
#[derive(Default)]
struct Course {
    /// The course after the last line of the file (deg).
    held: f64,
    /// The epoch of each line of an NMEA file and the course after it.
    after: Vec<(Time, f64)>,
}

impl Course {
    /// The course after the line of the first epoch from `time` on, else after the last
    /// line. `after` must be in the order of the epochs.
    fn at(&self, time: Time) -> f64 {
        let next = self.after.partition_point(|&(epoch, _)| epoch < time);
        self.after
            .get(next)
            .map_or(self.held, |&(_, course)| course)
    }

    fn sort(&mut self) {
        self.after.sort_by(|a, b| (a.0 - b.0).total_cmp(&0.0));
    }
}

/// Writes `lines` in the form `pos` into `out`, with no header, and flushes. `course` is
/// that of the file before the lines and then after them.
fn write_lines(
    out: &mut dyn Write,
    name: Option<&str>,
    pos: &PosOptions,
    lines: &[Line],
    course: &mut Course,
) -> Result<(), PostError> {
    let failed = |error: rtklib2_formats::Error| PostError::Write {
        name: name.map(str::to_owned),
        error,
    };
    let off = Cell::new(false);
    let text = Text { out, head: false };
    let mut writer = form_writer(None, pos, text, &off).map_err(failed)?;
    writer.set_course(course.held);
    for line in lines {
        writer.write(&line.solution).map_err(failed)?;
        course.held = writer.course();
        if let Some(epoch) = line.epoch.filter(|_| pos.form == PosForm::Nmea) {
            course.after.push((epoch, course.held));
        }
    }
    writer
        .into_inner()
        .flush()
        .map_err(|error| failed(error.into()))
}

/// An output that takes no text while `off` is set: a session after the first one of a
/// file writes no lines before its solutions.
struct Gate<'a, W> {
    out: W,
    off: &'a Cell<bool>,
}

impl<W: Write> Write for Gate<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.off.get() {
            Ok(bytes.len())
        } else {
            self.out.write(bytes)
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// A writer of the `.pos` form into `text`.
fn form_writer<'c, 'a, 'o>(
    header: Option<&PosHeader>,
    pos: &PosOptions,
    text: Text<'a, 'o>,
    off: &'c Cell<bool>,
) -> Result<PosWriter<Gate<'c, &'a mut (dyn Write + 'o)>>, rtklib2_formats::Error> {
    off.set(!text.head);
    let header = header.filter(|_| text.head);
    let gate = Gate { out: text.out, off };
    let writer = PosWriter::with_options(gate, header, pos)?;
    off.set(false);
    Ok(writer)
}

impl Run {
    /// Writes the headers into `out`, solves, and gives the solutions that are to be
    /// written with [`write_lines`]. `name` is that of the output in errors.
    fn solve(
        &self,
        out: Text<'_, '_>,
        name: Option<&str>,
        mut status: Option<Status<'_>>,
        observer: &mut Observer<'_>,
    ) -> Result<Solved, PostError> {
        let failed = |error: rtklib2_formats::Error| PostError::Write {
            name: name.map(str::to_owned),
            error,
        };
        let off = Cell::new(false);
        let writer = form_writer(self.header.as_ref(), &self.pos, out, &off).map_err(failed)?;
        let single = matches!(self.options.method, PostMethod::Single(_));
        let data = &self.data;
        let base = self.pos.base.filter(|_| !single);
        let mut input = match base {
            Some(base) => PostInput::relative(&data.rover, &data.base, base, &data.navigation),
            None => PostInput::single(&data.rover, &data.navigation),
        };
        input.marks = &data.marks;
        let mut status_error = None;
        let result = process(&input, &self.options, &mut |step| {
            if let (Some(status), Ok(solution)) = (status.as_mut(), step.solution) {
                let written = match step.rtk {
                    Some(rtk) => status.writer.write_rtk(solution, rtk),
                    None => status.writer.write_single(solution, step.satellites),
                };
                if let Err(error) = written {
                    status_error = Some(PostError::Write {
                        name: Some(status.name.to_owned()),
                        error,
                    });
                    return ControlFlow::Break(());
                }
            }
            observer(step)
        })
        .map_err(PostError::Engine)?;
        if let Some(error) = status_error {
            return Err(error);
        }
        let mut lines = Vec::with_capacity(result.solutions.len());
        let mut epochs = result.epochs.iter();
        for solution in result.solutions {
            // The one line of a static run has no epoch.
            let epoch = epochs.next().map(|&epoch| data.rover[epoch].time);
            lines.push(Line {
                epoch,
                shown: !writer.leaves_out(&solution),
                solution,
            });
        }
        let report = PostReport {
            files: Vec::new(),
            marks: result.marks.len(),
            earlier_events_file: None,
            rover_epochs: data.rover.len(),
            solutions: lines.len(),
            stopped: result.stopped,
            base_position: base,
            missing_files: Vec::new(),
        };
        Ok(Solved {
            report,
            marks: result.marks,
            lines,
        })
    }

    /// Whether the run goes back from the last epoch; a single point run never does.
    fn runs_backward(&self) -> bool {
        matches!(self.options.method, PostMethod::Relative(_))
            && self.options.direction == Direction::Backward
    }
}

/// A run over files that writes the `.pos` text into `out`. No file is made or changed.
///
/// It is [`run_to_files`] with a writer in place of the name; see it for `prepare` and
/// `observer`. Nothing is written when the run fails before its start.
///
/// # Errors
///
/// As [`run_to_files`]; [`PostError::StatusWithoutName`] when a status file is asked for.
pub fn run_to_writer(
    files: &PostFiles,
    span: &PostSpan,
    base: &BasePosition,
    output: &PostOutput,
    out: &mut dyn Write,
    prepare: &mut Prepare<'_>,
    observer: &mut Observer<'_>,
) -> Result<PostReport, PostError> {
    if output.status.is_some() {
        return Err(PostError::StatusWithoutName);
    }
    let listed = plan::files_of(files)?;
    let run = prepare_run(files, &listed, span, base, output, prepare)?;
    let text = Text {
        out: &mut *out,
        head: true,
    };
    let solved = run.solve(text, None, None, observer)?;
    let mut course = Course::default();
    write_lines(out, None, &run.pos, &solved.lines, &mut course)?;
    Ok(solved.report)
}

/// A run over files that writes the `.pos` file `name` and, when `output.status` is set,
/// the status file `<name>.stat`, and, when the rover has time marks in the span, the
/// events file (see the module documentation). A missing folder of `name` is made. Old
/// files of these names are replaced only after all inputs are read, the options are
/// checked and every output is open.
///
/// `prepare` is called once, after the inputs are read: it gets the data (for example the
/// antenna values of the headers), may change the form of the `.pos` file and gives the
/// options of the run. It can refuse the run with [`PostError::Refused`].
/// `prepare` can also set [`PosOptions::option_lines`]; a run writes no option lines by
/// itself.
///
/// `observer` sees each rover epoch as that of [`process`] does, and can stop the run. The
/// `.pos` file then holds the solutions up to that epoch, or none in a combined run, and
/// the report says `stopped`.
///
/// # Errors
///
/// [`PostError`]: an input, the data, the options, the outputs or a write. Only
/// [`PostError::Write`], and a system error while an old output is emptied, can leave a
/// changed file.
///
/// ```no_run
/// use std::ops::ControlFlow;
/// use rtklib2_core::coord::EcefPosition;
/// use rtklib2_core::post::PostOptions;
/// use rtklib2_core::rtk::RtkOptions;
/// use rtklib2_stream::post_files::{BasePosition, PostFiles, PostOutput, PostSpan, run_to_files};
///
/// let names = ["rover.obs", "base.obs", "brdc.nav"].map(String::from);
/// let report = run_to_files(
///     &PostFiles::from_arguments(&names)?,
///     &PostSpan::default(),
///     &BasePosition::Given(EcefPosition::from_raw([-3_978_242.4, 3_382_841.2, 3_649_902.8])),
///     &PostOutput::default(),
///     "rover.pos",
///     &mut |_, _| Ok(PostOptions::relative(RtkOptions::default())),
///     &mut |_| ControlFlow::Continue(()),
/// )?;
/// println!("{} solutions", report.solutions);
/// # Ok::<(), rtklib2_stream::post_files::PostError>(())
/// ```
pub fn run_to_files(
    files: &PostFiles,
    span: &PostSpan,
    base: &BasePosition,
    output: &PostOutput,
    name: &str,
    prepare: &mut Prepare<'_>,
    observer: &mut Observer<'_>,
) -> Result<PostReport, PostError> {
    if name.is_empty() {
        return Err(PostError::NoOutputName);
    }
    let listed = plan::files_of(files)?;
    let run = prepare_run(files, &listed, span, base, output, prepare)?;
    let inputs: Vec<String> = [
        &listed.rover,
        &listed.base,
        &listed.navigation,
        &listed.protected,
    ]
    .into_iter()
    .flatten()
    .cloned()
    .collect();
    let mut sink = Sink::new(name);
    sink.add(&run, output.status, &inputs, observer)?;
    sink.finish(&inputs)
}

/// The files of one `.pos` name while the runs that write it are done.
struct Sink {
    name: String,
    status_name: String,
    events_name: String,
    /// A device or a pipe: it has no folder of its own for a second file.
    special: bool,
    pos: Option<BufWriter<File>>,
    status: Option<BufWriter<File>>,
    events: Option<BufWriter<File>>,
    /// The form of the first session that ran.
    form: Option<PosOptions>,
    /// The station files of the sessions that ran: inputs too.
    station_files: Vec<String>,
    /// The lines of the events file.
    marks: Vec<MarkSolution>,
    /// The course of the `.pos` file.
    course: Course,
    /// The first line of the last session that gave lines.
    last_marks: usize,
    /// The epoch times of the lines that a later session can have too.
    border: Vec<Time>,
    /// The lines of the last session, when it ran backward: not yet in the file.
    held: Option<Held>,
    report: PostReport,
    /// The lines before the solutions of the `.pos` file, of its first session: the
    /// events file starts with the same ones.
    head: Vec<u8>,
}

impl Sink {
    fn new(name: &str) -> Sink {
        Sink {
            name: name.to_owned(),
            status_name: format!("{name}{STATUS_SUFFIX}"),
            events_name: events_name(name),
            special: std::fs::metadata(name).is_ok_and(|metadata| !metadata.is_file()),
            pos: None,
            status: None,
            events: None,
            form: None,
            station_files: Vec::new(),
            marks: Vec::new(),
            course: Course::default(),
            last_marks: 0,
            border: Vec::new(),
            held: None,
            report: PostReport {
                files: Vec::new(),
                marks: 0,
                earlier_events_file: None,
                rover_epochs: 0,
                solutions: 0,
                stopped: false,
                base_position: None,
                missing_files: Vec::new(),
            },
            head: Vec::new(),
        }
    }

    fn note_missing(&mut self, names: Vec<String>) {
        for name in names {
            if !self.report.missing_files.contains(&name) {
                self.report.missing_files.push(name);
            }
        }
    }

    /// Keeps the epoch times of `lines` that a later session can share: those within
    /// [`SESSION_GAP`](plan::SESSION_GAP) of the `last` epoch of the session.
    fn add_border(&mut self, lines: Vec<Time>, last: Option<&ObsEpoch>) {
        let Some(last) = last else { return };
        self.border.extend(lines);
        self.border
            .retain(|&time| last.time - time <= plan::SESSION_GAP);
    }

    /// Writes the lines that wait, without those of the epochs in `times`: they have a
    /// line of the next session.
    fn write_held(&mut self, times: &[Time]) -> Result<(), PostError> {
        let (Some(mut held), Some(pos)) = (self.held.take(), self.pos.as_mut()) else {
            return Ok(());
        };
        let all = held.lines.len();
        // The lines fall in time: only a time up to the first one can be shared.
        let last = held.lines.iter().find_map(|line| line.epoch);
        let times: Vec<Time> = times
            .iter()
            .copied()
            .filter(|&time| last.is_some_and(|last| time <= last))
            .collect();
        // A solution with no line stays counted.
        let shared = |time| times.contains(&time);
        held.lines
            .retain(|line| !line.shown_epoch().is_some_and(shared));
        self.report.solutions -= all - held.lines.len();
        write_lines(
            pos,
            Some(&self.name),
            &held.pos,
            &held.lines,
            &mut self.course,
        )
    }

    /// Adds the marks of a session. One that the last session with marks gave too (the
    /// same time) gets no second line; a line without a position takes that of the new one.
    fn add_marks(&mut self, marks: Vec<MarkSolution>) {
        if marks.is_empty() {
            return;
        }
        let end = self.marks.len();
        let mut old: Vec<usize> = (self.last_marks..end).collect();
        let lines = &self.marks;
        old.sort_by(|&a, &b| (lines[a].time - lines[b].time).total_cmp(&0.0));
        let mut taken = vec![false; old.len()];
        let mut first = end;
        for mark in marks {
            let from = old.partition_point(|&at| self.marks[at].time - mark.time < 0.0);
            let same = (from..old.len())
                .take_while(|&place| self.marks[old[place]].time == mark.time)
                .find(|&place| !taken[place]);
            match same {
                Some(place) => {
                    taken[place] = true;
                    let at = old[place];
                    first = first.min(at);
                    if self.marks[at].solution.is_none() {
                        self.marks[at].solution = mark.solution;
                    }
                }
                None => self.marks.push(mark),
            }
        }
        self.last_marks = first;
    }

    /// Whether the events file is to be made and can be.
    fn wants_events(&self, run_has_marks: bool) -> bool {
        self.events.is_none() && !self.special && (run_has_marks || !self.marks.is_empty())
    }

    /// Makes the files of the names that are not empty: `.pos`, status and events. No one
    /// may be one of `inputs`.
    fn make(&mut self, inputs: &[&str], names: [&str; 3]) -> Result<(), PostError> {
        let mut outputs = create_distinct_outputs_together(inputs, &names)
            .map_err(|error| output_error(&names, error))?
            .into_iter()
            .map(|file| file.map(BufWriter::new));
        let [pos, status, events] = [(); 3].map(|()| outputs.next().flatten());
        self.pos = self.pos.take().or(pos);
        self.status = self.status.take().or(status);
        if let Some(events) = events {
            // Kept before the write: the file is there also when the write fails.
            let events = self.events.insert(events);
            events
                .write_all(&self.head)
                .map_err(|error| PostError::Write {
                    name: Some(self.events_name.clone()),
                    error: error.into(),
                })?;
        }
        Ok(())
    }

    /// Does `run`, appends its text to the `.pos` and status files and keeps its marks; the
    /// lines of a backward run wait in `held`. These files are made at the first run, the
    /// events file at the first run with a time mark. No output may be one of `inputs`. Gives
    /// whether the observer stopped the run.
    fn add(
        &mut self,
        run: &Run,
        status: Option<StatusLevel>,
        inputs: &[String],
        observer: &mut Observer<'_>,
    ) -> Result<bool, PostError> {
        let first = self.pos.is_none();
        let marked = self.wants_events(!run.data.marks.is_empty());
        self.station_files.extend(run.station_file.clone());
        if first {
            PosWriter::with_options(&mut self.head, run.header.as_ref(), &run.pos).map_err(
                |error| PostError::Write {
                    name: Some(self.name.clone()),
                    error,
                },
            )?;
            self.form = Some(run.pos.clone());
        }
        if first || marked {
            let (name, status_name, events_name) = (
                self.name.clone(),
                self.status_name.clone(),
                self.events_name.clone(),
            );
            let mut inputs: Vec<&str> = inputs.iter().map(String::as_str).collect();
            inputs.extend(run.station_file.as_deref());
            // An empty name is no output.
            let mut names = ["", "", ""];
            if first {
                names[0] = &name;
                if status.is_some() {
                    names[1] = &status_name;
                }
            } else {
                inputs.push(&name);
                if self.status.is_some() {
                    inputs.push(&status_name);
                }
            }
            if marked {
                names[2] = &events_name;
            }
            self.make(&inputs, names)?;
        }
        let Some(pos) = self.pos.as_mut() else {
            return Err(PostError::NoOutputName);
        };
        let writer = match (status, self.status.as_mut()) {
            (Some(level), Some(file)) => Some(Status {
                name: &self.status_name,
                writer: StatusWriter::new(file, level),
            }),
            _ => None,
        };
        let text = Text {
            out: pos,
            head: first,
        };
        let Solved {
            report,
            marks,
            mut lines,
        } = run.solve(text, Some(&self.name), writer, observer)?;
        // An epoch that the forward session before has a line for gets no second one.
        let all = lines.len();
        let taken = |time| self.border.contains(&time);
        lines.retain(|line| !line.shown_epoch().is_some_and(taken));
        let second = all - lines.len();
        let shown: Vec<Time> = lines.iter().filter_map(Line::shown_epoch).collect();
        self.write_held(&shown)?;
        if run.runs_backward() {
            self.border.clear();
            self.held = Some(Held {
                pos: run.pos.clone(),
                lines,
            });
        } else {
            let Some(pos) = self.pos.as_mut() else {
                return Err(PostError::NoOutputName);
            };
            write_lines(pos, Some(&self.name), &run.pos, &lines, &mut self.course)?;
            self.add_border(shown, run.data.rover.last());
        }
        self.add_marks(marks);
        let total = &mut self.report;
        total.rover_epochs += report.rover_epochs;
        total.solutions += report.solutions - second;
        total.stopped = report.stopped;
        total.base_position = total.base_position.or(report.base_position);
        Ok(report.stopped)
    }

    /// Writes the lines of the marks, and makes the events file first when marks of a
    /// session that was left out ask for it. Nothing without a `.pos` file.
    fn write_events(&mut self, inputs: &[String]) -> Result<(), PostError> {
        if self.pos.is_none() {
            return Ok(());
        }
        if self.wants_events(false) {
            let (name, status_name, events_name) = (
                self.name.clone(),
                self.status_name.clone(),
                self.events_name.clone(),
            );
            let station_files = self.station_files.clone();
            let mut inputs: Vec<&str> = inputs.iter().map(String::as_str).collect();
            inputs.extend(station_files.iter().map(String::as_str));
            inputs.push(&name);
            if self.status.is_some() {
                inputs.push(&status_name);
            }
            self.make(&inputs, ["", "", &events_name])?;
        }
        let (Some(file), Some(form)) = (self.events.as_mut(), self.form.as_ref()) else {
            return Ok(());
        };
        let failed = |error: rtklib2_formats::Error| PostError::Write {
            name: Some(self.events_name.clone()),
            error,
        };
        let off = Cell::new(false);
        let text = Text {
            out: file,
            head: false,
        };
        let mut writer = form_writer(None, form, text, &off).map_err(failed)?;
        self.course.sort();
        for mark in &self.marks {
            // The sentences of a mark take the course of the `.pos` file at its place.
            writer.set_course(self.course.at(mark.time));
            writer.write_mark(mark).map_err(failed)?;
        }
        writer
            .into_inner()
            .flush()
            .map_err(|error| failed(error.into()))
    }

    /// The files that are open, also after a write that failed.
    fn files(&self) -> Vec<String> {
        [
            (self.pos.is_some(), &self.name),
            (self.status.is_some(), &self.status_name),
            (self.events.is_some(), &self.events_name),
        ]
        .into_iter()
        .filter(|&(open, _)| open)
        .map(|(_, name)| name.clone())
        .collect()
    }

    /// Ends the files and gives the report.
    fn finish(&mut self, inputs: &[String]) -> Result<PostReport, PostError> {
        self.write_held(&[])?;
        self.write_events(inputs)?;
        if let Some(file) = self.status.as_mut() {
            file.flush().map_err(|error| PostError::Write {
                name: Some(self.status_name.clone()),
                error: error.into(),
            })?;
        }
        self.report.marks = self.marks.len();
        self.report.files = self.files();
        if self.pos.is_some()
            && self.events.is_none()
            && !self.special
            && Path::new(&self.events_name).exists()
        {
            self.report.earlier_events_file = Some(self.events_name.clone());
        }
        Ok(self.report.clone())
    }
}

/// The error of the preparation of the outputs, with the name of the output.
fn output_error(names: &[&str], error: OutputError) -> PostError {
    let name = match &error.failure {
        OutputFailure::InputAlias { output, .. } | OutputFailure::Open { output, .. } => {
            names.get(*output)
        }
        OutputFailure::OutputAlias { second, .. } => names.get(*second),
        _ => names.iter().find(|name| !name.is_empty()),
    };
    PostError::Output {
        name: name.map_or_else(String::new, |name| (*name).to_owned()),
        error,
    }
}
