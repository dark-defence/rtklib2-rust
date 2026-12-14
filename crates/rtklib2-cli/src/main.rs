//! The program `rtklib2`: `rtklib2 <command> [options]`. The command `str2str` relays
//! a stream to up to four streams.

#![forbid(unsafe_code)]

mod str2str;

use std::io::Write;
use std::process::ExitCode;

/// Exit code of a bad command or bad options.
const EXIT_USAGE: u8 = 2;

/// Help text of the program.
const MAIN_HELP: &str = "
 usage: rtklib2 <command> [options]

 commands:
   str2str      input data from a stream and output them to up to four streams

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
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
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
        Some("str2str") => str2str::run(&args[1..]),
        Some(other) => {
            say(&format!("unknown command: {other}"));
            ExitCode::from(EXIT_USAGE)
        }
    }
}
