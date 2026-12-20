//! The command `str2str`: relays one input to up to four outputs, with per-output
//! UBX/RTCM 3 conversion to RTCM 3, as C (`app/consapp/str2str/str2str.c`).
//!
//! # Known differences from C
//!
//! - KD-CL1: an option error stops with exit code 2 and a message: arguments that
//!   are not UTF-8 text, unknown options (including arguments without initial `-`),
//!   missing values, invalid scalar numbers, bad stream paths, unsupported C
//!   options or output formats, invalid conversion settings, or configuration
//!   errors: fifth `-out`, `-b` naming no output, invalid `-log`, or a command file
//!   naming an absent output. C takes argument bytes as given, prints help and
//!   exits 0 on an unknown option, an option with no value and a fifth `-out`
//!   (`app/consapp/str2str/str2str.c` lines 140, 319 and 373), ignores an argument
//!   that does not start with `-` (line 373), exits 1 on a stream path with an
//!   unknown scheme (lines 200-202, 313 and 320) and leaves the other parts of a
//!   path to the open of the stream, converts to RTCM 3 or exits 1 on an
//!   unsupported output format (lines 382-395), but relays `#rtcm2` without
//!   conversion (its format number is 0, `src/rtklib.h` line 485, so line 383 skips
//!   it), reads a number with `atoi`, and ignores a bad `-b` and log for a file
//!   stream (`src/streamsvr.c` lines 533 and 699).
//!
//!   Active GGA configuration checks have KD-NR1 of `rtklib2_stream::server`.
//!   Conversion validates UBX/RTCM 3 input, RTCM 3 output and settings before opens
//!   (KD-CV1 of `rtklib2_formats::rtcm3`); encoding failure retains valid prefix and
//!   exits 1 after stop (KD-CV2 of `rtklib2_formats::rtcm3`). Received damage stays
//!   counted and nonfatal. File identity and open failures keep startup exit 1;
//!   identity rejection happens before any stream opens or file truncation.
//! - KD-CL2: `--version` prints `rtklib2 <version>`. C prints
//!   `str2str RTKLIB EX 2.5.1` (`app/consapp/str2str/str2str.c` line 370). The help
//!   text names only the options of this program, also `-d`, which the C help does
//!   not name (lines 48-133). Its line of the file path says `::xspeed` where C
//!   says `::xseppd` (line 78).
//! - KD-CL3: the program stops on `SIGINT` and `SIGTERM` and ignores `SIGHUP`, as C
//!   (`app/consapp/str2str/str2str.c` lines 411-413). It looks for the stop every
//!   100 ms while it waits between two status lines. C looks for it once per status
//!   line, after a sleep of `-d` ms (lines 437 and 450): on Linux and macOS a signal
//!   can end that sleep (`nanosleep`, `src/rtkcmn.c` line 2078), so C can stop at
//!   once; on Windows the sleep goes on (line 2072), so C can stop up to `-d` ms
//!   later. On Windows the C library sets `SIGINT` back to its default action when
//!   it calls the handler, so a second Ctrl-C can end C at once; here each Ctrl-C
//!   asks for the stop. At the stop the server writes the blocks that wait in its
//!   queues for at most the `-s` time (10 s when it is 0, 1 s when it is under 1000),
//!   so with an output that takes no data the stop can take that long and more;
//!   blocks left after that time are not written (KD-SV4 of `rtklib2_stream::server`).
//!   A failure to set the signal handlers stops the program with exit code 1 before
//!   the line `stream server start`; C does not check `signal`. Command-file errors
//!   at startup stop before stream opens. Stop sections reload from disk; failed
//!   reloads supply no stop actions for that stream, still close every worker, and
//!   exit 1. Runtime command errors also exit 1 after clean shutdown; C silently
//!   ignores missing command files (`str2str.c` lines 208-213 and 452-456).
//! - KD-CL4: with `-d` under 5 ms the program waits `-d` ms between two status lines;
//!   C on Windows waits 1 ms (`src/rtkcmn.c` line 2072). The message of a status
//!   line has no length limit; C writes it into a buffer of 1024 bytes with no bound
//!   check (`app/consapp/str2str/str2str.c` line 293, `src/streamsvr.c` line 780).
//!   The time of a status line has KD-CK1 of `rtklib2_stream::clock`; a second that
//!   prints as 60 goes to the next minute (KD-TX1 of `rtklib2_core::time`).

use rtklib2_core::coord::{EcefPosition, Geodetic};
use std::io::Write;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rtklib2_core::coord::geodetic_to_ecef;
use rtklib2_core::time::Time;
use rtklib2_formats::convert::options::InputFormat;
use rtklib2_formats::rtcm3::{Rtcm3ConvertConfig, StationInfo};
use rtklib2_stream::Error;
use rtklib2_stream::command::{CommandFile, CommandSection, parse_command_section};
use rtklib2_stream::path::{Direction, StreamFormat, StreamPath, parse_file_path, parse_stream};
use rtklib2_stream::server::{NmeaRequest, ServerConfig, ServerStatus, StreamServer, StreamSpec};
use rtklib2_stream::stream::StreamState;

use crate::options::{OptionError, number, value};

/// Help text of the command (C `help`, `app/consapp/str2str/str2str.c` lines 48-121,
/// for the options of this program).
pub(crate) const HELP_TEXT: &str = "
 usage: rtklib2 str2str [-in stream] [-out stream [-out stream...]] [options]

 Input data from a stream and divide and output them to multiple streams.
 Input can be serial, tcp client/server, ntrip client, udp server or a file.
 Output can be serial, tcp client/server, ntrip client/source/caster, udp client or a file.
 rtklib2 str2str is a
 resident type application. To stop it, type Ctrl-C in the console if run in
 the foreground or send the signal SIGINT or SIGTERM to a background process.
 To specify the log file use the -log option before a respective -in or -out
 option, and the streams should have separate log files. If the options -in
 or -out are omitted then stdin for input or stdout for output are used.
 Command options are as follows.

 SOURCE output: ntrips://:pw@caster[:port]/mountpoint[:STR]
 Default SOURCE port 80. Password is plain text; no TLS.
 GET caster output only: ntripc://[user:passwd@][addr][:port]/mountpoint[:srctbl]
 Default caster port 2101. Basic is encoding; no TLS.
 Caster addr is numeric IPv4. Omit for all IPv4 interfaces; 127.0.0.1 for local only.

 -in  stream       input  stream path
 -out stream       output stream path
 -msg list         messages for later outputs only [1004,1019], ordered duplicates kept
 -sta id           local station ID 1..4095; 0 copies remote station [0]
 -opt text         receiver options; converter always enables all ephemerides
 -a descriptor,serial,setup  antenna metadata; signed setup writes low 8 bits
 -i type,version,serial      receiver metadata; first three nonempty comma fields
 -o east north up  antenna delta (m ENU); does not set antenna height

 Output #rtcm3 converts final input #ubx or #rtcm3. No output format relays raw bytes.
 Observation periods number(seconds) use GPST TOW. Station/navigation cycles use ticks,
 only after positive input blocks; no input means no output. Station zero period is 30 s.
 Bad received messages count nonfatal loss. Encoding failure keeps valid prefix,
 reports accepted/discarded input and generated/written/dropped bytes, then exits 1
 after SIGINT/SIGTERM. Invalid settings exit 2 before stream opens.
 File example: rtklib2 str2str -in file://input.ubx#ubx -msg 1004,1019
               -out file://base.rtcm3#rtcm3 -out file://raw.ubx
 Local caster: rtklib2 str2str -in '#ubx'
               -out ntripc://user:pw@127.0.0.1:2101/MOUNT:RTCM3#rtcm3
 Connect GET clients before sending UBX bytes on stdin.

  stream path
    serial       : serial://port[:brate[:bsize[:parity[:stopb[:fctr]]]]]
    tcp server   : tcpsvr://:port
    tcp client   : tcpcli://addr[:port]
    ntrip client : ntrip://[user[:passwd]@]addr[:port][/mntpnt]
    udp server   : udpsvr://[addr]:port (only in)
    udp client   : udpcli://addr:port (only out)
    file         : [file://]path[::T][::+start][::xspeed][::S=swap]

 UDP input addr is numeric IPv4. Omit for all interfaces; use 127.0.0.1 for local input.

 -log file         input log file or output return log file
 -s  msec          timeout time (ms) [10000]
 -r  msec          reconnect interval (ms) [10000]
 -f  sec           file swap margin (s) [30]
 -d  msec          status interval (ms) [5000]
 -x  proxy_addr    http/ntrip proxy address [no]
 -b  str_no        relay back messages from output str to input str [no]
 -c  file          input receiver command file
 -c1 file          output 1 command file (-c2, -c3, -c4 for outputs 2 to 4)
 -n  msec          GGA request cycle (ms), 0 disables [0]; positive below 1000 clamps
 -p  lat lon hgt   fixed latitude/longitude (deg), ellipsoidal height (m)
 -px x y z         fixed ECEF position (m) for GGA and station; last -p or -px wins
 --version         print version
 -h                print help

 Positive -n needs explicit -p or -px. Position works with -n 0 or absent.
 GGA goes to the input after periodic commands. All scalar numbers must be finite.
 Example: rtklib2 str2str -in ntrip://127.0.0.1:2101/MOUNT -n 10000
          -p 0 0 0 -out file://corrections.bin

 command file cheat sheet:
   # begins a comment at column zero; empty lines ignored
   @ separates start, stop and periodic sections at column zero
   !WAIT [ms] sleeps (default 100, max 3000 ms)
   !BRATE [rate] sets host baud rate (default 115200), then waits 500 ms
   !HEX words sends hex bytes; optional 0x prefix, low byte of each word
   other text sends with CR LF; !UBX, !STQ and !NVS unsupported
   periodic line may end with # period_ms (default 1000)
   stop section reread on SIGINT or SIGTERM; file errors still close streams
";

/// Default status interval in ms (`dispint`, `app/consapp/str2str/str2str.c` line
/// 295).
const DEFAULT_INTERVAL_MS: u64 = 5000;

/// What the arguments ask for.
#[derive(Debug)]
pub(crate) enum Command {
    /// Print the help text.
    Help,
    /// Print the version.
    Version,
    /// Run the stream server.
    Run(Box<RunOptions>),
}

/// The options of a run.
#[derive(Debug)]
pub(crate) struct RunOptions {
    /// The configuration of the stream server.
    pub(crate) config: ServerConfig,
    /// The wait between two status lines.
    pub(crate) interval: Duration,
    command_paths: Vec<Option<String>>,
}

/// The error of a stream path text of the option `name`.
fn path_error(name: &str, error: Error) -> OptionError {
    OptionError(format!("{name}: {error}"))
}

/// The log of the next stream from the pending log text: none for an empty text,
/// else a file path (C passes the text to a file stream, `src/streamsvr.c` lines
/// 699-700). The `#` and `file://` of a text stay in the file name.
fn take_log(pending: &mut String) -> Result<Option<StreamPath>, OptionError> {
    let text = std::mem::take(pending);
    if text.is_empty() {
        return Ok(None);
    }
    let file = parse_file_path(&text).map_err(|error| path_error("-log", error))?;
    Ok(Some(StreamPath::File(file)))
}

/// The C options that this program does not have (`str2str.c` lines 311-368).
const UNSUPPORTED: [&str; 5] = ["-l", "-t", "-fl", "--daemon", "--deamon"];

/// Three finite components. Errors name option, never component values.
fn position(args: &[String], index: &mut usize, name: &str) -> Result<[f64; 3], OptionError> {
    let mut position = [0.0; 3];
    for component in &mut position {
        let text = args
            .get(*index + 1)
            .ok_or_else(|| OptionError::missing_value(name))?;
        *component = text
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| OptionError(format!("value of {name} needs three finite numbers")))?;
        *index += 1;
    }
    Ok(position)
}

/// A warning text for a log that no stream takes (C, `str2str.c` lines 329 and 380).
fn ignored_log(text: &str) -> String {
    format!("Warning log '{text}' ignored.")
}

/// Reads the arguments after the command name, in order, as C `main` does
/// (`app/consapp/str2str/str2str.c` lines 311-380). Warnings go to `warnings`.
pub(crate) fn parse(args: &[String], warnings: &mut Vec<String>) -> Result<Command, OptionError> {
    let mut input = StreamSpec::new(StreamPath::Stdio);
    let mut input_format = None;
    let mut output_formats = Vec::new();
    let mut messages = "1004,1019".to_owned();
    let mut station_id = None;
    let mut receiver_options = String::new();
    let mut station = StationInfo::default();
    let mut outputs: Vec<StreamSpec> = Vec::new();
    let mut log = String::new();
    let mut timeout: Option<u64> = None;
    let mut reconnect: Option<u64> = None;
    let mut swap_margin: Option<u64> = None;
    let mut interval = DEFAULT_INTERVAL_MS;
    let mut relay_back = None;
    let mut proxy = String::new();
    let mut command_paths = vec![None; STATUS_SLOTS];
    let mut nmea_cycle = 0u32;
    let mut nmea_position = None;
    let mut index = 0;
    while index < args.len() {
        let name = args[index].as_str();
        match name {
            "-in" => {
                let text = value(args, &mut index)?;
                let (path, format) =
                    parse_stream(text, Direction::Input).map_err(|e| path_error(name, e))?;
                input_format = format;
                input = StreamSpec::new(path);
                input.log = take_log(&mut log)?;
            }
            "-out" => {
                let text = value(args, &mut index)?;
                let (path, format) =
                    parse_stream(text, Direction::Output).map_err(|e| path_error(name, e))?;
                output_formats.push((format, messages.clone()));
                let mut spec = StreamSpec::new(path);
                spec.log = take_log(&mut log)?;
                outputs.push(spec);
            }
            "-msg" => messages = value(args, &mut index)?.to_owned(),
            "-opt" => receiver_options = value(args, &mut index)?.to_owned(),
            "-sta" => {
                let text = value(args, &mut index)?;
                let id = text
                    .parse::<u16>()
                    .ok()
                    .filter(|id| *id <= 4095)
                    .ok_or_else(|| {
                        OptionError("value of -sta needs an integer from 0 to 4095".into())
                    })?;
                station_id = (id != 0).then_some(id);
            }
            "-a" => {
                let text = value(args, &mut index)?;
                let mut fields = text.split(',').filter(|field| !field.is_empty()).take(3);
                station.antenna_descriptor = fields.next().unwrap_or_default().into();
                station.antenna_serial = fields.next().unwrap_or_default().into();
                station.antenna_setup = fields
                    .next()
                    .map(|text| {
                        text.parse::<i32>().map(|setup| setup as u8).map_err(|_| {
                            OptionError("value of -a setup needs a signed 32-bit integer".into())
                        })
                    })
                    .transpose()?
                    .unwrap_or(0);
            }
            "-i" => {
                let text = value(args, &mut index)?;
                let mut fields = text.split(',').filter(|field| !field.is_empty()).take(3);
                station.receiver_type = fields.next().unwrap_or_default().into();
                station.receiver_version = fields.next().unwrap_or_default().into();
                station.receiver_serial = fields.next().unwrap_or_default().into();
            }
            "-o" => station.delta = position(args, &mut index, name)?,
            "-log" => {
                let text = value(args, &mut index)?;
                if !log.is_empty() {
                    warnings.push(ignored_log(&log));
                }
                log = text.to_owned();
            }
            "-s" => timeout = Some(number(name, value(args, &mut index)?)?),
            "-r" => reconnect = Some(number(name, value(args, &mut index)?)?),
            "-f" => swap_margin = Some(number(name, value(args, &mut index)?)?),
            "-d" => interval = number(name, value(args, &mut index)?)?,
            "-n" => {
                nmea_cycle = number(name, value(args, &mut index)?)?;
                if nmea_cycle > i32::MAX as u32 {
                    return Err(OptionError(
                        "value of -n exceeds i32::MAX milliseconds".into(),
                    ));
                }
            }
            "-p" => {
                let mut coordinates = position(args, &mut index, name)?;
                coordinates[0] = coordinates[0].to_radians();
                coordinates[1] = coordinates[1].to_radians();
                nmea_position = Some(geodetic_to_ecef(&Geodetic::from_raw(coordinates)));
            }
            "-px" => {
                nmea_position = Some(EcefPosition::from_raw(position(args, &mut index, name)?));
            }
            "-b" => {
                let output: usize = number(name, value(args, &mut index)?)?;
                relay_back = (output != 0).then_some(output);
            }
            "-x" => proxy = value(args, &mut index)?.to_owned(),
            "-c" | "-c1" | "-c2" | "-c3" | "-c4" => {
                let slot = match name {
                    "-c" => 0,
                    "-c1" => 1,
                    "-c2" => 2,
                    "-c3" => 3,
                    _ => 4,
                };
                let path = value(args, &mut index)?;
                command_paths[slot] = Some(path.to_owned()).filter(|path| !path.is_empty());
            }
            "-h" => return Ok(Command::Help),
            "--version" => return Ok(Command::Version),
            _ if UNSUPPORTED.contains(&name) => {
                return Err(OptionError(format!("option not supported yet: {name}")));
            }
            _ => return Err(OptionError(format!("unknown option: {name}"))),
        }
        index += 1;
    }
    if outputs.is_empty() {
        let mut spec = StreamSpec::new(StreamPath::Stdio);
        spec.log = take_log(&mut log)?;
        outputs.push(spec);
        output_formats.push((None, messages));
    } else if !log.is_empty() {
        warnings.push(ignored_log(&log));
    }
    for (slot, path) in command_paths.iter().enumerate().skip(outputs.len() + 1) {
        if path.is_some() {
            return Err(OptionError(format!(
                "command file names absent output {slot}"
            )));
        }
    }
    command_paths.truncate(outputs.len() + 1);
    station.position = nmea_position.unwrap_or(EcefPosition::from_raw([0.0; 3]));
    let conversions = output_formats
        .into_iter()
        .enumerate()
        .map(|(index, (format, messages))| {
            let error =
                |reason: &str| OptionError(format!("output {} conversion: {reason}", index + 1));
            match format {
                None => Ok(None),
                Some(StreamFormat::Rtcm3) => {
                    let input = match input_format {
                        Some(StreamFormat::Ubx) => InputFormat::Ubx,
                        Some(StreamFormat::Rtcm3) => InputFormat::Rtcm3,
                        _ => return Err(error("input needs #ubx or #rtcm3")),
                    };
                    Rtcm3ConvertConfig::new(
                        input,
                        &messages,
                        station_id,
                        &receiver_options,
                        station.clone(),
                    )
                    .map(Some)
                    .map_err(|e| error(&e.to_string()))
                }
                _ => Err(error("output format needs #rtcm3")),
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut config = ServerConfig::new(input, outputs);
    if conversions.iter().any(Option::is_some) {
        config.conversions = conversions;
    }
    if let Some(ms) = timeout {
        config.options.timeout = Some(Duration::from_millis(ms));
    }
    if let Some(ms) = reconnect {
        config.options.reconnect = Duration::from_millis(ms);
    }
    if let Some(seconds) = swap_margin {
        config.options.swap_margin = Duration::from_secs(seconds);
    }
    // An empty text is no proxy, as C `*proxyaddr` (`src/stream.c` line 1795).
    config.options.proxy = Some(proxy).filter(|text| !text.is_empty());
    config.relay_back = relay_back;
    if nmea_cycle > 0 {
        config.nmea = Some(NmeaRequest {
            position_ecef: nmea_position
                .ok_or_else(|| OptionError("positive -n needs -p or -px".into()))?,
            cycle: Duration::from_millis(nmea_cycle.into()),
        });
    }
    Ok(Command::Run(Box::new(RunOptions {
        config,
        interval: Duration::from_millis(interval),
        command_paths,
    })))
}

/// Slots of the status line: the input and four outputs (C `MAXSTR`,
/// `app/consapp/str2str/str2str.c` line 39 and the loop of line 443).
const STATUS_SLOTS: usize = 5;

/// The letter of a stream state in the status line (C `ss[stat+1]` with
/// `ss={'E','-','W','C','C'}`, line 286).
fn state_letter(state: StreamState) -> char {
    match state {
        StreamState::Error => 'E',
        StreamState::Closed => '-',
        StreamState::Waiting => 'W',
        StreamState::Connected | StreamState::Active => 'C',
        // A state that a later version of the library adds shows as closed.
        _ => '-',
    }
}

/// A byte count or a rate as C prints it: a `uint32_t` count given as `int`
/// (`src/rtklib.h` line 1283, `str2str.c` lines 297 and 447-448).
fn as_c_int(count: u64) -> i32 {
    count as u32 as i32
}

/// One status line as C prints it (`str2str.c` lines 447-448):
/// `"%s [%s] %10d B %7d bps %s"`. `time` is in GPS time. `states` are the states of
/// the input and the outputs; a slot with no stream shows `-`. `bytes` and `rate_bps`
/// are those of the input.
pub(crate) fn status_line(
    time: Time,
    states: &[StreamState],
    bytes: u64,
    rate_bps: u64,
    message: &str,
) -> String {
    let letters: String = (0..STATUS_SLOTS)
        .map(|slot| states.get(slot).map_or('-', |state| state_letter(*state)))
        .collect();
    format!(
        "{} [{letters}] {:>10} B {:>7} bps {message}",
        time.format(0),
        as_c_int(bytes),
        as_c_int(rate_bps),
    )
}

/// The message of the next status line: the new text, or the last text when the new
/// one is empty (C writes nothing into its buffer then, `str2str.c` lines 293 and
/// 440, `src/streamsvr.c` line 780).
pub(crate) fn next_message(last: &str, new: &str) -> String {
    if new.is_empty() { last } else { new }.to_owned()
}

/// Pause between two looks at the stop flag while the program waits for the next
/// status line. Start value, not tested.
const STOP_POLL: Duration = Duration::from_millis(100);

/// Waits up to `interval` for the stop flag. Gives `true` when the flag is set.
fn wait_for_stop(stop: &AtomicBool, interval: Duration) -> bool {
    let start = Instant::now();
    loop {
        if stop.load(Ordering::SeqCst) {
            return true;
        }
        let elapsed = start.elapsed();
        if elapsed >= interval {
            return false;
        }
        std::thread::sleep(STOP_POLL.min(interval - elapsed));
    }
}

/// Sets `stop` on `SIGINT` and `SIGTERM` and ignores `SIGHUP`, as C
/// (`app/consapp/str2str/str2str.c` lines 411-413). The Rust runtime ignores `SIGPIPE`
/// already (line 414). On Windows, Ctrl-C gives `SIGINT`; `SIGHUP` does not exist
/// there.
fn handle_signals(stop: &Arc<AtomicBool>) -> std::io::Result<()> {
    use signal_hook::consts::{SIGINT, SIGTERM};
    use signal_hook::flag::register;
    register(SIGINT, Arc::clone(stop))?;
    register(SIGTERM, Arc::clone(stop))?;
    // A flag that nothing reads, so `SIGHUP` stops nothing.
    #[cfg(unix)]
    register(
        signal_hook::consts::SIGHUP,
        Arc::new(AtomicBool::new(false)),
    )?;
    Ok(())
}

/// The time of a status line: the UTC time `now` of the clock of the streams, in GPS
/// time (C `time2str(utc2gpst(timeget()),tstr,0)`, `app/consapp/str2str/str2str.c`
/// line 446). A replay sets that clock to the start time of its time tag file at the
/// open and to the time of the record that limits each read (C `timeset`,
/// `src/stream.c` lines 653 and 872).
fn status_time(now: Time) -> Time {
    now.utc_to_gps()
}

/// Runs the command with the arguments after its name. Gives exit code: 0 after
/// successful stop, 1 for startup, reload, runtime command or encoding errors,
/// 2 for option or configuration errors.
pub(crate) fn run(args: &[String]) -> ExitCode {
    let mut warnings = Vec::new();
    let result = parse(args, &mut warnings);
    for warning in &warnings {
        crate::say(warning);
    }
    let mut options = match result {
        Err(error) => return usage_error(&error.to_string()),
        Ok(Command::Help) => {
            let _ = write!(std::io::stderr(), "{HELP_TEXT}");
            return ExitCode::SUCCESS;
        }
        Ok(Command::Version) => {
            crate::say(&crate::version_text());
            return ExitCode::SUCCESS;
        }
        Ok(Command::Run(options)) => *options,
    };
    if let Err(error) = options.config.check() {
        return usage_error(&error.to_string());
    }
    match startup_commands(&options.command_paths) {
        Ok(commands) => options.config.commands = commands,
        Err(error) => {
            crate::say(&error);
            return ExitCode::FAILURE;
        }
    }
    let stop = Arc::new(AtomicBool::new(false));
    if let Err(error) = handle_signals(&stop) {
        crate::say(&format!("signal handler error: {error}"));
        return ExitCode::FAILURE;
    }
    crate::say("stream server start");
    let clock = options.config.options.clock.clone();
    let server = match StreamServer::start(options.config) {
        Ok(server) => server,
        Err(error) => {
            crate::say("stream server start error");
            crate::say(&error.to_string());
            return ExitCode::FAILURE;
        }
    };
    // C clears its flag when the loop starts (line 437), so a signal during the start
    // stops nothing.
    stop.store(false, Ordering::SeqCst);
    let mut message = String::new();
    loop {
        let status = server.status();
        message = next_message(&message, &status.message_text());
        let states: Vec<StreamState> = status.streams.iter().map(|s| s.state).collect();
        let (bytes, rate_bps) = status
            .streams
            .first()
            .map_or((0, 0), |input| (input.bytes_read, input.rate_bps));
        let time = status_time(clock.now());
        crate::say(&status_line(time, &states, bytes, rate_bps, &message));
        if wait_for_stop(&stop, options.interval) {
            break;
        }
    }
    let mut failed = false;
    let mut stops = Vec::new();
    for path in &options.command_paths {
        let actions = match path {
            None => Vec::new(),
            Some(path) => match read_commands(path, &[CommandSection::Stop]) {
                Ok(plan) => plan.stop,
                Err(error) => {
                    crate::say(&error);
                    failed = true;
                    Vec::new()
                }
            },
        };
        stops.push(actions);
    }
    match server.stop_with_commands(stops) {
        Ok(status) => {
            let (summary, control_error) = final_control_status(&status);
            if !summary.is_empty() {
                crate::say(&summary);
            }
            failed |= control_error;
        }
        Err(error) => {
            crate::say(&error.to_string());
            failed = true;
        }
    }
    crate::say("stream server stop");
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// Same message owner as regular status; counted request loss alone is nonfatal.
fn final_control_status(status: &ServerStatus) -> (String, bool) {
    (
        status.message_text(),
        status.streams.iter().any(|stream| {
            stream.command_error.is_some()
                || stream
                    .conversion
                    .as_ref()
                    .is_some_and(|c| c.error.is_some())
        }),
    )
}

/// Read once, selecting sections before command parsing. Stop reload never uses a
/// saved startup copy (C `str2str.c` lines 427-429 and 452-456).
fn read_commands(path: &str, sections: &[CommandSection]) -> Result<CommandFile, String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("command file {path}: {error}"))?;
    let mut result = CommandFile::default();
    for section in sections {
        let plan = parse_command_section(&text, *section)
            .map_err(|error| format!("command file {path}: {error}"))?;
        result.start.extend(plan.start);
        result.stop.extend(plan.stop);
        result.periodic.extend(plan.periodic);
    }
    Ok(result)
}

fn startup_commands(paths: &[Option<String>]) -> Result<Vec<Option<CommandFile>>, String> {
    paths
        .iter()
        .map(|path| {
            path.as_ref()
                .map(|path| read_commands(path, &[CommandSection::Start, CommandSection::Periodic]))
                .transpose()
        })
        .collect()
}

/// Prints an option error and gives the exit code of a bad option.
fn usage_error(text: &str) -> ExitCode {
    crate::say(text);
    ExitCode::from(crate::EXIT_USAGE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| (*arg).to_owned()).collect()
    }

    /// Parses `args` to run options and the warnings.
    fn run_options(args: &[&str]) -> (RunOptions, Vec<String>) {
        let mut warnings = Vec::new();
        match parse(&strings(args), &mut warnings) {
            Ok(Command::Run(options)) => (*options, warnings),
            other => panic!("not a run: {other:?}"),
        }
    }

    fn file(text: &str) -> StreamPath {
        StreamPath::File(parse_file_path(text).unwrap())
    }

    #[test]
    fn paths_get_their_direction() {
        let (options, warnings) = run_options(&[
            "-in",
            "tcpcli://base.example:5000#ubx",
            "-out",
            "tcpsvr://:2101",
            "-out",
            "file://a.bin",
        ]);
        let input = StreamPath::TcpClient {
            host: "base.example".to_owned(),
            port: 5000,
        };
        assert_eq!(options.config.input.path, input);
        assert_eq!(options.config.outputs.len(), 2);
        assert_eq!(
            options.config.outputs[0].path,
            StreamPath::TcpServer { port: 2101 }
        );
        assert_eq!(options.config.outputs[1].path, file("a.bin"));
        assert!(warnings.is_empty());
    }

    #[test]
    fn no_in_and_no_out_are_standard_streams() {
        let (options, _) = run_options(&[]);
        assert_eq!(options.config.input.path, StreamPath::Stdio);
        assert_eq!(options.config.outputs.len(), 1);
        assert_eq!(options.config.outputs[0].path, StreamPath::Stdio);
    }

    #[test]
    fn log_goes_to_the_next_stream() {
        let (options, warnings) = run_options(&[
            "-log",
            "a",
            "-in",
            "tcpsvr://:1",
            "-log",
            "b",
            "-out",
            "tcpsvr://:2",
            "-out",
            "tcpsvr://:3",
            "-log",
            "c",
            "-out",
            "tcpsvr://:4",
        ]);
        assert!(warnings.is_empty());
        assert_eq!(options.config.input.log, Some(file("a")));
        let logs: Vec<_> = options
            .config
            .outputs
            .iter()
            .map(|o| o.log.clone())
            .collect();
        assert_eq!(logs, [Some(file("b")), None, Some(file("c"))]);
    }

    #[test]
    fn empty_log_is_no_log_and_no_warning() {
        let (options, warnings) = run_options(&["-log", "", "-log", "", "-out", "tcpsvr://:2"]);
        assert_eq!(options.config.outputs[0].log, None);
        assert!(warnings.is_empty());
    }

    #[test]
    fn log_text_keeps_hash_and_scheme_in_the_file_name() {
        let (options, _) = run_options(&[
            "-log",
            "x#y",
            "-out",
            "tcpsvr://:2",
            "-log",
            "file://z",
            "-out",
            "tcpsvr://:3",
        ]);
        assert_eq!(options.config.outputs[0].log, Some(file("x#y")));
        assert_eq!(options.config.outputs[1].log, Some(file("file://z")));
    }

    #[test]
    fn second_log_before_its_stream_warns() {
        let (options, warnings) = run_options(&["-log", "a", "-log", "b", "-out", "tcpsvr://:2"]);
        assert_eq!(warnings, ["Warning log 'a' ignored."]);
        assert_eq!(options.config.outputs[0].log, Some(file("b")));
    }

    #[test]
    fn left_over_log_with_an_out_warns() {
        let (options, warnings) = run_options(&["-out", "tcpsvr://:2", "-log", "a"]);
        assert_eq!(warnings, ["Warning log 'a' ignored."]);
        assert_eq!(options.config.outputs[0].log, None);
    }

    #[test]
    fn left_over_log_with_no_out_is_the_log_of_standard_output() {
        let (options, warnings) = run_options(&["-log", "a"]);
        assert!(warnings.is_empty());
        assert_eq!(options.config.outputs[0].path, StreamPath::Stdio);
        assert_eq!(options.config.outputs[0].log, Some(file("a")));
    }

    #[test]
    fn numbers_set_the_options() {
        let (options, _) = run_options(&["-s", "500", "-r", "2000", "-d", "1000"]);
        assert_eq!(
            options.config.options.timeout,
            Some(Duration::from_millis(500))
        );
        assert_eq!(
            options.config.options.reconnect,
            Duration::from_millis(2000)
        );
        assert_eq!(options.interval, Duration::from_millis(1000));
    }

    #[test]
    fn defaults_are_those_of_c() {
        let (options, _) = run_options(&[]);
        assert_eq!(
            options.config.options.timeout,
            Some(Duration::from_millis(10000))
        );
        assert_eq!(
            options.config.options.reconnect,
            Duration::from_millis(10000)
        );
        assert_eq!(options.interval, Duration::from_millis(5000));
        assert_eq!(options.config.relay_back, None);
    }

    #[test]
    fn timeout_zero_is_kept_for_the_server() {
        let (options, _) = run_options(&["-s", "0"]);
        assert_eq!(options.config.options.timeout, Some(Duration::ZERO));
    }

    #[test]
    fn relay_back_zero_is_none() {
        assert_eq!(run_options(&["-b", "0"]).0.config.relay_back, None);
        assert_eq!(run_options(&["-b", "2"]).0.config.relay_back, Some(2));
    }

    #[test]
    fn five_outputs_are_taken() {
        let args = ["-out", "tcpsvr://:1"].repeat(5);
        let (options, _) = run_options(&args);
        assert_eq!(options.config.outputs.len(), 5);
    }

    #[test]
    fn help_and_version() {
        let mut warnings = Vec::new();
        let help = parse(&strings(&["-h"]), &mut warnings);
        assert!(matches!(help, Ok(Command::Help)));
        let version = parse(&strings(&["--version"]), &mut warnings);
        assert!(matches!(version, Ok(Command::Version)));
    }

    fn error_of(args: &[&str]) -> String {
        match parse(&strings(args), &mut Vec::new()) {
            Err(error) => error.to_string(),
            Ok(command) => panic!("no error: {command:?}"),
        }
    }

    #[test]
    fn option_errors_name_the_option() {
        assert_eq!(error_of(&["-zz"]), "unknown option: -zz");
        assert_eq!(error_of(&["-s"]), "option needs a value: -s");
        assert_eq!(
            error_of(&["-s", "abc"]),
            "value of -s is not a whole number: abc"
        );
        assert_eq!(
            error_of(&["-s", "-1"]),
            "value of -s is not a whole number: -1"
        );
        assert_eq!(error_of(&["-b", ""]), "value of -b is not a whole number: ");
    }

    #[test]
    fn options_not_supported_yet() {
        // C options of `main` that this program does not have
        // (`app/consapp/str2str/str2str.c` lines 318-368).
        let names = ["-l", "-t", "-fl", "--daemon", "--deamon"];
        for name in names {
            assert_eq!(
                error_of(&[name, "1004"]),
                format!("option not supported yet: {name}")
            );
        }
    }

    #[test]
    fn nmea_position_options_and_last_value_rules() {
        let expected = [rtklib2_core::consts::RE_WGS84, 0.0, 0.0];
        for args in [
            vec!["-p", "0", "0", "0", "-n", "1000"],
            vec!["-n", "1000", "-px", "6378137", "0", "0"],
            vec![
                "-p",
                "-3e1",
                "-1.3e2",
                "+2e2",
                "-px",
                "6.378137e6",
                "0",
                "0",
                "-n",
                "1000",
            ],
            vec!["-px", "1", "2", "3", "-n", "1000", "-p", "0", "0", "0"],
        ] {
            let (options, _) = run_options(&args);
            let request = options.config.nmea.unwrap();
            assert_eq!(request.cycle, Duration::from_secs(1));
            for (actual, expected) in request.position_ecef.into_array().into_iter().zip(expected) {
                assert!((actual - expected).abs() <= 1e-6);
            }
        }
        for args in [
            vec!["-n", "0"],
            vec!["-p", "0", "0", "0"],
            vec!["-p", "0", "0", "0", "-n", "1000", "-n", "0"],
            vec!["-n", "1000", "-n", "0"],
        ] {
            assert_eq!(run_options(&args).0.config.nmea, None);
        }
        for cycle in ["1", "500", "999", "1000", "10000", "2147483647"] {
            let (options, _) = run_options(&["-n", cycle, "-px", "0", "0", "0"]);
            options.config.check().unwrap();
        }
        assert_eq!(error_of(&["-n", "1"]), "positive -n needs -p or -px");
    }

    #[test]
    fn nmea_invalid_values_hide_position_and_help_names_units() {
        for args in [
            vec!["-n"],
            vec!["-n", "-1"],
            vec!["-n", "1.5"],
            vec!["-n", "2147483648"],
            vec!["-n", "9999999999999999999999"],
        ] {
            assert!(error_of(&args).contains("-n"));
        }
        for name in ["-p", "-px"] {
            for values in [
                vec![],
                vec!["3.125"],
                vec!["3.125", "4.25"],
                vec!["3.125", "NaN", "5.5"],
                vec!["3.125", "4.25", "inf"],
                vec!["bad", "4.25", "5.5"],
            ] {
                let mut args = vec![name];
                args.extend(values);
                let error = error_of(&args);
                assert!(error.contains(name));
                assert!(!error.contains("3.125") && !error.contains("4.25"));
            }
        }
        let (options, _) = run_options(&["-n", "1000", "-px", "1e308", "1e308", "1e308"]);
        assert!(matches!(
            options.config.check(),
            Err(Error::InvalidNmeaRequest { .. })
        ));
        for text in [
            "-n  msec",
            "0 disables",
            "1000 clamps",
            "-p  lat lon hgt",
            "ellipsoidal height (m)",
            "-px x y z",
            "ECEF position (m)",
            "Positive -n needs explicit -p or -px",
            "ntrip://127.0.0.1:2101/MOUNT",
        ] {
            assert!(HELP_TEXT.contains(text), "{text}");
        }
    }

    #[test]
    fn nmea_final_control_status_distinguishes_loss_from_error() {
        use rtklib2_stream::stream::ByteStream;
        struct RequestResult(bool);
        impl ByteStream for RequestResult {
            fn read(&mut self, _: &mut [u8]) -> Result<usize, Error> {
                Ok(0)
            }
            fn write(&mut self, _: &[u8]) -> Result<usize, Error> {
                if self.0 {
                    Err(std::io::Error::other("test native failure").into())
                } else {
                    Ok(0)
                }
            }
            fn state(&self) -> StreamState {
                StreamState::Connected
            }
        }
        for fail in [false, true] {
            let spec = |text, direction| StreamSpec::new(parse_stream(text, direction).unwrap().0);
            let mut config = ServerConfig::new(
                spec("tcpcli://127.0.0.1:1", Direction::Input),
                vec![spec("tcpcli://127.0.0.1:2", Direction::Output)],
            );
            config.nmea = Some(NmeaRequest {
                position_ecef: EcefPosition::from_raw([0.0; 3]),
                cycle: Duration::from_secs(1),
            });
            let server = StreamServer::start_streams(
                config,
                Box::new(RequestResult(fail)),
                vec![Box::new(RequestResult(false))],
                vec![None, None],
            )
            .unwrap();
            // Stop after a generated attempt, without a regular status report.
            let started = Instant::now();
            while server.status().streams[0].command_bytes_dropped == 0 {
                assert!(started.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(1));
            }
            let status = server.stop();
            let (summary, control_error) = final_control_status(&status);
            assert!(summary.contains("control bytes dropped:"));
            assert_eq!(control_error, fail);
            assert_eq!(summary.contains("test native failure"), fail);
        }
    }

    #[test]
    fn proxy_option_sets_the_proxy_of_the_stream_options() {
        // C `main` reads `-x` into `proxy` (`app/consapp/str2str/str2str.c` line 363).
        let (options, _) = run_options(&["-x", "127.0.0.1:2101"]);
        assert_eq!(
            options.config.options.proxy.as_deref(),
            Some("127.0.0.1:2101")
        );
        let (options, _) = run_options(&[]);
        assert_eq!(options.config.options.proxy, None);
        let (options, _) = run_options(&["-x", ""]);
        assert_eq!(options.config.options.proxy, None);
        assert_eq!(error_of(&["-x"]), "option needs a value: -x");
    }

    #[test]
    fn ntrip_client_path_is_an_input() {
        let (options, _) = run_options(&["-in", "ntrip://u:p@caster.example:2102/MNT"]);
        assert!(matches!(
            options.config.input.path,
            StreamPath::NtripClient(_)
        ));
    }

    #[test]
    fn in_and_out_check_their_direction() {
        // `udpcli` is output only and `udpsvr` input only (help of
        // `app/consapp/str2str/str2str.c` lines 76-77).
        assert_eq!(
            error_of(&["-in", "udpcli://192.0.2.7:1"]),
            "-in: stream udpcli cannot be used as input"
        );
        assert_eq!(
            error_of(&["-out", "udpsvr://:1"]),
            "-out: stream udpsvr cannot be used as output"
        );
        let (options, _) = run_options(&["-in", "udpsvr://:1"]);
        assert_eq!(
            options.config.input.path,
            StreamPath::UdpServer {
                address: std::net::Ipv4Addr::UNSPECIFIED,
                port: 1,
            }
        );
    }

    #[test]
    fn path_and_format_errors() {
        assert_eq!(
            error_of(&["-out", "tcpsvr://:2101#rtcm3"]),
            "output 1 conversion: input needs #ubx or #rtcm3"
        );
        assert_eq!(
            error_of(&["-out", "tcpsvr://:1", "-out", "tcpsvr://:2#ubx"]),
            "output 2 conversion: output format needs #rtcm3"
        );
        assert_eq!(
            error_of(&["-in", "xx://y"]),
            "-in: unknown stream scheme: xx"
        );
    }

    #[test]
    fn conversion_message_snapshots_final_input_and_metadata() {
        let (options, _) = run_options(&[
            "-msg",
            "1005(0.0001)",
            "-out",
            "#rtcm3",
            "-msg",
            "1006(0.0001)",
            "-out",
            "file://second#rtcm3",
            "-out",
            "file://raw",
            "-msg",
            "1007(0.0001),1033(0.0001)",
            "-out",
            "file://equipment#rtcm3",
            "-msg",
            "invalid-unused",
            "-in",
            "#nov",
            "-in",
            "#ubx",
            "-sta",
            "611",
            "-n",
            "0",
            "-px",
            "1000",
            "2000",
            "3000",
            "-o",
            "1",
            "2",
            "3",
            "-a",
            ",ANT,,SER,-1,ignored",
            "-i",
            ",TYPE,,VERSION,SERIAL,ignored",
        ]);
        assert!(options.config.nmea.is_none());
        assert_eq!(options.config.conversions.len(), 4);
        let now = Time::from_gps_week(2400, 1000.0).unwrap();
        for (index, number) in [(0, 1005), (1, 1006)] {
            let mut converter = rtklib2_formats::rtcm3::Rtcm3Converter::new(
                options.config.conversions[index].clone().unwrap(),
                0,
            );
            let mut frames = Vec::new();
            converter.push(&[0], now, 0, &mut frames).unwrap();
            assert_eq!(frames.len(), 1);
            assert_eq!(frames[0].number(), number);
            let mut decoder = rtklib2_formats::rtcm3::Rtcm3Decoder::new();
            decoder.decode_frame(&frames[0]).unwrap();
            assert_eq!(decoder.station_id(), 611);
            assert_eq!(
                decoder.station().position.into_array(),
                [1000.0, 2000.0, 3000.0]
            );
            assert_eq!(decoder.station().antenna_height, 0.0);
        }
        assert!(options.config.conversions[2].is_none());
        let mut converter = rtklib2_formats::rtcm3::Rtcm3Converter::new(
            options.config.conversions[3].clone().unwrap(),
            0,
        );
        let mut frames = Vec::new();
        converter.push(&[0], now, 0, &mut frames).unwrap();
        let mut decoder = rtklib2_formats::rtcm3::Rtcm3Decoder::new();
        for frame in frames {
            decoder.decode_frame(&frame).unwrap();
        }
        let station = decoder.station();
        assert_eq!(station.antenna_descriptor, "ANT");
        assert_eq!(station.antenna_serial, "SER");
        assert_eq!(station.antenna_setup, 255);
        assert_eq!(station.receiver_type, "TYPE");
        assert_eq!(station.receiver_version, "VERSION");
        assert_eq!(station.receiver_serial, "SERIAL");
        assert!(
            run_options(&["-in", "#ubx"])
                .0
                .config
                .conversions
                .is_empty()
        );
        assert!(HELP_TEXT.contains("no input means no output"));
        assert!(HELP_TEXT.contains("Station zero period is 30 s"));
    }

    #[test]
    fn conversion_preflight_errors_are_scalar_and_safe() {
        for (message, entry) in [
            ("", 1),
            ("1004,", 2),
            ("1004,,1019", 2),
            ("1004,secret", 2),
            ("1005(NaN)", 1),
            ("1005(2147483.648)", 1),
        ] {
            let error = error_of(&["-in", "#ubx", "-msg", message, "-out", "#rtcm3"]);
            assert!(error.contains(&format!("message entry {entry}:")));
            assert!(!error.contains("secret"));
        }
        let messages = std::iter::repeat_n("1004", 33)
            .collect::<Vec<_>>()
            .join(",");
        assert!(
            error_of(&["-in", "#ubx", "-msg", &messages, "-out", "#rtcm3"])
                .contains("message entry 33:")
        );
        for args in [
            vec!["-sta", "4096"],
            vec!["-sta", "1.5"],
            vec!["-sta", "secret"],
            vec!["-a", "ANT,SER,2147483648"],
            vec!["-a", "ANT,SER,1x"],
            vec!["-o", "NaN", "0", "0"],
            vec!["-o", "0", "secret", "0"],
        ] {
            let error = error_of(&args);
            assert!(!error.contains("secret"));
            assert!(!error.contains("2147483648"));
        }
        assert!(
            error_of(&["-in", "#ubx", "-opt", "secret", "-out", "#rtcm3"])
                .contains("invalid conversion receiver options")
        );
        for name in ["-msg", "-sta", "-opt", "-a", "-i", "-o"] {
            assert!(error_of(&[name]).contains(name));
        }
    }

    #[test]
    fn format_on_the_input_has_no_effect() {
        let (options, _) = run_options(&["-in", "tcpsvr://:2101#rtcm3"]);
        assert_eq!(
            options.config.input.path,
            StreamPath::TcpServer { port: 2101 }
        );
    }

    fn gps_time(unix_secs: i64) -> Time {
        Time::from_parts(unix_secs, 0.0).unwrap().utc_to_gps()
    }

    #[test]
    fn status_line_has_the_c_format() {
        // 1700000000 is 2023-11-14 22:13:20 UTC; GPS time is 18 s later.
        let line = status_line(
            gps_time(1_700_000_000),
            &[StreamState::Active, StreamState::Waiting],
            1234,
            5678,
            "(1) waiting... ",
        );
        assert_eq!(
            line,
            "2023/11/14 22:13:38 [CW---]       1234 B    5678 bps (1) waiting... "
        );
    }

    #[test]
    fn status_line_letters() {
        let states = [
            StreamState::Error,
            StreamState::Closed,
            StreamState::Connected,
        ];
        let line = status_line(gps_time(1_700_000_000), &states, 0, 0, "");
        assert!(line.contains(" [E-C--] "), "{line}");
    }

    #[test]
    fn status_line_counts_wrap_as_c_int() {
        let time = gps_time(1_700_000_000);
        let wrapped = status_line(time, &[], 4_294_967_301, 0, "");
        assert!(wrapped.contains("]          5 B "), "{wrapped}");
        let negative = status_line(time, &[], 2_147_483_648, 0, "");
        assert!(negative.contains("] -2147483648 B "), "{negative}");
    }

    #[test]
    fn empty_message_keeps_the_last_one() {
        assert_eq!(next_message("(0) a ", ""), "(0) a ");
        assert_eq!(next_message("(0) a ", "(1) b "), "(1) b ");
    }

    #[test]
    fn set_stop_flag_ends_the_wait() {
        let start = Instant::now();
        assert!(wait_for_stop(
            &AtomicBool::new(true),
            Duration::from_secs(10)
        ));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn wait_without_stop_lasts_the_interval() {
        let start = Instant::now();
        assert!(!wait_for_stop(
            &AtomicBool::new(false),
            Duration::from_millis(50)
        ));
        assert!(start.elapsed() >= Duration::from_millis(50));
    }

    #[test]
    fn swap_margin_option() {
        // C reads `-f` into `opts[6]`, 30 s by default
        // (`app/consapp/str2str/str2str.c` lines 295 and 354), and gives it to the
        // swap margin (`src/streamsvr.c` line 656, `src/stream.c` line 3121).
        let (options, _) = run_options(&["-f", "5"]);
        assert_eq!(options.config.options.swap_margin, Duration::from_secs(5));
        let (options, _) = run_options(&["-f", "0"]);
        assert_eq!(options.config.options.swap_margin, Duration::ZERO);
        let (options, _) = run_options(&[]);
        assert_eq!(options.config.options.swap_margin, Duration::from_secs(30));
        assert_eq!(
            error_of(&["-f", "x"]),
            "value of -f is not a whole number: x"
        );
        assert_eq!(error_of(&["-f"]), "option needs a value: -f");
    }

    #[test]
    fn help_names_the_file_options() {
        // C `help` (`app/consapp/str2str/str2str.c` lines 78 and 103), with `::xspeed`
        // for `::xseppd`.
        let file = "\n    file         : [file://]path[::T][::+start][::xspeed][::S=swap]\n";
        assert!(HELP_TEXT.contains(file));
        assert!(HELP_TEXT.contains("\n -f  sec           file swap margin (s) [30]\n"));
        let order = " -r  msec          reconnect interval (ms) [10000]\n -f  sec  ";
        assert!(HELP_TEXT.contains(order));
    }

    #[test]
    fn status_line_time_is_gps_time() {
        // UTC 2023-11-14 22:13:20 is 1700000000 s after 1970. The last leap second
        // of the table (2017-01-01) makes GPS time 18 s ahead, so 22:13:38.
        let clock = Time::from_parts(1_700_000_000, 0.0).unwrap();
        let line = status_line(status_time(clock), &[], 0, 0, "");
        assert!(line.starts_with("2023/11/14 22:13:38 ["), "{line}");
    }
    #[test]
    fn command_paths_all_five_slots_repeat_clear_and_default_stdout() {
        let (options, _) = run_options(&[
            "-c",
            "input.cmd",
            "-c1",
            "a",
            "-c2",
            "b",
            "-c3",
            "c",
            "-c4",
            "d",
            "-out",
            "a",
            "-out",
            "b",
            "-out",
            "c",
            "-out",
            "d",
        ]);
        assert_eq!(
            options.command_paths,
            ["input.cmd", "a", "b", "c", "d"].map(|text| Some(text.to_owned()))
        );
        let (options, _) = run_options(&["-c", "old", "-c", "new", "-c1", "out", "-c1", ""]);
        assert_eq!(options.command_paths, [Some("new".into()), None]);
        assert_eq!(options.config.outputs[0].path, StreamPath::Stdio);
        assert!(options.config.commands.is_empty());
        assert_eq!(
            error_of(&["-c3", "file"]),
            "command file names absent output 3"
        );
        for name in ["-c", "-c1", "-c2", "-c3", "-c4"] {
            assert!(error_of(&[name]).contains(name));
        }
    }
}
