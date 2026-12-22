//! Loss test of the client readers on loopback. Each connection gets numbered small
//! blocks with uneven gaps, and busy threads run beside. The reader must get every
//! byte once and in order. A gap near the read wait of the client lets data come in
//! the moment when that wait ends.
//!
//! Expected values: TCP gives the bytes of a connection in order and without loss
//! (RFC 9293); the numbered blocks are made up. No test talks to another host.

use std::io::Write;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rtklib2_stream::Error;
use rtklib2_stream::ntrip::{NtripClient, NtripSettings};
use rtklib2_stream::stream::{ByteStream, StreamOptions, StreamState};
use rtklib2_stream::tcp::TcpClientStream;

#[allow(dead_code, reason = "each block sender needs only part of the helpers")]
mod loopback;

use loopback::{accept_before, read_request};

/// Connections of one reader at the same time.
const CONNECTIONS: u64 = 24;
/// Blocks of one connection.
const BLOCKS: usize = 1500;
/// Bytes of one block: four 4-byte numbers.
const BLOCK_SIZE: usize = 16;
/// Bytes of one connection.
const TOTAL: usize = BLOCKS * BLOCK_SIZE;
/// Longest gap before a block, in microseconds.
const MAX_GAP_US: u64 = 20_000;
/// No byte for this long ends a connection: the rest is lost.
const STALL_LIMIT: Duration = Duration::from_secs(10);
/// Read wait of `NtripClient`: the wait of `TcpClientStream`, so that the gaps lie on
/// both sides of it.
const READ_WAIT: Duration = Duration::from_millis(10);
/// Longest time of a test.
const TEST_LIMIT: Duration = Duration::from_secs(120);

/// Byte `offset` of a connection: the stream is the 4-byte numbers 0, 1, 2 and so on.
fn byte_at(offset: usize) -> u8 {
    ((offset / 4) as u32).to_le_bytes()[offset % 4]
}

/// A client under test. A lost connection is an `Err`.
trait Reader {
    fn read_some(&mut self, buffer: &mut [u8]) -> Result<usize, String>;
    /// State and message for the failure text.
    fn status(&self) -> String;
}

impl Reader for TcpClientStream {
    fn read_some(&mut self, buffer: &mut [u8]) -> Result<usize, String> {
        let count = self.read(buffer).map_err(|error| error.to_string())?;
        if self.state() == StreamState::Waiting {
            return Err("connection lost".to_owned());
        }
        Ok(count)
    }

    fn status(&self) -> String {
        format!("state {:?}, message {:?}", self.state(), self.message())
    }
}

impl Reader for NtripClient {
    fn read_some(&mut self, buffer: &mut [u8]) -> Result<usize, String> {
        self.read(buffer).map_err(|error| match &error {
            // The number names a receive error that std has no word for.
            Error::Io(io) => format!("{error}, os error {:?}", io.raw_os_error()),
            _ => error.to_string(),
        })
    }

    fn status(&self) -> String {
        "NtripClient has no state".to_owned()
    }
}

/// Sends the blocks with gaps from a seeded sequence. Gives the socket back, so that
/// it stays open until the reader has all bytes.
fn send_blocks(mut socket: TcpStream, seed: u64, deadline: Instant) -> std::io::Result<TcpStream> {
    // Without this the system joins small blocks and the gaps are lost.
    socket.set_nodelay(true)?;
    socket.set_write_timeout(Some(STALL_LIMIT))?;
    // Xorshift sequence; the state must not be 0.
    let mut random = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    for block in 0..BLOCKS {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        std::thread::sleep(Duration::from_micros(random % (MAX_GAP_US + 1)));
        if Instant::now() > deadline {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        let start = block * BLOCK_SIZE;
        let bytes: [u8; BLOCK_SIZE] = std::array::from_fn(|i| byte_at(start + i));
        socket.write_all(&bytes)?;
    }
    Ok(socket)
}

/// Reads all bytes of one connection. Gives the count of reads with no data.
fn receive(reader: &mut dyn Reader, deadline: Instant) -> Result<u64, String> {
    let mut buffer = [0u8; 4096];
    let mut offset = 0;
    let mut empty = 0;
    let mut moved = Instant::now();
    let failure = |what: String, offset: usize, reader: &dyn Reader| {
        format!(
            "{what} at offset {offset} of {TOTAL} (block {}), {}",
            offset / BLOCK_SIZE,
            reader.status()
        )
    };
    while offset < TOTAL {
        if Instant::now() > deadline {
            return Err(failure("test time is over".to_owned(), offset, reader));
        }
        let count = match reader.read_some(&mut buffer) {
            Ok(count) => count,
            Err(error) => return Err(failure(error, offset, reader)),
        };
        if count == 0 {
            empty += 1;
            if moved.elapsed() > STALL_LIMIT {
                return Err(failure("no more bytes".to_owned(), offset, reader));
            }
            continue;
        }
        moved = Instant::now();
        for (index, &got) in buffer[..count].iter().enumerate() {
            if offset >= TOTAL || got != byte_at(offset) {
                let seen = &buffer[index..count.min(index + 8)];
                let what = format!("wrong bytes {seen:02x?}");
                return Err(failure(what, offset, reader));
            }
            offset += 1;
        }
    }
    match reader.read_some(&mut buffer) {
        Ok(0) => Ok(empty),
        other => Err(failure(format!("more data: {other:?}"), offset, reader)),
    }
}

/// One connection: a sender thread and the client that `open` gives.
fn connection(
    seed: u64,
    deadline: Instant,
    open: &(dyn Fn(SocketAddr) -> Result<Box<dyn Reader>, String> + Sync),
    accept: fn(&TcpListener) -> std::io::Result<TcpStream>,
) -> Result<u64, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    std::thread::scope(|scope| {
        let sender = scope.spawn(move || send_blocks(accept(&listener)?, seed, deadline));
        // The client is dropped before the join, so a failed reader stops the sender.
        let read = open(address).and_then(|mut client| receive(&mut *client, deadline));
        // The socket is closed here, after the last read.
        let sent = sender
            .join()
            .map_err(|_| "sender panicked".to_owned())
            .map(|result| result.map(drop));
        let empty = read.map_err(|error| format!("{error}; sender: {sent:?}"))?;
        sent?.map_err(|error| format!("sender: {error}"))?;
        Ok(empty)
    })
}

/// Runs `CONNECTIONS` connections at once beside busy threads and fails with the text
/// of every bad connection.
fn run(
    name: &str,
    open: &(dyn Fn(SocketAddr) -> Result<Box<dyn Reader>, String> + Sync),
    accept: fn(&TcpListener) -> std::io::Result<TcpStream>,
) {
    let start = Instant::now();
    let deadline = start + TEST_LIMIT;
    let stop = AtomicBool::new(false);
    // Half of the cores each: the two tests of this file run at the same time.
    let busy = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).max(1));
    let results: Vec<_> = std::thread::scope(|scope| {
        for _ in 0..busy {
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
                    std::hint::spin_loop();
                }
            });
        }
        let threads: Vec<_> = (0..CONNECTIONS)
            .map(|id| scope.spawn(move || connection(id, deadline, open, accept)))
            .collect();
        let results = threads.into_iter().map(|thread| thread.join()).collect();
        stop.store(true, Ordering::Relaxed);
        results
    });
    let mut empty = 0;
    let mut failures = Vec::new();
    for (id, result) in results.into_iter().enumerate() {
        match result.unwrap_or_else(|_| Err("thread panicked".to_owned())) {
            Ok(count) => empty += count,
            Err(error) => failures.push(format!("connection {id}: {error}")),
        }
    }
    // Written past the capture of the test runner: the count of ended read waits tells
    // whether a run on a system reached the case at all.
    let _ = writeln!(
        std::io::stderr(),
        "{name}: {CONNECTIONS} connections of {TOTAL} bytes, {empty} empty reads, \
         {:.1} s, {} failed",
        start.elapsed().as_secs_f64(),
        failures.len()
    );
    assert!(failures.is_empty(), "{name}:\n{}", failures.join("\n"));
}

#[test]
fn tcp_client_stream_gets_every_byte_once_and_in_order() {
    run(
        "TcpClientStream",
        &|address| {
            let options = StreamOptions::default();
            let client = TcpClientStream::new("127.0.0.1", address.port(), &options)
                .map_err(|error| error.to_string())?;
            Ok(Box::new(client))
        },
        |listener| Ok(accept_before(listener)),
    );
}

#[test]
fn ntrip_client_gets_every_byte_once_and_in_order() {
    run(
        "NtripClient",
        &|address| {
            let mut settings = NtripSettings::new("127.0.0.1", "MOUNT");
            settings.port = address.port();
            settings.read_timeout = READ_WAIT;
            let client =
                NtripClient::connect(&settings, STALL_LIMIT).map_err(|error| error.to_string())?;
            Ok(Box::new(client))
        },
        |listener| {
            // The whole request is read first: a close with unread bytes resets the
            // connection and can drop sent data.
            let mut socket = accept_before(listener);
            read_request(&mut socket);
            socket.write_all(b"ICY 200 OK\r\n")?;
            Ok(socket)
        },
    );
}
