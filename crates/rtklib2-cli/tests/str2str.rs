//! Tests of the program `rtklib2` and its command `str2str`: they start the built
//! binary with pipes for standard input and standard error. Every wait polls with a
//! deadline, except each fixed wait of 1 s that shows that the program still runs.

// Expected values follow the rule of rtklib2 where a known difference is named: an
// option error with exit code 2 and its message, `--version` and the help text are
// KD-CL1 and KD-CL2 of `../src/str2str.rs`; the stop, the command files at the start
// and the stop and the stop commands are KD-CL3 of `../src/str2str.rs` and KD-SV4 of
// `rtklib2_stream::server`; a GGA request is KD-NR1 and the file check is KD-SV1,
// both of `rtklib2_stream::server`; the direction of a stream kind and the bind
// address of a caster are KD-P1 and KD-P8 of `rtklib2_stream::path`; the SOURCE and
// caster cases are KD-NS1 to KD-NS4 and KD-CAS1 to KD-CAS5 of
// `rtklib2_stream::ntrip`. The signals, the exit code 1 of a stream start error and
// the lines `stream server start` and `stream server stop` are those of RTKLIB-EX
// (source, read). KD-UDP2 of `rtklib2_stream::udp`: an occupied UDP input port is an
// error here, with no `SO_REUSEADDR`.

mod shared;

#[cfg(unix)]
#[path = "../../rtklib2-formats/tests/common/mod.rs"]
mod conversion_common;

use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::Command;
use std::process::{Child, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use shared::{TempDir, program};

/// Longest wait of a test for a file, a line or an exit.
const DEADLINE: Duration = Duration::from_secs(10);
/// Pause between two polls.
const POLL: Duration = Duration::from_millis(20);

/// The stream text of a file for `-in` or `-out`.
fn file_text(path: &Path) -> String {
    format!("file://{}", path.display())
}

/// Made-up bytes: a linear congruential sequence.
fn made_up_bytes(length: usize) -> Vec<u8> {
    let mut state: u32 = 12345;
    (0..length)
        .map(|_| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (state >> 16) as u8
        })
        .collect()
}

/// Polls until `done` is true; panics at the deadline with `what`.
fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < DEADLINE, "deadline: {what}");
        std::thread::sleep(POLL);
    }
}

fn file_length(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |meta| meta.len())
}

/// Sends the signal `name` (`INT`, `TERM` or `HUP`) to the program with the program
/// `kill` of the system.
#[cfg(unix)]
fn send_signal(running: &Running, name: &str) {
    let status = Command::new("kill")
        .args(["-s", name, &running.child.id().to_string()])
        .status()
        .unwrap();
    assert!(status.success(), "kill -s {name}");
}

/// A started program. Dropping it kills the program and waits for its end, also when
/// a test panics, so that no program stays alive after a failed test. A test declares
/// it after the `TempDir` of its files, so that it drops first.
struct Running {
    child: Child,
    /// Lines of standard error, read by a thread from the start, so that the pipe
    /// never fills.
    lines: Receiver<String>,
    /// Lines that `line` took.
    seen: Vec<String>,
    stderr_reader: Option<std::thread::JoinHandle<String>>,
}

impl Running {
    /// Starts the program with `args`; standard input is `stdin`, standard output is
    /// closed.
    fn start<S: AsRef<OsStr>>(args: &[S], stdin: Stdio) -> Running {
        Self::start_with_stdout(args, stdin, Stdio::null())
    }

    fn start_with_stdout<S: AsRef<OsStr>>(args: &[S], stdin: Stdio, stdout: Stdio) -> Running {
        let mut child = program()
            .args(args)
            .stdin(stdin)
            .stdout(stdout)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stderr = child.stderr.take().unwrap();
        let (sender, lines) = channel();
        let stderr_reader = std::thread::spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut text = String::new();
            loop {
                let start = text.len();
                if reader.read_line(&mut text).expect("read stderr") == 0 {
                    return text;
                }
                let line = &text[start..];
                let line = line.strip_suffix('\n').unwrap_or(line);
                let line = line.strip_suffix('\r').unwrap_or(line);
                if sender.send(line.to_owned()).is_err() {
                    return text;
                }
            }
        });
        Running {
            child,
            lines,
            seen: Vec::new(),
            stderr_reader: Some(stderr_reader),
        }
    }

    /// Waits for the first line of standard error that `wanted` accepts; panics at
    /// the deadline with `what`.
    fn line(&mut self, what: &str, wanted: impl Fn(&str) -> bool) -> String {
        let start = Instant::now();
        loop {
            match self
                .lines
                .recv_timeout(DEADLINE.saturating_sub(start.elapsed()))
            {
                Ok(line) => {
                    self.seen.push(line.clone());
                    if wanted(&line) {
                        return line;
                    }
                }
                Err(RecvTimeoutError::Timeout) => panic!("deadline: {what}"),
                Err(RecvTimeoutError::Disconnected) => panic!("end of standard error: {what}"),
            }
        }
    }

    /// Waits for the exit. Gives the exit code and every line of standard error.
    fn exit(&mut self) -> (Option<i32>, Vec<String>) {
        let (code, lines, _) = self.exit_with_stderr();
        (code, lines)
    }

    /// Exit code, stderr lines and exact stderr text.
    fn exit_with_stderr(&mut self) -> (Option<i32>, Vec<String>, String) {
        let start = Instant::now();
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            assert!(start.elapsed() < DEADLINE, "deadline: exit");
            std::thread::sleep(POLL);
        };
        let mut lines = std::mem::take(&mut self.seen);
        loop {
            match self.lines.recv_timeout(DEADLINE) {
                Ok(line) => lines.push(line),
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => panic!("deadline: end of standard error"),
            }
        }
        let stderr = self.stderr_reader.take().unwrap().join().unwrap();
        (status.code(), lines, stderr)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.stderr_reader.take() {
            let _ = reader.join();
        }
    }
}

/// Starts `str2str` with the arguments and a pipe for standard input.
fn start_str2str(args: &[&str]) -> Running {
    let mut all = Vec::from(["str2str"]);
    all.extend_from_slice(args);
    Running::start(&all, Stdio::piped())
}

/// Runs with closed stdin; requires empty stdout. Returns exit code and exact stderr.
fn run_to_end(args: &[&str]) -> (Option<i32>, String) {
    use std::io::Read;
    let mut running = Running::start_with_stdout(args, Stdio::null(), Stdio::piped());
    let (code, _, stderr) = running.exit_with_stderr();
    let mut stdout = Vec::new();
    running
        .child
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut stdout)
        .unwrap();
    assert!(stdout.is_empty(), "unexpected stdout: {stdout:?}");
    (code, stderr)
}

/// Waits for the first status line (the first line that starts with a date).
fn first_status_line(running: &mut Running) -> String {
    running.line("status line", |line| line.starts_with("20"))
}

#[test]
fn nmea_positive_cycle_needs_position() {
    let dir = TempDir::new("nmea-missing-position");
    let output = dir.file("out.bin");
    std::fs::write(&output, b"KEEP").unwrap();
    let (code, stderr) = run_to_end(&["str2str", "-n", "1000", "-out", &file_text(&output)]);
    assert_eq!(code, Some(2));
    assert!(stderr.contains("positive -n needs -p or -px"), "{stderr}");
    assert_eq!(std::fs::read(output).unwrap(), b"KEEP");
    assert!(!stderr.contains("stream server start"));
}

#[test]
fn nmea_usage_errors_and_help_before_output_open() {
    let dir = TempDir::new("nmea-usage");
    for (index, options) in [
        vec!["-n"],
        vec!["-n", "-1"],
        vec!["-n", "1.5"],
        vec!["-n", "2147483648"],
        vec!["-n", "99999999999999999999"],
        vec!["-p"],
        vec!["-px", "3.125", "4.25"],
        vec!["-p", "3.125", "NaN", "5.5"],
        vec!["-px", "inf", "0", "0"],
        vec!["-n", "1000", "-px", "1e308", "1e308", "1e308"],
    ]
    .into_iter()
    .enumerate()
    {
        let output = dir.file(&format!("out-{index}.bin"));
        std::fs::write(&output, b"KEEP").unwrap();
        let text = file_text(&output);
        let mut args = vec!["str2str", "-out", &text];
        args.extend(options);
        let (code, stderr) = run_to_end(&args);
        assert_eq!(code, Some(2), "{stderr}");
        assert!(!stderr.contains("3.125") && !stderr.contains("4.25"));
        assert!(!stderr.contains("stream server start"));
        assert_eq!(std::fs::read(&output).unwrap(), b"KEEP");
    }
    let (code, help) = run_to_end(&["str2str", "-h"]);
    assert_eq!(code, Some(0));
    for text in [
        "-n  msec",
        "0 disables",
        "ellipsoidal height (m)",
        "-px x y z",
        "Positive -n needs explicit -p or -px",
    ] {
        assert!(help.contains(text), "{text}");
    }
}

#[cfg(unix)]
#[test]
fn nmea_loss_summary_at_shutdown_stays_nonfatal() {
    // Read-only file input takes no control bytes. Observe completed request loss,
    // then require distinct final summary before the stop line.
    for (index, options) in [
        vec!["-n", "1000", "-p", "0", "0", "0"],
        vec!["-n", "0"],
        vec!["-px", "0", "0", "0"],
    ]
    .into_iter()
    .enumerate()
    {
        let dir = TempDir::new(&format!("nmea-final-{index}"));
        let input = dir.file("in.bin");
        let output = dir.file("out.bin");
        std::fs::write(&input, b"DATA").unwrap();
        let input_text = file_text(&input);
        let output_text = file_text(&output);
        let mut args = vec![
            "str2str",
            "-in",
            &input_text,
            "-out",
            &output_text,
            "-d",
            "20",
        ];
        args.extend(options);
        let mut running = Running::start(&args, Stdio::null());
        if index == 0 {
            running.line("completed request loss", |line| {
                line.starts_with("20") && line.contains("control bytes dropped:")
            });
        } else {
            first_status_line(&mut running);
        }
        wait_until("data complete", || file_length(&output) == 4);
        send_signal(&running, "TERM");
        let (code, lines) = running.exit();
        assert_eq!(code, Some(0), "{lines:?}");
        assert_eq!(lines.last().map(String::as_str), Some("stream server stop"));
        let summary = &lines[lines.len() - 2];
        if index == 0 {
            assert!(summary.starts_with("(0) "), "{lines:?}");
        }
        assert_eq!(
            summary.contains("control bytes dropped:"),
            index == 0,
            "{lines:?}"
        );
        assert_eq!(std::fs::read(&output).unwrap(), b"DATA");
    }
}

#[cfg(unix)]
#[test]
fn nmea_cli_caster_releases_data_after_gga() {
    use loopback::{TIMEOUT, accept_before, gga_fields, read_request, read_until};
    use std::net::TcpListener;
    let data = &include_bytes!("../../../testdata/raw/ubx_20080526.ubx")[..512];
    for (signal, position, mixed) in [
        ("INT", ["-p", "0", "0", "0"], false),
        ("TERM", ["-px", "6378137", "0", "0"], true),
    ] {
        let dir = TempDir::new(&format!("nmea-caster-{signal}"));
        let output = dir.file("out.bin");
        let command = dir.file("receiver.cmd");
        std::fs::write(&command, "!WAIT 300\nSTART\n@\nSTOP\n@\nPERIODIC # 1000\n").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let input = format!(
            "ntrip://127.0.0.1:{}/MOUNT",
            listener.local_addr().unwrap().port()
        );
        std::thread::scope(|scope| {
            let peer = scope.spawn(|| {
                let mut socket = accept_before(&listener);
                assert!(read_request(&mut socket).starts_with(b"GET /MOUNT HTTP/1.0\r\n"));
                socket.set_write_timeout(Some(TIMEOUT)).unwrap();
                socket.write_all(b"ICY 200 OK\r\n").unwrap();
                if mixed {
                    assert_eq!(read_until(&mut socket, b"\r\n", 1024), b"START\r\n");
                    assert_eq!(read_until(&mut socket, b"\r\n", 1024), b"PERIODIC\r\n");
                }
                let fields = gga_fields(&read_until(&mut socket, b"\r\n", 1024));
                assert_eq!(&fields[2..6], &["0000.0000000", "N", "00000.0000000", "E"]);
                socket.write_all(data).unwrap();
                if mixed {
                    let start = Instant::now();
                    loop {
                        assert!(start.elapsed() < TIMEOUT, "stop command deadline");
                        let line = read_until(&mut socket, b"\r\n", 1024);
                        if line == b"STOP\r\n" {
                            break;
                        }
                        if line != b"PERIODIC\r\n" {
                            gga_fields(&line);
                        }
                    }
                }
            });
            let output_text = file_text(&output);
            let mut args = vec![
                "str2str",
                "-in",
                &input,
                "-out",
                &output_text,
                "-n",
                "1000",
                "-d",
                "60000",
            ];
            args.extend(position);
            let command_text = command.to_str().unwrap();
            if mixed {
                args.extend(["-c", command_text]);
            }
            let mut running = Running::start(&args, Stdio::null());
            running.line("server start", |line| line == "stream server start");
            first_status_line(&mut running);
            wait_until("GGA-gated correction bytes", || {
                file_length(&output) == data.len() as u64
            });
            let stop = Instant::now();
            send_signal(&running, signal);
            let (code, lines) = running.exit();
            assert_eq!(code, Some(0), "{lines:?}");
            assert!(stop.elapsed() < Duration::from_secs(2), "fast stop");
            assert_eq!(lines.last().map(String::as_str), Some("stream server stop"));
            assert_eq!(std::fs::read(&output).unwrap(), data);
            peer.join().unwrap();
        });
    }
}

#[test]
fn file_input_to_two_files() {
    let dir = TempDir::new("two_files");
    let bytes = made_up_bytes(1 << 20);
    std::fs::write(dir.file("in.bin"), &bytes).unwrap();
    let (out1, out2) = (dir.file("o1.bin"), dir.file("o2.bin"));
    let mut running = start_str2str(&[
        "-in",
        &file_text(&dir.file("in.bin")),
        "-out",
        &file_text(&out1),
        "-out",
        &file_text(&out2),
        "-d",
        "100",
    ]);
    running.line("start line", |line| line == "stream server start");
    let length = bytes.len() as u64;
    wait_until("both outputs have the input length", || {
        file_length(&out1) == length && file_length(&out2) == length
    });
    assert_eq!(std::fs::read(&out1).unwrap(), bytes);
    assert_eq!(std::fs::read(&out2).unwrap(), bytes);
}

#[cfg(unix)]
#[test]
fn interrupt_and_terminate_stop_the_server() {
    for signal in ["INT", "TERM"] {
        let dir = TempDir::new(&format!("signal_{signal}"));
        let bytes = made_up_bytes(1000);
        std::fs::write(dir.file("in.bin"), &bytes).unwrap();
        let output = dir.file("o.bin");
        let mut running = start_str2str(&[
            "-in",
            &file_text(&dir.file("in.bin")),
            "-out",
            &file_text(&output),
            "-d",
            "100",
        ]);
        // The program clears its stop flag before the first status line.
        first_status_line(&mut running);
        wait_until("the output has the input length", || {
            file_length(&output) == 1000
        });
        send_signal(&running, signal);
        let (code, lines) = running.exit();
        assert_eq!(code, Some(0), "{signal}: {lines:?}");
        assert_eq!(
            lines.last().map(String::as_str),
            Some("stream server stop"),
            "{signal}"
        );
        assert_eq!(std::fs::read(&output).unwrap(), bytes);
    }
}

#[cfg(unix)]
#[test]
fn hangup_does_not_stop_the_server() {
    let dir = TempDir::new("hangup");
    std::fs::write(dir.file("in.bin"), made_up_bytes(1000)).unwrap();
    let mut running = start_str2str(&[
        "-in",
        &file_text(&dir.file("in.bin")),
        "-out",
        &file_text(&dir.file("o.bin")),
    ]);
    first_status_line(&mut running);
    send_signal(&running, "HUP");
    std::thread::sleep(Duration::from_secs(1));
    assert!(running.child.try_wait().unwrap().is_none());
}

#[test]
fn closed_standard_input_does_not_stop_the_server() {
    let dir = TempDir::new("closed_stdin");
    std::fs::write(dir.file("in.bin"), made_up_bytes(1000)).unwrap();
    let args = [
        "str2str",
        "-in",
        &file_text(&dir.file("in.bin")),
        "-out",
        &file_text(&dir.file("o.bin")),
    ];
    let mut running = Running::start(&args, Stdio::null());
    std::thread::sleep(Duration::from_secs(1));
    assert!(running.child.try_wait().unwrap().is_none());
}

#[test]
fn no_input_reads_standard_input() {
    let dir = TempDir::new("stdin_input");
    let output = dir.file("s.bin");
    let mut running = start_str2str(&["-out", &file_text(&output)]);
    let mut stdin = running.child.stdin.take().unwrap();
    // A line `q` in the data is data.
    stdin.write_all(b"q\n0123456789").unwrap();
    drop(stdin);
    wait_until("the 12 bytes are in the output", || {
        file_length(&output) == 12
    });
    assert_eq!(std::fs::read(&output).unwrap(), b"q\n0123456789");
    assert!(running.child.try_wait().unwrap().is_none());
}

#[test]
fn version_text_and_exit_codes() {
    let version = format!("rtklib2 {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(run_to_end(&["--version"]), (Some(0), version.clone()));
    assert_eq!(run_to_end(&["str2str", "--version"]), (Some(0), version));
    let (code, stderr) = run_to_end(&["str2str", "-zz"]);
    assert_eq!(code, Some(2));
    assert!(stderr.contains("-zz"), "{stderr}");
    assert_eq!(run_to_end(&[]).0, Some(2));
    let (code, stderr) = run_to_end(&["xx"]);
    assert_eq!(code, Some(2));
    assert!(stderr.contains("unknown command: xx"), "{stderr}");
    let (code, stderr) = run_to_end(&["str2str", "-h"]);
    assert_eq!(code, Some(0));
    assert!(
        stderr.starts_with("\n usage: rtklib2 str2str [-in stream]"),
        "{stderr}"
    );
}

#[test]
fn tcp_client_help_requires_a_port() {
    let (code, stderr) = run_to_end(&["str2str", "-h"]);
    assert_eq!(code, Some(0));
    assert!(stderr.starts_with("\n usage: rtklib2 str2str [-in stream]"));
    let rows: Vec<_> = stderr
        .lines()
        .filter(|line| line.trim_start().starts_with("tcp client"))
        .collect();
    assert_eq!(rows, ["    tcp client   : tcpcli://addr:port"]);
    assert!(!stderr.contains("tcpcli://addr[:port]"));
    assert!(stderr.contains(concat!(
        "    tcp server   : tcpsvr://:port\n",
        "    tcp client   : tcpcli://addr:port\n",
        "    ntrip client : ntrip://[user[:passwd]@]addr[:port][/mntpnt]\n",
    )));
}

#[test]
fn tcp_client_missing_and_empty_ports_are_option_errors() {
    for flag in ["-in", "-out"] {
        for text in ["tcpcli://127.0.0.1", "tcpcli://127.0.0.1:"] {
            let (code, stderr) = run_to_end(&["str2str", flag, text]);
            assert_eq!(code, Some(2), "{flag} {text}");
            assert_eq!(
                stderr,
                format!("{flag}: port is not a number from 1 to 65535\n"),
                "{flag} {text}"
            );
            assert!(!stderr.contains("stream server start"));
        }
    }
}

#[test]
fn relay_back_that_names_no_output_is_an_option_error() {
    let dir = TempDir::new("relay_back");
    let (code, stderr) = run_to_end(&[
        "str2str",
        "-in",
        &file_text(&dir.file("in.bin")),
        "-out",
        &file_text(&dir.file("o.bin")),
        "-b",
        "3",
    ]);
    assert_eq!(code, Some(2));
    assert!(stderr.contains("relay back names no output: 3"), "{stderr}");
    assert!(!stderr.contains("stream server start"), "{stderr}");
}

#[test]
fn missing_input_file_is_a_start_error() {
    let dir = TempDir::new("missing_input");
    let (code, stderr) = run_to_end(&[
        "str2str",
        "-in",
        &file_text(&dir.file("missing.bin")),
        "-out",
        &file_text(&dir.file("o.bin")),
    ]);
    assert_eq!(code, Some(1));
    let lines: Vec<&str> = stderr.lines().collect();
    let position = |predicate: &dyn Fn(&str) -> bool| lines.iter().position(|l| predicate(l));
    let start = position(&|line| line == "stream server start").expect(&stderr);
    let error = position(&|line| line == "stream server start error").expect(&stderr);
    let detail = position(&|line| line.contains("open error")).expect(&stderr);
    assert!(start < error && error < detail, "{stderr}");
}

/// Known difference KD-SV1 of `rtklib2_stream::server`: an output that names the
/// input file by another text is a start error before any open, so the input keeps
/// its bytes; RTKLIB-EX empties it. The first two lines and the exit code are those
/// of RTKLIB-EX. The third line, the message of the stream, is printed by this
/// program after the start error; RTKLIB-EX prints no message of the stream.
#[test]
fn output_naming_the_input_file_is_a_start_error() {
    let dir = TempDir::new("output_is_input");
    let data = made_up_bytes(1000);
    std::fs::write(dir.file("in.bin"), &data).unwrap();
    let dotted = dir.0.join(".").join("in.bin");
    let (code, stderr) = run_to_end(&[
        "str2str",
        "-in",
        &file_text(&dir.file("in.bin")),
        "-out",
        &file_text(&dotted),
    ]);
    assert_eq!(code, Some(1));
    let lines: Vec<&str> = stderr.lines().collect();
    let expected = [
        "stream server start",
        "stream server start error",
        "output path error: output 1 is the input path",
    ];
    let at = |text: &str| lines.iter().position(|line| *line == text).expect(&stderr);
    assert!(at(expected[0]) < at(expected[1]) && at(expected[1]) < at(expected[2]));
    assert_eq!(std::fs::read(dir.file("in.bin")).unwrap(), data);
}

/// GPS time minus UTC in seconds since 2017-01-01: the last entry of the leap second
/// table of RTKLIB-EX (-18 for UTC minus GPS time).
const GPS_MINUS_UTC: i64 = 18;

/// Whole seconds of the system clock since 1970-01-01 00:00:00 UTC.
fn unix_seconds_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

/// Seconds since 1970-01-01 of a text `yyyy/mm/dd hh:mm:ss`, with no leap seconds
/// (the days come from the civil calendar rule of the proleptic Gregorian calendar).
fn seconds_of_text(text: &str) -> i64 {
    let number = |range: std::ops::Range<usize>| text[range].parse::<i64>().unwrap();
    let (year, month, day) = (number(0..4), number(5..7), number(8..10));
    let (hour, minute, second) = (number(11..13), number(14..16), number(17..19));
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    days * 86_400 + hour * 3600 + minute * 60 + second
}

#[test]
fn first_status_line_shows_gps_time() {
    let dir = TempDir::new("gps_time");
    std::fs::write(dir.file("in.bin"), made_up_bytes(1000)).unwrap();
    let before = unix_seconds_now();
    let mut running = start_str2str(&[
        "-in",
        &file_text(&dir.file("in.bin")),
        "-out",
        &file_text(&dir.file("o.bin")),
    ]);
    let line = first_status_line(&mut running);
    let after = unix_seconds_now();
    drop(running);
    let shown = seconds_of_text(&line);
    // One second of slack on each side for the cut of the fraction.
    let (low, high) = (before + GPS_MINUS_UTC - 1, after + GPS_MINUS_UTC + 1);
    assert!(
        (low..=high).contains(&shown),
        "{line}: {shown} not in {low}..={high}"
    );
}

#[cfg(unix)]
#[test]
fn argument_that_is_not_utf8_text_is_an_option_error() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let dir = TempDir::new("not_utf8");
    let mut input = file_text(&dir.file("in")).into_bytes();
    input.extend_from_slice(b"\xff.bin");
    let args = [
        OsString::from("str2str"),
        OsString::from("-in"),
        OsString::from_vec(input),
        OsString::from("-out"),
        OsString::from(file_text(&dir.file("o.bin"))),
    ];
    let (code, lines) = Running::start(&args, Stdio::null()).exit();
    assert_eq!(code, Some(2), "{lines:?}");
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("argument is not UTF-8 text: ")),
        "{lines:?}"
    );
}

/// The public log of `testdata/stream` with its made-up time tag file
/// (`testdata/reference/commands.txt`, section 21).
fn replay_log() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/stream/ubx_20080526.ubx")
}

// A replay sets the clock to the start time of the header of its time tag file,
// 2008/05/26 05:59:24.599 GPST, and RTKLIB-EX names an output file by that clock at
// its open (run f2 of section 21 opens `swap_055924.ubx`). The status line shows the
// same clock (run f2 shows "2008/05/26 05:59:25" at the start). Its time of day
// depends on whether the first read came before it, so only the date is checked.
#[test]
fn replay_with_time_tag_to_keyword_file() {
    let dir = TempDir::new("replay");
    let log = std::fs::read(replay_log()).unwrap();
    let input = format!("{}::T::x100", file_text(&replay_log()));
    let output = file_text(&dir.file("o_%Y%m%d%h%M.ubx"));
    let mut running = start_str2str(&["-in", &input, "-out", &output, "-d", "100"]);
    let line = first_status_line(&mut running);
    assert!(line.starts_with("2008/05/26 "), "{line}");
    let out = dir.file("o_200805260559.ubx");
    wait_until("the output has the log", || {
        file_length(&out) == log.len() as u64
    });
    assert!(std::fs::read(&out).unwrap() == log, "bytes of the output");
    let names: Vec<String> = std::fs::read_dir(&dir.0)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, ["o_200805260559.ubx"]);
}

fn udp_peer() -> std::net::UdpSocket {
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    socket.set_read_timeout(Some(DEADLINE)).unwrap();
    socket
}

/// IPv4 UDP payload ceiling, RFC 8085 section 1.
const MAX_IPV4_UDP_PAYLOAD: usize = 65_507;
/// Default stream block of RTKLIB-EX and of this program.
const DEFAULT_UDP_BLOCK_SIZE: usize = 32_768;

fn udp_payload(length: usize) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/raw/ubx_20080526.ubx"))
        .unwrap()[..length]
        .to_vec()
}

#[cfg(unix)]
fn udp_stop(running: &mut Running) {
    send_signal(running, "INT");
    let (code, lines) = running.exit();
    assert_eq!(code, Some(0), "{lines:?}");
    assert_eq!(lines.last().map(String::as_str), Some("stream server stop"));
}

#[test]
fn udp_help_and_wrong_direction_errors() {
    let (code, help) = run_to_end(&["str2str", "-h"]);
    assert_eq!(code, Some(0));
    assert!(help.contains("udpsvr://[addr]:port (only in)"));
    assert!(help.contains("numeric IPv4"));
    assert!(help.contains("127.0.0.1"));
    assert!(help.contains("udpcli://addr:port (only out)"));
    assert!(help.contains("ntrip client"));
    for (flag, text, error) in [
        (
            "-in",
            "udpcli://127.0.0.1:9",
            "stream udpcli cannot be used as input",
        ),
        (
            "-out",
            "udpsvr://127.0.0.1:9",
            "stream udpsvr cannot be used as output",
        ),
    ] {
        let (code, stderr) = run_to_end(&["str2str", flag, text]);
        assert_eq!(code, Some(2));
        assert!(stderr.contains(error), "{stderr}");
        assert!(!stderr.contains("stream server start"));
    }
}

// RFC 768 / native UDP interface: public log slices keep exact bytes.
#[test]
fn udp_input_to_file_runs_and_stops() {
    let dir = TempDir::new("udp_input");
    let reservation = udp_peer();
    let port = reservation.local_addr().unwrap().port();
    drop(reservation);
    let out = dir.file("out.bin");
    let input = format!("udpsvr://127.0.0.1:{port}");
    let mut running = start_str2str(&[
        "-in",
        &input,
        "-out",
        &file_text(&out),
        "-s",
        "1000",
        "-d",
        "100",
    ]);
    running.line("start", |line| line == "stream server start");
    first_status_line(&mut running);
    let socket = udp_peer();
    let data = udp_payload(4096);
    let mut length = 0;
    for packet in data.chunks(512) {
        socket
            .send_to(packet, (std::net::Ipv4Addr::LOCALHOST, port))
            .unwrap();
        length += packet.len();
        wait_until("UDP bytes in file", || file_length(&out) == length as u64);
    }
    let line = running.line("UDP positive status", |line| {
        line.contains(&format!("{} B", data.len()))
    });
    assert!(line.contains("[CC---]"), "{line}");
    #[cfg(unix)]
    udp_stop(&mut running);
    assert_eq!(std::fs::read(out).unwrap(), data);
}

#[test]
fn udp_file_to_native_peer_runs_and_stops() {
    let dir = TempDir::new("udp_output");
    let input = dir.file("in.bin");
    let data = udp_payload(DEFAULT_UDP_BLOCK_SIZE);
    assert_eq!(data.len(), DEFAULT_UDP_BLOCK_SIZE);
    std::fs::write(&input, &data).unwrap();
    let socket = udp_peer();
    let output = format!("udpcli://127.0.0.1:{}", socket.local_addr().unwrap().port());
    let mut running = start_str2str(&[
        "-in",
        &file_text(&input),
        "-out",
        &output,
        "-s",
        "1000",
        "-d",
        "100",
    ]);
    running.line("start", |line| line == "stream server start");
    first_status_line(&mut running);
    let mut buffer = vec![0; MAX_IPV4_UDP_PAYLOAD];
    let mut lengths = [0; 2];
    for count in &mut lengths {
        *count = socket.recv_from(&mut buffer).unwrap().0;
        if *count != 0 {
            assert_eq!(&buffer[..*count], data);
        }
    }
    lengths.sort_unstable();
    assert_eq!(lengths, [0, data.len()]);
    let line = running.line("UDP positive status", |line| {
        line.contains(&format!("{} B", data.len()))
    });
    assert!(line.contains("[CC---]"), "{line}");
    #[cfg(unix)]
    udp_stop(&mut running);
    socket.set_nonblocking(true).unwrap();
    assert_eq!(
        socket.recv_from(&mut buffer).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn udp_occupied_input_is_a_start_error() {
    let dir = TempDir::new("udp_occupied");
    let occupied = udp_peer();
    let input = format!(
        "udpsvr://127.0.0.1:{}",
        occupied.local_addr().unwrap().port()
    );
    let output = dir.file("out.bin");
    let (code, stderr) = run_to_end(&["str2str", "-in", &input, "-out", &file_text(&output)]);
    assert_eq!(code, Some(1));
    assert!(stderr.contains("stream server start error"), "{stderr}");
    assert!(stderr.contains("open error"), "{stderr}");
    assert!(!output.exists());
}

#[path = "../../rtklib2-stream/tests/loopback/mod.rs"]
mod loopback;

#[test]
fn command_startup_errors_leave_existing_output_untouched() {
    let dir = TempDir::new("command_errors");
    let output = dir.file("out.bin");
    std::fs::write(&output, b"KEEP").unwrap();
    for (name, bytes) in [
        ("missing", None),
        ("syntax", Some(&b"PUBLIC\n!UNKNOWN private_body"[..])),
        ("utf8", Some(&b"\xff"[..])),
    ] {
        let command = dir.file(name);
        if let Some(bytes) = bytes {
            std::fs::write(&command, bytes).unwrap();
        }
        let (code, error) = run_to_end(&[
            "str2str",
            "-in",
            "file://missing-input",
            "-out",
            &file_text(&output),
            "-c1",
            command.to_str().unwrap(),
        ]);
        assert_eq!(code, Some(1), "{error}");
        assert!(error.contains(command.to_str().unwrap()));
        assert!(!error.contains("private_body"));
        assert!(!error.contains("stream server start"));
        assert_eq!(std::fs::read(&output).unwrap(), b"KEEP");
    }
    let (code, error) = run_to_end(&["str2str", "-c4", "file"]);
    assert_eq!(code, Some(2));
    assert!(error.contains("absent output 4"));
    assert_eq!(run_to_end(&["str2str", "-c"]).0, Some(2));
}

#[test]
fn command_help_describes_supported_file_sections() {
    let (code, help) = run_to_end(&["str2str", "-h"]);
    assert_eq!(code, Some(0));
    for text in [
        "-c  file",
        "-c1 file",
        "-c2, -c3, -c4",
        "command file cheat sheet",
        "!WAIT",
        "!BRATE",
        "!HEX",
        "stop section reread",
        "!UBX, !STQ and !NVS unsupported",
    ] {
        assert!(help.contains(text), "{text}");
    }
}

#[cfg(unix)]
#[test]
fn command_stop_on_signals_to_tcp_output() {
    use std::io::Read;
    for signal in ["INT", "TERM"] {
        let dir = TempDir::new(&format!("command_signal_{signal}"));
        let payload = include_bytes!("../../../testdata/stream/commands/relay_payload.bin");
        std::fs::write(dir.file("in.bin"), payload).unwrap();
        std::fs::write(dir.file("commands.cmd"), b"# command check\n@\nSTOP\n@\n").unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let peer_path = format!(
            "tcpcli://127.0.0.1:{}",
            listener.local_addr().unwrap().port()
        );
        let output = dir.file("out.bin");
        let mut running = start_str2str(&[
            "-in",
            &file_text(&dir.file("in.bin")),
            "-out",
            &file_text(&output),
            "-out",
            &peer_path,
            "-c2",
            dir.file("commands.cmd").to_str().unwrap(),
            "-d",
            "20",
        ]);
        first_status_line(&mut running);
        let mut peer = loopback::accept_before(&listener);
        peer.set_read_timeout(Some(DEADLINE)).unwrap();
        let mut got = vec![0; payload.len()];
        peer.read_exact(&mut got).unwrap();
        assert_eq!(got, payload);
        wait_until("file payload", || {
            file_length(&output) == payload.len() as u64
        });
        let before = Instant::now();
        send_signal(&running, signal);
        let mut stop = Vec::new();
        peer.read_to_end(&mut stop).unwrap();
        let (code, lines) = running.exit();
        assert!(
            before.elapsed() < Duration::from_secs(2),
            "{signal}: stop exceeds 2 s"
        );
        assert_eq!(stop, b"STOP\r\n");
        assert_eq!(code, Some(0), "{lines:?}");
        assert_eq!(lines.last().map(String::as_str), Some("stream server stop"));
        assert_eq!(std::fs::read(output).unwrap(), payload);
    }
}

#[cfg(unix)]
#[test]
fn input_command_stop_on_signals() {
    use std::io::Read;
    for signal in ["INT", "TERM"] {
        let dir = TempDir::new(&format!("input_command_{signal}"));
        std::fs::write(dir.file("commands.cmd"), b"START\n@\nSTOP\n@").unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let input = format!(
            "tcpcli://127.0.0.1:{}",
            listener.local_addr().unwrap().port()
        );
        let output = dir.file("out.bin");
        let mut running = start_str2str(&[
            "-in",
            &input,
            "-out",
            &file_text(&output),
            "-c",
            dir.file("commands.cmd").to_str().unwrap(),
            "-d",
            "20",
        ]);
        first_status_line(&mut running);
        let mut peer = loopback::accept_before(&listener);
        peer.set_read_timeout(Some(DEADLINE)).unwrap();
        let mut start = [0; 7];
        peer.read_exact(&mut start).unwrap();
        assert_eq!(&start, b"START\r\n");
        peer.write_all(b"DATA").unwrap();
        wait_until("file data", || file_length(&output) == 4);
        let before = Instant::now();
        send_signal(&running, signal);
        let mut stop = Vec::new();
        peer.read_to_end(&mut stop).unwrap();
        let (code, lines) = running.exit();
        assert!(before.elapsed() < Duration::from_secs(2), "{signal}");
        assert_eq!(stop, b"STOP\r\n");
        assert_eq!(code, Some(0), "{lines:?}");
        assert_eq!(lines.last().map(String::as_str), Some("stream server stop"));
        assert_eq!(std::fs::read(output).unwrap(), b"DATA");
    }
}

#[cfg(unix)]
#[test]
fn command_file_reload_before_signal_stop() {
    use std::io::Read;
    let dir = TempDir::new("command_reload");
    std::fs::write(dir.file("in.bin"), b"DATA").unwrap();
    let commands = dir.file("commands.cmd");
    std::fs::write(&commands, b"START\n@\nOLD\n@\n!HEX 07 # 60000\n").unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let output = format!(
        "tcpcli://127.0.0.1:{}",
        listener.local_addr().unwrap().port()
    );
    let mut running = start_str2str(&[
        "-in",
        &file_text(&dir.file("in.bin")),
        "-out",
        &output,
        "-c1",
        commands.to_str().unwrap(),
        "-d",
        "20",
    ]);
    first_status_line(&mut running);
    let mut peer = loopback::accept_before(&listener);
    peer.set_read_timeout(Some(DEADLINE)).unwrap();
    let mut prefix = [0; 12];
    peer.read_exact(&mut prefix).unwrap();
    assert_eq!(&prefix, b"START\r\nDATA\x07");
    std::fs::write(&commands, b"NEVER\n@\nNEW\n@\n!HEX ff\n").unwrap();
    send_signal(&running, "TERM");
    let mut got = Vec::new();
    peer.read_to_end(&mut got).unwrap();
    let (code, lines) = running.exit();
    assert_eq!(got, b"NEW\r\n");
    assert_eq!(code, Some(0), "{lines:?}");
}

#[cfg(unix)]
#[test]
fn command_file_reload_failure_still_stops() {
    use std::io::Read;
    for mode in ["missing", "malformed", "utf8"] {
        let dir = TempDir::new(&format!("command_reload_{mode}"));
        std::fs::write(dir.file("in.bin"), b"DATA").unwrap();
        let bad = dir.file("bad.cmd");
        std::fs::write(&bad, b"#\n@\nOLD\n@").unwrap();
        std::fs::write(dir.file("good.cmd"), b"#\n@\nGOOD\n@").unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let peer_path = format!(
            "tcpcli://127.0.0.1:{}",
            listener.local_addr().unwrap().port()
        );
        let output = dir.file("out.bin");
        let mut running = start_str2str(&[
            "-in",
            &file_text(&dir.file("in.bin")),
            "-out",
            &file_text(&output),
            "-out",
            &peer_path,
            "-c1",
            bad.to_str().unwrap(),
            "-c2",
            dir.file("good.cmd").to_str().unwrap(),
            "-d",
            "20",
        ]);
        first_status_line(&mut running);
        let mut peer = loopback::accept_before(&listener);
        peer.set_read_timeout(Some(DEADLINE)).unwrap();
        let mut data = [0; 4];
        peer.read_exact(&mut data).unwrap();
        match mode {
            "missing" => std::fs::remove_file(&bad).unwrap(),
            "malformed" => std::fs::write(&bad, b"#\n@\nVALID\n!UNKNOWN secret_body\n@").unwrap(),
            _ => std::fs::write(&bad, b"\xff").unwrap(),
        }
        send_signal(&running, "TERM");
        let mut stop = Vec::new();
        peer.read_to_end(&mut stop).unwrap();
        let (code, lines) = running.exit();
        assert_eq!(stop, b"GOOD\r\n");
        assert_eq!(code, Some(1), "{lines:?}");
        let errors = lines.join("\n");
        assert!(errors.contains(bad.to_str().unwrap()));
        assert!(!errors.contains("secret_body"));
        assert_eq!(lines.last().map(String::as_str), Some("stream server stop"));
        assert_eq!(std::fs::read(output).unwrap(), b"DATA");
    }
}

#[cfg(unix)]
#[test]
fn command_cli_matches_c_artifacts() {
    for (name, commands, expected) in [
        (
            "text",
            "oem4_raw_1hz.cmd",
            &include_bytes!("../../../testdata/reference/str2str_commands_text.bin")[..],
        ),
        (
            "hex",
            "lifecycle_hex.cmd",
            &include_bytes!("../../../testdata/reference/str2str_commands_hex.bin")[..],
        ),
    ] {
        let dir = TempDir::new(&format!("command_c_{name}"));
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/stream/commands");
        let output = dir.file("out.bin");
        let mut running = start_str2str(&[
            "-in",
            &file_text(&root.join("relay_payload.bin")),
            "-out",
            &file_text(&output),
            "-c1",
            root.join(commands).to_str().unwrap(),
            "-d",
            "20",
        ]);
        first_status_line(&mut running);
        wait_until("complete payload", || {
            std::fs::read(&output).is_ok_and(|bytes| {
                bytes.windows(16).any(|window| {
                    window == include_bytes!("../../../testdata/stream/commands/relay_payload.bin")
                })
            })
        });
        send_signal(&running, "TERM");
        let (code, lines) = running.exit();
        assert_eq!(std::fs::read(output).unwrap(), expected, "{name}");
        assert_eq!(code, Some(0), "{lines:?}");
    }
}

#[test]
fn ntrips_help_direction_and_credentials() {
    let (code, help) = run_to_end(&["str2str", "-h"]);
    assert_eq!(code, Some(0));
    for expected in [
        "ntrip client/source",
        "ntrips://:pw@caster[:port]/mountpoint[:STR]",
        "port 80",
        "plain text",
        "no TLS",
    ] {
        assert!(help.contains(expected), "missing source help");
    }
    let (code, error) = run_to_end(&["str2str", "-in", "ntrips://:pw@127.0.0.1:1234/MOUNT"]);
    assert_ne!(code, Some(0));
    assert!(error.contains("ntrips") && error.contains("input"));
    let secret = ["hid", "den"].concat();
    for (url, proxy) in [
        (
            format!("ntrips://:{secret}\r@127.0.0.1:1234/MOUNT"),
            String::new(),
        ),
        (
            "ntrips://:pw@127.0.0.1:1234/MOUNT".into(),
            format!("127.0.0.1:1234/{secret}"),
        ),
        (
            "ntrips://:pw@127.0.0.1:1234/MOUNT".into(),
            format!("127.0.0.1:{secret}"),
        ),
    ] {
        let (code, error) = run_to_end(&["str2str", "-out", &url, "-x", &proxy]);
        assert_ne!(code, Some(0));
        assert!(!error.contains(&secret), "CLI credential leak");
        assert!(!error.contains('\r'), "CLI control leak");
    }
}

fn ntrips_cli_request(listener: &std::net::TcpListener) -> std::net::TcpStream {
    let mut peer = loopback::accept_before(listener);
    let request = loopback::read_request(&mut peer);
    assert_eq!(
        request,
        loopback::with_port_agent(include_bytes!(
            "../../../testdata/reference/str2str_ntrips_request_a.txt"
        ))
    );
    peer.set_read_timeout(Some(DEADLINE)).unwrap();
    peer
}

fn ntrips_cli_ready(running: &mut Running) {
    running.line("source ready", |line| {
        line.starts_with("20")
            && line
                .split_once('[')
                .is_some_and(|(_, states)| states.as_bytes().get(1) == Some(&b'C'))
    });
}

#[test]
fn ntrips_cli_upload_and_reconnect() {
    use std::io::Read;
    for signal in ["INT", "TERM"] {
        let dir = TempDir::new(&format!("source-cli-{signal}"));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "ntrips://user:pw@127.0.0.1:{}/MOUNT:RTCM3",
            listener.local_addr().unwrap().port()
        );
        let direct = dir.file("direct.bin");
        let mut running = start_str2str(&[
            "-out",
            &url,
            "-out",
            &file_text(&direct),
            "-s",
            "1000",
            "-r",
            "1000",
            "-d",
            "20",
        ]);
        first_status_line(&mut running);
        let mut first = ntrips_cli_request(&listener);
        first.write_all(b"OK\r\n").unwrap();
        ntrips_cli_ready(&mut running);
        let data = &include_bytes!("../../../testdata/raw/ubx_20080526.ubx")[..4096];
        let (a, b) = data.split_at(2048);
        assert_ne!(a, b);
        running.child.stdin.as_mut().unwrap().write_all(a).unwrap();
        let mut received = vec![0; a.len()];
        first.read_exact(&mut received).unwrap();
        assert_eq!(received, a);
        wait_until("source direct first block", || {
            file_length(&direct) == a.len() as u64
        });
        drop(first);
        let mut refused = ntrips_cli_request(&listener);
        refused.write_all(b"ERROR - Bad Password\r\n").unwrap();
        running.line("source refusal visible", |line| {
            line.contains("ERROR - Bad Password")
                && line
                    .split_once('[')
                    .is_some_and(|(_, states)| states.as_bytes().get(1) == Some(&b'E'))
        });
        drop(refused);
        let mut second = ntrips_cli_request(&listener);
        second.write_all(b"OK\r\n").unwrap();
        ntrips_cli_ready(&mut running);
        running.child.stdin.as_mut().unwrap().write_all(b).unwrap();
        second.read_exact(&mut received).unwrap();
        assert_eq!(received, b);
        wait_until("source direct full payload", || {
            file_length(&direct) == data.len() as u64
        });
        #[cfg(unix)]
        {
            send_signal(&running, signal);
            let (code, lines) = running.exit();
            assert_eq!(
                code,
                Some(0),
                "recoverable source failure became exit error"
            );
            assert_eq!(lines.last().map(String::as_str), Some("stream server stop"));
            assert!(
                !lines
                    .iter()
                    .any(|line| line.contains("SOURCE pw") || line.contains("user:pw")),
                "CLI wire credential leak"
            );
        }
        drop(running);
        assert_eq!(std::fs::read(direct).unwrap(), data);
    }
}

#[test]
fn ntripc_help_direction_bind_error_and_credentials() {
    let (code, help) = run_to_end(&["str2str", "-h"]);
    assert_eq!(code, Some(0));
    for expected in [
        "ntrip client/source/caster",
        "ntripc://[user:passwd@][addr][:port]/mountpoint[:srctbl]",
        "output only",
        "Default caster port 2101",
        "numeric IPv4",
        "all IPv4 interfaces",
        "127.0.0.1 for local only",
        "no TLS",
    ] {
        assert!(help.contains(expected), "missing caster help");
    }
    let (code, error) = run_to_end(&["str2str", "-in", "ntripc://user:pw@127.0.0.1:1234/MOUNT"]);
    assert_eq!(code, Some(2));
    assert!(error.contains("ntripc") && error.contains("input"));
    let reservation = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = reservation.local_addr().unwrap();
    let secret = ["hid", "den"].concat();
    let token = rtklib2_formats::ntrip::base64_encode(format!("user:{secret}").as_bytes());
    for suffix in [format!("/MOUNT:{secret}"), format!("/MOUNT:{secret}\r\n")] {
        let url = format!("ntripc://user:{secret}@{address}{suffix}");
        let (code, error) = run_to_end(&["str2str", "-out", &url]);
        assert_eq!(code, Some(1));
        for value in [&secret, &token] {
            assert!(!error.contains(value), "CLI credential leak");
        }
        assert!(!error.contains('\r'), "CLI control leak");
    }
}

fn ntripc_cli_start(
    direct: &Path,
    returned: &Path,
    conversion: bool,
) -> (Running, std::net::SocketAddr) {
    let mut started = None;
    for _ in 0..10 {
        let reservation = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = reservation.local_addr().unwrap();
        let suffix = if conversion { "#rtcm3" } else { "" };
        let url = format!("ntripc://user:pw@{address}/MOUNT:RTCM3{suffix}");
        let direct_text = format!("{}{suffix}", file_text(direct));
        let input = if conversion { "#ubx" } else { "" };
        drop(reservation);
        let mut running = start_str2str(&[
            "-in",
            input,
            "-log",
            returned.to_str().unwrap(),
            "-out",
            &url,
            "-out",
            &direct_text,
            "-s",
            "1000",
            "-r",
            "1000",
            "-d",
            "20",
        ]);
        let line = running.line("caster start", |line| {
            line.starts_with("20") || line.contains("caster bind failed")
        });
        if line.contains("caster bind failed") {
            assert_eq!(running.exit().0, Some(1));
            continue;
        }
        started = Some((running, address));
        break;
    }
    started.expect("caster bind collisions")
}

// The answers of the caster, the fan-out to clients, the ignored `SIGHUP`, the stop
// on `SIGINT` and `SIGTERM` and the last line `stream server stop` are those of
// RTKLIB-EX (source, read). The check that the status lines hold no credential is a
// rule of this crate.
#[test]
fn ntripc_cli_journey() {
    use std::io::Read;
    for signal in ["INT", "TERM"] {
        let dir = TempDir::new(&format!("caster-cli-{signal}"));
        let direct = dir.file("direct.bin");
        let returned = dir.file("return.log");
        let (mut running, address) = ntripc_cli_start(&direct, &returned, false);
        let request = include_bytes!("../../../testdata/reference/str2str_ntrip_request_a.txt");
        let connect = || {
            let mut peer = loopback::caster_client(address, request);
            assert_eq!(
                loopback::read_until(&mut peer, b"\r\n", 64),
                b"ICY 200 OK\r\n"
            );
            peer
        };
        let mut first = connect();
        let mut second = connect();
        ntrips_cli_ready(&mut running);
        let data = &include_bytes!("../../../testdata/raw/ubx_20080526.ubx")[..8192];
        let (a, b) = data.split_at(4096);
        assert_ne!(a, b);
        running.child.stdin.as_mut().unwrap().write_all(a).unwrap();
        for peer in [&mut first, &mut second] {
            let mut received = vec![0; a.len()];
            peer.read_exact(&mut received).unwrap();
            assert_eq!(received, a);
        }
        let mut refused =
            loopback::caster_client(address, b"GET /MOUNT HTTP/1.0\r\nUser-Agent: x\r\n\r\n");
        assert_eq!(
            loopback::read_until(&mut refused, b"\r\n", 128),
            b"HTTP/1.0 401 Unauthorized\r\n"
        );
        assert_eq!(refused.read(&mut [0; 1]).unwrap(), 0);
        let mut table =
            loopback::caster_client(address, b"GET / HTTP/1.0\r\nUser-Agent: x\r\n\r\n");
        let received = loopback::read_until(&mut table, b"ENDSOURCETABLE\r\n", 1024);
        assert!(received.starts_with(b"SOURCETABLE 200 OK\r\n"));
        assert!(received.ends_with(b"STR;MOUNT;RTCM3\r\nENDSOURCETABLE\r\n"));
        assert_eq!(table.read(&mut [0; 1]).unwrap(), 0);
        drop(second);
        let mut replacement = connect();
        running.child.stdin.as_mut().unwrap().write_all(b).unwrap();
        for peer in [&mut first, &mut replacement] {
            let mut received = vec![0; b.len()];
            peer.read_exact(&mut received).unwrap();
            assert_eq!(received, b);
        }
        first.write_all(b"SYNTHETIC\r\n").unwrap();
        wait_until("caster direct and return file", || {
            file_length(&direct) == data.len() as u64 && file_length(&returned) == 11
        });
        #[cfg(unix)]
        {
            send_signal(&running, "HUP");
            std::thread::sleep(Duration::from_secs(1));
            assert!(running.child.try_wait().unwrap().is_none());
            send_signal(&running, signal);
            let (code, lines) = running.exit();
            assert_eq!(code, Some(0));
            assert_eq!(lines.last().map(String::as_str), Some("stream server stop"));
            assert!(
                !lines
                    .iter()
                    .any(|line| line.contains("user:pw") || line.contains("dXNlcjpwdw==")),
                "CLI wire credential leak"
            );
        }
        drop(running);
        assert_eq!(std::fs::read(direct).unwrap(), data);
        assert_eq!(std::fs::read(returned).unwrap(), b"SYNTHETIC\r\n");
    }
}

// Exit code 2 for an invalid conversion setting is known difference KD-CL1 of
// `../src/str2str.rs` with KD-CV1 of `rtklib2_formats::rtcm3`: rule of rtklib2. An
// output whose text is the input file is refused with exit code 1 and the input keeps
// its bytes, as in RTKLIB-EX (source, read). The files stay as they were. The message
// `output path error` is printed by this program after the start error; RTKLIB-EX
// prints `stream server start` and `stream server start error`, and no message of the
// stream.
#[test]
fn conversion_cli_preflight_keeps_files_and_safe_errors() {
    let dir = TempDir::new("convert-preflight");
    let input = dir.file("in.ubx");
    let output = dir.file("out.rtcm3");
    std::fs::write(&input, b"input").unwrap();
    std::fs::write(&output, b"keep").unwrap();
    let input_text = format!("{}#ubx", file_text(&input));
    let output_text = format!("{}#rtcm3", file_text(&output));
    for options in [
        vec!["-msg", ""],
        vec!["-msg", "1004,"],
        vec!["-msg", "1005(inf)"],
        vec!["-msg", "1005(2147483.648)"],
        vec!["-msg", "1041"],
        vec!["-sta", "4096"],
        vec!["-sta", "secret"],
        vec!["-opt", "secret"],
        vec!["-a", "ANT,SER,1x"],
        vec!["-a", "ANT,SER,2147483648"],
        vec!["-o", "NaN", "0", "0"],
        vec!["-px", "inf", "0", "0"],
    ] {
        let mut args = vec!["str2str", "-in", &input_text];
        args.extend(options);
        args.extend(["-out", &output_text]);
        let (code, error) = run_to_end(&args);
        assert_eq!(code, Some(2), "conversion preflight exit");
        assert!(!error.contains("stream server start"));
        assert!(!error.contains("secret"));
        assert!(!error.contains("2147483648"));
        assert_eq!(std::fs::read(&output).unwrap(), b"keep");
        assert_eq!(std::fs::read(&input).unwrap(), b"input");
    }
    // Known difference KD-SV1 of `rtklib2_stream::server`: an output that names the
    // input file with a format suffix is refused at the start; RTKLIB-EX compares
    // the two texts, finds them different and empties the input file.
    let same = format!("{}#rtcm3", file_text(&input));
    let (code, error) = run_to_end(&["str2str", "-in", &input_text, "-out", &same]);
    assert_eq!(code, Some(1));
    assert!(error.contains("output path error"));
    assert_eq!(std::fs::read(&input).unwrap(), b"input");
    for (input, output) in [("#nov", "#rtcm3"), ("#ubx", "#ubx"), ("", "#rtcm3")] {
        assert_eq!(
            run_to_end(&["str2str", "-in", input, "-out", output]).0,
            Some(2)
        );
    }
    let (code, error) = run_to_end(&[
        "str2str",
        "-in",
        &input_text,
        "-out",
        &output_text,
        "-out",
        "a",
        "-out",
        "b",
        "-out",
        "c",
        "-out",
        "d",
    ]);
    assert_eq!(code, Some(2));
    assert!(error.contains("number of outputs"));
    assert_eq!(std::fs::read(&output).unwrap(), b"keep");
    let missing = format!("{}#ubx", file_text(&dir.file("missing.ubx")));
    assert_eq!(
        run_to_end(&["str2str", "-in", &missing, "-out", &output_text]).0,
        Some(1)
    );
    assert_eq!(std::fs::read(&output).unwrap(), b"keep");
}

// The converted bytes are the stored output of RTKLIB-EX for the same input; the
// counts of the final status line are the rule of this crate.
#[test]
fn conversion_cli_file_journey() {
    let source = include_bytes!("../../../testdata/raw/ubx_20080526.ubx");
    for (name, messages, station, expected) in [
        (
            "default",
            "1004,1019",
            "0",
            &include_bytes!("../../../testdata/reference/str2str_convert_ubx.rtcm3")[..],
        ),
        (
            "mixed",
            "1077,1004(10),1019",
            "611",
            &include_bytes!("../../../testdata/reference/str2str_convert_ubx_mixed.rtcm3")[..],
        ),
    ] {
        let dir = TempDir::new(&format!("convert-file-{name}"));
        std::fs::write(dir.file("in.ubx"), source).unwrap();
        let output = dir.file("out.rtcm3");
        let duplicate = dir.file("duplicate.rtcm3");
        let raw = dir.file("raw.ubx");
        let navigation = dir.file("nav.rtcm3");
        let mut running = start_str2str(&[
            "-in",
            "#nov",
            "-msg",
            messages,
            "-out",
            &format!("{}#rtcm3", file_text(&output)),
            "-out",
            &file_text(&raw),
            "-out",
            &format!("{}#rtcm3", file_text(&duplicate)),
            "-msg",
            "1019",
            "-out",
            &format!("{}#rtcm3", file_text(&navigation)),
            "-msg",
            "unused-invalid",
            "-sta",
            station,
            "-n",
            "0",
            "-p",
            "0",
            "0",
            "0",
            "-in",
            &format!("{}#ubx", file_text(&dir.file("in.ubx"))),
            "-d",
            "20",
        ]);
        first_status_line(&mut running);
        wait_until("all converted file outputs", || {
            file_length(&output) == expected.len() as u64
                && file_length(&duplicate) == expected.len() as u64
                && file_length(&raw) == source.len() as u64
                && file_length(&navigation) == 4824
        });
        assert_eq!(std::fs::read(&output).unwrap(), expected);
        assert_eq!(std::fs::read(&duplicate).unwrap(), expected);
        assert_eq!(std::fs::read(&raw).unwrap(), source);
        assert_eq!(
            std::fs::read(&navigation).unwrap(),
            include_bytes!("../../../testdata/reference/ubx_all_ephemerides_1019.rtcm3")
        );
        #[cfg(unix)]
        {
            send_signal(&running, if name == "default" { "INT" } else { "TERM" });
            let (code, lines) = running.exit();
            assert_eq!(code, Some(0), "{lines:?}");
            let final_status = &lines[lines.len() - 2];
            assert!(final_status.contains(&format!("generated {} bytes", expected.len())));
            assert!(final_status.contains(&format!("written {} dropped 0", expected.len())));
            assert!(final_status.contains("discarded 0"));
            assert!(final_status.contains("bad 0 frames 0 messages errors 0"));
        }
    }
}

#[test]
fn conversion_cli_rtcm_and_station_metadata() {
    let dir = TempDir::new("convert-metadata");
    std::fs::write(dir.file("in.rtcm3"), [0]).unwrap();
    let output = dir.file("station.rtcm3");
    let mut running = start_str2str(&[
        "-in",
        &format!("{}#rtcm3", file_text(&dir.file("in.rtcm3"))),
        "-msg",
        "1005(0.0001),1006(0.0001),1007(0.0001),1008(0.0001),1033(0.0001)",
        "-out",
        &format!("{}#rtcm3", file_text(&output)),
        "-sta",
        "1234",
        "-n",
        "0",
        "-px",
        "-3869297.51385",
        "3436571.33456",
        "3717369.3702",
        "-o",
        "1",
        "2",
        "3",
        "-a",
        ",ANTENNA DESCRIPTOR WITH 40 BYTES OF TEXT,,ANT-SN-0042,7,ignored",
        "-i",
        ",RECEIVER TYPE TEXT,,1.2.3,RX-SN-0007,ignored",
        "-d",
        "20",
    ]);
    let expected = include_bytes!("../../../testdata/rtcm/str2str_station_a.rtcm3");
    first_status_line(&mut running);
    wait_until("all metadata C bytes", || {
        file_length(&output) == expected.len() as u64
    });
    assert_eq!(std::fs::read(&output).unwrap(), expected);
    #[cfg(unix)]
    udp_stop(&mut running);
    drop(running);
    let source = include_bytes!("../../../testdata/rtcm/convert_navigation_replay.rtcm3");
    let expected =
        include_bytes!("../../../testdata/reference/str2str_convert_navigation_replay.rtcm3");
    std::fs::write(dir.file("replay.rtcm3"), source).unwrap();
    let replay = dir.file("replay-out.rtcm3");
    let mut running = start_str2str(&[
        "-in",
        &format!("{}#rtcm3", file_text(&dir.file("replay.rtcm3"))),
        "-msg",
        "1019",
        "-out",
        &format!("{}#rtcm3", file_text(&replay)),
        "-d",
        "20",
    ]);
    first_status_line(&mut running);
    wait_until("RTCM replay C bytes", || {
        file_length(&replay) == expected.len() as u64
    });
    assert_eq!(std::fs::read(&replay).unwrap(), expected);
    #[cfg(unix)]
    udp_stop(&mut running);
}

// Known difference KD-CV2 of `rtklib2_formats::rtcm3`: the valid prefix is kept and
// the exit code is 1 after the stop. This is the rule of rtklib2.
#[cfg(unix)]
#[test]
fn conversion_cli_runtime_failure_drains_prefix_and_exits_one() {
    let dir = TempDir::new("convert-error");
    let source = include_bytes!("../../../testdata/raw/ubx_20080526.ubx");
    let expected = include_bytes!("../../../testdata/reference/str2str_convert_ubx.rtcm3");
    let bad = conversion_common::legacy_ambiguity_overflow_ubx();
    let mut input = source.to_vec();
    input.extend(&bad);
    input.extend([0; 17]);
    std::fs::write(dir.file("in.ubx"), &input).unwrap();
    let output = dir.file("out.rtcm3");
    let raw = dir.file("raw.ubx");
    let mut running = start_str2str(&[
        "-in",
        &format!("{}#ubx", file_text(&dir.file("in.ubx"))),
        "-out",
        &format!("{}#rtcm3", file_text(&output)),
        "-out",
        &file_text(&raw),
        "-d",
        "20",
    ]);
    running.line("safe visible encoding failure", |line| {
        line.starts_with("20") && line.contains("output 1 conversion failed")
    });
    wait_until("valid prefix and raw suffix", || {
        file_length(&output) == expected.len() as u64 && file_length(&raw) == input.len() as u64
    });
    send_signal(&running, "TERM");
    let (code, lines) = running.exit();
    assert_eq!(code, Some(1));
    let summary = &lines[lines.len() - 2];
    assert!(summary.contains("output 1 conversion failed"));
    assert!(summary.contains("discarded 17"));
    assert!(summary.contains("errors 1"));
    assert!(summary.contains(&format!("written {} dropped 0", expected.len())));
    assert_eq!(std::fs::read(&output).unwrap(), expected);
    assert_eq!(std::fs::read(&raw).unwrap(), input);
}

#[test]
fn conversion_cli_stdin_stdout_formats() {
    let dir = TempDir::new("convert-stdio");
    let output = dir.file("stdout.rtcm3");
    let mut running = Running::start_with_stdout(
        &["str2str", "-in", "#ubx", "-out", "#rtcm3", "-d", "20"],
        Stdio::piped(),
        Stdio::from(std::fs::File::create(&output).unwrap()),
    );
    first_status_line(&mut running);
    running
        .child
        .stdin
        .take()
        .unwrap()
        .write_all(include_bytes!("../../../testdata/raw/ubx_20080526.ubx"))
        .unwrap();
    let expected = include_bytes!("../../../testdata/reference/str2str_convert_ubx.rtcm3");
    wait_until("stdout conversion", || {
        file_length(&output) == expected.len() as u64
    });
    assert_eq!(std::fs::read(&output).unwrap(), expected);
    #[cfg(unix)]
    udp_stop(&mut running);
}

#[test]
fn conversion_cli_source_upload_keeps_c_bytes() {
    use std::io::Read;
    let dir = TempDir::new("convert-source");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "ntrips://user:pw@127.0.0.1:{}/MOUNT:RTCM3#rtcm3",
        listener.local_addr().unwrap().port()
    );
    let direct = dir.file("direct.rtcm3");
    let mut running = start_str2str(&[
        "-in",
        "#ubx",
        "-out",
        &url,
        "-out",
        &format!("{}#rtcm3", file_text(&direct)),
        "-d",
        "20",
    ]);
    first_status_line(&mut running);
    let mut peer = ntrips_cli_request(&listener);
    peer.write_all(b"OK\r\n").unwrap();
    ntrips_cli_ready(&mut running);
    assert_eq!(
        file_length(&direct),
        0,
        "idle SOURCE handshake emits no RTCM"
    );
    running
        .child
        .stdin
        .take()
        .unwrap()
        .write_all(include_bytes!("../../../testdata/raw/ubx_20080526.ubx"))
        .unwrap();
    let expected = include_bytes!("../../../testdata/reference/str2str_convert_ubx.rtcm3");
    let mut received = vec![0; expected.len()];
    peer.read_exact(&mut received).unwrap();
    assert_eq!(received, expected);
    wait_until("SOURCE direct output", || {
        file_length(&direct) == expected.len() as u64
    });
    #[cfg(unix)]
    udp_stop(&mut running);
    assert_eq!(std::fs::read(&direct).unwrap(), expected);
}

/// Generated byte and frame totals after input and writes reach their target.
fn drained_conversion(line: &str, input: usize, output: usize) -> Option<(u64, u64)> {
    let prefix = format!("({output}) conversion: input {input} discarded 0 generated ");
    let (_, text) = line.split_once(&prefix)?;
    let fields: Vec<_> = text.split_whitespace().collect();
    let [
        generated,
        "bytes",
        frames,
        "frames",
        "written",
        written,
        "dropped",
        "0",
        ..,
    ] = fields.as_slice()
    else {
        return None;
    };
    let generated = generated.parse::<u64>().ok()?;
    let written = written.parse::<u64>().ok()?;
    if generated != written {
        return None;
    }
    Some((generated, frames.parse().ok()?))
}

/// Waits until the file of the GET client holds `bytes`. The failure text gives that
/// length, the real length and the last status line of the client: its counts and
/// the message of its input. The message of the file output is its path and stays
/// out.
fn wait_for_client_file(client: &mut Running, file: &Path, bytes: usize, sent: usize) {
    let start = Instant::now();
    while file_length(file) != bytes as u64 {
        if start.elapsed() >= DEADLINE {
            client.seen.extend(client.lines.try_iter());
            let line = client.seen.iter().rfind(|line| line.starts_with("20"));
            let status = line.and_then(|line| line.split_once(" bps "));
            let status = status.map(|(counts, message)| {
                let input = message.find("(0) ").map_or("", |at| &message[at..]);
                let input = input.split(" (1) ").next().unwrap_or("");
                format!("{counts} bps {input}")
            });
            panic!(
                "deadline: built GET client prefix {bytes} after input {sent}: \
                 file has {} bytes, last client status: {}",
                file_length(file),
                status.as_deref().unwrap_or("none")
            );
        }
        std::thread::sleep(POLL);
    }
}

#[test]
fn conversion_cli_caster_idle_get_and_built_client() {
    use std::io::Read;
    let dir = TempDir::new("convert-caster");
    let direct = dir.file("direct.rtcm3");
    let returned = dir.file("return.log");
    let (mut producer, address) = ntripc_cli_start(&direct, &returned, true);
    let mut peer = loopback::caster_client(
        address,
        include_bytes!("../../../testdata/reference/str2str_ntrip_request_a.txt"),
    );
    assert_eq!(
        loopback::read_until(&mut peer, b"\r\n", 64),
        b"ICY 200 OK\r\n"
    );
    let received_file = dir.file("client.rtcm3");
    let mut client = start_str2str(&[
        "-in",
        &format!("ntrip://user:pw@{address}/MOUNT"),
        "-out",
        &file_text(&received_file),
        "-d",
        "20",
    ]);
    first_status_line(&mut client);
    client.line("GET client connected", |line| {
        line.starts_with("20") && line.contains("[C")
    });
    assert_eq!(
        file_length(&direct),
        0,
        "GET handshake progresses without conversion input"
    );
    assert_eq!(
        file_length(&received_file),
        0,
        "idle GET client emits no data"
    );
    // Selected public UBX fixture has at most 21 RAW/SFRB completions per burst.
    // Observe both files and the first peer before sending more input.
    const INPUT_BATCH: usize = 4096;
    const MAX_BATCH_FRAMES: u64 = 21;
    let source = include_bytes!("../../../testdata/raw/ubx_20080526.ubx");
    let expected = include_bytes!("../../../testdata/reference/str2str_convert_ubx.rtcm3");
    let mut input = producer.child.stdin.take().unwrap();
    let mut received = Vec::new();
    let mut sent = 0;
    let mut prefix_frames = 0;
    for batch in source.chunks(INPUT_BATCH) {
        input.write_all(batch).unwrap();
        sent += batch.len();
        let line = producer.line("GET conversion batch accepted and written", |line| {
            drained_conversion(line, sent, 1)
                .is_some_and(|first| drained_conversion(line, sent, 2) == Some(first))
        });
        let (bytes, frames) = drained_conversion(&line, sent, 1).unwrap();
        assert!(
            frames.checked_sub(prefix_frames).unwrap() <= MAX_BATCH_FRAMES,
            "converted batch below producer FIFO capacity"
        );
        prefix_frames = frames;
        let bytes = usize::try_from(bytes).unwrap();
        assert!(bytes <= expected.len(), "GET prefix within complete C body");
        wait_until(
            &format!("direct conversion prefix {bytes} after input {sent}"),
            || file_length(&direct) == bytes as u64,
        );
        assert_eq!(std::fs::read(&direct).unwrap(), &expected[..bytes]);
        wait_for_client_file(&mut client, &received_file, bytes, sent);
        assert_eq!(std::fs::read(&received_file).unwrap(), &expected[..bytes]);
        let previous = received.len();
        assert!(bytes >= previous, "GET prefix never shrinks");
        received.resize(bytes, 0);
        peer.read_exact(&mut received[previous..])
            .expect("first GET peer converted prefix");
        assert_eq!(received, &expected[..bytes]);
    }
    drop(input);
    assert_eq!(received, expected);
    #[cfg(unix)]
    {
        udp_stop(&mut producer);
        udp_stop(&mut client);
    }
    assert_eq!(std::fs::read(&direct).unwrap(), expected);
    assert_eq!(std::fs::read(&received_file).unwrap(), expected);
}

// Known difference KD-SV4 of the module documentation of `rtklib2_stream::server`:
// the reads of the command phase and the stop are the rule of rtklib2; no GGA request
// follows the stop commands (RTKLIB-EX sends its stop commands while its thread runs,
// so its thread may send one more); the converted bytes are the stored output of
// RTKLIB-EX.
#[cfg(unix)]
#[test]
fn conversion_cli_signal_drains_command_phase_and_stops_gga() {
    use loopback::{accept_before, gga_fields, read_until};
    use std::io::Read;

    fn drained_frames(line: &str, input: usize, output: &Path, raw: &Path) -> Option<u64> {
        let (generated, frames) = drained_conversion(line, input, 1)?;
        if file_length(output) != generated || file_length(raw) != input as u64 {
            return None;
        }
        Some(frames)
    }

    let source = include_bytes!("../../../testdata/raw/ubx_20080526.ubx");
    let expected = include_bytes!("../../../testdata/reference/str2str_convert_ubx.rtcm3");
    for signal in ["INT", "TERM"] {
        let dir = TempDir::new(&format!("convert-signal-{signal}"));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let input = format!(
            "tcpcli://127.0.0.1:{}#ubx",
            listener.local_addr().unwrap().port()
        );
        let output = dir.file("out.rtcm3");
        let raw = dir.file("raw.ubx");
        let input_commands = dir.file("input.cmd");
        let output_commands = dir.file("output.cmd");
        std::fs::write(&input_commands, "START\n@\nSTOP\n").unwrap();
        std::fs::write(&output_commands, "@\n!WAIT 3000\n").unwrap();
        let prefix = source.len() - 2048;
        let batch_ends: Vec<_> = (8192..prefix)
            .step_by(8192)
            .chain(std::iter::once(prefix))
            .collect();
        let (batch_sent, batches) = channel();
        let (next_batch, permit) = channel();
        std::thread::scope(|scope| {
            let schedule = &batch_ends;
            let peer = scope.spawn(move || {
                let mut socket = accept_before(&listener);
                socket.set_write_timeout(Some(DEADLINE)).unwrap();
                assert_eq!(read_until(&mut socket, b"\r\n", 1024), b"START\r\n");
                gga_fields(&read_until(&mut socket, b"\r\n", 1024));
                let mut sent = 0;
                for &end in schedule {
                    socket.write_all(&source[sent..end]).unwrap();
                    sent = end;
                    batch_sent.send(sent).unwrap();
                    permit.recv_timeout(DEADLINE).unwrap();
                }
                loop {
                    let line = read_until(&mut socket, b"\r\n", 1024);
                    if line == b"STOP\r\n" {
                        break;
                    }
                    gga_fields(&line);
                }
                // Output stop WAIT keeps FIFO busy; eligible command-phase reads
                // must finish retained input and queue complete converted frames.
                socket.write_all(&source[prefix..]).unwrap();
                socket.set_read_timeout(Some(DEADLINE)).unwrap();
                let mut remaining = Vec::new();
                socket.read_to_end(&mut remaining).unwrap();
                assert!(remaining.is_empty(), "no GGA or repeated stop after STOP");
            });
            let mut running = start_str2str(&[
                "-in",
                &input,
                "-out",
                &format!("{}#rtcm3", file_text(&output)),
                "-out",
                &file_text(&raw),
                "-c",
                input_commands.to_str().unwrap(),
                "-c1",
                output_commands.to_str().unwrap(),
                "-n",
                "1000",
                "-p",
                "0",
                "0",
                "0",
                "-s",
                "5000",
                "-d",
                "20",
            ]);
            first_status_line(&mut running);
            let mut prefix_frames = 0;
            for &sent in &batch_ends {
                assert_eq!(batches.recv_timeout(DEADLINE).unwrap(), sent);
                let line = running.line("converted and raw prefix batch drained", |line| {
                    drained_frames(line, sent, &output, &raw).is_some()
                });
                let frames = drained_frames(&line, sent, &output, &raw).unwrap();
                // Public fixture: at most 40 default frames per 8192-byte batch,
                // below the existing 64-frame FIFO. Observe both sinks before more.
                assert!(
                    frames.checked_sub(prefix_frames).unwrap() <= 40,
                    "batch below output FIFO capacity"
                );
                prefix_frames = frames;
                next_batch.send(()).unwrap();
            }
            assert_eq!(file_length(&raw), prefix as u64);
            assert!(file_length(&output) > 0);
            send_signal(&running, "HUP");
            first_status_line(&mut running);
            assert!(running.child.try_wait().unwrap().is_none());
            send_signal(&running, signal);
            let (code, lines) = running.exit();
            assert_eq!(code, Some(0), "{lines:?}");
            assert_eq!(std::fs::read(&output).unwrap(), expected);
            assert_eq!(std::fs::read(&raw).unwrap(), source);
            let summary = &lines[lines.len() - 2];
            assert!(summary.contains(&format!("written {} dropped 0", expected.len())));
            assert!(summary.contains("discarded 0"));
            let final_frames = drained_frames(summary, source.len(), &output, &raw).unwrap();
            let tail_frames = final_frames.checked_sub(prefix_frames).unwrap();
            assert!(
                (1..=6).contains(&tail_frames),
                "positive tail below output FIFO capacity"
            );
            peer.join().unwrap();
        });
    }
}

#[test]
fn conversion_cli_damage_counts_without_runtime_error() {
    let dir = TempDir::new("convert-damage");
    let mut damage = rtklib2_formats::ubx::Frame::new(1, 0x22, vec![0; 20])
        .unwrap()
        .to_bytes();
    *damage.last_mut().unwrap() ^= 1;
    damage.extend(include_bytes!("../../../testdata/raw/ubx_20080526.ubx"));
    std::fs::write(dir.file("damaged.ubx"), &damage).unwrap();
    let output = dir.file("out.rtcm3");
    let mut running = start_str2str(&[
        "-in",
        &format!("{}#ubx", file_text(&dir.file("damaged.ubx"))),
        "-out",
        &format!("{}#rtcm3", file_text(&output)),
        "-d",
        "20",
    ]);
    running.line("nonfatal damage count", |line| {
        line.starts_with("20") && line.contains("bad 1 frames 0 messages errors 0")
    });
    let expected = include_bytes!("../../../testdata/reference/str2str_convert_ubx.rtcm3");
    wait_until("valid frames after damage", || {
        file_length(&output) == expected.len() as u64
    });
    assert_eq!(std::fs::read(&output).unwrap(), expected);
    #[cfg(unix)]
    udp_stop(&mut running);
}
