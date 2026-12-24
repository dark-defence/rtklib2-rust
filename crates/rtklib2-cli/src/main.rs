//! The program `rtklib2`: `rtklib2 <command> [options]`. The command `str2str` relays
//! a stream to up to four streams. The command `convbin` converts a receiver raw data
//! log to RINEX. The command `rnx2rtkp` computes receiver positions from RINEX files.

#![forbid(unsafe_code)]

mod convbin;
mod options;
mod rnx2rtkp;
mod signals;
mod str2str;
#[cfg(test)]
#[path = "../tests/shared/temp_dir.rs"]
mod temp_dir;

use std::io::Write;
use std::process::ExitCode;

/// Exit code of a bad command or bad options.
const EXIT_USAGE: u8 = 2;

/// Help text of the program.
const MAIN_HELP: &str = "
 usage: rtklib2 <command> [options]

 commands:
   str2str      input data from a stream and output them to up to four streams
   convbin      convert a receiver raw data log to RINEX
   rnx2rtkp     compute receiver positions from RINEX files

 rtklib2 <command> -h prints the help of a command.
 rtklib2 --version prints the version.
";

/// The version text, `rtklib2 <version>`.
pub(crate) fn version_text() -> String {
    format!("rtklib2 {}", env!("CARGO_PKG_VERSION"))
}

/// Writes `text` and a line end to standard error. A failed write is no error of the
/// program.
pub(crate) fn say(text: &str) {
    let _ = writeln!(std::io::stderr(), "{text}");
}

fn main() -> ExitCode {
    let mut args = Vec::new();
    for arg in std::env::args_os().skip(1) {
        match arg.into_string() {
            Ok(text) => args.push(text),
            Err(arg) => {
                // RTKLIB-EX takes the bytes as they are; a lossy text would name
                // another file (KD-CL1 of `str2str.rs`).
                say(&format!(
                    "argument is not UTF-8 text: {}",
                    arg.to_string_lossy()
                ));
                return ExitCode::from(EXIT_USAGE);
            }
        }
    }
    match args.first().map(String::as_str) {
        None => {
            let _ = write!(std::io::stderr(), "{MAIN_HELP}");
            ExitCode::from(EXIT_USAGE)
        }
        Some("--version") => {
            say(&version_text());
            ExitCode::SUCCESS
        }
        Some("-h") => {
            let _ = write!(std::io::stderr(), "{MAIN_HELP}");
            ExitCode::SUCCESS
        }
        Some("convbin") => convbin::run(&args[1..]),
        Some("rnx2rtkp") => rnx2rtkp::run(&args[1..]),
        Some("str2str") => str2str::run(&args[1..]),
        Some(other) => {
            say(&format!("unknown command: {other}"));
            ExitCode::from(EXIT_USAGE)
        }
    }
}
