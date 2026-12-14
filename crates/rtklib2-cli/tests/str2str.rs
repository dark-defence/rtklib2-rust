//! Tests of the program `rtklib2` and its command `str2str`: they start the built
//! binary with pipes for standard input and standard error. Every wait polls with a
//! deadline.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Longest wait of a test for a file or an exit.
const DEADLINE: Duration = Duration::from_secs(10);
/// Pause between two polls.
const POLL: Duration = Duration::from_millis(20);

/// A folder of the test under the temporary folder, removed at the end.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> TempDir {
        let path = std::env::temp_dir().join(format!("rtklib2-cli-{}-{test}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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

fn program() -> Command {
    Command::new(env!("CARGO_BIN_EXE_rtklib2"))
}

/// Starts `str2str` with the arguments, standard input and error piped.
fn spawn_str2str(args: &[&str]) -> Child {
    program()
        .arg("str2str")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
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

/// Waits for the exit of `child` and gives its exit code and its standard error.
fn wait_exit(child: &mut Child) -> (Option<i32>, String) {
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(start.elapsed() < DEADLINE, "deadline: exit");
        std::thread::sleep(POLL);
    };
    let mut text = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    (status.code(), text)
}

/// Kills the child and waits for it.
fn kill(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn file_input_to_two_files_and_stop_by_q() {
    let dir = TempDir::new("two_files");
    let bytes = made_up_bytes(1 << 20);
    std::fs::write(dir.file("in.bin"), &bytes).unwrap();
    let (out1, out2) = (dir.file("o1.bin"), dir.file("o2.bin"));
    let mut child = spawn_str2str(&[
        "-in",
        &file_text(&dir.file("in.bin")),
        "-out",
        &file_text(&out1),
        "-out",
        &file_text(&out2),
        "-d",
        "100",
    ]);
    let length = bytes.len() as u64;
    wait_until("both outputs have the input length", || {
        file_length(&out1) == length && file_length(&out2) == length
    });
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"q\n").unwrap();
    stdin.flush().unwrap();
    let (code, stderr) = wait_exit(&mut child);
    assert_eq!(code, Some(0));
    assert_eq!(std::fs::read(&out1).unwrap(), bytes);
    assert_eq!(std::fs::read(&out2).unwrap(), bytes);
    let lines: Vec<&str> = stderr.lines().collect();
    assert!(lines.contains(&"stream server start"), "{stderr}");
    assert!(lines.contains(&"stream server stop"), "{stderr}");
}

#[test]
fn closed_standard_input_does_not_stop_the_server() {
    let dir = TempDir::new("closed_stdin");
    std::fs::write(dir.file("in.bin"), made_up_bytes(1000)).unwrap();
    let mut child = program()
        .args(["str2str", "-in", &file_text(&dir.file("in.bin"))])
        .args(["-out", &file_text(&dir.file("o.bin"))])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_secs(1));
    assert!(child.try_wait().unwrap().is_none());
    kill(&mut child);
}

#[test]
fn no_input_reads_standard_input() {
    let dir = TempDir::new("stdin_input");
    let output = dir.file("s.bin");
    let mut child = spawn_str2str(&["-out", &file_text(&output)]);
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"0123456789").unwrap();
    drop(stdin);
    wait_until("the 10 bytes are in the output", || {
        file_length(&output) == 10
    });
    assert_eq!(std::fs::read(&output).unwrap(), b"0123456789");
    kill(&mut child);
}

/// Runs the program with the arguments to its end. Gives the exit code and the
/// standard error text.
fn run_to_end(args: &[&str]) -> (Option<i32>, String) {
    let mut child = program()
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    wait_exit(&mut child)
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

/// GPS time minus UTC in seconds since 2017-01-01: the last entry of the C table
/// `leaps` (`src/rtkcmn.c`, -18 for UTC minus GPS time).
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
    let mut child = spawn_str2str(&[
        "-in",
        &file_text(&dir.file("in.bin")),
        "-out",
        &file_text(&dir.file("o.bin")),
    ]);
    let stderr = child.stderr.take().unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                return;
            }
        }
    });
    // The status line is the first line that starts with a date.
    let line = loop {
        let line = receiver
            .recv_timeout(DEADLINE)
            .expect("deadline: status line");
        if line.starts_with("20") {
            break line;
        }
    };
    let after = unix_seconds_now();
    kill(&mut child);
    let shown = seconds_of_text(&line);
    // One second of slack on each side for the cut of the fraction.
    let (low, high) = (before + GPS_MINUS_UTC - 1, after + GPS_MINUS_UTC + 1);
    assert!(
        (low..=high).contains(&shown),
        "{line}: {shown} not in {low}..={high}"
    );
}
