//! Use of the stream server from another crate: a configuration is built with `new`
//! and the fields are set by assignment, then the server relays a file input to file
//! outputs and to TCP/UDP client outputs; UDP input also feeds file and log outputs.
//! SOURCE/caster checks cover idle handshakes, retries, loss, return log and relay.
//! Expected values: relayed bytes equal input bytes (RTKLIB-EX writes each block it
//! reads to every output; source, read). Every wait ends at the first moment that the
//! thing happens and fails after `TIMEOUT`. The test peer is a listener on `127.0.0.1`
//! port 0. It also checks that the start refuses, before any open, a configuration in
//! which two paths name one file (KD-SV1 of `rtklib2_stream::server`).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rtklib2_core::coord::EcefPosition;
use rtklib2_stream::Error;
use rtklib2_stream::path::{Direction, parse_stream};
use rtklib2_stream::server::{FileRole, NmeaRequest, ServerConfig, StreamServer, StreamSpec};

mod loopback;

use loopback::{TIMEOUT, accept_before, gga_fields, read_request, read_until};

// Checks known difference KD-NR1 of `rtklib2_stream::server`: the count of the GGA
// request is a separate control count. This is the rule of rtklib2.
#[test]
fn nmea_request_reaches_ntrip_input() {
    // Synthetic waiting caster; payload comes from the public upstream UBX fixture.
    let data = &include_bytes!("../../../testdata/raw/ubx_20080526.ubx")[..512];
    let dir = TempDir::new("nmea-caster");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::scope(|scope| {
        let peer = scope.spawn(|| {
            let mut socket = accept_before(&listener);
            assert!(read_request(&mut socket).starts_with(b"GET /MOUNT HTTP/1.0\r\n"));
            socket.set_write_timeout(Some(TIMEOUT)).unwrap();
            socket.write_all(b"ICY 200 OK\r\n").unwrap();
            let first = read_until(&mut socket, b"\r\n", 1024);
            let fields = gga_fields(&first);
            assert_eq!(&fields[2..6], &["0000.0000000", "N", "00000.0000000", "E"]);
            // No correction payload is sent before a complete valid GGA.
            socket.write_all(data).unwrap();
            let second = gga_fields(&read_until(&mut socket, b"\r\n", 1024));
            assert_eq!(&second[2..], &fields[2..]);
            assert_ne!(second[1], fields[1]);
        });
        let mut input = from_text(&format!("ntrip://127.0.0.1:{port}/MOUNT"), Direction::Input);
        input.log = Some(spec(&dir.path("in.log"), Direction::Output).path);
        let mut config =
            ServerConfig::new(input, vec![spec(&dir.path("out.bin"), Direction::Output)]);
        assert_eq!(config.nmea, None);
        config.nmea = Some(NmeaRequest {
            position_ecef: EcefPosition::from_raw([rtklib2_core::consts::RE_WGS84, 0.0, 0.0]),
            cycle: Duration::from_millis(1),
        });
        let server = StreamServer::start(config).unwrap();
        peer.join().unwrap();
        wait_until("output and input log", || {
            let status = server.status();
            status.streams[1].bytes_written == data.len() as u64
                && status.logs[0].as_ref().unwrap().bytes_written == data.len() as u64
        });
        let status = server.stop();
        assert_eq!(std::fs::read(dir.path("out.bin")).unwrap(), data);
        assert_eq!(std::fs::read(dir.path("in.log")).unwrap(), data);
        assert_eq!(status.streams[0].bytes_read, data.len() as u64);
        assert_eq!(status.streams[0].bytes_written, 0);
        assert!(status.streams[0].command_bytes_written > 0);
        assert!(status.streams[0].command_error.is_none());
    });
}

// Known difference KD-NR1 of the module documentation of `rtklib2_stream::server`: the
// separate control counts and the text `control bytes dropped:` are the rule of
// rtklib2.
#[test]
fn nmea_config_default_and_external_build() {
    use rtklib2_stream::stream::{StreamOptions, open_stream};
    let dir = TempDir::new("nmea-public-build");
    std::fs::write(dir.path("in.bin"), b"DATA").unwrap();
    let input = spec(&dir.path("in.bin"), Direction::Input);
    let output = spec(&dir.path("out.bin"), Direction::Output);
    let mut config = ServerConfig::new(input, vec![output]);
    assert_eq!(config.nmea, None);
    config.options.clock = rtklib2_stream::clock::Clock::system();
    config.nmea = Some(NmeaRequest {
        position_ecef: EcefPosition::from_raw([0.0; 3]),
        cycle: Duration::from_secs(1),
    });
    let options = StreamOptions::default();
    let input = open_stream(&config.input.path, Direction::Input, &options).unwrap();
    let output = open_stream(&config.outputs[0].path, Direction::Output, &options).unwrap();
    let server =
        StreamServer::start_streams(config, input, vec![output], vec![None, None]).unwrap();
    wait_until("data and read-only input request loss", || {
        let status = server.status();
        status.streams[1].bytes_written == 4 && status.streams[0].command_bytes_dropped > 0
    });
    let status = server.stop();
    assert_eq!(std::fs::read(dir.path("out.bin")).unwrap(), b"DATA");
    assert_eq!(status.streams[0].command_bytes_written, 0);
    assert!(status.streams[0].command_error.is_none());
    assert!(status.message_text().contains("control bytes dropped:"));
}

// Known difference KD-NR1 of the module documentation of `rtklib2_stream::server`: an
// invalid active GGA setting is an error before any open; RTKLIB-EX accepts it. This is
// the rule of rtklib2.
#[test]
fn nmea_invalid_active_settings_preserve_files_before_open() {
    let dir = TempDir::new("nmea-preopen");
    for name in ["in.bin", "out.bin", "log.bin"] {
        std::fs::write(dir.path(name), name.as_bytes()).unwrap();
    }
    for (cycle, position_ecef) in [
        (Duration::from_secs(1), [f64::NAN, 0.0, 0.0]),
        (Duration::from_secs(1), [f64::MAX; 3]),
        (Duration::from_millis(i32::MAX as u64 + 1), [0.0; 3]),
        (Duration::from_secs(1) + Duration::from_nanos(1), [0.0; 3]),
    ] {
        let mut network = from_text("tcpcli://127.0.0.1:1", Direction::Output);
        network.log = Some(spec(&dir.path("log.bin"), Direction::Output).path);
        let mut config = ServerConfig::new(
            spec(&dir.path("in.bin"), Direction::Input),
            vec![
                spec(&dir.path("out.bin"), Direction::Output),
                spec(&dir.path("new.bin"), Direction::Output),
                network,
            ],
        );
        config.nmea = Some(NmeaRequest {
            position_ecef: EcefPosition::from_raw(position_ecef),
            cycle,
        });
        assert!(matches!(
            StreamServer::start(config),
            Err(Error::InvalidNmeaRequest { .. })
        ));
        for name in ["in.bin", "out.bin", "log.bin"] {
            assert_eq!(std::fs::read(dir.path(name)).unwrap(), name.as_bytes());
        }
        assert!(!dir.path("new.bin").exists());
    }
}

/// Size of the big input, 1 MiB.
const MIB: usize = 1 << 20;

/// A folder under the temp folder, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let dir =
            std::env::temp_dir().join(format!("rtklib2-server-api-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("make the test folder");
        TempDir(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn made_up_bytes(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| (i.wrapping_mul(31) ^ (i >> 8)) as u8)
        .collect()
}

fn spec(path: &std::path::Path, direction: Direction) -> StreamSpec {
    from_text(path.to_str().expect("path text"), direction)
}

fn wait_until(what: &str, condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < TIMEOUT, "timeout: {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Starts a server and waits until the input is at its end and every output has taken
/// `size` bytes. Gives the status after `stop`.
fn relay_file(config: ServerConfig, size: usize) -> rtklib2_stream::server::ServerStatus {
    config.check().expect("a valid configuration");
    let server = StreamServer::start(config).expect("start");
    wait_until("end of file and all bytes written", || {
        let status = server.status();
        status.streams[0].message.as_deref() == Some("end of file")
            && status.streams[1..]
                .iter()
                .all(|stream| stream.bytes_written == size as u64)
    });
    server.stop()
}

/// A configuration made with `new`, the cycle set by assignment: one file to one file.
#[test]
fn config_built_with_new_relays_a_file() {
    let dir = TempDir::new("one");
    let data = made_up_bytes(5000);
    std::fs::write(dir.path("in.bin"), &data).expect("write the input");
    let mut config = ServerConfig::new(
        spec(&dir.path("in.bin"), Direction::Input),
        vec![spec(&dir.path("out.bin"), Direction::Output)],
    );
    config.cycle = Duration::from_millis(5);
    relay_file(config, data.len());
    assert_eq!(std::fs::read(dir.path("out.bin")).expect("output"), data);
}

/// 1 MiB to two files: equal bytes and equal counts (RTKLIB-EX counts the bytes taken;
/// source, read). The buffer is 4096 bytes, so the input is 256 blocks, four times the
/// queue of an output: a file input waits for room, so no block is dropped.
#[test]
fn one_mib_goes_to_two_files() {
    let dir = TempDir::new("two");
    let data = made_up_bytes(MIB);
    std::fs::write(dir.path("in.bin"), &data).expect("write the input");
    let mut config = ServerConfig::new(
        spec(&dir.path("in.bin"), Direction::Input),
        vec![
            spec(&dir.path("a.bin"), Direction::Output),
            spec(&dir.path("b.bin"), Direction::Output),
        ],
    );
    config.options.buffer_size = 4096;
    let status = relay_file(config, MIB);
    assert_eq!(status.streams[0].bytes_read, MIB as u64);
    for stream in &status.streams[1..] {
        assert_eq!(stream.bytes_written, MIB as u64);
        assert_eq!(stream.dropped, 0);
    }
    for name in ["a.bin", "b.bin"] {
        assert!(
            std::fs::read(dir.path(name)).expect("output") == data,
            "{name}"
        );
    }
}

/// Least buffer of RTKLIB-EX, 4096 bytes.
const STOP_BLOCK: usize = 4096;

/// A stop that comes while a 4 MiB file is relayed to two files: each output holds the
/// start of the input, with every byte that the input read written, except a block
/// that it read after the stop, if there is one (RTKLIB-EX writes no block that it
/// reads after the stop; source, read). The write-out time is 60 s, far above the time
/// of the writes, so no block is left at its end.
#[test]
fn stop_writes_every_block_read_before_it() {
    let dir = TempDir::new("stop");
    let data = made_up_bytes(4 * MIB);
    std::fs::write(dir.path("in.bin"), &data).expect("write the input");
    let mut config = ServerConfig::new(
        spec(&dir.path("in.bin"), Direction::Input),
        vec![
            spec(&dir.path("a.bin"), Direction::Output),
            spec(&dir.path("b.bin"), Direction::Output),
        ],
    );
    config.options.buffer_size = STOP_BLOCK;
    config.options.timeout = Some(Duration::from_secs(60));
    let server = StreamServer::start(config).expect("start");
    wait_until("the first read", || {
        server.status().streams[0].bytes_read > 0
    });
    let status = server.stop();
    let read = status.streams[0].bytes_read;
    for (index, name) in ["a.bin", "b.bin"].into_iter().enumerate() {
        let stream = &status.streams[index + 1];
        let dropped = stream.dropped;
        assert_eq!(stream.bytes_written + dropped, read, "{name}");
        assert!(dropped <= STOP_BLOCK as u64, "{name}");
        let file = std::fs::read(dir.path(name)).expect("output");
        assert_eq!(file.len() as u64, stream.bytes_written, "{name}");
        assert!(file == data[..file.len()], "{name}");
    }
}

/// A file to a `tcpcli` output: the test listener gets every byte in order. The input
/// is 10 blocks of 4096 bytes, so less than the buffers of the sockets: a write without
/// wait (as RTKLIB-EX sends) takes each block whole, whatever the speed of the peer.
#[test]
fn file_goes_to_a_tcp_client_output() {
    const SIZE: usize = 10 * 4096;
    let dir = TempDir::new("tcp");
    let data = made_up_bytes(SIZE);
    std::fs::write(dir.path("in.bin"), &data).expect("write the input");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let output = StreamSpec::new(
        parse_stream(&format!("tcpcli://127.0.0.1:{port}"), Direction::Output)
            .expect("stream text")
            .0,
    );
    let mut config = ServerConfig::new(spec(&dir.path("in.bin"), Direction::Input), vec![output]);
    config.options.buffer_size = 4096;
    let server = StreamServer::start(config).expect("start");
    let mut peer = accept_before(&listener);
    peer.set_read_timeout(Some(TIMEOUT)).expect("timeout");
    let mut got = vec![0u8; SIZE];
    peer.read_exact(&mut got).expect("peer read");
    assert!(got == data);
    let _ = server.stop();
}

// Expected values of the tests below: made-up files, folders and links, so which names
// open one file is known by construction. C has no such check (known difference
// KD-SV1), so there is no C result.

/// A stream spec from a stream text.
fn from_text(text: &str, direction: Direction) -> StreamSpec {
    StreamSpec::new(parse_stream(text, direction).expect("stream text").0)
}

/// The text of a file `name` of the folder, with a `.` before the name.
fn dotted(dir: &TempDir, name: &str) -> String {
    format!("{}/./{name}", dir.0.display())
}

/// A `tcpcli` stream for `direction` with the log `log`. Nothing connects: the check
/// comes first.
fn tcp_with_log(listener: &TcpListener, direction: Direction, log: &str) -> StreamSpec {
    let port = listener.local_addr().expect("address").port();
    let mut tcp = from_text(&format!("tcpcli://127.0.0.1:{port}"), direction);
    tcp.log = Some(parse_stream(log, Direction::Output).expect("stream text").0);
    tcp
}

/// The error of a start that must fail.
fn start_error(config: ServerConfig) -> Error {
    match StreamServer::start(config) {
        Ok(_) => panic!("start must fail"),
        Err(error) => error,
    }
}

fn entries(dir: &TempDir) -> usize {
    std::fs::read_dir(&dir.0).expect("read the folder").count()
}

fn write_input(dir: &TempDir, name: &str) -> Vec<u8> {
    let data = made_up_bytes(1000);
    std::fs::write(dir.path(name), &data).expect("write the input");
    data
}

fn input_spec(dir: &TempDir, name: &str) -> StreamSpec {
    spec(&dir.path(name), Direction::Input)
}

// Known difference KD-SV1 of the module documentation of `rtklib2_stream::server`: the
// refusal follows the rule of rtklib2; RTKLIB-EX empties the input file here.
#[test]
fn output_naming_the_input_file_is_refused_before_any_open() {
    let dir = TempDir::new("same-out");
    let data = write_input(&dir, "in.bin");
    std::fs::write(dir.path("out1.bin"), [0x5Au8; 100]).expect("write an output");
    let outputs = [
        spec(&dir.path("out1.bin"), Direction::Output),
        spec(&dir.path("new.bin"), Direction::Output),
        from_text(&dotted(&dir, "in.bin"), Direction::Output),
    ];
    let config = ServerConfig::new(input_spec(&dir, "in.bin"), outputs.to_vec());
    assert!(matches!(start_error(config), Error::OutputPath(3)));
    assert_eq!(std::fs::read(dir.path("in.bin")).expect("input"), data);
    assert_eq!(
        std::fs::read(dir.path("out1.bin")).expect("output"),
        [0x5Au8; 100]
    );
    assert!(!dir.path("new.bin").exists());
    assert_eq!(entries(&dir), 2);
}

// Checks known difference KD-SV1 of `rtklib2_stream::server`: RTKLIB-EX opens a log
// with no check; the port refuses a log that names the input file. Rule of rtklib2.
#[test]
fn log_naming_the_input_file_is_refused_before_any_open() {
    let dir = TempDir::new("same-log");
    let data = write_input(&dir, "in.bin");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let log = dotted(&dir, "in.bin");
    let config = ServerConfig::new(
        input_spec(&dir, "in.bin"),
        vec![tcp_with_log(&listener, Direction::Output, &log)],
    );
    let error = start_error(config);
    assert_eq!(
        error.to_string(),
        format!("same file for input and output 1 log: {log}")
    );
    match error {
        Error::SameFile {
            first,
            second,
            path,
        } => {
            assert_eq!((first, second), (FileRole::Stream(0), FileRole::Log(1)));
            assert_eq!(path, log);
        }
        other => panic!("wrong error: {other}"),
    }
    assert_eq!(std::fs::read(dir.path("in.bin")).expect("input"), data);
}

/// Checks a start that must give `SameFile` with these roles and this display text;
/// nothing is made in the folder.
fn assert_same_file(config: ServerConfig, dir: &TempDir, roles: (FileRole, FileRole), text: &str) {
    let before = entries(dir);
    let error = start_error(config);
    assert_eq!(error.to_string(), text);
    match error {
        Error::SameFile {
            first,
            second,
            path,
        } => {
            assert_eq!((first, second), roles);
            assert!(text.ends_with(&path), "{path}");
        }
        other => panic!("wrong error: {other}"),
    }
    assert_eq!(entries(dir), before, "nothing is made");
}

// Checks known difference KD-SV1 of `rtklib2_stream::server`: RTKLIB-EX lets two
// outputs or logs write one file; the port refuses it. Rule of rtklib2.
#[test]
fn two_writers_of_one_file_are_refused() {
    let dir = TempDir::new("two-writers");
    write_input(&dir, "in.bin");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let input = || input_spec(&dir, "in.bin");
    let out = |name: &str| spec(&dir.path(name), Direction::Output);
    // a: two outputs.
    let second = dotted(&dir, "o.bin");
    let config = ServerConfig::new(
        input(),
        vec![out("o.bin"), from_text(&second, Direction::Output)],
    );
    let text = format!("same file for output 1 and output 2: {second}");
    assert_same_file(
        config,
        &dir,
        (FileRole::Stream(1), FileRole::Stream(2)),
        &text,
    );
    // b: an output and the log of another output.
    let log = dir.path("o.bin").to_str().expect("path text").to_owned();
    let config = ServerConfig::new(
        input(),
        vec![
            out("o.bin"),
            tcp_with_log(&listener, Direction::Output, &log),
        ],
    );
    let text = format!("same file for output 1 and output 2 log: {log}");
    assert_same_file(config, &dir, (FileRole::Stream(1), FileRole::Log(2)), &text);
    // c: two logs.
    let first = dir.path("l.bin").to_str().expect("path text").to_owned();
    let second = dotted(&dir, "l.bin");
    let config = ServerConfig::new(
        input(),
        vec![
            tcp_with_log(&listener, Direction::Output, &first),
            tcp_with_log(&listener, Direction::Output, &second),
        ],
    );
    let text = format!("same file for output 1 log and output 2 log: {second}");
    assert_same_file(config, &dir, (FileRole::Log(1), FileRole::Log(2)), &text);
    // d: the log of the input and an output.
    let log = dir.path("x.bin").to_str().expect("path text").to_owned();
    let tcp = tcp_with_log(&listener, Direction::Input, &log);
    let output = dotted(&dir, "x.bin");
    let config = ServerConfig::new(tcp, vec![from_text(&output, Direction::Output)]);
    let text = format!("same file for output 1 and input log: {log}");
    assert_same_file(config, &dir, (FileRole::Stream(1), FileRole::Log(0)), &text);
}

// Unix only: links need no rights there.
// Checks known difference KD-SV1 of `rtklib2_stream::server`: a link to the input file
// names that file; RTKLIB-EX compares only the text. Rule of rtklib2.
#[cfg(unix)]
#[test]
fn links_to_the_input_file_are_refused() {
    use std::os::unix::fs::symlink;
    let dir = TempDir::new("links");
    std::fs::create_dir_all(dir.path("real")).expect("make a folder");
    let data = write_input(&dir, "real/in.bin");
    symlink(dir.path("real/in.bin"), dir.path("l.bin")).expect("symbolic link");
    std::fs::hard_link(dir.path("real/in.bin"), dir.path("h.bin")).expect("hard link");
    symlink(dir.path("real"), dir.path("lf")).expect("folder link");
    for name in ["l.bin", "h.bin", "lf/in.bin"] {
        let config = ServerConfig::new(
            input_spec(&dir, "real/in.bin"),
            vec![spec(&dir.path(name), Direction::Output)],
        );
        assert!(
            matches!(start_error(config), Error::OutputPath(1)),
            "{name}"
        );
        assert_eq!(std::fs::read(dir.path("real/in.bin")).expect("input"), data);
    }
}

// Unix only: links need no rights there. A link whose target does not exist at the
// check names a file once an earlier open has made a folder on the way, so the check
// follows the link by its target text.
// Known difference KD-SV1 of the module documentation of `rtklib2_stream::server`: the
// refusal follows the rule of rtklib2.
#[cfg(unix)]
#[test]
fn link_whose_target_is_missing_is_followed() {
    use std::os::unix::fs::symlink;
    let dir = TempDir::new("dangling");
    let data = write_input(&dir, "in.bin");
    symlink("m/../in.bin", dir.path("up")).expect("symbolic link");
    symlink("new.bin", dir.path("ahead")).expect("symbolic link");
    let out = |name: &str| spec(&dir.path(name), Direction::Output);
    // Output 1 makes the folder `m`, then `up` names the input.
    let config = ServerConfig::new(input_spec(&dir, "in.bin"), vec![out("m/o.bin"), out("up")]);
    assert!(matches!(start_error(config), Error::OutputPath(2)));
    assert_eq!(std::fs::read(dir.path("in.bin")).expect("input"), data);
    assert!(!dir.path("m").exists());
    // The same without a link: `..` after the missing `m`.
    let config = ServerConfig::new(
        input_spec(&dir, "in.bin"),
        vec![out("m/o.bin"), out("m/../in.bin")],
    );
    assert!(matches!(start_error(config), Error::OutputPath(2)));
    assert!(!dir.path("m").exists());
    // `ahead` names the new file of output 1.
    let ahead = dir.path("ahead").to_str().expect("path text").to_owned();
    let config = ServerConfig::new(
        input_spec(&dir, "in.bin"),
        vec![out("new.bin"), out("ahead")],
    );
    let text = format!("same file for output 1 and output 2: {ahead}");
    assert_same_file(
        config,
        &dir,
        (FileRole::Stream(1), FileRole::Stream(2)),
        &text,
    );
}

// Unix only: on Windows the temp folder and the working folder can be on two drives,
// so no relative path exists.
// Known difference KD-SV1 of the module documentation of `rtklib2_stream::server`: the
// refusal follows the rule of rtklib2; RTKLIB-EX compares the texts only.
#[cfg(unix)]
#[test]
fn relative_output_path_of_the_input_is_refused() {
    use std::path::Component;
    let dir = TempDir::new("relative");
    let data = write_input(&dir, "in.bin");
    let current = std::env::current_dir().expect("working folder");
    let up = current
        .components()
        .filter(|part| matches!(part, Component::Normal(_)))
        .count();
    let input = dir.path("in.bin");
    let below_root = input.strip_prefix("/").expect("absolute path");
    let relative = format!("{}{}", "../".repeat(up), below_root.display());
    let config = ServerConfig::new(
        input_spec(&dir, "in.bin"),
        vec![from_text(&relative, Direction::Output)],
    );
    assert!(matches!(start_error(config), Error::OutputPath(1)));
    assert_eq!(std::fs::read(&input).expect("input"), data);
}

/// The oracle is the file system: when `case.bin` opens the file `Case.bin`, the two
/// names are one file and the start refuses; else they are two files and it starts.
/// Known difference KD-SV1 of the module documentation of `rtklib2_stream::server` for
/// the case where the two names are one file; the case of two files gives the result of
/// RTKLIB-EX.
#[test]
fn letter_case_follows_the_file_system() {
    let dir = TempDir::new("case");
    let data = write_input(&dir, "Case.bin");
    let one_file = std::fs::metadata(dir.path("case.bin")).is_ok() && entries(&dir) == 1;
    let config = ServerConfig::new(
        input_spec(&dir, "Case.bin"),
        vec![spec(&dir.path("case.bin"), Direction::Output)],
    );
    if one_file {
        assert!(matches!(start_error(config), Error::OutputPath(1)));
    } else {
        let server = StreamServer::start(config).expect("start");
        let _ = server.stop();
    }
    assert_eq!(std::fs::read(dir.path("Case.bin")).expect("input"), data);
}

// Unix only: `/dev/null` does not exist on Windows. C compares the text of an output
// with the input only, so two outputs on one device start; the port leaves a path
// that names no regular file out of the file compare.
#[cfg(unix)]
#[test]
fn same_device_for_two_outputs_is_allowed() {
    let dir = TempDir::new("device");
    let data = write_input(&dir, "in.bin");
    let config = ServerConfig::new(
        input_spec(&dir, "in.bin"),
        vec![
            from_text("/dev/null", Direction::Output),
            from_text("/dev/null", Direction::Output),
        ],
    );
    let server = StreamServer::start(config).expect("start");
    let _ = server.stop();
    assert_eq!(std::fs::read(dir.path("in.bin")).expect("input"), data);
}

fn udp_peer() -> std::net::UdpSocket {
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").expect("UDP peer");
    socket.set_read_timeout(Some(TIMEOUT)).unwrap();
    socket
}

/// IPv4 UDP payload ceiling, RFC 8085 section 1.
const MAX_IPV4_UDP_PAYLOAD: usize = 65_507;
/// Default stream block of `str2str` of RTKLIB-EX.
const DEFAULT_UDP_BLOCK_SIZE: usize = 32_768;

fn udp_bytes(length: usize) -> Vec<u8> {
    std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/raw/ubx_20080526.ubx"),
    )
    .unwrap()[..length]
        .to_vec()
}

fn udp_output(socket: &std::net::UdpSocket) -> StreamSpec {
    from_text(
        &format!("udpcli://127.0.0.1:{}", socket.local_addr().unwrap().port()),
        Direction::Output,
    )
}

fn udp_no_second_packet(socket: &std::net::UdpSocket) {
    socket.set_nonblocking(true).unwrap();
    assert_eq!(
        socket.recv_from(&mut [0; 1]).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

// Startup empty send, as in RTKLIB-EX (source, read).
#[test]
fn udp_output_start_writes_one_empty_datagram() {
    use std::io::Write;
    let socket = udp_peer();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let input = from_text(
        &format!(
            "tcpcli://127.0.0.1:{}",
            listener.local_addr().unwrap().port()
        ),
        Direction::Input,
    );
    let mut config = ServerConfig::new(input, vec![udp_output(&socket)]);
    config.options.timeout = Some(Duration::from_secs(1));
    let server = StreamServer::start(config).unwrap();
    assert_eq!(socket.recv_from(&mut [0; 128]).unwrap().0, 0);
    let before = server.status();
    for stream in &before.streams {
        assert_eq!(
            (stream.bytes_read, stream.bytes_written, stream.dropped),
            (0, 0, 0)
        );
        assert_ne!(stream.state, rtklib2_stream::stream::StreamState::Error);
    }
    // One byte cannot be split into several positive TCP reads.
    let data = &udp_bytes(1);
    let mut input_peer = accept_before(&listener);
    input_peer.set_write_timeout(Some(TIMEOUT)).unwrap();
    input_peer.write_all(data).unwrap();
    let mut buffer = [0; 128];
    let count = socket.recv_from(&mut buffer).unwrap().0;
    assert_eq!(&buffer[..count], data);
    wait_until("positive UDP bytes accounted", || {
        server.status().streams[1].bytes_written == data.len() as u64
    });
    let status = server.stop();
    assert_eq!(status.streams[0].bytes_read, data.len() as u64);
    assert_eq!(status.streams[1].bytes_written, data.len() as u64);
    assert_eq!(status.streams[1].dropped, 0);
    assert_eq!(
        status.streams[1].bytes_written + status.streams[1].dropped,
        status.streams[0].bytes_read
    );
    udp_no_second_packet(&socket);
}

// Native peer / RFC 768: one input packet becomes one block of identical bytes.
#[test]
fn udp_input_goes_to_file_and_input_log() {
    let dir = TempDir::new("udp-input");
    let output = dir.path("out.bin");
    let log = dir.path("input.log");
    let (server, port) = (0..16)
        .find_map(|_| {
            let reservation = udp_peer();
            let port = reservation.local_addr().unwrap().port();
            drop(reservation);
            let mut input = from_text(&format!("udpsvr://127.0.0.1:{port}"), Direction::Input);
            input.log = Some(spec(&log, Direction::Output).path);
            let mut config = ServerConfig::new(input, vec![spec(&output, Direction::Output)]);
            config.options.timeout = Some(Duration::from_secs(1));
            match StreamServer::start(config) {
                Ok(server) => Some((server, port)),
                Err(Error::Open { error, .. }) if error.kind() == std::io::ErrorKind::AddrInUse => {
                    None
                }
                Err(error) => panic!("start UDP input: {error}"),
            }
        })
        .expect("free reserved UDP port");
    let source = udp_peer();
    let data = udp_bytes(4096);
    let mut expected = Vec::new();
    for packet in data.chunks(512) {
        source
            .send_to(packet, (std::net::Ipv4Addr::LOCALHOST, port))
            .unwrap();
        expected.extend_from_slice(packet);
        wait_until("UDP input and log accounted", || {
            let status = server.status();
            status.streams[1].bytes_written == expected.len() as u64
                && status.logs[0].as_ref().unwrap().bytes_written == expected.len() as u64
        });
    }
    let status = server.stop();
    assert_eq!(status.streams[0].bytes_read, expected.len() as u64);
    for stream in [&status.streams[1], status.logs[0].as_ref().unwrap()] {
        assert_eq!(stream.bytes_written, expected.len() as u64);
        assert_eq!(stream.dropped, 0);
        assert_eq!(
            stream.bytes_written + stream.dropped,
            status.streams[0].bytes_read
        );
    }
    assert_eq!(std::fs::read(output).unwrap(), expected);
    assert_eq!(std::fs::read(log).unwrap(), expected);
}

// The first empty datagram is the startup write of 0 bytes, as RTKLIB-EX makes it.
#[test]
fn udp_file_input_sends_one_positive_datagram() {
    let dir = TempDir::new("udp-output");
    let data = udp_bytes(DEFAULT_UDP_BLOCK_SIZE);
    assert_eq!(data.len(), DEFAULT_UDP_BLOCK_SIZE);
    std::fs::write(dir.path("in.bin"), &data).unwrap();
    let socket = udp_peer();
    let mut config = ServerConfig::new(
        spec(&dir.path("in.bin"), Direction::Input),
        vec![udp_output(&socket)],
    );
    config.options.timeout = Some(Duration::from_secs(1));
    let server = StreamServer::start(config).unwrap();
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
    wait_until("UDP file bytes accounted", || {
        server.status().streams[1].bytes_written == data.len() as u64
    });
    let status = server.stop();
    assert_eq!(status.streams[0].bytes_read, data.len() as u64);
    assert_eq!(status.streams[1].bytes_written, data.len() as u64);
    assert_eq!(status.streams[1].dropped, 0);
    assert_eq!(
        status.streams[1].bytes_written + status.streams[1].dropped,
        status.streams[0].bytes_read
    );
    udp_no_second_packet(&socket);
}

// The empty startup datagram and the command packet are those of RTKLIB-EX. The
// separate count of the command bytes is known difference KD-NR1 of
// `rtklib2_stream::server`: rule of rtklib2.
#[test]
fn udp_configured_start_sends_existing_empty_then_command_packet() {
    use rtklib2_stream::command::parse_command_file;
    let dir = TempDir::new("udp-command-start");
    std::fs::write(dir.path("in.bin"), b"").unwrap();
    let peer = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    peer.set_read_timeout(Some(TIMEOUT)).unwrap();
    let port = peer.local_addr().unwrap().port();
    let mut config = ServerConfig::new(
        spec(&dir.path("in.bin"), Direction::Input),
        vec![from_text(
            &format!("udpcli://127.0.0.1:{port}"),
            Direction::Output,
        )],
    );
    config.commands = vec![None, Some(parse_command_file("!HEX 01 02").unwrap())];
    let server = StreamServer::start(config).unwrap();
    let mut packet = [0; 16];
    let mut received = Vec::new();
    for _ in 0..2 {
        let count = peer.recv(&mut packet).unwrap();
        received.push(packet[..count].to_vec());
    }
    received.sort();
    assert_eq!(received, [Vec::new(), vec![1, 2]]);
    let status = server.stop();
    assert_eq!(status.streams[1].bytes_written, 0);
    assert_eq!(status.streams[1].command_bytes_written, 2);
    assert_eq!(status.streams[1].command_bytes_dropped, 0);
}

fn ntrips_config(listener: &TcpListener, input: StreamSpec) -> ServerConfig {
    let port = listener.local_addr().unwrap().port();
    let output = from_text(
        &format!("ntrips://user:pw@127.0.0.1:{port}/MOUNT:RTCM3"),
        Direction::Output,
    );
    let mut config = ServerConfig::new(input, vec![output]);
    config.options.timeout = Some(Duration::from_secs(1));
    config.options.reconnect = Duration::from_secs(1);
    config
}

// The request is the stored request of RTKLIB-EX with the agent text `rtklib2/<crate
// version>` (KD-NC2 of the module documentation of `rtklib2_stream::ntrip`).
fn ntrips_request(listener: &TcpListener) -> std::net::TcpStream {
    let peer = loopback::try_accept_before(listener);
    let (peer, actual) = match peer {
        Some(mut peer) => {
            let actual = read_request(&mut peer);
            (Some(peer), actual)
        }
        None => (None, Vec::new()),
    };
    let expected = loopback::with_port_agent(include_bytes!(
        "../../../testdata/reference/str2str_ntrips_request_a.txt"
    ));
    assert_eq!(actual, expected, "stored C SOURCE request");
    peer.unwrap()
}

fn ntrips_ready(server: &StreamServer) -> bool {
    matches!(
        server.status().streams[1].state,
        rtklib2_stream::stream::StreamState::Connected
            | rtklib2_stream::stream::StreamState::Active
    )
}

// Known difference KD-NS4 of the module documentation of `rtklib2_stream::ntrip`: a
// source output progresses once per idle server cycle, so the handshake and the
// reconnect need no data. This is the rule of rtklib2.
#[test]
fn ntrips_idle_handshake_and_reconnect() {
    let dir = TempDir::new("source-idle");
    std::fs::write(dir.path("in.bin"), []).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let config = ntrips_config(&listener, spec(&dir.path("in.bin"), Direction::Input));
    let server = StreamServer::start(config).unwrap();
    let mut first = ntrips_request(&listener);
    first.write_all(b"OK\r\n").unwrap();
    wait_until("idle source ready", || ntrips_ready(&server));
    drop(first);
    wait_until("idle source lost", || {
        server.status().streams[1].message.as_deref() == Some("disconnected")
    });
    let mut second = ntrips_request(&listener);
    second.write_all(b"OK\r\n").unwrap();
    wait_until("idle source retry ready", || ntrips_ready(&server));
    let status = server.stop();
    assert_eq!(status.streams[0].bytes_read, 0);
    assert_eq!(status.streams[1].bytes_written, 0);
    assert_eq!(status.streams[1].dropped, 0);
    assert_eq!(status.streams[1].command_bytes_written, 0);
    assert!(status.streams[1].command_error.is_none());
}

// A block before the answer `OK` is dropped with no replay, as in RTKLIB-EX. The
// output then reaches `OK` with no more data: known difference KD-NS4 of the module
// documentation of `rtklib2_stream::ntrip`, rule of rtklib2.
#[test]
fn ntrips_final_pre_ok_block_stays_dropped() {
    let dir = TempDir::new("source-final-block");
    let data = &include_bytes!("../../../testdata/raw/ubx_20080526.ubx")[..512];
    std::fs::write(dir.path("in.bin"), data).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let config = ntrips_config(&listener, spec(&dir.path("in.bin"), Direction::Input));
    let server = StreamServer::start(config).unwrap();
    let mut peer = ntrips_request(&listener);
    wait_until("final pre-OK block dropped", || {
        let status = server.status();
        status.streams[0].message.as_deref() == Some("end of file")
            && status.streams[1].dropped == data.len() as u64
    });
    peer.write_all(b"OK\r\n").unwrap();
    wait_until("ready after input EOF", || ntrips_ready(&server));
    let status = server.stop();
    peer.set_read_timeout(Some(TIMEOUT)).unwrap();
    let mut body = Vec::new();
    peer.read_to_end(&mut body).unwrap();
    assert!(body.is_empty(), "pre-OK data replayed");
    assert_eq!(status.streams[1].bytes_written, 0);
    assert_eq!(status.streams[1].dropped, data.len() as u64);
    assert_eq!(status.streams[0].bytes_read, data.len() as u64);
}

// Known difference KD-NS4 of the module documentation of `rtklib2_stream::ntrip`: the
// output reaches `OK` before any data. This is the rule of rtklib2. The tail of the
// answer and the later return bytes go back to the input in order, as in RTKLIB-EX.
#[test]
fn ntrips_paced_input_return_log_and_relay() {
    let dir = TempDir::new("source-return");
    let source_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let input_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let input = from_text(
        &format!(
            "tcpcli://127.0.0.1:{}",
            input_listener.local_addr().unwrap().port()
        ),
        Direction::Input,
    );
    let mut config = ntrips_config(&source_listener, input);
    config.outputs[0].log = Some(spec(&dir.path("return.log"), Direction::Output).path);
    config
        .outputs
        .push(spec(&dir.path("direct.bin"), Direction::Output));
    config.relay_back = Some(1);
    let server = StreamServer::start(config).unwrap();
    let mut input_peer = accept_before(&input_listener);
    let mut source_peer = ntrips_request(&source_listener);
    source_peer.write_all(b"OK\r\nTAIL").unwrap();
    wait_until("paced source ready", || ntrips_ready(&server));
    let data = &include_bytes!("../../../testdata/raw/ubx_20080526.ubx")[..4096];
    input_peer.write_all(data).unwrap();
    source_peer.set_read_timeout(Some(TIMEOUT)).unwrap();
    let mut body = vec![0; data.len()];
    source_peer.read_exact(&mut body).unwrap();
    assert_eq!(body, data);
    source_peer.write_all(b"LATER").unwrap();
    input_peer.set_read_timeout(Some(TIMEOUT)).unwrap();
    let mut returned = [0; 9];
    input_peer.read_exact(&mut returned).unwrap();
    assert_eq!(&returned, b"TAILLATER");
    wait_until("return log persisted", || {
        let status = server.status();
        status.logs[1].as_ref().unwrap().bytes_written == 9
            && status.streams[2].bytes_written == data.len() as u64
    });
    let status = server.stop();
    assert_eq!(std::fs::read(dir.path("return.log")).unwrap(), b"TAILLATER");
    assert_eq!(std::fs::read(dir.path("direct.bin")).unwrap(), data);
    assert_eq!(status.streams[0].bytes_read, data.len() as u64);
    assert_eq!(status.streams[0].bytes_written, 9);
    assert_eq!(status.streams[1].bytes_read, 9);
    assert_eq!(status.streams[1].bytes_written, data.len() as u64);
    assert_eq!(status.streams[1].dropped, 0);
    assert_eq!(status.streams[1].command_bytes_written, 0);
}

// Checks known differences KD-NS1 (a refusal is recoverable until the next retry) and
// KD-NS4 (the output reads each answer with no data) of `rtklib2_stream::ntrip`: rule
// of rtklib2.
#[test]
fn ntrips_refusal_retries_without_worker_failure() {
    let dir = TempDir::new("source-refusal");
    std::fs::write(dir.path("in.bin"), []).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let config = ntrips_config(&listener, spec(&dir.path("in.bin"), Direction::Input));
    let server = StreamServer::start(config).unwrap();
    for answer in [
        b"ERROR - Bad Password\r\n".as_slice(),
        b"ERROR pw\x1b\n\r\n",
    ] {
        let mut peer = ntrips_request(&listener);
        peer.write_all(answer).unwrap();
        wait_until("visible source refusal", || {
            server.status().streams[1].state == rtklib2_stream::stream::StreamState::Error
        });
        let message = server.status().streams[1].message.clone().unwrap();
        assert!(!message.contains("pw"), "status credential leak");
        assert!(
            !message.chars().any(char::is_control),
            "status control leak"
        );
    }
    let mut peer = ntrips_request(&listener);
    peer.write_all(b"OK\r\n").unwrap();
    wait_until("source recovered from refusal", || ntrips_ready(&server));
    let status = server.stop();
    assert!(status.streams[1].command_error.is_none());
    assert_eq!(
        status.streams[1].bytes_written + status.streams[1].dropped,
        0
    );
}

fn ntripc_start(
    input: StreamSpec,
    dir: &TempDir,
    relay: bool,
) -> (StreamServer, std::net::SocketAddr) {
    for _ in 0..10 {
        let reservation = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = reservation.local_addr().unwrap();
        let mut output = from_text(
            &format!("ntripc://user:pw@{address}/MOUNT:RTCM3"),
            Direction::Output,
        );
        output.log = Some(spec(&dir.path("return.log"), Direction::Output).path);
        let mut config = ServerConfig::new(
            input.clone(),
            vec![output, spec(&dir.path("direct.bin"), Direction::Output)],
        );
        config.options.timeout = Some(Duration::from_secs(1));
        config.options.reconnect = Duration::from_secs(1);
        if relay {
            config.relay_back = Some(1);
        }
        drop(reservation);
        match StreamServer::start(config) {
            Ok(server) => return (server, address),
            Err(Error::Open { .. }) => continue,
            Err(_) => panic!("caster start failed"),
        }
    }
    panic!("caster bind collisions");
}
fn ntripc_peer(address: std::net::SocketAddr) -> std::net::TcpStream {
    let mut peer = loopback::caster_client(
        address,
        include_bytes!("../../../testdata/reference/str2str_ntrip_request_a.txt"),
    );
    assert_eq!(read_until(&mut peer, b"\r\n", 64), b"ICY 200 OK\r\n");
    peer
}

// Known difference KD-CAS4 of the module documentation of `rtklib2_stream::ntrip`: idle
// outputs progress requests and closure. This is the rule of rtklib2.
#[test]
fn ntripc_idle_output_progress() {
    let dir = TempDir::new("caster-idle");
    std::fs::write(dir.path("in.bin"), []).unwrap();
    let (server, address) = ntripc_start(spec(&dir.path("in.bin"), Direction::Input), &dir, false);
    let peer = ntripc_peer(address);
    wait_until("idle caster ready", || {
        server.status().streams[1].state == rtklib2_stream::stream::StreamState::Connected
    });
    let mut pending = loopback::caster_client(address, b"GET /MOUNT HTTP/1.0\r\n");
    let mut byte = [0; 1];
    assert_eq!(pending.read(&mut byte).unwrap(), 0);
    drop(peer);
    wait_until("idle caster client closed", || {
        server.status().streams[1].state == rtklib2_stream::stream::StreamState::Waiting
    });
    let mut live = ntripc_peer(address);
    wait_until("live caster peer before stop", || {
        server.status().streams[1].state == rtklib2_stream::stream::StreamState::Connected
    });
    let status = server.stop();
    live.set_read_timeout(Some(TIMEOUT)).unwrap();
    assert_eq!(live.read(&mut byte).unwrap(), 0);
    assert_eq!(status.streams[0].bytes_read, 0);
    assert_eq!(status.streams[1].bytes_read, 0);
    assert_eq!(status.streams[1].bytes_written, 0);
    assert_eq!(status.streams[1].dropped, 0);
    assert!(std::fs::read(dir.path("return.log")).unwrap().is_empty());
}

// A block before the client joins is not replayed, as in RTKLIB-EX. The output answers
// a client that comes after the end of the input: known difference KD-CAS4 of the
// module documentation of `rtklib2_stream::ntrip`, rule of rtklib2.
#[test]
fn ntripc_final_pre_join_block_stays_dropped() {
    let dir = TempDir::new("caster-final");
    let data = &include_bytes!("../../../testdata/raw/ubx_20080526.ubx")[..4096];
    std::fs::write(dir.path("in.bin"), data).unwrap();
    let (server, address) = ntripc_start(spec(&dir.path("in.bin"), Direction::Input), &dir, false);
    wait_until("pre-join loss", || {
        server.status().streams[1].dropped == data.len() as u64
    });
    let mut peer = ntripc_peer(address);
    peer.set_nonblocking(true).unwrap();
    assert!(
        matches!(peer.read(&mut [0; 32]), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
    );
    let status = server.stop();
    assert_eq!(status.streams[1].bytes_written, 0);
    assert_eq!(status.streams[1].dropped, data.len() as u64);
    assert_eq!(status.streams[0].bytes_read, data.len() as u64);
    assert_eq!(std::fs::read(dir.path("direct.bin")).unwrap(), data);
}

// Known difference KD-CAS4 of the module documentation of `rtklib2_stream::ntrip`: the
// output answers both clients before any data. This is the rule of rtklib2. The payload
// to each client, the return bytes and the byte counts are those of RTKLIB-EX (source,
// read).
#[test]
fn ntripc_server_payload_log_and_stop() {
    let dir = TempDir::new("caster-return");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let input = from_text(
        &format!("tcpcli://{}", listener.local_addr().unwrap()),
        Direction::Input,
    );
    let (server, address) = ntripc_start(input, &dir, true);
    let mut input_peer = accept_before(&listener);
    let mut first = ntripc_peer(address);
    let mut second = ntripc_peer(address);
    wait_until("two caster clients", || {
        server.status().streams[1].message.as_deref() == Some("2 clients")
    });
    let data = &include_bytes!("../../../testdata/raw/ubx_20080526.ubx")[..8192];
    for block in data.chunks(4096) {
        input_peer.write_all(block).unwrap();
        for peer in [&mut first, &mut second] {
            let mut received = vec![0; block.len()];
            peer.read_exact(&mut received).unwrap();
            assert_eq!(received, block);
        }
    }
    first.write_all(b"SYNTHETIC\r\n").unwrap();
    input_peer.set_read_timeout(Some(TIMEOUT)).unwrap();
    let mut returned = [0; 11];
    input_peer.read_exact(&mut returned).unwrap();
    assert_eq!(&returned, b"SYNTHETIC\r\n");
    wait_until("caster log and direct output persisted", || {
        let status = server.status();
        status.logs[1].as_ref().unwrap().bytes_written == 11
            && status.streams[2].bytes_written == data.len() as u64
    });
    let status = server.stop();
    assert_eq!(
        std::fs::read(dir.path("return.log")).unwrap(),
        b"SYNTHETIC\r\n"
    );
    assert_eq!(std::fs::read(dir.path("direct.bin")).unwrap(), data);
    assert_eq!(status.streams[0].bytes_read, data.len() as u64);
    assert_eq!(status.streams[0].bytes_written, 11);
    assert_eq!(status.streams[1].bytes_read, 11);
    assert_eq!(status.streams[1].bytes_written, data.len() as u64);
    assert_eq!(status.streams[1].dropped, 0);
    assert_eq!(status.streams[1].command_bytes_written, 0);
}

fn conversion_config() -> rtklib2_formats::rtcm3::Rtcm3ConvertConfig {
    rtklib2_formats::rtcm3::Rtcm3ConvertConfig::new(
        rtklib2_formats::convert::options::InputFormat::Ubx,
        "1004,1019",
        None,
        "",
        rtklib2_formats::rtcm3::StationInfo::default(),
    )
    .unwrap()
}

// The converted bytes are the stored output of RTKLIB-EX; the fields of the public
// configuration and the conversion counts are the rule of this crate.
#[test]
fn conversion_public_config_factory_and_caller_streams() {
    use rtklib2_stream::stream::{StreamOptions, open_stream};
    let source = include_bytes!("../../../testdata/raw/ubx_20080526.ubx");
    let expected = include_bytes!("../../../testdata/reference/str2str_convert_ubx.rtcm3");
    for caller in [false, true] {
        let dir = TempDir::new(if caller {
            "convert-caller"
        } else {
            "convert-factory"
        });
        std::fs::write(dir.path("in.ubx"), source).unwrap();
        let mut config = ServerConfig::new(
            spec(&dir.path("in.ubx"), Direction::Input),
            vec![
                spec(&dir.path("out.rtcm3"), Direction::Output),
                spec(&dir.path("raw.ubx"), Direction::Output),
            ],
        );
        assert!(config.conversions.is_empty());
        config.conversions = vec![Some(conversion_config()), None];
        let server = if caller {
            let options = StreamOptions::default();
            let input = open_stream(&config.input.path, Direction::Input, &options).unwrap();
            let outputs = config
                .outputs
                .iter()
                .map(|s| open_stream(&s.path, Direction::Output, &options).unwrap())
                .collect();
            StreamServer::start_streams(config, input, outputs, vec![None, None, None]).unwrap()
        } else {
            StreamServer::start(config).unwrap()
        };
        wait_until("C conversion and raw output", || {
            let status = server.status();
            status.streams[1].bytes_written == expected.len() as u64
                && status.streams[2].bytes_written == source.len() as u64
        });
        let status = server.stop();
        assert_eq!(std::fs::read(dir.path("out.rtcm3")).unwrap(), expected);
        assert_eq!(std::fs::read(dir.path("raw.ubx")).unwrap(), source);
        let conversion = status.streams[1].conversion.as_ref().unwrap();
        assert_eq!(conversion.stats.input_bytes, source.len() as u64);
        assert_eq!(conversion.stats.generated_bytes, expected.len() as u64);
        assert_eq!(conversion.stats.generated_frames, 314);
        assert_eq!(conversion.discarded_input_bytes, 0);
        assert!(conversion.error.is_none());
        assert_eq!(status.streams[1].dropped, 0);
        assert!(status.streams[0].conversion.is_none());
        assert!(status.streams[2].conversion.is_none());
    }
}

#[test]
fn conversion_count_preflight_preserves_outputs() {
    let dir = TempDir::new("convert-count");
    std::fs::write(dir.path("in.ubx"), b"input").unwrap();
    std::fs::write(dir.path("out.bin"), b"keep").unwrap();
    let mut config = ServerConfig::new(
        spec(&dir.path("in.ubx"), Direction::Input),
        vec![spec(&dir.path("out.bin"), Direction::Output)],
    );
    config.conversions = vec![Some(conversion_config()), None];
    let error = start_error(config);
    assert!(matches!(
        error,
        Error::ConversionCount {
            expected: 1,
            given: 2
        }
    ));
    assert_eq!(std::fs::read(dir.path("out.bin")).unwrap(), b"keep");
    assert_eq!(std::fs::read(dir.path("in.ubx")).unwrap(), b"input");
}

#[test]
fn conversion_udp_writes_one_frame_per_packet() {
    let dir = TempDir::new("convert-udp");
    let source = include_bytes!("../../../testdata/rtcm/convert_navigation_replay.rtcm3");
    let expected =
        include_bytes!("../../../testdata/reference/str2str_convert_navigation_replay.rtcm3");
    std::fs::write(dir.path("in.rtcm3"), source).unwrap();
    let socket = udp_peer();
    let mut config = ServerConfig::new(
        spec(&dir.path("in.rtcm3"), Direction::Input),
        vec![udp_output(&socket)],
    );
    config.conversions = vec![Some(
        rtklib2_formats::rtcm3::Rtcm3ConvertConfig::new(
            rtklib2_formats::convert::options::InputFormat::Rtcm3,
            "1019",
            None,
            "",
            rtklib2_formats::rtcm3::StationInfo::default(),
        )
        .unwrap(),
    )];
    let server = StreamServer::start(config).unwrap();
    let mut packet = [0; 1024];
    assert_eq!(
        socket.recv(&mut packet).unwrap(),
        0,
        "single startup packet"
    );
    let mut reader = rtklib2_formats::rtcm3::Rtcm3Reader::new();
    reader.push(expected);
    let mut count = 0;
    while let Some(frame) = reader.next_frame() {
        let length = socket.recv(&mut packet).unwrap();
        assert_eq!(
            &packet[..length],
            frame.to_bytes(),
            "one full stored C frame per datagram"
        );
        count += 1;
    }
    assert_eq!(count, 4);
    wait_until("UDP conversion counts", || {
        server.status().streams[1].bytes_written == expected.len() as u64
    });
    let status = server.stop();
    assert_eq!(status.streams[1].dropped, 0);
    assert_eq!(
        status.streams[1]
            .conversion
            .as_ref()
            .unwrap()
            .stats
            .generated_frames,
        4
    );
    udp_no_second_packet(&socket);
}
