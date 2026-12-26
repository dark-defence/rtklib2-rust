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
//! # Memory
//!
//! Both receivers are in memory for the whole run. One receiver of a station with all
//! systems takes about 60 MB for a day at 30 s and about 1.8 GB for a day at 1 Hz (from
//! the layout of the types, not measured). Use a step or a time span for long data at a
//! high rate.
//!
//! # Limits
//!
//! - Wild cards, keywords in names and sessions are not supported.
//!
//! # Base position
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
//! - KD-PP9: an output that names an input is refused (on Windows not through a hard
//!   link). RTKLIB-EX empties the input and writes the solution over it.
//! - KD-PP14: RTKLIB-EX names the events file by cutting the output name at the last dot of
//!   the whole path, so the output `folder.1/res` gives `folder_events.pos` in another
//!   folder. Here only the file name is cut.
//! - KD-PP16: RTKLIB-EX makes the events file at every run, also with no mark and for
//!   standard output. Here there is one only with a mark, and none beside a device or a
//!   named pipe.

use std::error::Error as StdError;
use std::fmt;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Write};
use std::ops::ControlFlow;
use std::path::Path;

use rtklib2_core::coord::EcefPosition;
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::obs::{ObsEpoch, TimeMark};
use rtklib2_core::post::{PostInput, PostMethod, PostOptions, PostStep, mean_position, process};
use rtklib2_core::rtk::{Rtk, RtkOptions};
use rtklib2_core::time::Time;
use rtklib2_formats::pos::{PosForm, PosHeader, PosOptions, PosWriter};
use rtklib2_formats::rinex::{
    ObsReadOptions, ObsStation, RinexObs, join_obs, read_file_type, read_nav, read_obs_with,
};
use rtklib2_formats::station::find_station;
use rtklib2_formats::status::{StatusLevel, StatusWriter};

use crate::file::{OutputError, OutputFailure, create_distinct_outputs_together};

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

/// Where the position of the base antenna of a relative run comes from.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum BasePosition {
    /// This position (ECEF, m).
    Given(EcefPosition),
    /// The position of the header of the last base file. The antenna height of the header
    /// is not added.
    Header,
    /// The position of the base station in a station position file ([`find_station`]). In a
    /// relative run no output may name this file.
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
    /// Time marks that the run gave a result for, with or without a position: the lines of
    /// the events file. A writer gets no events file and has the count too.
    pub marks: usize,
    /// Name of a file at the place of the events file that the run did not write, as the
    /// rover files have no time mark in the span: it is not of this run.
    pub earlier_events_file: Option<String>,
    /// Rover epochs in the span.
    pub rover_epochs: usize,
    /// Solutions of the run.
    pub solutions: usize,
    /// Whether the observer stopped the run.
    pub stopped: bool,
    /// Base position of a relative run.
    pub base_position: Option<EcefPosition>,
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
    /// The header of the base file has no position.
    NoHeaderPosition {
        /// Name of the base file.
        name: String,
    },
    /// The station file has no position of the base station.
    NoStationPosition {
        /// Name of the station.
        station: String,
        /// Name of the station file.
        name: String,
    },
    /// No base epoch has a single point solution, so there is no mean position.
    NoSinglePoint,
    /// A status file was asked with a writer in place of a name.
    StatusWithoutName,
    /// The output has an empty name.
    NoOutputName,
    /// The form east, north, up without a base station.
    NoBaseForForm,
    /// `prepare` does not want this run. The text is that of the caller.
    Refused(String),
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
            PostError::StatusWithoutName => f.write_str("a status file needs an output name"),
            PostError::NoOutputName => f.write_str("no output name"),
            PostError::NoBaseForForm => {
                f.write_str("the form east, north, up needs a base station")
            }
            PostError::Refused(text) => f.write_str(text),
            PostError::Engine(error) => write!(f, "{error}"),
            PostError::Output { name, error } => write!(f, "output {name}: {error}"),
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
            let letter = read_file_type(open(name)?).map_err(|error| PostError::Read {
                name: name.clone(),
                error: error.into(),
            })?;
            match letter {
                Some('O') if files.rover.is_empty() => files.rover.push(name.clone()),
                Some('O') if files.base.is_empty() => files.base.push(name.clone()),
                Some('O') => return Err(PostError::ThirdReceiver { name: name.clone() }),
                Some('N' | 'G' | 'H' | 'J' | 'L') => files.navigation.push(name.clone()),
                _ => return Err(PostError::FileKind { name: name.clone() }),
            }
        }
        files.argument_order = arguments.to_vec();
        Ok(files)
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

/// The position of the base antenna of a relative run, from its source.
fn locate_base(
    source: &BasePosition,
    files: &PostFiles,
    data: &PostData,
    rtk: &RtkOptions,
) -> Result<EcefPosition, PostError> {
    // A relative run has base epochs here, so it has a base file.
    let last = files.base.last().map(String::as_str).unwrap_or_default();
    match source {
        BasePosition::Given(position) => Ok(*position),
        BasePosition::Header => {
            data.base_station
                .position
                .ok_or_else(|| PostError::NoHeaderPosition {
                    name: last.to_owned(),
                })
        }
        BasePosition::StationFile(name) => {
            let marker = &data.base_station.marker_name;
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
            mean_position(&data.base, &data.navigation, &options).ok_or(PostError::NoSinglePoint)
        }
    }
}

/// Reads the inputs, asks for the options and checks them.
fn prepare_run(
    files: &PostFiles,
    span: &PostSpan,
    base: &BasePosition,
    output: &PostOutput,
    prepare: &mut Prepare<'_>,
) -> Result<Run, PostError> {
    let data = read_data(files, span)?;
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
            Some(locate_base(base, files, &data, rtk)?)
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

/// The events file of a run before its text is written.
struct Events<'a> {
    name: &'a str,
    out: &'a mut BufWriter<File>,
}

/// The status file of a run while it is written.
struct Status<'a> {
    name: &'a str,
    writer: StatusWriter<&'a mut BufWriter<File>>,
}

impl Run {
    /// Writes the headers into `out` and the events file, solves and writes the solutions
    /// and the marks. `name` is that of the output in errors.
    fn solve(
        &self,
        out: &mut dyn Write,
        name: Option<&str>,
        mut status: Option<Status<'_>>,
        events: Option<Events<'_>>,
        observer: &mut Observer<'_>,
    ) -> Result<PostReport, PostError> {
        let failed = |error: rtklib2_formats::Error| PostError::Write {
            name: name.map(str::to_owned),
            error,
        };
        let mut writer =
            PosWriter::with_options(out, self.header.as_ref(), &self.pos).map_err(failed)?;
        let events_failed = |name: &str, error: rtklib2_formats::Error| PostError::Write {
            name: Some(name.to_owned()),
            error,
        };
        let events = match events {
            Some(Events { name, out }) => {
                let writer = PosWriter::with_options(out, self.header.as_ref(), &self.pos)
                    .map_err(|error| events_failed(name, error))?;
                Some((name, writer))
            }
            None => None,
        };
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
        for solution in &result.solutions {
            writer.write(solution).map_err(failed)?;
        }
        writer
            .into_inner()
            .flush()
            .map_err(|error| failed(error.into()))?;
        if let Some((name, mut writer)) = events {
            for mark in &result.marks {
                writer
                    .write_mark(mark)
                    .map_err(|error| events_failed(name, error))?;
            }
            writer
                .into_inner()
                .flush()
                .map_err(|error| events_failed(name, error.into()))?;
        }
        Ok(PostReport {
            files: Vec::new(),
            marks: result.marks.len(),
            earlier_events_file: None,
            rover_epochs: data.rover.len(),
            solutions: result.solutions.len(),
            stopped: result.stopped,
            base_position: base,
        })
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
    prepare_run(files, span, base, output, prepare)?.solve(out, None, None, None, observer)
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
    let run = prepare_run(files, span, base, output, prepare)?;
    let status_name = match output.status {
        Some(_) => format!("{name}{STATUS_SUFFIX}"),
        None => String::new(),
    };
    let inputs: Vec<&str> = files
        .rover
        .iter()
        .chain(&files.base)
        .chain(&files.navigation)
        .chain(&files.protected)
        .chain(&run.station_file)
        .map(String::as_str)
        .collect();
    let events = events_name(name);
    // A device or a pipe has no folder of its own for a second file.
    let special = std::fs::metadata(name).is_ok_and(|metadata| !metadata.is_file());
    // An empty name is no output.
    let marked = match special || run.data.marks.is_empty() {
        true => "",
        false => events.as_str(),
    };
    let names = [name, status_name.as_str(), marked];
    let mut outputs = create_distinct_outputs_together(&inputs, &names)
        .map_err(|error| output_error(&names, error))?
        .into_iter()
        .map(|file| file.map(BufWriter::new));
    let Some(mut pos) = outputs.next().flatten() else {
        return Err(PostError::NoOutputName);
    };
    let mut status_file = outputs.next().flatten();
    let mut events_file = outputs.next().flatten();
    let status = match (output.status, status_file.as_mut()) {
        (Some(level), Some(file)) => Some(Status {
            name: &status_name,
            writer: StatusWriter::new(file, level),
        }),
        _ => None,
    };
    let marks_out = events_file
        .as_mut()
        .map(|out| Events { name: &events, out });
    let mut report = run.solve(&mut pos, Some(name), status, marks_out, observer)?;
    report.files.push(name.to_owned());
    if let Some(mut file) = status_file {
        file.flush().map_err(|error| PostError::Write {
            name: Some(status_name.clone()),
            error: error.into(),
        })?;
        report.files.push(status_name);
    }
    if events_file.is_some() {
        report.files.push(events);
    } else if !special && Path::new(&events).exists() {
        report.earlier_events_file = Some(events);
    }
    Ok(report)
}

/// The error of the preparation of the outputs, with the name of the output.
fn output_error(names: &[&str], error: OutputError) -> PostError {
    let name = match &error.failure {
        OutputFailure::InputAlias { output, .. } | OutputFailure::Open { output, .. } => {
            names.get(*output)
        }
        OutputFailure::OutputAlias { second, .. } => names.get(*second),
        _ => names.first(),
    };
    PostError::Output {
        name: name.map_or_else(String::new, |name| (*name).to_owned()),
        error,
    }
}
