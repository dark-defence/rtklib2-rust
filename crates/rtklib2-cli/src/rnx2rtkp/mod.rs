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
//!   calendar does not have, an end of the span before its start and a step below
//!   0. `-p` also takes the word of a mode, which RTKLIB-EX reads as 0. A `-te` date
//!   with no day is the last day of its month; RTKLIB-EX takes day 31, so for a shorter
//!   month the end falls in the next one.
//! - KD-RX2: a wrong command line ends with exit code 2 before any file is opened,
//!   another error with exit code 1. RTKLIB-EX ends with exit code 0 after most
//!   errors.
//! - KD-RX3: `--help` and `-h` as the only argument print the help. `--version`
//!   prints `rtklib2 <version>`. The help names the options of this program only.
//!   An unknown option and an option with no value are option errors; RTKLIB-EX
//!   prints the help and exits 0. The trace option `-x` is not supported.
//! - KD-RX6: all input files are used. RTKLIB-EX drops the files after the 16th
//!   with no message.

mod args;

use std::io::Write;

use args::{Command, Config, HELP_TEXT};

use crate::{EXIT_USAGE, version_text};

/// Exit code of an error that is not one of the command line.
const EXIT_FAILURE: u8 = 1;

/// Reads the arguments after the command name. Gives the arguments of a run, or the
/// exit code of a program that is done: the help, the version or an error, with its
/// text written to `messages`. A failed write is no error of the program.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "no command of the program calls this function")
)]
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
