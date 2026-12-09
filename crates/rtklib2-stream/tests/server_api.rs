//! Use of the stream server from another crate: a configuration is built with `new`
//! and the fields are set by assignment, then the server relays a file input to file
//! outputs and to a TCP client output. Expected values: the relayed bytes equal the
//! input bytes (C `strsvrthread` writes each block it reads to every output,
//! `src/streamsvr.c` lines 507-515). Every wait ends at the first moment that the
//! thing happens and fails after `TIMEOUT`. The test peer is a listener on `127.0.0.1`
//! port 0.

use std::io::Read;
use std::net::TcpListener;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rtklib2_stream::path::{Direction, parse_stream};
use rtklib2_stream::server::{ServerConfig, StreamServer, StreamSpec};

mod loopback;

use loopback::{TIMEOUT, accept_before};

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
    let text = path.to_str().expect("path text");
    StreamSpec::new(parse_stream(text, direction).expect("stream text").0)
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

/// 1 MiB to two files: equal bytes and equal counts (C `strread` and `strwrite` count
/// the bytes taken, `src/stream.c` lines 2934 and 2984). The buffer is 4096 bytes, so
/// the input is 256 blocks, four times the queue of an output: a file input waits for
/// room, so no block is dropped.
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

/// A file to a `tcpcli` output: the test listener gets every byte in order. The input
/// is 10 blocks of 4096 bytes, so less than the buffers of the sockets: a write without
/// wait (C `send_nb`) takes each block whole, whatever the speed of the peer.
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
