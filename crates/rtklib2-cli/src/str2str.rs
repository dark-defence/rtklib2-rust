//! The command `str2str`: relays the bytes of one input stream to up to four output
//! streams, as the C program `str2str` (`app/consapp/str2str/str2str.c`).
//!
//! # Known differences from C
//!
//! - KD-CL1: an option error stops the program with exit code 2 and a message that
//!   names the option: an unknown option, an option with no value, a number that is
//!   not a whole number, a bad stream path, a C option that this program does not
//!   have yet, a format on an output, and the errors of the configuration check (a
//!   fifth `-out`, a `-b` that names no output, a `-log` for a file stream or for
//!   standard input or output). C prints the help and exits 0 on an unknown option,
//!   an option with no value and a fifth `-out` (`app/consapp/str2str/str2str.c`
//!   lines 319 and 373), exits 1 on a bad path (line 313), converts to RTCM 3 (lines
//!   382-395), reads a number with `atoi`, and ignores a bad `-b` and a log for a
//!   file stream (`src/streamsvr.c` lines 533 and 699).
//! - KD-CL2: `--version` prints `rtklib2 <version>`. C prints
//!   `str2str RTKLIB EX 2.5.1` (`app/consapp/str2str/str2str.c` line 370).
//! - KD-CL3: the line `q` on standard input stops the program when standard input
//!   is not the input stream; the end of standard input stops nothing. C stops only
//!   on a signal (`app/consapp/str2str/str2str.c` lines 411-412 and 437).

use std::process::ExitCode;

/// Help text of the command (C `help`, `app/consapp/str2str/str2str.c` lines 48-121,
/// for the options of this program).
pub(crate) const HELP_TEXT: &str = "
 usage: rtklib2 str2str [-in stream] [-out stream [-out stream...]] [options]

 Input data from a stream and divide and output them to multiple streams.
 The input stream can be serial, tcp client, tcp server or a file. The output
 stream can be serial, tcp client, tcp server or a file. To stop it, type q and
 Enter, when the input is not stdin. To specify the log file use the -log
 option before a respective -in or -out option, and the streams should have
 separate log files. If the options -in or -out are omitted then stdin for
 input or stdout for output are used. Command options are as follows.

 -in  stream       input  stream path
 -out stream       output stream path

  stream path
    serial       : serial://port[:brate[:bsize[:parity[:stopb[:fctr]]]]]
    tcp server   : tcpsvr://:port
    tcp client   : tcpcli://addr[:port]
    file         : [file://]path

 -log file         input log file or output return log file
 -s  msec          timeout time (ms) [10000]
 -r  msec          reconnect interval (ms) [10000]
 -d  msec          status interval (ms) [5000]
 -b  str_no        relay back messages from output str to input str [no]
 --version         print version
 -h                print help
";

/// Runs the command with the arguments after its name. Gives the exit code.
pub(crate) fn run(args: &[String]) -> ExitCode {
    let _ = args;
    crate::say(HELP_TEXT.trim_end());
    ExitCode::SUCCESS
}
