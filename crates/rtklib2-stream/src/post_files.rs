// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Post-processing over files: from the names of RINEX files to a solution file.
//!
//! [`read_data`] reads the observation and navigation files of a run into memory. It joins
//! the files of one receiver and keeps the epochs of the time span and of the step.
//! [`run_to_files`] does the whole run: it reads, asks the caller for the options, solves
//! with [`rtklib2_core::post::process`] and writes the `.pos` file and, when asked for, the
//! status file `<name>.stat`. [`run_to_writer`] writes the `.pos` text into a writer and
//! makes no file.
//!
//! # Order of a run
//!
//! 1. All inputs are read. An input that cannot be read ends the run.
//! 2. The rover must have an epoch in the span, and the navigation files a record.
//! 3. `prepare` gets the data and gives the options of the run.
//! 4. A relative run needs base epochs and a base position. A single point run does not use
//!    the base files; they are still read.
//! 5. The options are checked: those of the engine, and the form east, north, up.
//! 6. The outputs are made. An output that names an input, a protected file or the other
//!    output is refused, by the identity of the files.
//! 7. The header is written, the run is solved, the solutions are written.
//!
//! An error in the steps 1 to 6 changes no file.
//!
//! # Memory
//!
//! Both receivers are in memory for the whole run. For a station with all systems this is
//! about 60 MB for a day at 30 s and about 1.8 GB for a day at 1 Hz (from the layout of the
//! types, not measured). Use a step or a time span for long data at a high rate.
//!
//! # Limits
//!
//! - The base position comes from the caller ([`BasePosition::Given`]).
//! - A single point run writes no status file.
//! - Wild cards, keywords in names and sessions are not supported.
//!
//! # Differences from RTKLIB-EX
//!
//! - KD-PP8: an input that is not there, that cannot be read or that is not a RINEX file of
//!   the kind of its list is an error, and so is a third observation file of
//!   [`PostFiles::from_arguments`]. RTKLIB-EX goes on without such a file, with no message.
//! - KD-PP9: an output that names an input is refused. RTKLIB-EX empties the input and
//!   writes the solution over it.

use rtklib2_core::coord::EcefPosition;
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::obs::{ObsEpoch, TimeMark};
use rtklib2_core::time::Time;
use rtklib2_formats::pos::PosOptions;
use rtklib2_formats::rinex::ObsStation;
use rtklib2_formats::status::StatusLevel;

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
    /// Step of the epochs (s) of both receivers. `None`: every epoch.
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
    /// The position of the header of the base file. Not supported.
    Header,
    /// A station position file. Not supported.
    StationFile(String),
    /// The mean of the single point solutions of the base. Not supported.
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
    /// Rover epochs in the span.
    pub rover_epochs: usize,
    /// Solutions of the run.
    pub solutions: usize,
    /// Whether the observer stopped the run.
    pub stopped: bool,
    /// Base position of a relative run.
    pub base_position: Option<EcefPosition>,
}
